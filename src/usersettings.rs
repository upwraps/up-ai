//! User Settings: Discord's full-window settings layer (Onyx), same frame as Server Settings.
//! V1's profile and presence go through `/api/me` and `/api/presence`; voice settings go through
//! `Store::set_voice_settings`; everything else is a local pref (crate::prefs).

use std::{
  cell::Cell,
  rc::Rc,
  sync::Arc,
  time::{Duration, Instant},
};

use gpui::{
  AnyElement, AppContext as _, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
  ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection, ParentElement as _, PathPromptOptions, Pixels, Render,
  RenderImage, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, anchored, canvas, deferred, div, img, point,
  prelude::FluentBuilder as _, px, rgb, rgba,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
  images::{Images, Shape},
  settings::{Btn, button, divider, field, field_bg, h1, label, note, preview, red, switch},
  store::{Status, Store},
  theme as t,
  ui::{icon, status_mark, ui_font},
};

// ---------------------------------------------------------------------------- prefs

fn pref_bool(k: &str, def: bool) -> bool {
  crate::prefs::get_bool(k).unwrap_or(def)
}
fn set_pref_bool(k: &str, v: bool) {
  crate::prefs::set_json(k, Value::Bool(v));
}
fn pref_num(k: &str, def: f32) -> f32 {
  crate::prefs::get_json(k).and_then(|v| v.as_f64()).map(|f| f as f32).unwrap_or(def)
}
/// A bool inside a pref object (`notif_types.dm`, `sounds.message`).
fn pref_in(obj: &str, k: &str, def: bool) -> bool {
  crate::prefs::get_json(obj).and_then(|v| v.get(k).and_then(|b| b.as_bool())).unwrap_or(def)
}
fn set_pref_in(obj: &str, k: &str, v: bool) {
  let mut o = crate::prefs::get_json(obj).filter(|v| v.is_object()).unwrap_or_else(|| json!({}));
  o[k] = Value::Bool(v);
  crate::prefs::set_json(obj, o);
}

/// Notification types (pref object `notif_types`), defaults from V1 Client.
const NOTIF_TYPES: [(&str, &str, bool); 6] = [
  ("dm", "Direct Messages", true),
  ("mention", "@mentions of V1", true),
  ("reply", "Replies to V1", true),
  ("role", "Mentions of V1's roles", true),
  ("everyone", "@everyone and @here", false),
  ("reaction", "Reactions to V1's messages", true),
];
/// Sounds (pref object `sounds`).
const SOUNDS: [(&str, &str, bool); 11] = [
  ("message", "Message", true),
  ("join", "User Join", true),
  ("leave", "User Leave", true),
  ("connect", "Voice Connected", true),
  ("disconnect", "Voice Disconnected", true),
  ("mute", "Mute", true),
  ("unmute", "Unmute", true),
  ("deafen", "Deafen", true),
  ("undeafen", "Undeafen", true),
  ("pttOn", "PTT Activate", false),
  ("pttOff", "PTT Deactivate", false),
];
const FONT_SIZES: [f32; 7] = [12., 14., 15., 16., 18., 20., 24.];
const SPACINGS: [f32; 5] = [0., 4., 8., 16., 24.];
const SCROLL_SPEEDS: [f32; 7] = [0.5, 0.75, 1., 1.5, 2., 3., 4.];
const ACT_TYPES: [(i64, &str); 5] = [(0, "Playing"), (2, "Listening to"), (3, "Watching"), (5, "Competing in"), (4, "Custom Status")];
const STATUSES: [(&str, &str, Status, Option<&str>); 4] = [
  ("online", "Online", Status::Online, None),
  ("idle", "Idle", Status::Idle, None),
  ("dnd", "Do Not Disturb", Status::Dnd, Some("You will not receive desktop notifications.")),
  ("invisible", "Invisible", Status::Offline, Some("You will not appear online, but will have full access to Discord.")),
];

/// Discord's default keybinds (read-only list).
const KEYBINDS: &[(&str, &[&[&str]])] = &[
  ("Navigate between servers", &[&["Ctrl", "Alt", "↑"], &["Ctrl", "Alt", "↓"]]),
  ("Navigate between channels", &[&["Alt", "↑"], &["Alt", "↓"]]),
  ("Navigate between unread channels", &[&["Alt", "Shift", "↑"], &["Alt", "Shift", "↓"]]),
  ("Navigate between unread channels with mentions", &[&["Ctrl", "Shift", "Alt", "↑"], &["Ctrl", "Shift", "Alt", "↓"]]),
  ("Navigate back and forward in history", &[&["Ctrl", "["], &["Ctrl", "]"]]),
  ("Mark server read", &[&["Shift", "Esc"]]),
  ("Mark channel read", &[&["Esc"]]),
  ("Toggle Quick Switcher", &[&["Ctrl", "K"]]),
  ("Create a private group", &[&["Ctrl", "Shift", "T"]]),
  ("Toggle pins popout", &[&["Ctrl", "P"]]),
  ("Toggle inbox popout", &[&["Ctrl", "I"]]),
  ("Toggle channel member list", &[&["Ctrl", "U"]]),
  ("Toggle emoji picker", &[&["Ctrl", "E"]]),
  ("Toggle GIF picker", &[&["Ctrl", "G"]]),
  ("Toggle sticker picker", &[&["Ctrl", "S"]]),
  ("Scroll chat up or down", &[&["PgUp"], &["PgDn"]]),
  ("Jump to oldest unread message", &[&["Shift", "PgUp"]]),
  ("Focus text area", &[&["Tab"]]),
  ("Edit last message", &[&["↑"]]),
  ("Toggle mute", &[&["Ctrl", "Shift", "M"]]),
  ("Toggle deafen", &[&["Ctrl", "Shift", "D"]]),
  ("Answer incoming call", &[&["Ctrl", "Enter"]]),
  ("Decline incoming call", &[&["Esc"]]),
  ("Upload a file", &[&["Ctrl", "Shift", "U"]]),
  ("Return to connected audio channel", &[&["Alt", "←"]]),
  ("Return to previous text channel", &[&["Alt", "→"]]),
  ("Search", &[&["Ctrl", "F"]]),
  ("Open settings", &[&["Ctrl", ","]]),
];

/// `KeyboardEvent.code`-style name (what voice.rs binds) → what Discord shows.
fn key_label(code: &str) -> String {
  match code {
    "Backquote" => "`".into(),
    "Mouse1" => "Middle Click".into(),
    "Mouse3" => "Mouse 4".into(),
    "Mouse4" => "Mouse 5".into(),
    "CapsLock" => "Caps Lock".into(),
    "ShiftLeft" => "Left Shift".into(),
    "ShiftRight" => "Right Shift".into(),
    "ControlLeft" => "Left Ctrl".into(),
    "ControlRight" => "Right Ctrl".into(),
    "AltLeft" => "Left Alt".into(),
    "AltRight" => "Right Alt".into(),
    "MetaLeft" | "MetaRight" => "Super".into(),
    "Minus" => "-".into(),
    "Equal" => "=".into(),
    "BracketLeft" => "[".into(),
    "BracketRight" => "]".into(),
    "Semicolon" => ";".into(),
    "Quote" => "'".into(),
    "Backslash" => "\\".into(),
    "Comma" => ",".into(),
    "Period" => ".".into(),
    "Slash" => "/".into(),
    "PageUp" => "Page Up".into(),
    "PageDown" => "Page Down".into(),
    c => c.strip_prefix("Key").or_else(|| c.strip_prefix("Digit")).unwrap_or(c).to_string(),
  }
}

/// A GPUI key name → the `code` voice.rs understands.
fn key_code(key: &str) -> Option<String> {
  let c = match key {
    "`" => "Backquote",
    "-" => "Minus",
    "=" => "Equal",
    "[" => "BracketLeft",
    "]" => "BracketRight",
    ";" => "Semicolon",
    "'" => "Quote",
    "\\" => "Backslash",
    "," => "Comma",
    "." => "Period",
    "/" => "Slash",
    "space" => "Space",
    "tab" => "Tab",
    "insert" => "Insert",
    "home" => "Home",
    "end" => "End",
    "pageup" => "PageUp",
    "pagedown" => "PageDown",
    "delete" => "Delete",
    k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphabetic()) => return Some(format!("Key{}", k.to_ascii_uppercase())),
    k if k.len() == 1 && k.chars().all(|c| c.is_ascii_digit()) => return Some(format!("Digit{k}")),
    k if k.starts_with('f') && k[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => return Some(k.to_ascii_uppercase()),
    _ => return None,
  };
  Some(c.into())
}

/// ALSA's raw plugin names are noise in a device picker (same filter as V1 Client).
fn plain_device(n: &str) -> bool {
  const SKIP: [&str; 19] =
    ["hw", "plughw", "dsnoop", "dmix", "sysdefault", "front", "surround", "iec958", "hdmi", "usbstream", "null", "lavrate", "samplerate", "speexrate", "upmix", "vdownmix", "jack", "oss", "speex"];
  n != "default" && !SKIP.iter().any(|p| n.starts_with(p))
}

/// A picked banner, decoded to `w`×`h` device pixels (BGRA, like images.rs).
fn preview_rect(bytes: &[u8], w: u32, h: u32) -> Option<Arc<RenderImage>> {
  let img = image::load_from_memory(bytes).ok()?.resize_to_fill(w, h, image::imageops::FilterType::CatmullRom);
  let mut rgba = img.into_rgba8();
  for p in rgba.pixels_mut() {
    p.0.swap(0, 2);
  }
  Some(Arc::new(RenderImage::new([image::Frame::new(rgba)])))
}

