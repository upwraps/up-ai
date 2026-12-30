//! up's ai: use Discord as your bot (a bot account), drawn by GPUI (gpui-fast) instead of a browser engine.
//! Based on V1 Client by PointOfPressure (AGPL-3.0).

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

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
#[cfg(feature = "voice")]
mod voice;
#[cfg(not(feature = "voice"))]
#[path = "voice_stub.rs"]
mod voice;
mod paths;
mod wire;

use std::borrow::Cow;

use gpui::{App, AppContext as _, Application, AssetSource, Bounds, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, WindowBounds, WindowDecorations, WindowOptions, div, px, size};

/// The app's SVG icons, compiled into the binary.
#[derive(rust_embed::RustEmbed)]
#[folder = "assets"]
struct Embedded;

struct Assets;

impl AssetSource for Assets {
  fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
    // The code still asks for Discord's icon names (icons/discord/*); up's ai draws its own instead.
    if let Some(name) = path.strip_prefix("icons/discord/").and_then(|n| n.strip_suffix(".svg")) {
      return Ok(Embedded::get(&format!("icons/{}.svg", own_icon(name))).map(|f| f.data));
    }
    Ok(Embedded::get(path).map(|f| f.data))
  }

  fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
    Ok(Embedded::iter().filter(|p| p.starts_with(path)).map(|p| p.to_string().into()).collect())
  }
}

/// up's ai's own icon for each Discord icon name the UI asks for.
fn own_icon(discord: &str) -> &'static str {
  match discord {
    "SparklesIcon" => "spark",
    "ChatIcon" => "chat",
    "ChatCheckIcon" | "CheckmarkSmallBoldIcon" => "read",
    "PencilIcon" => "edit",
    "DoorExitIcon" => "leave",
    "UserCircleIcon" => "head",
    "ThreadIcon" => "threads",
    "StopIcon" => "stop",
    "MicrophoneIcon" | "WaveformIcon" => "mic",
    "WaveformSlashIcon" => "micOff",
    "CopyIcon" => "copy",
    "BellIcon" => "bell",
    "AtIcon" => "at",
    "WrenchIcon" | "SettingsIcon" => "gear",
    "TrashIcon" => "trash",
    "TimerIcon" | "ClockIcon" => "clock",
    "SlashBoxIcon" => "code",
    "ShieldUserIcon" | "ShieldIcon" => "shield",
    "SendMessageIcon" => "send",
    "ScreenArrowIcon" => "desktop",
    "ReactionIcon" => "smile",
    "PinIcon" => "pin",
    "PhoneHangUpIcon" => "close",
    "PhoneCallIcon" | "SoundboardIcon" => "speaker",
    "PaintPaletteIcon" => "palette",
    "MagnifyingGlassIcon" => "search",
    "LockIcon" | "LockUnlockedIcon" => "lock",
    "LinkIcon" => "link",
    "LanguageIcon" => "translate",
    "IdIcon" => "idcard",
    "HammerIcon" => "hammer",
    "GroupPlusIcon" => "invite",
    "FolderIcon" => "folder",
    "ConnectionFineIcon" | "ConnectionUnknownIcon" => "web",
    "CirclePlusIcon" => "plus",
    "ArrowSmallRightIcon" => "fwd",
    "ArrowSmallLeftIcon" => "back",
    "ArrowAngleRightUpIcon" => "fwdi",
    "ArrowAngleLeftUpIcon" => "reply",
    "AnnouncementsIcon" => "announce",
    _ => "dots",
  }
}

/// Shown until the bot helper answers; then swapped for the real window content.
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
        .font_family(crate::theme::FONT)
        .flex()
        .items_center()
        .justify_center()
        .child(self.error.clone().unwrap_or_else(|| "Connecting to your bot…".into())),
    }
  }
}

fn main() {
  if let Some(v) = prefs::get_json("scroll_speed").and_then(|v| v.as_f64()) {
    chat::set_scroll_speed(v as f32);
  }
  #[cfg(all(feature = "voice", target_os = "linux"))]
  if std::env::var_os("PIPEWIRE_LATENCY").is_none() {
    // PipeWire's ALSA bridge runs 5 ms cycles that crackle; ask for 21 ms
    unsafe { std::env::set_var("PIPEWIRE_LATENCY", "1024/48000") };
  }
  env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
  // start loading before the window exists: the network and the GPU start-up overlap.
  // A missing config isn't fatal: the window opens and says how to fix it.
  let api = api::Api::from_config();
  let boot = api.as_ref().ok().map(|a| api::rt().spawn(store::Store::load(a.clone())));
  let setup_error: Option<SharedString> = api.as_ref().err().map(|e| {
    format!("{e}\n\nPut the bot helper's address and key in {}\\api and \\key, then reopen up's ai.", paths::config().display()).into()
  });

  Application::with_platform(gpui_platform::current_platform(false)).with_assets(Assets).run(move |cx: &mut App| {
    gpui_component::init(cx);
    theme::set_outlines(prefs::get_bool("outlines").unwrap_or(false));
    // gpui-component draws the window frame (shadow, resize edges) from its theme: make it ours
    gpui_component::Theme::change(gpui_component::ThemeMode::Dark, None, cx);
    {
      let th = gpui_component::Theme::global_mut(cx);
      th.font_family = crate::theme::FONT.into();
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
      app_id: Some("up-ai".into()),
      // appears_transparent: the app draws its own title bar (no second, native one on Windows)
      titlebar: Some(gpui::TitlebarOptions { title: Some("up's ai".into()), appears_transparent: true, ..Default::default() }),
      ..Default::default()
    };
    cx.open_window(opts, move |window, cx| {
      let bootv = cx.new(|_| Boot { root: None, error: setup_error.clone() });
      let weak = bootv.downgrade();
      let (Ok(api), Some(boot)) = (api, boot) else {
        return cx.new(|cx| gpui_component::Root::new(bootv, window, cx));
      };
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
                b.error = Some(format!("Can't reach your bot: {e}").into());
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
