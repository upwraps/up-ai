//! Images: fetched once (disk cache), decoded and shrunk to the size they're drawn at,
//! off the UI thread. A 40 px avatar costs 6 KB of RAM, not the CDN original.

use std::{
  collections::{HashMap, VecDeque},
  hash::{Hash, Hasher},
  path::PathBuf,
  sync::Arc,
};

use gpui::{App, EntityId, Global, RenderImage};
use image::{Frame, ImageBuffer, imageops::FilterType};

use crate::api::rt;

const RAM_CAP: usize = 96 << 20; // decoded pixels kept in memory

enum Slot {
  Loading(Vec<EntityId>),
  Ready(Arc<RenderImage>, usize),
  Failed,
}

#[derive(Default)]
pub struct Images {
  slots: HashMap<(String, u32, u32), Slot>,
  order: VecDeque<(String, u32, u32)>,
  bytes: usize,
}

impl Global for Images {}

fn cache_dir() -> PathBuf {
  let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
  PathBuf::from(home).join(".cache/v1-native/img")
}

/// Discord CDN links carry expiring signatures; the picture behind them doesn't change.
fn stable(url: &str) -> String {
  let Some((base, q)) = url.split_once('?') else { return url.to_string() };
  let keep: Vec<&str> = q.split('&').filter(|p| !(p.starts_with("ex=") || p.starts_with("is=") || p.starts_with("hm=") || p.is_empty())).collect();
  if keep.is_empty() { base.to_string() } else { format!("{base}?{}", keep.join("&")) }
}

fn file_for(url: &str) -> PathBuf {
  let mut h = std::collections::hash_map::DefaultHasher::new();
  stable(url).hash(&mut h);
  cache_dir().join(format!("{:016x}", h.finish()))
}

async fn fetch(http: reqwest::Client, url: String) -> anyhow::Result<Vec<u8>> {
  // local files (soundboard thumbnails) load straight from disk
  if url.starts_with('/') {
    return Ok(tokio::fs::read(&url).await?);
  }
  let path = file_for(&url);
  if let Ok(b) = tokio::fs::read(&path).await {
    return Ok(b);
  }
  let b = http.get(&url).send().await?.error_for_status()?.bytes().await?.to_vec();
  let _ = tokio::fs::create_dir_all(cache_dir()).await;
  let tmp = path.with_extension("part");
  if tokio::fs::write(&tmp, &b).await.is_ok() {
    let _ = tokio::fs::rename(&tmp, &path).await;
  }
  Ok(b)
}

const MAX_FRAMES: usize = 200;

/// Shapes cut into the pixels with an anti-aliased edge (GPU clipping of images is jagged).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
  Square,
  Circle,
  /// Rounded corners, radius in logical px.
  Round(u8),
}

fn mask(img: &mut image::RgbaImage, shape: Shape, scale: f32) {
  let (w, h) = (img.width() as f32, img.height() as f32);
  let r = match shape {
    Shape::Square => return,
    Shape::Circle => w.min(h) / 2.,
    Shape::Round(r) => (r as f32 * scale).min(w.min(h) / 2.),
  };
  for (x, y, px) in img.enumerate_pixels_mut() {
    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
    // distance outside the rounded rectangle (negative inside)
    let dx = (r - cx).max(cx - (w - r)).max(0.);
    let dy = (r - cy).max(cy - (h - r)).max(0.);
    let d = (dx * dx + dy * dy).sqrt() - r;
    let a = (0.5 - d).clamp(0., 1.);
    if a < 1. {
      px.0[3] = (px.0[3] as f32 * a).round() as u8;
    }
  }
}

fn bgra(mut rgba: image::RgbaImage) -> image::RgbaImage {
  for px in rgba.pixels_mut() {
    px.0.swap(0, 2);
  }
  rgba
}

