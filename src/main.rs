//! DiscordGPUIBotClient: Discord as V1 (a bot account), drawn by GPUI (gpui-fast) instead of a browser engine.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod ai;
mod api;
mod bench;
mod call;
mod chat;
mod settings;
mod images;
mod lottie;
mod md;
mod picker;
mod prefs;
mod profile;
mod store;
mod theme;
mod ui;
mod usersettings;
mod voice;
mod wire;

use std::borrow::Cow;

use gpui::{App, AppContext as _, Application, AssetSource, Bounds, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, WindowBounds, WindowDecorations, WindowOptions, div, px, size};

/// V1 Client's SVG icons, compiled into the binary.
#[derive(rust_embed::RustEmbed)]
#[folder = "assets"]
struct Embedded;

struct Assets;

impl AssetSource for Assets {
  fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
    // Discord's own icons, ripped locally into ~/.local/share/v1-native/icons (never shipped), win
    if let Some(name) = path.strip_prefix("icons/") {
      if let Ok(home) = std::env::var("HOME") {
        if let Ok(b) = std::fs::read(std::path::PathBuf::from(home).join(".local/share/v1-native/icons").join(name)) {
          return Ok(Some(Cow::Owned(b)));
        }
      }
    }
    Ok(Embedded::get(path).map(|f| f.data))
  }

  fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
    Ok(Embedded::iter().filter(|p| p.starts_with(path)).map(|p| p.to_string().into()).collect())
  }
}

/// Discord's gg sans, converted to TTF once into ~/.local/share/v1-native/fonts (not shipped in the repo).
fn load_fonts(cx: &mut App) {
  let Ok(home) = std::env::var("HOME") else { return };
  let dir = std::path::PathBuf::from(home).join(".local/share/v1-native/fonts");
  let fonts: Vec<Cow<'static, [u8]>> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "ttf" || x == "otf")).filter_map(|e| std::fs::read(e.path()).ok()).map(Cow::Owned).collect();
  if let Err(e) = cx.text_system().add_fonts(fonts) {
    log::warn!("fonts: {e}");
  }
}

/// Shown until V1 answers; then swapped for the real window content.
struct Boot {
  root: Option<gpui::Entity<ui::Root>>,
  error: Option<SharedString>,
}

impl Render for Boot {
  fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
    match &self.root {
      Some(r) => div().size_full().child(r.clone()),
      None => div()
        .size_full()
        .bg(theme::bg())
        .text_color(theme::text())
        .font_family("gg sans")
        .flex()
        .items_center()
        .justify_center()
        .child(self.error.clone().unwrap_or_else(|| "Connecting to V1".into())),
    }
  }
}

fn main() {
  if let Some(v) = prefs::get_json("scroll_speed").and_then(|v| v.as_f64()) {
    chat::set_scroll_speed(v as f32);
  }
  // PipeWire's ALSA bridge ignores the buffer size we ask cpal for and runs 256-frame (5 ms) cycles,
  // which drop out on this machine (crackle). Ask the graph for 1024 frames (21 ms) instead.
  if std::env::var_os("PIPEWIRE_LATENCY").is_none() {
    unsafe { std::env::set_var("PIPEWIRE_LATENCY", "1024/48000") };
  }
  env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
  let api = match api::Api::from_config() {
    Ok(a) => a,
    Err(e) => {
      eprintln!("v1-native: {e}");
      std::process::exit(1);
    }
  };
  // start loading before the window exists: the network and the GPU start-up overlap
  let boot = api::rt().spawn(store::Store::load(api.clone()));

  Application::with_platform(gpui_platform::current_platform(false)).with_assets(Assets).run(move |cx: &mut App| {
    gpui_component::init(cx);
    load_fonts(cx);
    theme::set_outlines(prefs::get_bool("outlines").unwrap_or(false));
    // gpui-component draws the window frame (shadow, resize edges) from its theme: make it ours
    gpui_component::Theme::change(gpui_component::ThemeMode::Dark, None, cx);
    {
      let th = gpui_component::Theme::global_mut(cx);
      th.font_family = "gg sans".into();
      th.colors.window_border = theme::bg();
      th.colors.background = theme::bg();
      th.colors.foreground = theme::text();
      th.colors.muted_foreground = theme::text();
      th.colors.border = theme::line();
      th.colors.input = gpui::transparent_black();
      th.colors.caret = theme::text();
      th.colors.selection = theme::accent_soft();
    }
    let bounds = Bounds::centered(None, size(px(1400.), px(900.)), cx);
    let opts = WindowOptions {
      window_bounds: Some(WindowBounds::Windowed(bounds)),
      window_decorations: Some(WindowDecorations::Client),
      window_min_size: Some(size(px(940.), px(500.))),
      app_id: Some("DiscordGPUIBotClient".into()),
      titlebar: Some(gpui::TitlebarOptions { title: Some("DiscordGPUIBotClient".into()), ..Default::default() }),
      ..Default::default()
    };
    cx.open_window(opts, move |window, cx| {
      let bootv = cx.new(|_| Boot { root: None, error: None });
      let weak = bootv.downgrade();
      window
        .spawn(cx, async move |cx| {
          let got = boot.await.map_err(anyhow::Error::from).and_then(|r| r);
          cx.update(|window, cx| match got {
            Ok((state, dms)) => {
              let store = cx.new(|cx| store::Store::new(api, state, dms, cx));
              let root = cx.new(|cx| ui::Root::new(store, window, cx));
              weak.update(cx, |b, cx| {
                b.root = Some(root);
                cx.notify();
              })
              .ok();
            }
            Err(e) => {
              weak.update(cx, |b, cx| {
                b.error = Some(format!("Can't reach V1: {e}").into());
                cx.notify();
              })
              .ok();
            }
          })
          .ok();
        })
        .detach();
      cx.new(|cx| gpui_component::Root::new(bootv, window, cx))
    })
    .unwrap();
    cx.activate(true);
  });
}
