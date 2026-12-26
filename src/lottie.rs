//! Discord's Lottie stickers (`.json`, e.g. the built-in Wave): parsed by velato, drawn on the
//! CPU by vello_cpu, every frame up front, so they play like GIFs.

use velato::{Composition, RenderSink, Renderer, model::ImageAsset, model::fixed};
use vello_cpu::{
  PaintType, Pixmap, RenderContext, Resources,
  kurbo::{Affine, BezPath, Shape},
  peniko::{BlendMode, Brush, Fill, ImageAlphaType},
};

/// Frames per second drawn (Lottie is usually 60; 30 keeps a sticker at a few MB).
const MAX_FPS: f64 = 30.;
const MAX_FRAMES: usize = 200;
const TOLERANCE: f64 = 0.1;

struct Sink<'a>(&'a mut RenderContext);

fn path(shape: &impl Shape) -> BezPath {
  shape.to_path(TOLERANCE)
}

impl RenderSink for Sink<'_> {
  fn push_layer(&mut self, blend: impl Into<BlendMode>, alpha: f32, transform: Affine, shape: &impl Shape) {
    self.0.set_transform(transform);
    self.0.push_layer(Some(&path(shape)), Some(blend.into()), Some(alpha), None, None);
  }

  fn push_clip_layer(&mut self, transform: Affine, shape: &impl Shape) {
    self.0.set_transform(transform);
    self.0.push_clip_layer(&path(shape));
  }

  fn pop_layer(&mut self) {
    self.0.pop_layer();
  }

  fn draw(&mut self, stroke: Option<&fixed::Stroke>, transform: Affine, brush: &fixed::Brush, shape: &impl Shape) {
    let paint: PaintType = match brush {
      Brush::Solid(c) => PaintType::Solid(*c),
      Brush::Gradient(g) => PaintType::Gradient(g.clone()),
      Brush::Image(_) => return,
    };
    self.0.set_transform(transform);
    self.0.set_paint(paint);
    let p = path(shape);
    match stroke {
      Some(s) => {
        self.0.set_stroke(s.clone());
        self.0.stroke_path(&p);
      }
      None => {
        self.0.set_fill_rule(Fill::NonZero);
        self.0.fill_path(&p);
      }
    }
  }

  // stickers are vector-only; embedded bitmaps are skipped
  fn draw_image(&mut self, _: &ImageAsset, _: Affine, _: f64) {}
}

/// The animation's frames (all of them, or just the first when `still`), fit inside `w`×`h`
/// device px: straight-alpha RGBA, their size, and the delay per frame in ms. `None` if the
/// JSON isn't a Lottie velato can read.
pub fn frames(json: &[u8], w: u32, h: u32, still: bool) -> Option<(Vec<Vec<u8>>, (u32, u32), u32)> {
  let comp = Composition::from_slice(json).ok()?;
  let (cw, ch) = (comp.width.max(1) as f64, comp.height.max(1) as f64);
  let s = (w as f64 / cw).min(h as f64 / ch);
  let (fw, fh) = (((cw * s).round() as u32).clamp(1, 2048), ((ch * s).round() as u32).clamp(1, 2048));
  let fr = if comp.frame_rate > 0. { comp.frame_rate } else { 60. };
  // step through the timeline in whole source frames, at most MAX_FPS
  let step = (fr / MAX_FPS).ceil().max(1.);
  let (start, end) = (comp.frames.start, comp.frames.end);
  let n = if still { 1 } else { (((end - start) / step).ceil().max(1.) as usize).min(MAX_FRAMES) };
  let delay = ((step / fr) * 1000.).round().max(10.) as u32;

  let mut ctx = RenderContext::new(fw as u16, fh as u16);
  let mut res = Resources::new();
  let mut renderer = Renderer::new();
  let mut out = Vec::with_capacity(n);
  for i in 0..n {
    ctx.reset();
    renderer.append(&comp, start + i as f64 * step, Affine::scale(s), 1., &mut Sink(&mut ctx));
    ctx.flush();
    let mut px = Pixmap::new(fw as u16, fh as u16);
    ctx.render(&mut px, &mut res);
    out.push(px.take_rgba8(ImageAlphaType::Alpha));
  }
  Some((out, (fw, fh), delay))
}