/// All frames of an animated GIF / WebP, each shrunk to fit `w`×`h`. `None` when not animated.
fn decode_anim(bytes: &[u8], w: u32, h: u32, cover: bool, shape: Shape, scale: f32) -> Option<RenderImage> {
  use image::{AnimationDecoder, ImageFormat, codecs::gif::GifDecoder, codecs::webp::WebPDecoder};
  let fmt = image::guess_format(bytes).ok()?;
  let frames: Vec<image::Frame> = match fmt {
    ImageFormat::Gif => GifDecoder::new(std::io::Cursor::new(bytes)).ok()?.into_frames().take(MAX_FRAMES).collect::<Result<_, _>>().ok()?,
    ImageFormat::WebP => {
      let d = WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
      if !d.has_animation() {
        return None;
      }
      d.into_frames().take(MAX_FRAMES).collect::<Result<_, _>>().ok()?
    }
    _ => return None,
  };
  if frames.len() < 2 {
    return None;
  }
  let out: Vec<Frame> = frames
    .into_iter()
    .map(|f| {
      let delay = f.delay();
      let buf = f.into_buffer();
      let (fw, fh) = fit_dims(buf.width(), buf.height(), w, h, cover);
      let small = if (fw, fh) == (buf.width(), buf.height()) { buf } else if cover { image::DynamicImage::ImageRgba8(buf).resize_to_fill(fw, fh, FilterType::Triangle).into_rgba8() } else { image::imageops::resize(&buf, fw, fh, FilterType::Triangle) };
      let mut small = small;
      mask(&mut small, shape, scale);
      Frame::from_parts(bgra(small), 0, 0, delay)
    })
    .collect();
  Some(RenderImage::new(out))
}

fn fit_dims(iw: u32, ih: u32, w: u32, h: u32, cover: bool) -> (u32, u32) {
  if cover {
    return (w, h);
  }
  if iw <= w && ih <= h {
    return (iw, ih);
  }
  let s = (w as f32 / iw as f32).min(h as f32 / ih as f32);
  (((iw as f32 * s).round() as u32).max(1), ((ih as f32 * s).round() as u32).max(1))
}

/// Decode, fit inside `w`×`h` device pixels (cover for squares), convert to BGRA.
/// A preview of a local file (upload cards): cover-cropped to w×h, rounded corners.
pub fn thumb(bytes: &[u8], w: f32, h: f32, scale: f32) -> Option<RenderImage> {
  decode(bytes, (w * scale).ceil() as u32, (h * scale).ceil() as u32, true, false, Shape::Round(4), scale).ok()
}

/// A Lottie sticker (JSON), drawn frame by frame; fit, never cropped.
fn decode_lottie(bytes: &[u8], w: u32, h: u32, anim: bool, shape: Shape, scale: f32) -> anyhow::Result<RenderImage> {
  let (frames, (fw, fh), delay) = crate::lottie::frames(bytes, w, h, !anim).ok_or_else(|| anyhow::anyhow!("unreadable Lottie"))?;
  let out: Vec<Frame> = frames
    .into_iter()
    .filter_map(|px| {
      let mut img = image::RgbaImage::from_raw(fw, fh, px)?;
      mask(&mut img, shape, scale);
      Some(Frame::from_parts(bgra(img), 0, 0, image::Delay::from_numer_denom_ms(delay, 1)))
    })
    .collect();
  anyhow::ensure!(!out.is_empty(), "empty Lottie");
  Ok(RenderImage::new(out))
}

fn decode(bytes: &[u8], w: u32, h: u32, cover: bool, anim: bool, shape: Shape, scale: f32) -> anyhow::Result<RenderImage> {
  // Discord's Lottie stickers come as JSON
  if bytes.trim_ascii_start().first() == Some(&b'{') {
    return decode_lottie(bytes, w, h, anim, shape, scale);
  }
  if anim {
    if let Some(r) = decode_anim(bytes, w, h, cover, shape, scale) {
      return Ok(r);
    }
  }
  let img = image::load_from_memory(bytes)?;
  let img = if cover {
    img.resize_to_fill(w, h, FilterType::CatmullRom)
  } else if img.width() > w || img.height() > h {
    img.resize(w, h, FilterType::CatmullRom)
  } else {
    img
  };
  let mut rgba = img.into_rgba8();
  mask(&mut rgba, shape, scale);
  let buf: ImageBuffer<image::Rgba<u8>, Vec<u8>> = bgra(rgba);
  Ok(RenderImage::new([Frame::new(buf)]))
}