fn amber() -> Hsla {
  rgb(0xf0b232).into()
}

// ---------------------------------------------------------------------------- API shapes

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Me {
  username: String,
  avatar: Option<String>,
  banner: Option<String>,
  accent: Option<String>,
  about: Option<String>,
  id: String,
  created: Option<f64>,
}

#[derive(Clone, Default, PartialEq)]
struct Pres {
  status: String,
  kind: i64,
  name: String,
}

impl Pres {
  fn of(v: &Value) -> Self {
    let a = v.get("activity").filter(|a| !a.is_null());
    Pres {
      status: v.get("status").and_then(|s| s.as_str()).unwrap_or("online").to_string(),
      kind: a.and_then(|a| a.get("type")).and_then(|k| k.as_i64()).unwrap_or(0),
      name: a.and_then(|a| a.get("name")).and_then(|n| n.as_str()).unwrap_or("").to_string(),
    }
  }
  fn body(&self) -> Value {
    json!({ "status": self.status, "activity": if self.name.trim().is_empty() { Value::Null } else { json!({ "type": self.kind, "name": self.name.trim() }) } })
  }
}

// ---------------------------------------------------------------------------- state

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sec {
  Account,
  Profiles,
  Appearance,
  Voice,
  Chat,
  Notifications,
  Keybinds,
  Advanced,
}

impl Sec {
  fn from(k: &str) -> Self {
    match k {
      "profiles" | "profile" => Sec::Profiles,
      "appearance" => Sec::Appearance,
      "voice" | "voice-audio" => Sec::Voice,
      "chat" | "text" => Sec::Chat,
      "notifications" => Sec::Notifications,
      "keybinds" => Sec::Keybinds,
      "advanced" => Sec::Advanced,
      _ => Sec::Account,
    }
  }
  fn key(self) -> &'static str {
    match self {
      Sec::Account => "my-account",
      Sec::Profiles => "profiles",
      Sec::Appearance => "appearance",
      Sec::Voice => "voice",
      Sec::Chat => "chat",
      Sec::Notifications => "notifications",
      Sec::Keybinds => "keybinds",
      Sec::Advanced => "advanced",
    }
  }
  fn nav(self) -> &'static str {
    match self {
      Sec::Account => "My Account",
      Sec::Profiles => "Profiles",
      Sec::Appearance => "Appearance",
      Sec::Voice => "Voice & Audio",
      Sec::Chat => "Chat",
      Sec::Notifications => "Notifications",
      Sec::Keybinds => "Keybinds",
      Sec::Advanced => "Advanced",
    }
  }
  fn icon(self) -> &'static str {
    match self {
      Sec::Account => "discord/UserCircleIcon",
      Sec::Profiles => "discord/PencilIcon",
      Sec::Appearance => "discord/PaintPaletteIcon",
      Sec::Voice => "discord/MicrophoneIcon",
      Sec::Chat => "discord/ChatIcon",
      Sec::Notifications => "discord/BellIcon",
      Sec::Keybinds => "discord/SlashBoxIcon",
      Sec::Advanced => "discord/WrenchIcon",
    }
  }
}

const NAV: &[(&str, &[Sec])] = &[
  ("User Settings", &[Sec::Account, Sec::Profiles]),
  ("App Settings", &[Sec::Appearance, Sec::Voice, Sec::Chat, Sec::Notifications, Sec::Keybinds, Sec::Advanced]),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dd {
  ActType,
  NickGuild,
  Input,
  Output,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Drag {
  Sens,
  Font,
  Space,
  Scroll,
}

#[derive(Clone, Copy, PartialEq)]
enum ProfTab {
  User,
  Server,
}

#[derive(Clone, Copy)]
enum PickImg {
  Avatar,
  Banner,
}

struct Modal {
  title: SharedString,
  label: SharedString,
  note: Option<SharedString>,
}

pub struct UserSettings {
  store: Entity<Store>,
  sec: Sec,
  focus: FocusHandle,
  scroll: ScrollHandle,
  saving: bool,

  me: Option<Me>,
  me_err: Option<SharedString>,
  pres: Option<Pres>,
  act_kind: i64,
  act_name: Entity<InputState>,

  prof_tab: ProfTab,
  about: Entity<TextareaState>,
  new_avatar: Option<(String, Arc<RenderImage>)>,
  new_banner: Option<(String, Arc<RenderImage>)>,

  nick_gid: u64,
  nick: Entity<InputState>,
  nick_was: String,

  devices: Option<(Vec<String>, Vec<String>)>,
  recording: bool,
  sens: f32,
  drag: Option<Drag>,
  tracks: [Rc<Cell<Bounds<Pixels>>>; 4],
  dd_bounds: [Rc<Cell<Bounds<Pixels>>>; 4],
  font: f32,
  spacing: f32,
  scroll_speed: f32,

  dd: Option<Dd>,
  dd_closed: Option<(Dd, Instant)>,
  nag: Option<Instant>,
  modal: Option<Modal>,
  m_input: Entity<InputState>,
  _tick: Task<()>,
  _subs: Vec<Subscription>,
}

impl UserSettings {
  pub fn new(store: Entity<Store>, section: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let focus = cx.focus_handle();
    window.focus(&focus, cx);
    let act_name = cx.new(|cx| InputState::new(window, cx).placeholder("What are you up to?"));
    let about = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 10).placeholder("Tell people a bit about V1"));
    let (me_name, gid, sens) = {
      let s = store.read(cx);
      (s.me_name.to_string(), s.gid, s.vsettings.threshold)
    };
    let nick = cx.new(|cx| InputState::new(window, cx).placeholder(me_name));
    let m_input = cx.new(|cx| InputState::new(window, cx));
    let mut subs = vec![];
    for e in [&act_name, &nick] {
      subs.push(cx.subscribe_in(e, window, |_, _, ev: &InputEvent, _, cx| {
        if matches!(ev, InputEvent::Change) {
          cx.notify();
        }
      }));
    }
    subs.push(cx.subscribe_in(&about, window, |_, _, ev: &InputEvent, _, cx| {
      if matches!(ev, InputEvent::Change) {
        cx.notify();
      }
    }));
    subs.push(cx.subscribe_in(&m_input, window, |this, _, ev: &InputEvent, window, cx| {
      if matches!(ev, InputEvent::PressEnter { .. }) {
        this.confirm(window, cx);
      }
    }));
    // the mic meter and nothing else: repaint while Voice is open and audio runs
    let tick = cx.spawn(async move |this, cx| {
      loop {
        cx.background_executor().timer(Duration::from_millis(50)).await;
        let alive = this.update(cx, |this, cx| {
          if this.sec == Sec::Voice && this.store.read(cx).voice.shared().active() {
            cx.notify();
          }
        });
        if alive.is_err() {
          break;
        }
      }
    });
    let nick_gid = {
      let s = store.read(cx);
      if s.guild(gid).is_some() { gid } else { s.guilds.first().map(|g| g.id).unwrap_or(0) }
    };
    let mut this = UserSettings {
      store,
      sec: Sec::from(section),
      focus,
      scroll: ScrollHandle::new(),
      saving: false,
      me: None,
      me_err: None,
      pres: None,
      act_kind: 0,
      act_name,
      prof_tab: ProfTab::User,
      about,
      new_avatar: None,
      new_banner: None,
      nick_gid,
      nick,
      nick_was: String::new(),
      devices: None,
      recording: false,
      sens,
      drag: None,
      tracks: [Rc::new(Cell::new(Bounds::default())), Rc::new(Cell::new(Bounds::default())), Rc::new(Cell::new(Bounds::default())), Rc::new(Cell::new(Bounds::default()))],
      dd_bounds: Default::default(),
      font: pref_num("font_size", 16.),
      spacing: pref_num("group_spacing", 16.),
      scroll_speed: pref_num("scroll_speed", 1.),
      dd: None,
      dd_closed: None,
      nag: None,
      modal: None,
      m_input,
      _tick: tick,
      _subs: subs,
    };
    this.load_me(window, cx);
    this.load_presence(window, cx);
    this.fill_nick(window, cx);
    if this.sec == Sec::Voice {
      this.load_devices(cx);
    }
    this
  }

  fn close(&mut self, cx: &mut Context<Self>) {
    self.store.update(cx, |s, cx| s.close_user_settings(cx));
  }

  fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    window.focus(&self.focus, cx);
    if self.recording {
      self.recording = false;
      cx.notify();
    } else if self.modal.take().is_some() || self.dd.take().is_some() {
      cx.notify();
    } else if !self.blocked(cx) {
      self.close(cx);
    }
  }

  fn notice(&self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
    let text = text.into();
    self.store.update(cx, |s, cx| s.notice(text, cx));
  }

  fn go(&mut self, sec: Sec, window: &mut Window, cx: &mut Context<Self>) {
    if self.blocked(cx) {
      return;
    }
    self.sec = sec;
    self.dd = None;
    self.recording = false;
    self.scroll.set_offset(point(px(0.), px(0.)));
    match sec {
      Sec::Voice => self.load_devices(cx),
      Sec::Account | Sec::Profiles if self.me.is_none() => self.load_me(window, cx),
      _ => {}
    }
    cx.notify();
  }

  // ------------------------------------------------------------ unsaved changes

  fn account_dirty(&self, cx: &Context<Self>) -> bool {
    let Some(p) = &self.pres else { return false };
    self.act_kind != p.kind || self.act_name.read(cx).value().trim() != p.name.trim()
  }

  fn profile_dirty(&self, cx: &Context<Self>) -> bool {
    match self.prof_tab {
      ProfTab::User => {
        let Some(me) = &self.me else { return false };
        self.new_avatar.is_some() || self.new_banner.is_some() || self.about.read(cx).value().as_ref() != me.about.as_deref().unwrap_or("")
      }
      ProfTab::Server => self.nick.read(cx).value().trim() != self.nick_was,
    }
  }

  fn dirty(&self, cx: &Context<Self>) -> bool {
    match self.sec {
      Sec::Account => self.account_dirty(cx),
      Sec::Profiles => self.profile_dirty(cx),
      _ => false,
    }
  }

  /// Discord won't leave a page with unsaved changes: the bar flashes red instead.
  fn blocked(&mut self, cx: &mut Context<Self>) -> bool {
    if !self.dirty(cx) {
      return false;
    }
    self.nag = Some(Instant::now());
    cx.notify();
    cx.spawn(async move |this, cx| {
      cx.background_executor().timer(Duration::from_millis(1000)).await;
      this.update(cx, |_, cx| cx.notify()).ok();
    })
    .detach();
    true
  }

  fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    match self.sec {
      Sec::Account => {
        if let Some(p) = self.pres.clone() {
          self.fill_presence(&p, window, cx);
        }
      }
      Sec::Profiles => match self.prof_tab {
        ProfTab::User => {
          self.new_avatar = None;
          self.new_banner = None;
          let about = self.me.as_ref().and_then(|m| m.about.clone()).unwrap_or_default();
          self.about.update(cx, |i, cx| i.set_value(about, window, cx));
        }
        ProfTab::Server => {
          let v = self.nick_was.clone();
          self.nick.update(cx, |i, cx| i.set_value(v, window, cx));
        }
      },
      _ => {}
    }
    cx.notify();
  }

  fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if self.saving {
      return;
    }
    match self.sec {
      Sec::Account => {
        let Some(mut p) = self.pres.clone() else { return };
        p.kind = self.act_kind;
        p.name = self.act_name.read(cx).value().trim().to_string();
        let msg = if p.name.is_empty() { "Activity cleared" } else { "Activity set" };
        self.send(reqwest::Method::POST, "/presence".into(), p.body(), window, cx, move |this, v, window, cx| {
          let p = Pres::of(&v);
          this.fill_presence(&p, window, cx);
          this.pres = Some(p);
          this.store.update(cx, |s, cx| s.load_presence(cx));
          this.notice(msg, cx);
        });
      }
      Sec::Profiles if self.prof_tab == ProfTab::User => {
        let Some(me) = self.me.clone() else { return };
        let mut b = serde_json::Map::new();
        if let Some((d, _)) = &self.new_avatar {
          b.insert("avatar".into(), json!(d));
        }
        if let Some((d, _)) = &self.new_banner {
          b.insert("banner".into(), json!(d));
        }
        let about = self.about.read(cx).value().to_string();
        if about != me.about.clone().unwrap_or_default() {
          b.insert("about".into(), json!(about));
        }
        self.send(reqwest::Method::POST, "/me".into(), Value::Object(b), window, cx, |this, v, window, cx| {
          this.new_avatar = None;
          this.new_banner = None;
          this.got_me(&v, window, cx);
          this.notice("Saved", cx);
        });
      }
      Sec::Profiles => {
        let (gid, nick) = (self.nick_gid, self.nick.read(cx).value().trim().to_string());
        self.send(reqwest::Method::PATCH, format!("/guilds/{gid}/nick"), json!({ "nick": nick }), window, cx, move |this, _, _, cx| {
          this.nick_was = nick.clone();
          this.notice("Nickname saved", cx);
        });
      }
      _ => {}
    }
  }

  /// A write to V1; `ok` runs with the reply, failures become a toast.
  fn send(&mut self, method: reqwest::Method, path: String, body: Value, window: &mut Window, cx: &mut Context<Self>, ok: impl FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static) {
    let fut = self.store.read(cx).api.send(method, path, Some(body));
    self.saving = true;
    cx.notify();
    cx.spawn_in(window, async move |this, cx| {
      let got = fut.await;
      this
        .update_in(cx, |this, window, cx| {
          this.saving = false;
          match got {
            Ok(v) => ok(this, v, window, cx),
            Err(e) => this.notice(e.to_string(), cx),
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  // ------------------------------------------------------------ loads

  fn load_me(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let fut = self.store.read(cx).api.get::<Value>("/me");
    cx.spawn_in(window, async move |this, cx| {
      let got = fut.await;
      this
        .update_in(cx, |this, window, cx| {
          match got {
            Ok(v) => this.got_me(&v, window, cx),
            Err(e) => this.me_err = Some(e.to_string().into()),
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  fn got_me(&mut self, v: &Value, window: &mut Window, cx: &mut Context<Self>) {
    match serde_json::from_value::<Me>(v.clone()) {
      Ok(me) => {
        let about = me.about.clone().unwrap_or_default();
        self.about.update(cx, |i, cx| i.set_value(about, window, cx));
        // the user panel shows the new avatar straight away
        if let Some(a) = me.avatar.clone() {
          self.store.update(cx, |s, cx| {
            if s.me_avatar.as_deref() != Some(a.as_str()) {
              s.me_avatar = Some(a);
              cx.notify();
            }
          });
        }
        self.me = Some(me);
        self.me_err = None;
      }
      Err(e) => self.me_err = Some(format!("Bad reply from V1: {e}").into()),
    }
  }

  fn load_presence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let fut = self.store.read(cx).api.get::<Value>("/presence");
    cx.spawn_in(window, async move |this, cx| {
      let got = fut.await;
      this
        .update_in(cx, |this, window, cx| {
          if let Ok(v) = got {
            let p = Pres::of(&v);
            this.fill_presence(&p, window, cx);
            this.pres = Some(p);
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  fn fill_presence(&mut self, p: &Pres, window: &mut Window, cx: &mut Context<Self>) {
    self.act_kind = p.kind;
    let n = p.name.clone();
    self.act_name.update(cx, |i, cx| i.set_value(n, window, cx));
  }

  fn set_status(&mut self, st: &'static str, window: &mut Window, cx: &mut Context<Self>) {
    let Some(mut p) = self.pres.clone() else { return };
    if p.status == st {
      return;
    }
    p.status = st.to_string();
    self.send(reqwest::Method::POST, "/presence".into(), p.body(), window, cx, |this, v, _, cx| {
      // keep any unsaved activity edits; only the status changed
      let got = Pres::of(&v);
      if let Some(p) = &mut this.pres {
        p.status = got.status;
      }
      this.store.update(cx, |s, cx| s.load_presence(cx));
    });
  }

  /// V1's nickname in `nick_gid`, from that server's member list when it's loaded.
  fn fill_nick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let cur = {
      let s = self.store.read(cx);
      s.members
        .get(&self.nick_gid)
        .and_then(|l| {
          l.iter().find_map(|m| match m {
            crate::store::MemberItem::Member(r) if r.id == s.me => Some(r.name.to_string()),
            _ => None,
          })
        })
        .filter(|n| *n != s.me_name.as_ref())
        .unwrap_or_default()
    };
    self.nick_was = cur.clone();
    self.nick.update(cx, |i, cx| i.set_value(cur, window, cx));
  }

  fn load_devices(&mut self, cx: &mut Context<Self>) {
    if self.devices.is_some() {
      return;
    }
    let job = cx.background_executor().spawn(async move { crate::voice::audio_devices() });
    cx.spawn(async move |this, cx| {
      let v = job.await;
      let list = |k: &str| v.get(k).and_then(|a| a.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).filter(|n| plain_device(n)).map(String::from).collect()).unwrap_or_default();
      let (i, o) = (list("inputs"), list("outputs"));
      this
        .update(cx, |this, cx| {
          this.devices = Some((i, o));
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  fn voice(&self, cx: &Context<Self>) -> crate::voice::Settings {
    self.store.read(cx).vsettings.clone()
  }

  fn set_voice(&mut self, f: impl FnOnce(&mut crate::voice::Settings), cx: &mut Context<Self>) {
    let mut v = self.voice(cx);
    f(&mut v);
    self.store.update(cx, |s, cx| s.set_voice_settings(v, cx));
    cx.notify();
  }

  // ------------------------------------------------------------ images

  fn pick_image(&mut self, what: PickImg, window: &mut Window, cx: &mut Context<Self>) {
    let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Select".into()) });
    let scale = window.scale_factor();
    cx.spawn_in(window, async move |this, cx| {
      let Ok(Ok(Some(paths))) = rx.await else { return };
      let Some(path) = paths.into_iter().next() else { return };
      let job = cx.background_executor().spawn(async move {
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        if bytes.len() > 10 * 1024 * 1024 {
          return Err("Images must be under 10 MB".to_string());
        }
        let pv = match what {
          PickImg::Avatar => preview(&bytes, (80. * scale).ceil() as u32),
          PickImg::Banner => preview_rect(&bytes, (300. * scale).ceil() as u32, (120. * scale).ceil() as u32),
        };
        let pv = pv.ok_or_else(|| "That file isn't an image".to_string())?;
        Ok::<_, String>((crate::api::b64(&bytes), pv))
      });
      let got = job.await;
      this
        .update_in(cx, |this, _, cx| {
          match got {
            Err(e) => this.notice(e, cx),
            Ok(x) => match what {
              PickImg::Avatar => this.new_avatar = Some(x),
              PickImg::Banner => this.new_banner = Some(x),
            },
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  // ------------------------------------------------------------ modal (username)

  fn edit_username(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let cur = self.me.as_ref().map(|m| m.username.clone()).unwrap_or_default();
    self.m_input.update(cx, |i, cx| {
      i.set_value(cur, window, cx);
      i.focus(window, cx);
    });
    self.modal = Some(Modal { title: "Change your username".into(), label: "Username".into(), note: Some("Discord limits username changes to twice an hour.".into()) });
    cx.notify();
  }

  fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if self.modal.take().is_none() {
      return;
    }
    window.focus(&self.focus, cx);
    let name = self.m_input.read(cx).value().trim().to_string();
    if name.is_empty() || self.me.as_ref().is_some_and(|m| m.username == name) {
      return cx.notify();
    }
    self.send(reqwest::Method::POST, "/me".into(), json!({ "username": name }), window, cx, |this, v, window, cx| {
      this.got_me(&v, window, cx);
      this.notice("Username changed", cx);
    });
  }

  // ------------------------------------------------------------ dropdowns

  fn toggle_dd(&mut self, d: Dd, cx: &mut Context<Self>) {
    if let Some((c, at)) = self.dd_closed.take() {
      if c == d && at.elapsed() < Duration::from_millis(400) {
        return;
      }
    }
    self.dd = if self.dd == Some(d) { None } else { Some(d) };
    cx.notify();
  }

  fn pick(&mut self, d: Dd, v: &str, window: &mut Window, cx: &mut Context<Self>) {
    match d {
      Dd::ActType => self.act_kind = v.parse().unwrap_or(0),
      Dd::NickGuild => {
        if self.profile_dirty(cx) {
          self.blocked(cx);
          return;
        }
        self.nick_gid = v.parse().unwrap_or(0);
        let gid = self.nick_gid;
        self.store.update(cx, |s, cx| s.ensure_members(gid, cx));
        self.fill_nick(window, cx);
      }
      Dd::Input => {
        let n = (!v.is_empty()).then(|| v.to_string());
        self.set_voice(|s| s.input = n, cx);
      }
      Dd::Output => {
        let n = (!v.is_empty()).then(|| v.to_string());
        self.set_voice(|s| s.output = n, cx);
      }
    }
  }

  fn select(&self, d: Dd, w: Option<f32>, opts: Vec<(String, SharedString)>, cur: &str, cx: &mut Context<Self>) -> AnyElement {
    let shown = opts.iter().find(|(v, _)| v == cur).map(|(_, l)| l.clone()).unwrap_or_else(|| "Select".into());
    let open = self.dd == Some(d);
    let name: &'static str = match d {
      Dd::ActType => "dd-act",
      Dd::NickGuild => "dd-nick",
      Dd::Input => "dd-in",
      Dd::Output => "dd-out",
    };
    let bounds = self.dd_bounds[d as usize].clone();
    let b2 = bounds.clone();
    let mut wrap = div().flex_none().relative().flex().flex_col().map(|d| match w {
      Some(w) => d.w(px(w)),
      None => d.w_full(),
    });
    wrap = wrap.child(
      field()
        .id(name)
        .cursor_pointer()
        .gap(px(8.))
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_dd(d, cx)))
        .child(div().flex_1().min_w_0().truncate().child(shown))
        .child(icon("caret", 18.).text_color(t::subtle()).when(open, |s| s.with_transformation(gpui::Transformation::rotate(gpui::radians(std::f32::consts::PI)))))
        .child(canvas(move |b, _, _| b2.set(b), |_, _, _, _| {}).absolute().inset_0()),
    );
    if open {
      let cur = cur.to_string();
      let rows = opts.into_iter().enumerate().map(|(i, (v, l))| {
        let on = v == cur;
        div()
          .id((name, i))
          .h(px(40.))
          .px(px(12.))
          .flex_none()
          .flex()
          .items_center()
          .gap(px(8.))
          .rounded(px(4.))
          .cursor_pointer()
          .when(on, |s| s.bg(t::sel()).text_color(t::white()))
          .when(!on, |s| s.text_color(t::text()).hover(|s| s.bg(t::hover())))
          .on_click(cx.listener(move |this, _, window, cx| {
            this.dd = None;
            this.pick(d, &v, window, cx);
            cx.notify();
          }))
          .child(div().flex_1().min_w_0().truncate().child(l))
          .when(on, |s| s.child(icon("discord/CheckmarkSmallBoldIcon", 18.).text_color(t::white())))
      });
      let mw = w.unwrap_or_else(|| f32::from(bounds.get().size.width).max(200.));
      wrap = wrap.child(div().absolute().left_0().top(px(44.)).child(
        deferred(
          anchored().snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(
            div()
              .id((name, 9999usize))
              .occlude()
              .w(px(mw))
              .max_h(px(320.))
              .overflow_y_scroll()
              .p(px(4.))
              .rounded(px(8.))
              .bg(t::menu())
              .shadow_lg()
              .font(ui_font())
              .text_size(px(16.))
              .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                this.dd = None;
                this.dd_closed = Some((d, Instant::now()));
                cx.notify();
              }))
              .children(rows),
          ),
        )
        .with_priority(4),
      ));
    }
    wrap.into_any_element()
  }

  // ------------------------------------------------------------ sliders

  fn drag_to(&mut self, which: Drag, x: Pixels, cx: &mut Context<Self>) {
    let b = self.tracks[which as usize].get();
    let w = f32::from(b.size.width);
    if w <= 0. {
      return;
    }
    let f = ((f32::from(x) - f32::from(b.origin.x)) / w).clamp(0., 1.);
    match which {
      Drag::Sens => self.sens = (-100. + f * 100.).round(),
      Drag::Font => self.font = snap(&FONT_SIZES, f),
      Drag::Space => self.spacing = snap(&SPACINGS, f),
      Drag::Scroll => self.scroll_speed = SCROLL_SPEEDS[(f * (SCROLL_SPEEDS.len() - 1) as f32).round() as usize],
    }
    cx.notify();
  }

  fn drag_end(&mut self, cx: &mut Context<Self>) {
    let Some(which) = self.drag.take() else { return };
    match which {
      Drag::Sens => {
        let v = self.sens;
        self.set_voice(|s| s.threshold = v, cx);
      }
      Drag::Font => crate::prefs::set_json("font_size", json!(self.font)),
      Drag::Space => crate::prefs::set_json("group_spacing", json!(self.spacing)),
      Drag::Scroll => {
        crate::prefs::set_json("scroll_speed", json!(self.scroll_speed));
        crate::chat::set_scroll_speed(self.scroll_speed);
      }
    }
    cx.notify();
  }

  /// Discord's slider: 8 px track, a 10×24 white grabber; `marks` are (fraction, label) ticks above.
  fn slider(&self, which: Drag, frac: f32, fill: Option<AnyElement>, marks: Vec<(f32, SharedString, bool)>, cx: &mut Context<Self>) -> AnyElement {
    let cell = self.tracks[which as usize].clone();
    let name: &'static str = match which {
      Drag::Sens => "sl-sens",
      Drag::Font => "sl-font",
      Drag::Space => "sl-space",
      Drag::Scroll => "sl-scroll",
    };
    let mut wrap = div().relative().w_full().flex().flex_col();
    if !marks.is_empty() {
      let mut row = div().relative().h(px(28.)).mx(px(5.));
      for (f, l, on) in marks {
        row = row.child(
          div()
            .absolute()
            .top_0()
            .left(gpui::relative(f))
            .child(div().ml(px(-24.)).w(px(48.)).flex().flex_col().items_center().child(div().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(if on { t::strong() } else { t::muted() }).child(l)).child(div().mt(px(2.)).w(px(2.)).h(px(10.)).bg(t::line()))),
        );
      }
      wrap = wrap.child(row);
    }
    let track = div()
      .id(name)
      .relative()
      .h(px(24.))
      .mx(px(5.))
      .cursor_pointer()
      .child(canvas(move |b, _, _| cell.set(b), |_, _, _, _| {}).absolute().inset_0())
      .child(div().absolute().left_0().right_0().top(px(8.)).h(px(8.)).rounded(px(4.)).bg(t::raise()).children(fill))
      .when(fill_is_none(which), |d| d.child(div().absolute().left_0().top(px(8.)).h(px(8.)).w(gpui::relative(frac)).rounded(px(4.)).bg(t::accent())))
      .child(div().absolute().top_0().left(gpui::relative(frac)).child(div().ml(px(-5.)).w(px(10.)).h(px(24.)).rounded(px(3.)).bg(t::white()).shadow_md()))
      .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
          this.drag = Some(which);
          this.drag_to(which, ev.position.x, cx);
        }),
      );
    wrap.child(track).into_any_element()
  }

  // ------------------------------------------------------------ pieces

  fn input_field(&self, e: &Entity<InputState>) -> Div {
    field().child(div().flex_1().min_w_0().child(Input::new(e).appearance(false).text_size(px(16.)).px(px(0.))))
  }

  fn face(&self, url: Option<&str>, size: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
    let http = self.store.read(cx).http.clone();
    let viewer = cx.entity_id();
    let im = url.filter(|u| !u.is_empty()).and_then(|u| Images::shaped(cx, &http, u, size, window.scale_factor(), Shape::Circle, viewer));
    match im {
      Some(i) => img(i).size(px(size)).flex_none().into_any_element(),
      None => div().size(px(size)).flex_none().rounded_full().bg(t::accent()).into_any_element(),
    }
  }

  /// Discord's switch row: title + switch, description under it, a divider after.
  fn toggle_row(&self, id: &'static str, title: impl Into<SharedString>, desc: Option<&str>, on: bool, enabled: bool, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
    div()
      .mb(px(20.))
      .pb(px(20.))
      .border_b_1()
      .border_color(t::line())
      .flex()
      .flex_col()
      .gap(px(8.))
      .child(
        div()
          .flex()
          .items_center()
          .gap(px(16.))
          .child(div().flex_1().font_weight(FontWeight::MEDIUM).text_color(if enabled { t::strong() } else { t::muted() }).child(title.into()))
          .child(switch(id, on, enabled).when(enabled, |s| {
            s.on_click(cx.listener(move |this, _, window, cx| {
              f(this, window, cx);
              cx.notify();
            }))
          })),
      )
      .children(desc.map(|d| note(d.to_string())))
      .into_any_element()
  }

  fn radio(&self, id: (&'static str, usize), on: bool, lead: Option<AnyElement>, title: &str, desc: Option<&str>, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
    div()
      .id(id)
      .mb(px(8.))
      .p(px(10.))
      .rounded(px(8.))
      .flex()
      .items_center()
      .gap(px(12.))
      .cursor_pointer()
      .bg(if on { t::sel() } else { t::raise() })
      .when(!on, |s| s.hover(|s| s.bg(t::active())))
      .on_click(cx.listener(move |this, _, window, cx| {
        f(this, window, cx);
        cx.notify();
      }))
      .child(if on {
        div().flex_none().size(px(20.)).rounded_full().bg(t::accent()).flex().items_center().justify_center().child(div().size(px(8.)).rounded_full().bg(t::white()))
      } else {
        div().flex_none().size(px(20.)).rounded_full().border_2().border_color(t::subtle())
      })
      .children(lead)
      .child(
        div()
          .flex()
          .flex_col()
          .child(div().font_weight(FontWeight::MEDIUM).text_color(if on { t::white() } else { t::strong() }).child(title.to_string()))
          .children(desc.map(|d| note(d.to_string()).mt(px(2.)))),
      )
      .into_any_element()
  }

  fn keycap(text: &str) -> Div {
    div()
      .flex_none()
      .h(px(24.))
      .min_w(px(24.))
      .px(px(6.))
      .rounded(px(4.))
      .bg(t::raise())
      .flex()
      .items_center()
      .justify_center()
      .text_size(px(12.))
      .font_weight(FontWeight::SEMIBOLD)
      .text_color(t::strong())
      .child(text.to_uppercase())
  }

  /// Discord's keybind recorder: the key in a field, "Edit Keybind" / "Stop Recording" on the right.
  fn key_recorder(&self, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
    let key = self.voice(cx).key;
    let rec = self.recording;
    field()
      .pr(px(4.))
      .gap(px(8.))
      .when(rec, |d| d.bg(rgba(0xda3e4429)))
      .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(if rec { t::bad() } else { t::strong() }).child(if rec { "Press a key or mouse button…".to_string() } else { key_label(&key) }))
      .child(
        button(id, if rec { "Stop Recording" } else { "Edit Keybind" }, if rec { Btn::Red } else { Btn::Grey }).h(px(32.)).on_click(cx.listener(|this, _, _, cx| {
          this.recording = !this.recording;
          cx.notify();
        })),
      )
      .into_any_element()
  }

  fn save_bar(&self, cx: &mut Context<Self>) -> AnyElement {
    let nag = self.nag.is_some_and(|t| t.elapsed() < Duration::from_millis(1000));
    div()
      .absolute()
      .left(px(20.))
      .right(px(20.))
      .bottom(px(20.))
      .occlude()
      .p(px(10.))
      .pl(px(16.))
      .rounded(px(8.))
      .bg(if nag { red() } else { t::menu() })
      .shadow_lg()
      .flex()
      .items_center()
      .gap(px(10.))
      .child(div().flex_1().font_weight(FontWeight::MEDIUM).text_color(if nag { t::white() } else { t::strong() }).child("Careful — you have unsaved changes!"))
      .child(button("us-reset", "Reset", Btn::Link).on_click(cx.listener(|this, _, window, cx| this.reset(window, cx))))
      .child(button("us-save", if self.saving { "Saving…" } else { "Save Changes" }, Btn::Green).on_click(cx.listener(|this, _, window, cx| this.save(window, cx))))
      .into_any_element()
  }

  // ------------------------------------------------------------ sections

  fn sec_account(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("My Account").into_any_element()];
    let (me_name, me_avatar, status) = {
      let s = self.store.read(cx);
      (s.me_name.to_string(), s.me_avatar.clone(), s.presence.0)
    };
    let me = self.me.clone();
    if let Some(e) = self.me_err.clone() {
      out.push(err_box(e).into_any_element());
    }
    // the account card: banner, avatar with status, name, then the field rows
    let http = self.store.read(cx).http.clone();
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let banner_url = me.as_ref().and_then(|m| m.banner.clone());
    let accent = me.as_ref().and_then(|m| m.accent.as_deref()).and_then(hex).unwrap_or_else(t::accent);
    let banner = match banner_url.and_then(|u| Images::get(cx, &http, &u, 660., 100., scale, true, viewer)) {
      Some(i) => img(i).w_full().h(px(100.)).rounded_t(px(8.)).into_any_element(),
      None => div().w_full().h(px(100.)).rounded_t(px(8.)).bg(accent).into_any_element(),
    };
    let avatar = self.face(me.as_ref().and_then(|m| m.avatar.as_deref()).or(me_avatar.as_deref()), 80., window, cx);
    let row = |k: &'static str, v: String| div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).child(div().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::muted()).child(k.to_uppercase())).child(div().truncate().text_color(t::strong()).child(v));
    let username = me.as_ref().map(|m| m.username.clone()).unwrap_or_else(|| "…".into());
    let id = me.as_ref().map(|m| m.id.clone()).unwrap_or_default();
    let created = me.as_ref().and_then(|m| m.created).map(|c| date(c as i64)).unwrap_or_default();
    let id2 = id.clone();
    out.push(
      div()
        .rounded(px(8.))
        .bg(t::menu())
        .flex()
        .flex_col()
        .child(banner)
        .child(
          div()
            .relative()
            .h(px(72.))
            .pl(px(120.))
            .pr(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().absolute().left(px(16.)).top(px(-46.)).p(px(6.)).rounded_full().bg(t::menu()).child(div().relative().child(avatar).child(status_mark(status, 16., t::menu()).absolute().right(px(-4.)).bottom(px(-4.)))))
            .child(div().truncate().text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(me_name))
            .child(div().flex_none().px(px(4.)).rounded(px(3.)).bg(t::accent()).text_size(px(10.)).line_height(px(15.)).font_weight(FontWeight::BOLD).text_color(t::white()).child("APP"))
            .child(div().flex_1())
            .child(button("acc-edit", "Edit User Profile", Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.go(Sec::Profiles, window, cx)))),
        )
        .child(
          div()
            .m(px(16.))
            .mt(px(0.))
            .p(px(16.))
            .rounded(px(8.))
            .bg(t::section())
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(div().flex().items_center().gap(px(16.)).child(row("Username", username)).child(button("acc-user", "Edit", Btn::Grey).h(px(32.)).on_click(cx.listener(|this, _, window, cx| this.edit_username(window, cx)))))
            .child(
              div().flex().items_center().gap(px(16.)).child(row("User ID", id)).child(button("acc-id", "Copy", Btn::Grey).h(px(32.)).on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(id2.clone()));
                this.notice("Copied", cx);
              }))),
            )
            .child(div().flex().items_center().child(row("Account Created", created))),
        )
        .into_any_element(),
    );
    out.push(divider().into_any_element());
    // status: applies straight away, like Discord's status menu
    out.push(label("Status").into_any_element());
    let cur = self.pres.as_ref().map(|p| p.status.clone());
    if cur.is_none() {
      out.push(note("Loading…").into_any_element());
    }
    for (i, (key, name, st, desc)) in STATUSES.iter().enumerate() {
      if cur.is_none() {
        break;
      }
      let on = cur.as_deref() == Some(*key);
      let lead = status_mark(*st, 12., gpui::transparent_black()).into_any_element();
      let k: &'static str = key;
      out.push(self.radio(("st", i), on, Some(lead), name, *desc, move |this, window, cx| this.set_status(k, window, cx), cx));
    }
    out.push(divider().into_any_element());
    // activity: saved with the bar
    out.push(label("Activity").into_any_element());
    let kinds = ACT_TYPES.iter().map(|(v, l)| (v.to_string(), SharedString::from(*l))).collect();
    let kind = self.act_kind.to_string();
    out.push(div().flex().gap(px(12.)).child(self.select(Dd::ActType, Some(200.), kinds, &kind, cx)).child(self.input_field(&self.act_name).flex_1()).into_any_element());
    out.push(note("Shown under V1's name everywhere. Leave it empty to clear it.").mt(px(8.)).into_any_element());
    out
  }

  fn sec_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Profiles").into_any_element()];
    let mut bar = div().flex().gap(px(28.)).mb(px(24.)).border_b_1().border_color(t::line());
    for (tab, name) in [(ProfTab::User, "User Profile"), (ProfTab::Server, "Server Profiles")] {
      let on = self.prof_tab == tab;
      bar = bar.child(
        div()
          .id(name)
          .pb(px(10.))
          .mb(px(-1.))
          .border_b_2()
          .border_color(if on { t::accent() } else { gpui::transparent_black() })
          .cursor_pointer()
          .font_weight(FontWeight::MEDIUM)
          .text_color(if on { t::white() } else { t::subtle() })
          .hover(|s| s.text_color(t::strong()))
          .on_click(cx.listener(move |this, _, _, cx| {
            if this.prof_tab != tab && !this.blocked(cx) {
              this.prof_tab = tab;
              this.dd = None;
              cx.notify();
            }
          }))
          .child(name),
      );
    }
    out.push(bar.into_any_element());
    if self.prof_tab == ProfTab::Server {
      out.push(note("Show who you are with different profiles for each of your servers.").mb(px(20.)).into_any_element());
      let guilds: Vec<(String, SharedString)> = self.store.read(cx).guilds.iter().map(|g| (g.id.to_string(), g.name.clone())).collect();
      let gid = self.nick_gid.to_string();
      out.push(label("Choose a server").into_any_element());
      out.push(self.select(Dd::NickGuild, None, guilds, &gid, cx));
      out.push(divider().into_any_element());
      out.push(label("Server Nickname").into_any_element());
      out.push(self.input_field(&self.nick).into_any_element());
      out.push(note("V1's name in this server only. Leave it empty to use its username.").mt(px(8.)).into_any_element());
      return out;
    }
    if let Some(e) = self.me_err.clone() {
      out.push(err_box(e).into_any_element());
    }
    let left = div()
      .flex_1()
      .min_w_0()
      .flex()
      .flex_col()
      .child(label("Avatar"))
      .child(
        div()
          .flex()
          .gap(px(4.))
          .child(button("pf-av", "Change Avatar", Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.pick_image(PickImg::Avatar, window, cx))))
          .when(self.new_avatar.is_some(), |d| {
            d.child(button("pf-av-x", "Undo", Btn::Link).on_click(cx.listener(|this, _, _, cx| {
              this.new_avatar = None;
              cx.notify();
            })))
          }),
      )
      .child(divider())
      .child(label("Profile Banner"))
      .child(note("We recommend an image of at least 600x240. You can upload a PNG, JPG, or an animated GIF under 10 MB.").mb(px(12.)))
      .child(
        div()
          .flex()
          .gap(px(4.))
          .child(button("pf-ban", "Change Banner", Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.pick_image(PickImg::Banner, window, cx))))
          .when(self.new_banner.is_some(), |d| {
            d.child(button("pf-ban-x", "Undo", Btn::Link).on_click(cx.listener(|this, _, _, cx| {
              this.new_banner = None;
              cx.notify();
            })))
          }),
      )
      .child(divider())
      .child(label("About Me"))
      .child(note("You can use markdown and links if you'd like.").mb(px(12.)))
      .child(div().px(px(12.)).py(px(10.)).rounded(px(8.)).bg(field_bg()).child(Textarea::new(&self.about).appearance(false).text_size(px(16.)).p(px(0.))))
      .child(note(format!("{} / 400", self.about.read(cx).value().chars().count())).mt(px(6.)));
    let right = div().flex_none().w(px(300.)).flex().flex_col().child(label("Preview")).child(self.profile_card(window, cx));
    out.push(div().flex().gap(px(32.)).items_start().child(left).child(right).into_any_element());
    out
  }

  /// Discord's profile popout, live with the unsaved avatar / banner / about.
  fn profile_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let (me_name, me_avatar, status) = {
      let s = self.store.read(cx);
      (s.me_name.to_string(), s.me_avatar.clone(), s.presence.0)
    };
    let me = self.me.clone().unwrap_or_default();
    let http = self.store.read(cx).http.clone();
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let accent = me.accent.as_deref().and_then(hex).unwrap_or_else(t::accent);
    let banner = match (&self.new_banner, me.banner.as_deref()) {
      (Some((_, pv)), _) => img(pv.clone()).w(px(300.)).h(px(120.)).rounded_t(px(8.)).into_any_element(),
      (None, Some(u)) => match Images::get(cx, &http, u, 300., 120., scale, true, viewer) {
        Some(i) => img(i).w(px(300.)).h(px(120.)).rounded_t(px(8.)).into_any_element(),
        None => div().w(px(300.)).h(px(120.)).rounded_t(px(8.)).bg(accent).into_any_element(),
      },
      (None, None) => div().w(px(300.)).h(px(120.)).rounded_t(px(8.)).bg(accent).into_any_element(),
    };
    let avatar = match &self.new_avatar {
      Some((_, pv)) => img(pv.clone()).size(px(80.)).into_any_element(),
      None => self.face(me.avatar.as_deref().or(me_avatar.as_deref()), 80., window, cx),
    };
    let about = self.about.read(cx).value().to_string();
    div()
      .w(px(300.))
      .rounded(px(8.))
      .bg(t::menu())
      .shadow_lg()
      .flex()
      .flex_col()
      .child(banner)
      .child(div().relative().h(px(48.)).child(div().absolute().left(px(10.)).top(px(-46.)).p(px(6.)).rounded_full().bg(t::menu()).child(div().relative().child(avatar).child(status_mark(status, 16., t::menu()).absolute().right(px(-4.)).bottom(px(-4.))))))
      .child(
        div()
          .px(px(16.))
          .pb(px(16.))
          .flex()
          .flex_col()
          .gap(px(12.))
          .child(
            div()
              .flex()
              .flex_col()
              .child(div().flex().items_center().gap(px(6.)).child(div().truncate().text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::BOLD).text_color(t::strong()).child(me_name)).child(div().flex_none().px(px(4.)).rounded(px(3.)).bg(t::accent()).text_size(px(10.)).line_height(px(15.)).font_weight(FontWeight::BOLD).text_color(t::white()).child("APP")))
              .child(div().text_size(px(14.)).text_color(t::text()).child(me.username.clone())),
          )
          .when(!about.trim().is_empty(), |d| d.child(div().p(px(12.)).rounded(px(8.)).bg(t::section()).flex().flex_col().gap(px(6.)).child(div().text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(t::strong()).child("About Me")).child(div().text_size(px(14.)).line_height(px(18.)).text_color(t::text()).child(about)))),
      )
      .into_any_element()
  }

  fn sec_voice(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Voice Settings").into_any_element()];
    let v = self.voice(cx);
    let sh = self.store.read(cx).voice.shared();
    // devices
    match self.devices.clone() {
      None => out.push(note("Looking for audio devices…").into_any_element()),
      Some((ins, outs)) => {
        let opts = |list: Vec<String>, cur: &Option<String>| {
          let mut o = vec![(String::new(), SharedString::from("Default"))];
          if let Some(c) = cur.as_ref().filter(|c| !list.contains(c)) {
            o.push((c.clone(), c.clone().into()));
          }
          o.extend(list.into_iter().map(|n| (n.clone(), SharedString::from(n))));
          o
        };
        let (ci, co) = (v.input.clone().unwrap_or_default(), v.output.clone().unwrap_or_default());
        let (oi, oo) = (opts(ins, &v.input), opts(outs, &v.output));
        out.push(
          div()
            .flex()
            .gap(px(20.))
            .child(div().flex_1().min_w_0().flex().flex_col().child(label("Input Device")).child(self.select(Dd::Input, None, oi, &ci, cx)))
            .child(div().flex_1().min_w_0().flex().flex_col().child(label("Output Device")).child(self.select(Dd::Output, None, oo, &co, cx)))
            .into_any_element(),
        );
        out.push(note("Device changes apply the next time you join a call.").mt(px(8.)).into_any_element());
      }
    }
    out.push(divider().into_any_element());
    // input mode
    out.push(label("Input Mode").into_any_element());
    let ptt = v.mode == "ptt";
    out.push(self.radio(("mode", 0), !ptt, None, "Voice Activity", None, |this, _, cx| this.set_voice(|s| s.mode = "open".into(), cx), cx));
    out.push(self.radio(("mode", 1), ptt, None, "Push to Talk", None, |this, _, cx| this.set_voice(|s| s.mode = "ptt".into(), cx), cx));
    if ptt {
      out.push(label("Shortcut").mt(px(12.)).into_any_element());
      out.push(self.key_recorder("ptt-rec", cx));
      out.push(note("Works everywhere, even while a game is focused.").mt(px(8.)).into_any_element());
    } else {
      out.push(label("Input Sensitivity").mt(px(20.)).into_any_element());
      let thr = if self.drag == Some(Drag::Sens) { self.sens } else { v.threshold };
      let tf = ((thr + 100.) / 100.).clamp(0., 1.);
      let active = sh.active();
      let lf = if active { ((sh.level() + 100.) / 100.).clamp(0., 1.) } else { 0. };
      // amber up to the threshold, green past it; the bright part is the live mic level
      let fill = div()
        .size_full()
        .relative()
        .child(div().absolute().left_0().top_0().bottom_0().w(gpui::relative(tf)).rounded_l(px(4.)).bg(amber()).opacity(0.25))
        .child(div().absolute().left(gpui::relative(tf)).right_0().top_0().bottom_0().rounded_r(px(4.)).bg(t::good()).opacity(0.25))
        .child(div().absolute().left_0().top_0().bottom_0().w(gpui::relative(lf.min(tf))).rounded_l(px(4.)).bg(amber()))
        .when(lf > tf, |d| d.child(div().absolute().left(gpui::relative(tf)).top_0().bottom_0().w(gpui::relative(lf - tf)).bg(t::good())))
        .into_any_element();
      out.push(self.slider(Drag::Sens, tf, Some(fill), vec![], cx));
      let sending = active && sh.sending();
      out.push(
        div()
          .mt(px(8.))
          .flex()
          .items_center()
          .gap(px(8.))
          .child(note(if active { format!("{thr:.0} dB · anything past the white line is sent") } else { format!("{thr:.0} dB · join a call to see your mic level") }).flex_1())
          .when(active, |d| d.child(div().flex().items_center().gap(px(6.)).child(div().size(px(8.)).rounded_full().bg(if sending { t::good() } else { t::off() })).child(div().text_size(px(14.)).text_color(if sending { t::good() } else { t::subtle() }).child(if sending { "Sending" } else { "Quiet" }))))
          .into_any_element(),
      );
    }
    out.push(divider().into_any_element());
    out.push(label("Voice Processing").mb(px(16.)).into_any_element());
    out.push(self.toggle_row("noise", "Noise Suppression", Some("Removes background noise from your mic (RNNoise)."), v.noise, true, |this, _, cx| this.set_voice(|s| s.noise = !s.noise, cx), cx));
    out.push(label("People").mt(px(8.)).into_any_element());
    let n = v.gains.len();
    out.push(note(if n == 0 { "Everyone is at their normal volume.".to_string() } else { format!("You've changed the volume of {n} {}.", if n == 1 { "person" } else { "people" }) }).mb(px(12.)).into_any_element());
    out.push(
      div()
        .flex()
        .child(button("gains", "Reset Everyone's Volume", Btn::Red).when(n == 0, |b| b.opacity(0.5)).on_click(cx.listener(move |this, _, _, cx| {
          if n > 0 {
            this.set_voice(|s| s.gains.clear(), cx);
            this.notice("Volumes reset", cx);
          }
        })))
        .into_any_element(),
    );
    out
  }

  fn sec_chat(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Chat").into_any_element(), label("Display Images, Videos and Lolcats").mb(px(16.)).into_any_element()];
    out.push(self.toggle_row("embeds", "Show embeds and preview website links pasted into chat", None, pref_bool("embeds", true), true, |_, _, _| set_pref_bool("embeds", !pref_bool("embeds", true)), cx));
    out.push(label("Time").mt(px(8.)).mb(px(16.)).into_any_element());
    out.push(self.toggle_row("hour24", "Use 24-hour clock", Some("Message timestamps show 14:30 instead of 2:30 PM."), pref_bool("hour24", false), true, |_, _, _| set_pref_bool("hour24", !pref_bool("hour24", false)), cx));
    out
  }

  fn sec_notifications(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Notifications").into_any_element()];
    let desk = pref_bool("notif_desktop", true);
    out.push(self.toggle_row("n-desk", "Enable Desktop Notifications", Some("DMs and mentions, while the window is in the background or on another channel."), desk, true, |_, _, _| set_pref_bool("notif_desktop", !pref_bool("notif_desktop", true)), cx));
    out.push(label("Notify Me About").mt(px(8.)).mb(px(16.)).into_any_element());
    for (i, (k, name, def)) in NOTIF_TYPES.iter().enumerate() {
      let (k, def) = (*k, *def);
      const IDS: [&str; 6] = ["nt-0", "nt-1", "nt-2", "nt-3", "nt-4", "nt-5"];
      out.push(self.toggle_row(IDS[i], *name, None, pref_in("notif_types", k, def), desk, move |_, _, _| set_pref_in("notif_types", k, !pref_in("notif_types", k, def)), cx));
    }
    out.push(note("Muted channels never notify.").mb(px(28.)).into_any_element());
    out.push(label("Sounds").mb(px(16.)).into_any_element());
    for (i, (k, name, def)) in SOUNDS.iter().enumerate() {
      let (k, def) = (*k, *def);
      const IDS: [&str; 11] = ["snd-0", "snd-1", "snd-2", "snd-3", "snd-4", "snd-5", "snd-6", "snd-7", "snd-8", "snd-9", "snd-10"];
      out.push(self.toggle_row(IDS[i], *name, None, pref_in("sounds", k, def), true, move |_, _, _| set_pref_in("sounds", k, !pref_in("sounds", k, def)), cx));
    }
    out
  }

  fn sec_appearance(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Appearance").into_any_element(), label("Theme").into_any_element()];
    out.push(
      div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(div().relative().size(px(60.)).rounded_full().bg(t::bg()).border_2().border_color(t::accent()).child(div().absolute().top(px(-4.)).right(px(-4.)).size(px(20.)).rounded_full().bg(t::accent()).flex().items_center().justify_center().child(icon("discord/CheckmarkSmallBoldIcon", 14.).text_color(t::white()))))
        .child(div().flex().flex_col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).text_color(t::strong()).child("Onyx")).child(note("This client always uses Discord's Onyx theme.")))
        .into_any_element(),
    );
    out.push(divider().into_any_element());
    out.push(label("Chat Font Scaling").mb(px(16.)).into_any_element());
    let (lo, hi) = (FONT_SIZES[0], FONT_SIZES[FONT_SIZES.len() - 1]);
    let font = self.font;
    let marks = FONT_SIZES.iter().map(|v| ((v - lo) / (hi - lo), SharedString::from(format!("{v:.0}px")), *v == font)).collect();
    out.push(self.slider(Drag::Font, (font - lo) / (hi - lo), None, marks, cx));
    out.push(label("Space Between Message Groups").mt(px(28.)).mb(px(16.)).into_any_element());
    let (lo, hi) = (SPACINGS[0], SPACINGS[SPACINGS.len() - 1]);
    let sp = self.spacing;
    let marks = SPACINGS.iter().map(|v| ((v - lo) / (hi - lo), SharedString::from(format!("{v:.0}px")), *v == sp)).collect();
    out.push(self.slider(Drag::Space, (sp - lo) / (hi - lo), None, marks, cx));
    out.push(label("Scroll Speed").mt(px(28.)).mb(px(16.)).into_any_element());
    // even spacing per step (the speeds aren't linear)
    let n = (SCROLL_SPEEDS.len() - 1) as f32;
    let sc = self.scroll_speed;
    let pos = SCROLL_SPEEDS.iter().position(|v| (*v - sc).abs() < 0.01).unwrap_or(2) as f32 / n;
    let marks = SCROLL_SPEEDS.iter().enumerate().map(|(i, v)| (i as f32 / n, SharedString::from(format!("{v}×")), (*v - sc).abs() < 0.01)).collect();
    out.push(self.slider(Drag::Scroll, pos, None, marks, cx));
    out.push(divider().into_any_element());
    out.push(self.toggle_row("outlines", "Outlines on cards and menus", Some("A thin border around popouts, menus and cards."), t::outlines(), true, |_, window, _| {
      let on = !t::outlines();
      t::set_outlines(on);
      set_pref_bool("outlines", on);
      window.refresh();
    }, cx));
    out
  }

  fn sec_keybinds(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Keybinds").into_any_element()];
    out.push(label("Push to Talk").into_any_element());
    out.push(self.key_recorder("kb-ptt", cx));
    let ptt = self.voice(cx).mode == "ptt";
    out.push(note(if ptt { "Hold it to talk. Works everywhere, even while a game is focused." } else { "Used when Input Mode is Push to Talk (Voice & Audio)." }).mt(px(8.)).into_any_element());
    out.push(divider().into_any_element());
    out.push(label("Default Keybinds").mb(px(8.)).into_any_element());
    for (name, combos) in KEYBINDS {
      let mut keys = div().flex_none().flex().items_center().gap(px(4.));
      for (ci, combo) in combos.iter().enumerate() {
        if ci > 0 {
          keys = keys.child(div().px(px(4.)).text_size(px(12.)).text_color(t::muted()).child("/"));
        }
        for k in combo.iter() {
          keys = keys.child(Self::keycap(k));
        }
      }
      out.push(div().py(px(12.)).border_b_1().border_color(t::line()).flex().items_center().gap(px(16.)).child(div().flex_1().min_w_0().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(t::text()).child(*name)).child(keys).into_any_element());
    }
    out
  }

  fn sec_advanced(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Advanced").into_any_element()];
    out.push(self.toggle_row("dev", "Developer Mode", Some("Developer Mode exposes context menu items helpful for people writing bots using the Discord API."), pref_bool("dev_mode", false), true, |_, _, _| set_pref_bool("dev_mode", !pref_bool("dev_mode", false)), cx));
    let diag = {
      let s = self.store.read(cx);
      let v = &s.vsettings;
      let sh = s.voice.shared();
      [
        format!("DiscordGPUIBotClient {} ({} {})", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH),
        format!("V1: {} · {}", s.api.base, if s.online { "connected" } else { "disconnected" }),
        format!("Account: {} ({})", s.me_name, s.me),
        format!("Servers: {} · DMs: {}", s.guilds.len(), s.dms.len()),
        format!("Voice: {} · mode {} · threshold {:.0} dB · noise {}", if sh.active() { "in a call" } else { "idle" }, v.mode, v.threshold, if v.noise { "on" } else { "off" }),
        format!("Devices: in {} · out {}", v.input.as_deref().unwrap_or("default"), v.output.as_deref().unwrap_or("default")),
      ]
      .join("\n")
    };
    out.push(label("Diagnostics").mb(px(12.)).into_any_element());
    out.push(div().p(px(12.)).rounded(px(8.)).bg(t::menu()).font_family(crate::theme::MONO).text_size(px(13.)).line_height(px(20.)).text_color(t::text()).children(diag.lines().map(|l| div().child(l.to_string()))).into_any_element());
    out.push(
      div()
        .mt(px(12.))
        .flex()
        .child(button("diag", "Copy Diagnostics", Btn::Grey).on_click(cx.listener(move |this, _, _, cx| {
          cx.write_to_clipboard(ClipboardItem::new_string(diag.clone()));
          this.notice("Copied", cx);
        })))
        .into_any_element(),
    );
    out
  }

  fn modal_el(&self, m: &Modal, cx: &mut Context<Self>) -> AnyElement {
    div()
      .absolute()
      .inset_0()
      .occlude()
      .bg(rgba(0x000000d0))
      .flex()
      .items_center()
      .justify_center()
      .on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _, window, cx| {
          this.modal = None;
          window.focus(&this.focus, cx);
          cx.notify();
        }),
      )
      .child(
        div()
          .id("us-modal")
          .occlude()
          .w(px(440.))
          .rounded(px(12.))
          .bg(t::menu())
          .shadow_lg()
          .flex()
          .flex_col()
          .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
          .child(div().p(px(16.)).pb(px(8.)).text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(m.title.clone()))
          .child(div().px(px(16.)).pb(px(16.)).flex().flex_col().child(label(m.label.clone()).mt(px(8.))).child(self.input_field(&self.m_input).bg(t::bg())).children(m.note.clone().map(|n| note(n).mt(px(8.)))))
          .child(
            div()
              .p(px(16.))
              .flex()
              .justify_end()
              .gap(px(8.))
              .child(button("m-cancel", "Cancel", Btn::Link).on_click(cx.listener(|this, _, window, cx| {
                this.modal = None;
                window.focus(&this.focus, cx);
                cx.notify();
              })))
              .child(button("m-ok", "Done", Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx)))),
          ),
      )
      .into_any_element()
  }

  /// A key, modifier or mouse button pressed while recording the push-to-talk key.
  fn record(&mut self, code: String, cx: &mut Context<Self>) {
    self.recording = false;
    self.set_voice(|s| s.key = code, cx);
  }
}