impl Images {
  /// The image at `url`, sized to `w`×`h` logical px. `None` while loading; `viewer` is
  /// notified when it arrives. `cover` crops to fill (avatars, icons); otherwise fits.
  pub fn get(cx: &mut App, http: &reqwest::Client, url: &str, w: f32, h: f32, scale: f32, cover: bool, viewer: EntityId) -> Option<Arc<RenderImage>> {
    Self::get_ex(cx, http, url, w, h, scale, cover, false, viewer)
  }

  /// A cover-fit image with its shape cut in (avatars: `Circle`, server icons: `Round`).
  pub fn shaped(cx: &mut App, http: &reqwest::Client, url: &str, size: f32, scale: f32, shape: Shape, viewer: EntityId) -> Option<Arc<RenderImage>> {
    Self::load(cx, http, url, size, size, scale, true, false, shape, viewer)
  }

  /// Like `get`, but keeps every frame of animated GIF/WebP so it plays.
  pub fn get_ex(cx: &mut App, http: &reqwest::Client, url: &str, w: f32, h: f32, scale: f32, cover: bool, anim: bool, viewer: EntityId) -> Option<Arc<RenderImage>> {
    Self::load(cx, http, url, w, h, scale, cover, anim, Shape::Square, viewer)
  }

  #[allow(clippy::too_many_arguments)]
  fn load(cx: &mut App, http: &reqwest::Client, url: &str, w: f32, h: f32, scale: f32, cover: bool, anim: bool, shape: Shape, viewer: EntityId) -> Option<Arc<RenderImage>> {
    let (pw, ph) = ((w * scale).ceil().max(1.) as u32, (h * scale).ceil().max(1.) as u32);
    let key = (format!("{}{:?}|{}", if anim { "a|" } else { "" }, shape, stable(url)), pw, ph);
    let store = cx.default_global::<Images>();
    match store.slots.get_mut(&key) {
      Some(Slot::Ready(img, _)) => return Some(img.clone()),
      Some(Slot::Failed) => return None,
      Some(Slot::Loading(w)) => {
        if !w.contains(&viewer) {
          w.push(viewer);
        }
        return None;
      }
      None => {}
    }
    store.slots.insert(key.clone(), Slot::Loading(vec![viewer]));
    let (http, url) = (http.clone(), url.to_string());
    let job = rt().spawn(async move {
      let bytes = fetch(http, url).await?;
      tokio::task::spawn_blocking(move || decode(&bytes, pw, ph, cover, anim, shape, scale)).await?
    });
    cx.spawn(async move |cx| {
      let res = job.await.map_err(anyhow::Error::from).and_then(|r| r);
      cx.update(|cx| {
        let store = cx.default_global::<Images>();
        let waiters = match store.slots.remove(&key) {
          Some(Slot::Loading(w)) => w,
          _ => vec![],
        };
        match res {
          Ok(img) => {
            let size = (pw * ph * 4) as usize * img.frame_count().max(1);
            store.slots.insert(key.clone(), Slot::Ready(Arc::new(img), size));
            store.order.push_back(key);
            store.bytes += size;
            while store.bytes > RAM_CAP {
              let Some(old) = store.order.pop_front() else { break };
              if let Some(Slot::Ready(_, s)) = store.slots.remove(&old) {
                store.bytes -= s;
              }
            }
          }
          Err(e) => {
            log::debug!("image: {e}");
            store.slots.insert(key, Slot::Failed);
          }
        }
        for id in waiters {
          cx.notify(id);
        }
      });
    })
    .detach();
    None
  }
}