fn snap(vals: &[f32], f: f32) -> f32 {
  let (lo, hi) = (vals[0], vals[vals.len() - 1]);
  let want = lo + f * (hi - lo);
  vals.iter().copied().min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs())).unwrap_or(lo)
}

/// Font / spacing sliders draw Discord's blue fill; the sensitivity bar brings its own.
fn fill_is_none(which: Drag) -> bool {
  which != Drag::Sens
}

fn hex(s: &str) -> Option<Hsla> {
  let h = s.trim().trim_start_matches('#');
  if h.len() != 6 {
    return None;
  }
  u32::from_str_radix(h, 16).ok().map(|n| rgb(n).into())
}

fn date(ms: i64) -> String {
  use chrono::{Local, TimeZone as _};
  Local.timestamp_millis_opt(ms).single().map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_default()
}

fn err_box(e: SharedString) -> Div {
  div().mb(px(16.)).p(px(12.)).rounded(px(8.)).bg(rgba(0xda3e4429)).text_size(px(14.)).text_color(t::strong()).child(e)
}

impl Render for UserSettings {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    // nav
    let mut nav = div().w(px(218.)).flex_none().flex().flex_col().pt(px(60.)).pr(px(6.)).pb(px(60.)).pl(px(20.));
    let item = |id: &'static str, ic: &'static str, text: &'static str, on: bool| {
      div()
        .id(id)
        .h(px(32.))
        .px(px(10.))
        .mb(px(2.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(16.))
        .line_height(px(20.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .when(on, |d| d.bg(t::sel()).text_color(t::white()))
        .when(!on, |d| d.text_color(t::subtle()).hover(|s| s.bg(t::hover()).text_color(t::strong())))
        .child(icon(ic, 18.).text_color(if on { t::white() } else { t::subtle() }))
        .child(div().flex_1().min_w_0().truncate().child(text))
    };
    for (gi, (head, items)) in NAV.iter().enumerate() {
      if gi > 0 {
        nav = nav.child(div().mx(px(10.)).my(px(8.)).h(px(1.)).bg(t::line()));
      }
      nav = nav.child(div().px(px(10.)).py(px(6.)).truncate().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::muted()).child(head.to_uppercase()));
      for &sec in items.iter() {
        nav = nav.child(item(sec.key(), sec.icon(), sec.nav(), self.sec == sec).on_click(cx.listener(move |this, _, window, cx| this.go(sec, window, cx))));
      }
    }
    nav = nav.child(div().mx(px(10.)).my(px(8.)).h(px(1.)).bg(t::line())).child(
      div()
        .id("us-close-nav")
        .h(px(32.))
        .px(px(10.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t::dnd())
        .cursor_pointer()
        .hover(|s| s.bg(t::hover()))
        .on_click(cx.listener(|this, _, _, cx| {
          if !this.blocked(cx) {
            this.close(cx);
          }
        }))
        .child(div().flex_1().child("Close Settings"))
        .child(icon("discord/DoorExitIcon", 18.).text_color(t::dnd())),
    );
    nav = nav.child(div().px(px(10.)).pt(px(16.)).text_size(px(12.)).line_height(px(16.)).text_color(t::muted()).child(format!("DiscordGPUIBotClient {}", env!("CARGO_PKG_VERSION"))));
    let side = div().id("us-nav").flex_grow(1.).flex_shrink_0().flex_basis(px(218.)).h_full().overflow_y_scroll().bg(t::bg()).flex().justify_end().items_start().child(nav);
    // content
    let body = match self.sec {
      Sec::Account => self.sec_account(window, cx),
      Sec::Profiles => self.sec_profiles(window, cx),
      Sec::Appearance => self.sec_appearance(window, cx),
      Sec::Voice => self.sec_voice(window, cx),
      Sec::Chat => self.sec_chat(window, cx),
      Sec::Notifications => self.sec_notifications(window, cx),
      Sec::Keybinds => self.sec_keybinds(window, cx),
      Sec::Advanced => self.sec_advanced(window, cx),
    };
    let dirty = self.dirty(cx);
    let bar = dirty.then(|| self.save_bar(cx));
    let column = div()
      .relative()
      .flex_1()
      .max_w(px(740.))
      .min_w(px(460.))
      .h_full()
      .child(div().id("us-scroll").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(div().pt(px(60.)).px(px(40.)).pb(px(if dirty { 140. } else { 80. })).flex().flex_col().children(body)))
      .children(bar);
    let tools = div().flex_none().w(px(57.)).pt(px(60.)).pr(px(21.)).child(
      div()
        .flex()
        .flex_col()
        .items_center()
        .w(px(36.))
        .child(
          div()
            .id("us-close")
            .size(px(36.))
            .rounded_full()
            .border_2()
            .border_color(t::subtle())
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(t::hover()))
            .on_click(cx.listener(|this, _, _, cx| {
              if !this.blocked(cx) {
                this.close(cx);
              }
            }))
            .child(icon("x", 18.).text_color(t::subtle())),
        )
        .child(div().mt(px(8.)).text_size(px(13.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::subtle()).child("ESC")),
    );
    let content = div().flex_grow(1.).flex_shrink(1.).flex_basis(px(800.)).h_full().bg(t::bg()).flex().child(column).child(tools);
    let modal = self.modal.as_ref().map(|m| self.modal_el(m, cx));
    div()
      .id("user-settings")
      .track_focus(&self.focus)
      .size_full()
      .relative()
      .flex()
      .bg(t::bg())
      .font(ui_font())
      .text_color(t::text())
      .text_size(px(16.))
      .line_height(px(20.))
      .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
        let key = ev.keystroke.key.as_str();
        if this.recording {
          cx.stop_propagation();
          if key == "escape" {
            this.recording = false;
            cx.notify();
          } else if let Some(code) = key_code(key) {
            this.record(code, cx);
          }
          return;
        }
        if key == "escape" {
          this.escape(window, cx);
          cx.stop_propagation();
        }
      }))
      .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, _, cx| {
        if !this.recording {
          return;
        }
        let m = ev.modifiers;
        let code = if m.control {
          "ControlLeft"
        } else if m.shift {
          "ShiftLeft"
        } else if m.alt {
          "AltLeft"
        } else if m.platform {
          "MetaLeft"
        } else {
          return;
        };
        this.record(code.into(), cx);
      }))
      .capture_any_mouse_down(cx.listener(|this, ev: &MouseDownEvent, _, cx| {
        if !this.recording {
          return;
        }
        let code = match ev.button {
          MouseButton::Middle => "Mouse1",
          MouseButton::Navigate(NavigationDirection::Back) => "Mouse3",
          MouseButton::Navigate(NavigationDirection::Forward) => "Mouse4",
          _ => return,
        };
        cx.stop_propagation();
        this.record(code.into(), cx);
      }))
      .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
        if let Some(d) = this.drag {
          if ev.pressed_button == Some(MouseButton::Left) {
            this.drag_to(d, ev.position.x, cx);
          } else {
            this.drag_end(cx);
          }
        }
      }))
      .capture_any_mouse_up(cx.listener(|this, _: &MouseUpEvent, _, cx| this.drag_end(cx)))
      .on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _, window, cx| {
          if window.focused(cx).is_none() {
            window.focus(&this.focus, cx);
          }
        }),
      )
      .child(side)
      .child(content)
      .children(modal)
  }
}
