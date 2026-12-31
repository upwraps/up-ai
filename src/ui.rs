//! The window: title bar over server rail | channels | chat (+ header, typing, composer) | members.
//! Each panel is its own view so a click only rebuilds what changed.
//! Sizes and colours follow Discord's own CSS (docs/discord-metrics.md), Onyx theme.

use std::{sync::Arc, time::Duration};

use gpui::{
  prelude::FluentBuilder as _, Animation, AnimationExt as _, AnyElement, AppContext as _, Context, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
  ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Window, div, img, px, svg, uniform_list,
};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::{
  images::{Images, Shape},
  store::{ChannelRow, Compose, DMS, Kind, Lightbox, MemberItem, MenuItem, Modal, Status, Store, StoreEvent},
  theme::{self as t, Outline as _},
};

/// Channel list and member list widths: Discord's defaults, drag-resizable (saved in prefs).
static SIDE_W_PX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(248);
static MEMBERS_W_PX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(264);
#[allow(non_snake_case)]
pub fn SIDE_W() -> f32 {
  SIDE_W_PX.load(std::sync::atomic::Ordering::Relaxed) as f32
}
#[allow(non_snake_case)]
pub fn MEMBERS_W() -> f32 {
  MEMBERS_W_PX.load(std::sync::atomic::Ordering::Relaxed) as f32
}
pub fn load_widths() {
  if let Some(w) = crate::prefs::get_u64("side_w") {
    SIDE_W_PX.store((w as u32).clamp(200, 420), std::sync::atomic::Ordering::Relaxed);
  }
  if let Some(w) = crate::prefs::get_u64("members_w") {
    MEMBERS_W_PX.store((w as u32).clamp(200, 420), std::sync::atomic::Ordering::Relaxed);
  }
}
/// Which edge is being dragged: 1 = channel list, 2 = member list.
static RESIZING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// Text chat column beside a call.
pub const CALL_CHAT_W: f32 = 400.;

/// Discord's tooltip (no outline): menu fill, radius 8, 14/500 text, soft shadow.
pub struct TipView(SharedString);

impl Render for TipView {
  fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
    div().mt(px(4.)).px(px(12.)).py(px(8.)).rounded(px(8.)).bg(t::menu()).shadow_lg().font(ui_font()).text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(self.0.clone())
  }
}

/// A tooltip with runtime text.
pub fn tip_owned(text: SharedString) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
  move |_, cx| cx.new(|_| TipView(text.clone())).into()
}

/// A plain tooltip.
pub fn tip(text: &'static str) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
  move |_, cx| cx.new(|_| TipView(text.into())).into()
}

/// Room left under the rail + channel list for the floating user panel.
const PANEL_ROOM: f32 = 72.;

fn initials(name: &str) -> String {
  name.split_whitespace().filter_map(|w| w.chars().next()).take(3).collect()
}

/// Discord's status marks: dot, moon, bar, ring, on a ring of the background colour.
pub fn status_mark(s: Status, size: f32, ring: Hsla) -> gpui::Div {
  let name = match s {
    Status::Online => "st_online",
    Status::Idle => "st_idle",
    Status::Dnd => "st_dnd",
    Status::Offline => "st_offline",
  };
  div().size(px(size + 6.)).rounded_full().bg(ring).flex().items_center().justify_center().child(svg().path(format!("icons/{name}.svg")).size(px(size)).text_color(status_color(s)))
}

pub fn status_color(s: Status) -> Hsla {
  match s {
    Status::Online => t::good(),
    Status::Idle => t::idle(),
    Status::Dnd => t::dnd(),
    Status::Offline => t::off(),
  }
}

/// gg sans, with Apple Color Emoji ahead of the system's fallbacks (fontconfig would pick
/// DejaVu's outline emoji for some characters).
pub fn ui_font() -> gpui::Font {
  gpui::Font {
    family: crate::theme::FONT.into(),
    features: Default::default(),
    fallbacks: Some(gpui::FontFallbacks::from_fonts(vec!["Segoe UI Emoji".into(), "Apple Color Emoji".into(), "Noto Color Emoji".into()])),
    weight: FontWeight::NORMAL,
    style: gpui::FontStyle::Normal,
  }
}

pub fn icon(name: &str, size: f32) -> gpui::Svg {
  svg().path(format!("icons/{name}.svg")).size(px(size)).flex_none().text_color(t::text())
}

fn channel_icon(c: &ChannelRow) -> &'static str {
  match (c.kind, c.private) {
    _ if c.rules => "rules",
    (Kind::News, false) => "announce",
    (Kind::News, true) => "announceLock",
    (Kind::Forum, false) => "forum",
    (Kind::Forum, true) => "forumLock",
    (Kind::Voice, false) => "speaker",
    (Kind::Voice, true) => "speakerLock",
    (Kind::Stage, false) => "stage",
    (Kind::Stage, true) => "stageLock",
    (_, true) => "hashLock",
    _ if c.thread => "threads",
    _ => "hash",
  }
}

/// Discord's left pill: 8 wide with −4 margin (4 px show), right side rounded; height animates .2s.
fn pill(id: (&'static str, usize), from: f32, to: f32, top_of: f32) -> AnyElement {
  div()
    .absolute()
    .left(px(-4.))
    .top(px((top_of - to) / 2.))
    .w(px(8.))
    .h(px(to))
    .rounded_r(px(4.))
    .bg(t::strong())
    .with_animation(gpui::ElementId::NamedInteger(id.0.into(), id.1 as u64 * 1000 + to as u64), Animation::new(Duration::from_millis(200)).with_easing(gpui::ease_out_quint()), move |d, k| {
      let h = from + (to - from) * k;
      d.h(px(h)).top(px((top_of - h) / 2.))
    })
    .into_any_element()
}

/// Right-click menu for a person (names, avatars, member rows, voice rows).
pub fn user_menu(store: &Entity<Store>, uid: u64, at: gpui::Point<gpui::Pixels>, cx: &gpui::App) -> Vec<MenuItem> {
  let (s1, s2, s3) = (store.clone(), store.clone(), store.clone());
  let mut v = vec![
    MenuItem::new("Profile", move |cx| s1.update(cx, |s, cx| s.open_profile(uid, at, cx))),
    MenuItem::new("Mention", move |cx| s2.update(cx, |s, cx| s.insert_text(format!("<@{uid}> "), cx))),
    MenuItem::new("Message", move |cx| s3.update(cx, |s, cx| s.open_dm(uid, cx))),
    MenuItem::volume(uid),
  ];
  let st = store.clone();
  let more = {
    use crate::md::Names as _;
    let s = st.read(cx);
    let gid = s.gid;
    if gid == DMS || uid == s.me {
      vec![]
    } else {
    let name = s.names.user(&uid.to_string()).unwrap_or_else(|| "them".into());
    let m = |p: &str| format!("/guilds/{gid}/members/{uid}/{p}");
    let (a, b, c, d, e) = (st.clone(), st.clone(), st.clone(), st.clone(), st.clone());
    let (nick_p, kick_p, ban_p, to_p) = (m("nick"), m("kick"), m("ban"), m("timeout"));
    let (n1, n2) = (name.clone(), name.clone());
    vec![
      MenuItem::sep(),
      MenuItem::new("Voice…", move |cx| {
        let items = voice_mod_menu(&e, gid, uid, cx);
        e.update(cx, |s, cx| s.open_menu(at, items, cx));
      }),
      MenuItem::new("Change Nickname", move |cx| {
        let (st, path) = (a.clone(), nick_p.clone());
        a.update(cx, |s, cx| {
          s.open_modal(
            Modal::new("Change Nickname", "Save", move |f, _, cx| {
              let nick = f.first().map(|x| x.trim().to_string()).unwrap_or_default();
              st.update(cx, |s, cx| s.call(reqwest::Method::POST, path.clone(), Some(serde_json::json!({ "nick": nick })), "Nickname changed", cx));
            })
            .field("Nickname", n1.clone()),
            cx,
          )
        })
      }),
      MenuItem::new("Timeout…", move |cx| {
        let opts: [(&str, u64); 7] = [("60 seconds", 60_000), ("5 minutes", 300_000), ("10 minutes", 600_000), ("1 hour", 3_600_000), ("1 day", 86_400_000), ("1 week", 604_800_000), ("Remove Timeout", 0)];
        let items = opts
          .iter()
          .map(|(l, ms)| {
            let (st, path, ms, l) = (b.clone(), to_p.clone(), *ms, *l);
            let it = MenuItem::new(l, move |cx| {
              let body = serde_json::json!({ "ms": if ms == 0 { serde_json::Value::Null } else { ms.into() } });
              st.update(cx, |s, cx| s.call(reqwest::Method::POST, path.clone(), Some(body), if ms == 0 { "Timeout removed".to_string() } else { format!("Timed out for {l}") }, cx));
            });
            if ms == 0 { it.danger() } else { it }
          })
          .collect();
        b.update(cx, |s, cx| s.open_menu(at, items, cx));
      }),
      MenuItem::new(format!("Kick {name}"), move |cx| {
        let (st, path, who) = (c.clone(), kick_p.clone(), n2.clone());
        c.update(cx, |s, cx| {
          s.open_modal(
            Modal::new(format!("Kick {who}"), "Kick", move |f, _, cx| {
              let reason = f.first().cloned().unwrap_or_default();
              st.update(cx, |s, cx| s.call(reqwest::Method::POST, path.clone(), Some(serde_json::json!({ "reason": reason })), "Kicked", cx));
            })
            .body(format!("{who} can rejoin with a new invite."))
            .field("Reason (optional)", "")
            .danger(),
            cx,
          )
        })
      })
      .danger(),
      MenuItem::new(format!("Ban {name}"), move |cx| {
        let (st, path, who) = (d.clone(), ban_p.clone(), name.clone());
        d.update(cx, |s, cx| {
          s.open_modal(
            Modal::new(format!("Ban {who}"), "Ban", move |f, _, cx| {
              let reason = f.first().cloned().unwrap_or_default();
              st.update(cx, |s, cx| s.call(reqwest::Method::POST, path.clone(), Some(serde_json::json!({ "reason": reason, "deleteSeconds": 3600 })), "Banned", cx));
            })
            .body("Also deletes their messages from the last hour.")
            .field("Reason (optional)", "")
            .danger(),
            cx,
          )
        })
      })
      .danger(),
    ]
    }
  };
  v.extend(more);
  v.push(MenuItem::sep());
  v.push(MenuItem::copy("Copy User ID", uid.to_string()));
  v
}

/// Server voice moderation for one person (V1 needs the permissions).
fn voice_mod_menu(store: &Entity<Store>, gid: u64, uid: u64, cx: &gpui::App) -> Vec<MenuItem> {
  let s = store.read(cx);
  let vcs: Vec<(u64, SharedString)> = s.guild(gid).map(|g| g.channels.iter().filter(|c| matches!(c.kind, Kind::Voice | Kind::Stage)).map(|c| (c.id, c.name.clone())).collect()).unwrap_or_default();
  let act = |label: String, body: serde_json::Value, done: &'static str| {
    let st = store.clone();
    MenuItem::new(label, move |cx| st.update(cx, |s, cx| s.call(reqwest::Method::POST, format!("/voice/{gid}"), Some(body.clone()), done, cx)))
  };
  let mut v: Vec<MenuItem> = vcs.into_iter().map(|(c, n)| act(format!("Move to {n}"), serde_json::json!({ "userId": uid.to_string(), "action": "move", "to": c.to_string() }), "Moved")).collect();
  v.push(MenuItem::sep());
  v.push(act("Server Mute".into(), serde_json::json!({ "userId": uid.to_string(), "action": "mute", "on": true }), "Muted"));
  v.push(act("Server Unmute".into(), serde_json::json!({ "userId": uid.to_string(), "action": "mute", "on": false }), "Unmuted"));
  v.push(act("Server Deafen".into(), serde_json::json!({ "userId": uid.to_string(), "action": "deafen", "on": true }), "Deafened"));
  v.push(act("Server Undeafen".into(), serde_json::json!({ "userId": uid.to_string(), "action": "deafen", "on": false }), "Undeafened"));
  v.push(act("Disconnect".into(), serde_json::json!({ "userId": uid.to_string(), "action": "disconnect" }), "Disconnected").danger());
  v
}

static VOL_DRAG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Discord's "User Volume" row: label, then a 0–200% track (8 high, accent fill, white grabber).
fn volume_row(store: &Entity<Store>, uid: u64, gain: f32) -> AnyElement {
  let bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::<gpui::Pixels>::default()));
  let set = {
    let (store, bounds) = (store.clone(), bounds.clone());
    move |x: gpui::Pixels, cx: &mut gpui::App| {
      let b = bounds.get();
      let w = f32::from(b.size.width).max(1.);
      let f = ((f32::from(x - b.origin.x)) / w).clamp(0., 1.);
      store.update(cx, |s, cx| s.set_gain(uid, f * 2., cx));
    }
  };
  let set2 = set.clone();
  let frac = (gain / 2.).clamp(0., 1.);
  let rec = bounds.clone();
  div()
    .px(px(8.))
    .py(px(6.))
    .flex()
    .flex_col()
    .gap(px(8.))
    .child(div().flex().child(div().flex_1().child("User Volume")).child(div().text_color(t::subtle()).child(format!("{}%", (gain * 100.).round() as i32))))
    .child(
      div()
        .id(("vol", uid))
        .relative()
        .h(px(24.))
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
          VOL_DRAG.store(uid, std::sync::atomic::Ordering::Relaxed);
          set(ev.position.x, cx);
          cx.stop_propagation();
        })
        // track the drag ourselves: touchpads don't always report the held button on move
        .on_mouse_move({
          let set3 = set2.clone();
          move |ev, _, cx| {
            if VOL_DRAG.load(std::sync::atomic::Ordering::Relaxed) == uid || ev.pressed_button == Some(MouseButton::Left) {
              set3(ev.position.x, cx);
            }
          }
        })
        .on_mouse_up(MouseButton::Left, move |ev, _, cx| {
          if VOL_DRAG.swap(0, std::sync::atomic::Ordering::Relaxed) == uid {
            set2(ev.position.x, cx);
          }
        })
        .on_mouse_up_out(MouseButton::Left, |_, _, _| VOL_DRAG.store(0, std::sync::atomic::Ordering::Relaxed))
        .child(gpui::canvas(move |b, _, _| rec.set(b), |_, _, _, _| {}).absolute().inset_0())
        .child(div().w_full().h(px(8.)).rounded(px(4.)).bg(t::line_strong()).child(div().h_full().w(gpui::relative(frac)).rounded(px(4.)).bg(t::accent())))
        .child(div().absolute().top(px(2.)).left(gpui::relative(frac)).ml(px(-5.)).w(px(10.)).h(px(20.)).rounded(px(3.)).bg(t::white()).shadow_sm()),
    )
    .into_any_element()
}

/// Discord's server dropdown (the caret by the server name), as far as a bot can do each item.
fn server_menu(store: &Entity<Store>, gid: u64, cx: &gpui::App) -> Vec<MenuItem> {
  let st = || store.clone();
  let s = store.read(cx);
  let (muted_guild, hide_muted) = (s.muted.contains(&gid), s.hide_muted);
  let (m1, m2) = (create_channel_modal(store, gid, None, false), create_channel_modal(store, gid, None, true));
  let (a, b, c, d, e, f, g, h, i) = (st(), st(), st(), st(), st(), st(), st(), st(), st());
  vec![
    MenuItem::new("Invite to Server", move |cx| a.update(cx, |s, cx| s.open_server_settings(gid, "invites", cx))),
    MenuItem::new("Server Settings", move |cx| b.update(cx, |s, cx| s.open_server_settings(gid, "overview", cx))),
    MenuItem::new("Create Channel", move |cx| d.update(cx, |s, cx| s.open_modal(m1.clone(), cx))),
    MenuItem::new("Create Category", move |cx| e.update(cx, |s, cx| s.open_modal(m2.clone(), cx))),
    MenuItem::new("Active Threads", move |cx| f.update(cx, |s, cx| s.open_server_threads(gid, cx))),
    MenuItem::sep(),
    MenuItem::new("Mute Server", move |cx| g.update(cx, |s, cx| s.toggle_mute_channel(gid, cx))).checked(muted_guild),
    MenuItem::new("Hide Muted Channels", move |cx| h.update(cx, |s, cx| s.toggle_hide_muted(cx))).checked(hide_muted),
    MenuItem::sep(),
    MenuItem::new("Edit Per-server Profile", move |cx| {
      let st = i.clone();
      let m = Modal::new("Edit Per-server Profile", "Save", move |f, _, cx| {
        let nick = f.first().map(|x| x.trim().to_string()).unwrap_or_default();
        st.update(cx, |s, cx| s.call(reqwest::Method::PATCH, format!("/guilds/{gid}/nick"), Some(serde_json::json!({ "nick": nick })), "Nickname saved", cx));
      })
      .body("V1's nickname in this server. Leave it empty to use its username.")
      .field("Server Nickname", "");
      i.update(cx, |s, cx| s.open_modal(m, cx));
    }),
    MenuItem::new("Mark As Read", move |cx| c.update(cx, |s, cx| s.mark_guild_read(gid, cx))),
    MenuItem::sep(),
    MenuItem::copy("Copy Server ID", gid.to_string()),
  ]
}

/// "Create Channel" (type picker + name), or a category when `category`.
fn create_channel_modal(store: &Entity<Store>, gid: u64, parent: Option<u64>, category: bool) -> Modal {
  const TYPES: [&str; 5] = ["Text", "Voice", "Announcement", "Stage", "Forum"];
  const KEYS: [&str; 5] = ["text", "voice", "announcement", "stage", "forum"];
  let st = store.clone();
  let m = Modal::new(if category { "Create Category" } else { "Create Channel" }, "Create", move |f, pick, cx| {
    let name = f.first().map(|x| x.trim().to_string()).unwrap_or_default();
    if name.is_empty() {
      return;
    }
    let kind = if category { "category" } else { KEYS[pick.min(4)] };
    let body = serde_json::json!({ "name": name, "type": kind, "parent": parent.map(|p| p.to_string()) });
    st.update(cx, |s, cx| s.call(reqwest::Method::POST, format!("/guilds/{gid}/manage/channels"), Some(body), "Created", cx));
  });
  if category { m.field("Category name", "") } else { m.choices(&TYPES).field("Channel name", "") }
}

pub fn edit_channel_modal(store: &Entity<Store>, gid: u64, c: &ChannelRow) -> Modal {
  let (st, cid) = (store.clone(), c.id);
  Modal::new("Edit Channel", "Save Changes", move |f, _, cx| {
    let name = f.first().map(|x| x.trim().to_string()).unwrap_or_default();
    let topic = f.get(1).cloned().unwrap_or_default();
    st.update(cx, |s, cx| s.call(reqwest::Method::PATCH, format!("/guilds/{gid}/manage/channels/{cid}"), Some(serde_json::json!({ "name": name, "topic": topic })), "Saved", cx));
  })
  .field("Channel name", c.name.to_string())
  .field("Channel topic", c.topic.as_ref().map(|t| t.to_string()).unwrap_or_default())
}

fn delete_channel_modal(store: &Entity<Store>, gid: u64, cid: u64, name: &str, what: &str) -> Modal {
  let st = store.clone();
  Modal::new(format!("Delete {what}"), format!("Delete {what}"), move |_, _, cx| {
    st.update(cx, |s, cx| s.call(reqwest::Method::DELETE, format!("/guilds/{gid}/manage/channels/{cid}"), None, "Deleted", cx));
  })
  .body(format!("Are you sure you want to delete {name}? This cannot be undone."))
  .danger()
}

/// Right-click on a channel row: Discord's items for text, voice, thread or category, as far as V1 can do them.
fn channel_menu(store: &Entity<Store>, gid: u64, cid: u64, at: gpui::Point<gpui::Pixels>, cx: &gpui::App) -> Vec<MenuItem> {
  let s = store.read(cx);
  let link = if gid == DMS { format!("https://discord.com/channels/@me/{cid}") } else { format!("https://discord.com/channels/{gid}/{cid}") };
  let Some(c) = s.channel(cid).cloned() else { return vec![MenuItem::copy("Copy Channel ID", cid.to_string())] };
  let st = || store.clone();
  let modal = |m: Modal| {
    let st = store.clone();
    move |cx: &mut gpui::App| st.update(cx, |s, cx| s.open_modal(m.clone(), cx))
  };
  let post = |path: String, body: serde_json::Value, done: &'static str| {
    let st = store.clone();
    move |cx: &mut gpui::App| st.update(cx, |s, cx| s.call(reqwest::Method::POST, path.clone(), Some(body.clone()), done, cx))
  };
  let read = {
    let st = st();
    MenuItem::new("Mark As Read", move |cx| st.update(cx, |s, cx| s.mark_channel_read(cid, cx)))
  };
  let mut v = vec![];
  if gid == DMS {
    v.push(read);
    v.push(MenuItem::copy("Copy Link", link));
  } else if c.kind == Kind::Category {
    v.push(MenuItem::new("Create Channel", modal(create_channel_modal(store, gid, Some(cid), false))));
    let s2 = st();
    v.push(MenuItem::new(
      "Edit Category",
      modal(
        Modal::new("Edit Category", "Save Changes", move |f, _, cx| {
          let name = f.first().map(|x| x.trim().to_string()).unwrap_or_default();
          s2.update(cx, |s, cx| s.call(reqwest::Method::PATCH, format!("/guilds/{gid}/manage/channels/{cid}"), Some(serde_json::json!({ "name": name })), "Saved", cx));
        })
        .field("Category name", c.name.to_string()),
      ),
    ));
    v.push(MenuItem::new("Delete Category", modal(delete_channel_modal(store, gid, cid, &c.name, "Category"))).danger());
  } else if matches!(c.kind, Kind::Voice | Kind::Stage) {
    let here = s.in_vc == Some(cid);
    let (a, b) = (st(), st());
    v.push(MenuItem::new(if here { "Disconnect" } else { "Join" }, move |cx| a.update(cx, |s, cx| if here { s.leave_voice(cx) } else { s.join_voice(cid, cx) })));
    v.push(MenuItem::new("Open Chat", move |cx| b.update(cx, |s, cx| s.open_channel(cid, cx))));
    let s2 = st();
    v.push(MenuItem::new(
      "Edit Channel",
      modal(
        Modal::new("Edit Channel", "Save Changes", move |f, _, cx| {
          let name = f.first().map(|x| x.trim().to_string()).unwrap_or_default();
          let limit: u64 = f.get(1).and_then(|x| x.trim().parse().ok()).unwrap_or(0);
          s2.update(cx, |s, cx| s.call(reqwest::Method::PATCH, format!("/guilds/{gid}/manage/channels/{cid}"), Some(serde_json::json!({ "name": name, "userLimit": limit })), "Saved", cx));
        })
        .field("Channel name", c.name.to_string())
        .field("User limit (0 = no limit)", "0"),
      ),
    ));
    let others = s.guild(gid).and_then(|g| g.voice.get(&cid)).map(|p| p.iter().filter(|m| m.id != s.me).count()).unwrap_or(0);
    if others > 0 {
      v.push(MenuItem::sep());
      let vb = |extra: serde_json::Value| {
        let mut b = serde_json::json!({ "channelId": cid.to_string() });
        if let (Some(o), Some(e)) = (b.as_object_mut(), extra.as_object()) {
          o.extend(e.clone());
        }
        b
      };
      for ch in s.guild(gid).map(|g| g.channels.clone()).unwrap_or_default().into_iter().filter(|x| matches!(x.kind, Kind::Voice | Kind::Stage) && x.id != cid) {
        v.push(MenuItem::new(format!("Move Everyone to {}", ch.name), post(format!("/voice/{gid}"), vb(serde_json::json!({ "action": "move", "to": ch.id.to_string() })), "Moved")));
      }
      v.push(MenuItem::new("Mute Everyone", post(format!("/voice/{gid}"), vb(serde_json::json!({ "action": "mute", "on": true })), "Muted")));
      v.push(MenuItem::new("Unmute Everyone", post(format!("/voice/{gid}"), vb(serde_json::json!({ "action": "mute", "on": false })), "Unmuted")));
      v.push(MenuItem::new("Disconnect Everyone", post(format!("/voice/{gid}"), vb(serde_json::json!({ "action": "disconnect" })), "Disconnected")).danger());
    }
  } else if c.thread {
    v.push(read);
    v.push(MenuItem::copy("Copy Link", link));
    v.push(MenuItem::sep());
    let s2 = st();
    v.push(MenuItem::new(
      "Edit Thread",
      modal(
        Modal::new("Edit Thread", "Save Changes", move |f, _, cx| {
          let name = f.first().map(|x| x.trim().to_string()).unwrap_or_default();
          s2.update(cx, |s, cx| s.call(reqwest::Method::PATCH, format!("/guilds/{gid}/manage/channels/{cid}"), Some(serde_json::json!({ "name": name })), "Saved", cx));
        })
        .field("Thread name", c.name.to_string()),
      ),
    ));
    let ta = format!("/channels/{cid}/threadact");
    v.push(MenuItem::new("Leave Thread", post(ta.clone(), serde_json::json!({ "action": "leave" }), "Left thread")));
    if c.thread_manage {
      v.push(MenuItem::new("Close Thread", post(ta.clone(), serde_json::json!({ "action": "close" }), "Thread closed")));
      v.push(MenuItem::new(if c.locked { "Unlock Thread" } else { "Lock Thread" }, post(ta, serde_json::json!({ "action": "lock", "on": !c.locked }), if c.locked { "Thread unlocked" } else { "Thread locked" })));
      v.push(MenuItem::new("Delete Thread", modal(delete_channel_modal(store, gid, cid, &c.name, "Thread"))).danger());
    }
  } else {
    v.push(read);
    v.push(MenuItem::copy("Copy Link", link));
    v.push(MenuItem::sep());
    v.push(MenuItem::new("Edit Channel", modal(edit_channel_modal(store, gid, &c))));
    v.push(MenuItem::new("Create Channel", modal(create_channel_modal(store, gid, c.parent, false))));
    v.push(MenuItem::new(if c.locked { "Unlock Channel" } else { "Lock Channel" }, post(format!("/channels/{cid}/lock"), serde_json::json!({ "on": !c.locked }), if c.locked { "Unlocked" } else { "Locked: only people with extra permissions can talk" })));
    let s3 = st();
    v.push(MenuItem::new("Slowmode…", move |cx| {
      let opts: [(&str, u64); 6] = [("Off", 0), ("5 seconds", 5), ("30 seconds", 30), ("1 minute", 60), ("5 minutes", 300), ("1 hour", 3600)];
      let items = opts
        .iter()
        .map(|(l, sec)| {
          let (st, sec, l) = (s3.clone(), *sec, *l);
          MenuItem::new(l, move |cx| st.update(cx, |s, cx| s.call(reqwest::Method::PATCH, format!("/guilds/{gid}/manage/channels/{cid}"), Some(serde_json::json!({ "slowmode": sec })), if sec == 0 { "Slowmode off".to_string() } else { format!("Slowmode: {l}") }, cx)))
        })
        .collect();
      s3.update(cx, |s, cx| s.open_menu(at, items, cx));
    }));
    v.push(MenuItem::new("Clone Channel", post(format!("/channels/{cid}/clone"), serde_json::json!({}), "Cloned")));
    if c.manage {
      let s4 = st();
      v.push(
        MenuItem::new(
          "Purge Messages…",
          modal(
            Modal::new("Purge Messages", "Delete", move |f, _, cx| {
              let n: u64 = f.first().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
              if n > 0 {
                s4.update(cx, |s, cx| s.call(reqwest::Method::POST, format!("/channels/{cid}/purge"), Some(serde_json::json!({ "count": n.min(100) })), "Purged", cx));
              }
            })
            .body("Bulk-deletes the newest messages in this channel for everyone. Up to 100 at a time, and only messages younger than 14 days.")
            .field("How many", "10")
            .danger(),
          ),
        )
        .danger(),
      );
    }
    v.push(MenuItem::new("Delete Channel", modal(delete_channel_modal(store, gid, cid, &c.name, "Channel"))).danger());
  }
  v.push(MenuItem::sep());
  v.push(MenuItem::copy(if c.kind == Kind::Category { "Copy Category ID" } else { "Copy Channel ID" }, cid.to_string()));
  v
}

/// Discord's context menu (surface-higher, radius 8, 8 px padding, 14/500 rows, min 188 wide).
fn menu_el(store: &Entity<Store>, items: Vec<MenuItem>, gains: &std::collections::HashMap<String, f32>) -> AnyElement {
  let mut m = div().min_w(px(188.)).p(px(8.)).flex().flex_col().rounded(px(8.)).bg(t::menu()).shadow_lg().font(ui_font()).text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM);
  for (i, it) in items.into_iter().enumerate() {
    if it.label.as_ref() == "-" {
      m = m.child(div().mx(px(8.)).my(px(4.)).h(px(1.)).bg(t::line()));
      continue;
    }
    if let Some(uid) = it.volume {
      m = m.child(volume_row(store, uid, gains.get(&uid.to_string()).copied().unwrap_or(1.)));
      continue;
    }
    let (store, act, check) = (store.clone(), it.action.clone(), it.check);
    m = m.child(
      div()
        .id(("menu", i))
        .px(px(8.))
        .py(px(6.))
        .min_h(px(32.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(if it.danger { gpui::rgb(0xf87e7a).into() } else { t::text() })
        .hover(move |s| s.bg(if it.danger { gpui::rgba(0xd22d3914).into() } else { t::hover() }))
        .on_click(move |ev, _, cx| {
          crate::store::SHIFT_CLICK.store(ev.modifiers().shift, std::sync::atomic::Ordering::Relaxed);
          if let Some(on) = check {
            // checkbox rows tick in place; the menu stays open until you click away (Discord)
            act(cx);
            store.update(cx, |s, cx| {
              if let Some((_, items)) = s.menu.as_mut() {
                if let Some(it) = items.get_mut(i) {
                  it.check = Some(!on);
                }
              }
              cx.emit(crate::store::StoreEvent::Overlay);
            });
            return;
          }
          store.update(cx, |s, cx| s.close_overlays(cx));
          act(cx);
        })
        .child(div().flex_1().min_w_0().pr(px(8.)).child(it.label.clone()))
        .children(match it.check {
          // Discord's menu checkbox: 18 px, radius 4; ticked = brand fill + white tick
          Some(true) => Some(div().size(px(18.)).flex_none().rounded(px(4.)).bg(t::accent()).flex().items_center().justify_center().child(icon("discord/CheckmarkSmallBoldIcon", 14.).text_color(t::white())).into_any_element()),
          Some(false) => Some(div().size(px(18.)).flex_none().rounded(px(4.)).border_2().border_color(t::subtle()).into_any_element()),
          None => it.icon.or_else(|| menu_icon(&it.label)).map(|n| icon(n, 18.).text_color(if it.danger { gpui::rgb(0xf87e7a).into() } else { t::text() }).into_any_element()),
        }),
    );
  }
  m.into_any_element()
}

/// Discord's right-hand menu icons for the items it gives one.
fn menu_icon(label: &str) -> Option<&'static str> {
  Some(match label {
    "Add Reaction" => "discord/ReactionIcon",
    "Edit Message" | "Edit Channel" | "Edit Category" | "Edit Thread" | "Edit Per-server Profile" | "Change Nickname" => "discord/PencilIcon",
    "Reply" => "discord/ArrowAngleLeftUpIcon",
    "Forward" => "discord/ArrowAngleRightUpIcon",
    "Create Thread" => "discord/ThreadIcon",
    "Copy Text" => "discord/CopyIcon",
    "Copy Message Link" | "Copy Link" => "discord/LinkIcon",
    "Pin Message" | "Unpin Message" => "discord/PinIcon",
    "Publish" => "discord/AnnouncementsIcon",
    "Delete Message" | "Delete Channel" | "Delete Category" | "Delete Thread" => "discord/TrashIcon",
    "Copy Message ID" | "Copy Channel ID" | "Copy Category ID" | "Copy User ID" | "Copy Server ID" => "discord/IdIcon",
    "Invite People" | "Invite to Server" => "discord/GroupPlusIcon",
    "Server Settings" => "discord/SettingsIcon",
    "Create Channel" => "discord/CirclePlusIcon",
    "Create Category" => "discord/FolderIcon",
    "Active Threads" => "discord/ThreadIcon",
    "Notification Settings" => "discord/BellIcon",
    "Privacy Settings" | "Security Actions" => "discord/ShieldIcon",
    "Mark As Read" => "discord/ChatCheckIcon",
    "Profile" => "discord/UserCircleIcon",
    "Mention" => "discord/AtIcon",
    "Message" => "discord/ChatIcon",
    "Join" => "discord/PhoneCallIcon",
    "Disconnect" => "discord/PhoneHangUpIcon",
    "Open Chat" => "discord/ChatIcon",
    "Lock Channel" | "Lock Thread" => "discord/LockIcon",
    "Unlock Channel" | "Unlock Thread" => "discord/LockUnlockedIcon",
    "Clone Channel" => "discord/CopyIcon",
    "Slowmode…" => "discord/TimerIcon",
    "Timeout…" => "discord/ClockIcon",
    "Voice…" => "discord/MicrophoneIcon",
    "Leave Thread" => "discord/DoorExitIcon",
    _ if label.starts_with("Kick ") => "discord/DoorExitIcon",
    _ if label.starts_with("Ban ") => "discord/HammerIcon",
    _ => return None,
  })
}

// ---------------------------------------------------------------------------- title bar

pub struct TitleBar {
  store: Entity<Store>,
  _sub: Subscription,
}

impl TitleBar {
  pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
    let _sub = cx.subscribe(&store, |_, _, ev, cx| {
      if matches!(ev, StoreEvent::Selected | StoreEvent::Guilds) {
        cx.notify();
      }
    });
    TitleBar { store, _sub }
  }
}

/// Minimise, maximise and close, for windows that draw their own frame.
pub fn window_btn(id: &'static str, name: &str, red: bool) -> gpui::Stateful<gpui::Div> {
  div()
    .id(id)
    .w(px(44.))
    .h(px(32.))
    .flex()
    .items_center()
    .justify_center()
    .cursor_pointer()
    .hover(move |s| s.bg(if red { gpui::rgb(0xe81123).into() } else { t::hover() }))
    .child(icon(name, 12.).text_color(t::muted()))
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn tbtn(id: &'static str, name: &str, enabled: bool) -> gpui::Stateful<gpui::Div> {
  let b = div().id(id).w(px(28.)).h(px(24.)).rounded(px(4.)).flex().items_center().justify_center().child(icon(name, 18.).text_color(t::muted()));
  if enabled { b.cursor_pointer().hover(|s| s.bg(t::hover())) } else { b.opacity(0.35) }
}

impl Render for TitleBar {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let scale = window.scale_factor();
    let viewer = cx.entity_id();
    let s = self.store.read(cx);
    let (can_back, can_fwd) = (!s.back.is_empty(), !s.fwd.is_empty());
    let http = s.http.clone();
    let dm = s.gid == DMS;
    let (title, icon_url): (SharedString, Option<String>) = if dm { ("Direct Messages".into(), None) } else { s.guild(s.gid).map(|g| (g.name.clone(), g.icon.clone())).unwrap_or_default() };
    let face = icon_url.as_deref().and_then(|u| Images::shaped(cx, &http, u, 18., scale, Shape::Round(5), viewer));
    let (st1, st2, st3) = (self.store.clone(), self.store.clone(), self.store.clone());
    let stop = |_: &gpui::MouseDownEvent, _: &mut Window, cx: &mut gpui::App| cx.stop_propagation();
    div()
      .id("titlebar")
      .h(px(32.))
      .w_full()
      .flex_none()
      .flex()
      .items_center()
      .bg(t::bg())
      .on_mouse_down(MouseButton::Left, |ev, window, _| {
        if ev.click_count >= 2 {
          window.zoom_window();
        } else {
          window.start_window_move();
        }
      })
      .child(
        div()
          .w(px(140.))
          .pl(px(8.))
          .flex()
          .gap(px(2.))
          .child(tbtn("tback", "back", can_back).on_mouse_down(MouseButton::Left, stop).on_click(move |_, _, cx| st1.update(cx, |s, cx| s.go_back(cx))))
          .child(tbtn("tfwd", "fwd", can_fwd).on_mouse_down(MouseButton::Left, stop).on_click(move |_, _, cx| st2.update(cx, |s, cx| s.go_fwd(cx))))
          .child(tbtn("treload", "reload", true).on_mouse_down(MouseButton::Left, stop).on_click(move |_, _, cx| {
            if let Some(c) = st3.read(cx).current_chat() {
              c.update(cx, |c, cx| c.resync(cx));
            }
          })),
      )
      .child(
        div()
          .flex_1()
          .flex()
          .items_center()
          .justify_center()
          .gap(px(8.))
          .text_size(px(14.))
          .font_weight(FontWeight::SEMIBOLD)
          .text_color(t::strong())
          .child(match face {
            Some(f) => img(f).size(px(18.)).into_any_element(),
            None if dm => icon("dm", 18.).into_any_element(),
            None => div().into_any_element(),
          })
          .child(title),
      )
      .child(
        div()
          .w(px(140.))
          .flex()
          .justify_end()
          .child(window_btn("tmin", "min", false).on_click(|_, window, _| window.minimize_window()))
          .child(window_btn("tmax", "max", false).on_click(|_, window, _| window.zoom_window()))
          .child(window_btn("tclose", "close", true).on_click(|_, window, _| window.remove_window())),
      )
  }
}

// ---------------------------------------------------------------------------- rail

/// Hovering a server: its name, who's in voice and streaming, and online / member counts.
#[derive(Clone)]
pub struct ServerTip {
  name: SharedString,
  icon: Option<String>,
  voice: Vec<Option<String>>,
  streams: Vec<Option<String>>,
  online: u64,
  total: u64,
  http: reqwest::Client,
}

impl Render for ServerTip {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let (scale, viewer, http) = (window.scale_factor(), cx.entity_id(), self.http.clone());
    let face = self.icon.as_deref().and_then(|u| Images::shaped(cx, &http, u, 20., scale, Shape::Round(6), viewer));
    let mut head = div().flex().items_center().gap(px(8.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong());
    if let Some(f) = face {
      head = head.child(img(f).size(px(20.)));
    }
    let mut c = div().flex().flex_col().gap(px(8.)).px(px(12.)).py(px(8.)).rounded(px(8.)).bg(t::card()).outline(t::line()).shadow_lg().text_color(t::text()).font(ui_font()).text_size(px(14.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).child(head.child(self.name.clone()));
    for (ic, list) in [("speaker", self.voice.clone()), ("desktop", self.streams.clone())] {
      if list.is_empty() {
        continue;
      }
      let mut row = div().flex().items_center().gap(px(6.)).child(icon(ic, 18.)).child(div().w(px(2.)));
      for v in list.iter().take(8) {
        row = row.child(match v.as_deref().and_then(|u| Images::shaped(cx, &http, u, 22., scale, Shape::Circle, viewer)) {
          Some(f) => img(f).size(px(22.)).into_any_element(),
          None => div().size(px(22.)).rounded_full().bg(t::raise()).into_any_element(),
        });
      }
      c = c.child(row);
    }
    c.child(
      div()
        .flex()
        .items_center()
        .gap(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().flex().items_center().gap(px(6.)).child(div().size(px(10.)).rounded_full().bg(t::good())).child(div().text_color(t::good()).child(self.online.to_string())))
        .child(div().flex().items_center().gap(px(6.)).child(div().size(px(10.)).rounded_full().border_2().border_color(t::text())).child(self.total.to_string())),
    )
  }
}

pub struct Rail {
  store: Entity<Store>,
  hovered: Option<usize>,
  tip: Option<Entity<ServerTip>>,
  pills: std::collections::HashMap<usize, f32>,
  _sub: Subscription,
}

impl Rail {
  pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
    let _sub = cx.subscribe(&store, |_, _, ev, cx| {
      if matches!(ev, StoreEvent::Guilds | StoreEvent::Selected | StoreEvent::Channels(_)) {
        cx.notify();
      }
    });
    Rail { store, hovered: None, tip: None, pills: Default::default(), _sub }
  }
}

impl Render for Rail {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    const SZ: f32 = 40.;
    let scale = window.scale_factor();
    let viewer = cx.entity_id();
    let s = self.store.read(cx);
    let http = s.http.clone();
    let sel = s.gid;
    let my_vc = s.voice_channel();
    let items: Vec<(u64, SharedString, Option<String>, crate::store::Unread)> =
      std::iter::once((DMS, SharedString::from("Direct Messages"), None, s.guild_unread(DMS))).chain(s.guilds.iter().map(|g| (g.id, g.name.clone(), g.icon.clone(), s.guild_unread(g.id)))).collect();
    let tips: std::collections::HashMap<u64, ServerTip> = s
      .guilds
      .iter()
      .map(|g| (g.id, ServerTip { name: g.name.clone(), icon: g.icon.clone(), voice: g.voice.values().flatten().map(|x| x.avatar.clone()).collect(), streams: g.voice.values().flatten().filter(|x| x.stream).map(|x| x.avatar.clone()).collect(), online: g.online, total: g.total, http: http.clone() }))
      .collect();
    let in_voice: Vec<(u64, bool)> = s.guilds.iter().filter(|g| g.voice.values().any(|v| !v.is_empty())).map(|g| (g.id, my_vc.is_some_and(|c| g.voice.contains_key(&c)))).collect();
    let in_call_now = self.store.read(cx).in_vc.is_some();
    let mut col = div().id("rail").font(ui_font()).flex().flex_col().items_center().gap(px(8.)).pt(px(4.)).pb(px(24. + PANEL_ROOM + if in_call_now { 96. } else { 0. })).w(px(72.)).h_full().flex_none().overflow_y_scroll();
    for (i, (gid, name, icon_url, unread)) in items.into_iter().enumerate() {
      let on = gid == sel;
      let hov = self.hovered == Some(i);
      let face = match icon_url.as_deref().and_then(|u| Images::shaped(cx, &http, u, SZ, scale, Shape::Round(12), viewer)) {
        Some(im) => img(im).size(px(SZ)).into_any_element(),
        None if gid == DMS => div().size(px(SZ)).rounded(px(12.)).flex().items_center().justify_center().bg(if on || hov { t::accent() } else { t::raise() }).child(icon("dm", 20.).text_color(if on || hov { t::white() } else { t::text() })).into_any_element(),
        None => div().size(px(SZ)).rounded(px(12.)).flex().items_center().justify_center().bg(if on || hov { t::accent() } else { t::raise() }).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(if on || hov { t::white() } else { t::text() }).child(initials(&name)).into_any_element(),
      };
      let target = if on { 40. } else if hov { 20. } else if unread.n > 0 && gid != DMS { 8. } else { 0. };
      let from = self.pills.insert(i, target).unwrap_or(target);
      let store = self.store.clone();
      let tip_data = tips.get(&gid).cloned();
      let mut b = div()
        .id(("srv", i))
        .relative()
        .w(px(72.))
        .h(px(SZ))
        .flex()
        .justify_center()
        .cursor_pointer()
        .on_click(move |_, _, cx| store.update(cx, |s, cx| s.open_guild(gid, cx)))
        .on_mouse_down(MouseButton::Right, {
          let st = self.store.clone();
          move |ev, _, cx| {
            let s2 = st.clone();
            let mut items = vec![MenuItem::new("Mark As Read", move |cx| s2.update(cx, |s, cx| s.mark_guild_read(gid, cx)))];
            if gid != DMS {
              items.push(MenuItem::copy("Copy Server ID", gid.to_string()));
            }
            let at = ev.position;
            st.update(cx, |s, cx| s.open_menu(at, items, cx));
          }
        })
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
          if *h {
            this.hovered = Some(i);
            this.tip = tip_data.clone().map(|t| cx.new(|_| t));
          } else if this.hovered == Some(i) {
            this.hovered = None;
            this.tip = None;
          }
          cx.notify();
        }))
        .child(pill(("rpill", i), from, target, SZ))
        .child(div().size(px(SZ)).child(face));
      if let Some((_, mine)) = in_voice.iter().find(|x| x.0 == gid) {
        b = b.child(div().absolute().top(px(-4.)).right(px(12.)).size(px(16.)).rounded_full().bg(if *mine { t::good() } else { gpui::rgb(0x000000).into() }).flex().items_center().justify_center().child(icon("speaker", 12.).text_color(t::white())));
      }
      let badge = if gid == DMS { unread.n } else { unread.mentions };
      if badge > 0 {
        let w = if badge < 10 { 16. } else if badge < 100 { 22. } else { 30. };
        b = b.child(
          div()
            .absolute()
            .bottom(px(-4.))
            .right(px(12.))
            .w(px(w + 6.))
            .h(px(22.))
            .rounded_full()
            .bg(t::bg())
            .flex()
            .items_center()
            .justify_center()
            .child(div().w(px(w)).h(px(16.)).rounded_full().bg(t::badge()).text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(t::white()).flex().items_center().justify_center().child(badge.to_string())),
        );
      }
      if hov {
        if let Some(tip) = self.tip.clone() {
          b = b.child(gpui::deferred(div().absolute().left(px(64.)).top(px(-200.)).h(px(SZ + 400.)).flex().items_center().child(svg().path("icons/tip_arrow.svg").w(px(6.)).h(px(12.)).text_color(t::card())).child(tip)).with_priority(1));
        }
      }
      col = col.child(b);
      if i == 0 {
        let store = self.store.clone();
        col = col.child(div().id("readall").text_size(px(10.)).line_height(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(t::muted()).cursor_pointer().hover(|s| s.text_color(t::strong())).on_click(move |_, _, cx| store.update(cx, |s, cx| s.read_all(cx))).child("Read All"));
        col = col.child(div().w(px(32.)).h(px(1.)).rounded(px(1.)).bg(t::line()));
      }
    }
    col
  }
}

// ---------------------------------------------------------------------------- channels

pub struct Side {
  store: Entity<Store>,
  /// DM list filter ("Find or start a conversation"), made on first draw.
  dm_search: Option<Entity<InputState>>,
  _dm_sub: Option<Subscription>,
  hovered: Option<u64>,
  pills: std::collections::HashMap<u64, f32>,
  _sub: Subscription,
}

impl Side {
  pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
    let _sub = cx.subscribe(&store, |_, store, ev, cx| {
      let gid = store.read(cx).gid;
      match ev {
        StoreEvent::Selected | StoreEvent::Guilds => cx.notify(),
        StoreEvent::Channels(g) if *g == gid => cx.notify(),
        _ => {}
      }
    });
    // call timers on voice channel rows: redraw once a second while any are showing
    cx.spawn(async move |this, cx| {
      loop {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let ok = this
          .update(cx, |this, cx| {
            let s = this.store.read(cx);
            let busy = s.guild(s.gid).is_some_and(|g| g.voice.values().any(|v| !v.is_empty()));
            if busy {
              cx.notify();
            }
          })
          .is_ok();
        if !ok {
          break;
        }
      }
    })
    .detach();
    Side { store, dm_search: None, _dm_sub: None, hovered: None, pills: Default::default(), _sub }
  }
}

/// "6:04" / "1:02:09" since a call started.
fn call_time(since_ms: i64) -> String {
  let e = ((chrono::Utc::now().timestamp_millis() - since_ms) / 1000).max(0);
  if e >= 3600 { format!("{}:{:02}:{:02}", e / 3600, e / 60 % 60, e % 60) } else { format!("{}:{:02}", e / 60, e % 60) }
}

trait Talk: Styled + Sized {
  fn when_text(self, on: bool) -> Self {
    if on { self.text_color(t::strong()) } else { self }
  }
}
impl<T: Styled> Talk for T {}

fn caret(shut: bool) -> gpui::Svg {
  let c = icon("caret", 12.).text_color(t::channel());
  if shut { c.with_transformation(gpui::Transformation::rotate(gpui::radians(-std::f32::consts::FRAC_PI_2))) } else { c }
}

impl Render for Side {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    if self.dm_search.is_none() {
      let i = cx.new(|cx| InputState::new(window, cx).placeholder("Find or start a conversation"));
      self._dm_sub = Some(cx.subscribe(&i, |_, _, ev: &InputEvent, cx| {
        if matches!(ev, InputEvent::Change) {
          cx.notify();
        }
      }));
      self.dm_search = Some(i);
    }
    let scale = window.scale_factor();
    let viewer = cx.entity_id();
    let s = self.store.read(cx);
    let http = s.http.clone();
    let (gid, cid) = (s.gid, s.cid);
    let dm = gid == DMS;
    let title: SharedString = if dm { "Direct Messages".into() } else { s.guild(gid).map(|g| g.name.clone()).unwrap_or_default() };
    let dm_q = self.dm_search.as_ref().map(|i| i.read(cx).value().trim().to_lowercase()).unwrap_or_default();
    let rows: Vec<ChannelRow> = if dm { s.dms.iter().filter(|c| dm_q.is_empty() || c.name.to_lowercase().contains(&dm_q)).cloned().collect() } else { s.guild(gid).map(|g| g.channels.clone()).unwrap_or_default() };
    let voice = s.guild(gid).map(|g| g.voice.clone()).unwrap_or_default();
    let unread = s.unread.clone();
    let muted_set = s.muted.clone();
    let hide_muted = s.hide_muted;
    let shut = s.shut.clone();
    let typing: Vec<u64> = s.typing.iter().filter(|(_, l)| !l.is_empty()).map(|(c, _)| *c).collect();
    let gicon = s.guild(gid).and_then(|g| g.icon.clone());
    let (speaking, me_id, self_talk) = (s.speaking.clone(), s.me, s.self_speaking);
    // DM partners' presence, from whichever server member list knows them
    let dm_status: std::collections::HashMap<u64, Status> = if dm {
      let names = s.names.0.read().ok();
      s.dm_users.iter().filter_map(|(c, u)| Some((*c, *names.as_ref()?.status.get(&u.to_string())?))).collect()
    } else {
      Default::default()
    };

    // Discord leaves 8 px between the header line and the first row
    let in_call_now = self.store.read(cx).in_vc.is_some();
    let mut list = div().id("chans").flex().flex_col().pt(px(if dm { 8. } else { 0. })).pr(px(8.)).pb(px(16. + PANEL_ROOM + if in_call_now { 96. } else { 0. })).flex_1().overflow_y_scroll();
    let mut cat_shut = false;
    for c in rows {
      let id = c.id;
      if c.kind == Kind::Category {
        cat_shut = shut.contains(&id);
        let store = self.store.clone();
        list = list.child(
          div().flex_none().pt(px(16.)).child(
            div()
              .id(("cat", id as usize))
              .h(px(24.))
              .flex()
              .items_center()
              .gap(px(4.))
              .pl(px(16.))
              .pr(px(8.))
              .cursor_pointer()
              .text_size(px(12.))
              .line_height(px(16.))
              .font_weight(FontWeight::SEMIBOLD)
              .text_color(t::channel())
              .hover(|st| st.text_color(t::strong()))
              .on_click(move |_, _, cx| store.update(cx, |s, cx| s.toggle_category(id, cx)))
              .on_mouse_down(MouseButton::Right, {
                let st = self.store.clone();
                move |ev, _, cx| {
                  let at = ev.position;
                  let items = channel_menu(&st, gid, id, at, cx);
                  st.update(cx, |s, cx| s.open_menu(at, items, cx));
                }
              })
              .child(c.name.clone())
              .child(caret(cat_shut)),
          ),
        );
        continue;
      }
      let on = cid == Some(id);
      let is_muted = muted_set.contains(&id);
      // muted: Discord dims the row and drops the unread mark (mentions still count)
      let u = unread.get(&id).copied().map(|mut u| { if is_muted && u.mentions == 0 { u.n = 0; } u }).unwrap_or_default();
      let members = voice.get(&id).cloned().unwrap_or_default();
      if cat_shut && !on && u.mentions == 0 && members.is_empty() {
        continue;
      }
      if hide_muted && is_muted && !on && u.mentions == 0 {
        continue;
      }
      // hover looks come from hover styles (no redraw), so rows draw as not-hovered here
      let hov = false;
      let bright = on || hov || u.n > 0 || c.kind == Kind::Dm;
      let name_col = if bright { t::strong() } else { t::channel() };
      let lead = if c.thread {
        div().into_any_element()
      } else if c.kind == Kind::Dm {
        let st = dm_status.get(&id).copied().unwrap_or(Status::Offline);
        div()
          .relative()
          .size(px(32.))
          .flex_none()
          .child(match c.icon.as_deref().and_then(|u| Images::shaped(cx, &http, u, 32., scale, Shape::Circle, viewer)) {
            Some(im) => img(im).size(px(32.)).into_any_element(),
            None => div().size(px(32.)).rounded_full().bg(t::raise()).into_any_element(),
          })
          .child(status_mark(st, 10., t::bg()).absolute().right(px(-3.)).bottom(px(-3.)))
          .into_any_element()
      } else {
        let live_vc = matches!(c.kind, Kind::Voice | Kind::Stage) && !members.is_empty();
        icon(channel_icon(&c), 20.).text_color(if live_vc { t::good() } else if on || hov { t::strong() } else if u.n > 0 { t::subtle() } else { t::channel() }).group_hover("chrow", |st| st.text_color(t::strong())).into_any_element()
      };
      let (store, store2) = (self.store.clone(), self.store.clone());
      let clickable = !matches!(c.kind, Kind::Voice | Kind::Stage | Kind::Forum);
      let voiceish = matches!(c.kind, Kind::Voice | Kind::Stage);
      let mut link = div()
        .id(("ch", id as usize))
        .relative()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(4.))
        .h(px(if c.kind == Kind::Dm { 42. } else { 32. }))
        .rounded(px(8.))
        .cursor_pointer()
        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
          if *h {
            this.hovered = Some(id);
            if clickable {
              store2.update(cx, |s, cx| {
                s.chat(id, cx);
              });
            }
          } else if this.hovered == Some(id) {
            this.hovered = None;
          }
          // no redraw: hover looks are GPUI hover styles below (redrawing the list per hover was the lag)
        }))
        .on_click(move |_, _, cx| {
          if clickable {
            store.update(cx, |s, cx| s.open_channel(id, cx))
          } else if voiceish {
            store.update(cx, |s, cx| s.join_voice(id, cx))
          }
        })
        .on_mouse_down(MouseButton::Right, {
          let st = self.store.clone();
          move |ev, _, cx| {
            let at = ev.position;
            let items = channel_menu(&st, gid, id, at, cx);
            st.update(cx, |s, cx| s.open_menu(at, items, cx));
          }
        })
        .child(lead)
        .group("chrow")
        .child(div().flex_1().min_w_0().truncate().text_size(px(if c.thread { 14. } else { 16. })).line_height(px(24.)).font_weight(FontWeight::MEDIUM).text_color(name_col).group_hover("chrow", |st| st.text_color(t::strong())).child(c.name.clone()));
      if on {
        link = link.bg(t::sel());
      } else {
        link = link.hover(|st| st.bg(t::hover()));
      }
      if typing.contains(&id) && !on {
        link = link.child(div().text_size(px(12.)).text_color(t::strong()).child("•••"));
      }
      if u.mentions > 0 {
        link = link.child(div().min_w(px(16.)).h(px(16.)).px(px(4.)).rounded_full().bg(t::badge()).text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(t::white()).flex().items_center().justify_center().child(u.mentions.to_string()));
      }
      if voiceish && !members.is_empty() && !on {
        if let Some(t0) = c.since {
          link = link.child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t::good()).child(call_time(t0)));
        }
      }
      if c.kind != Kind::Dm && !c.thread {
        let (si, sg, crow) = (self.store.clone(), self.store.clone(), c.clone());
        // invite + gear: always laid out, shown by the row's hover style (selected rows show them too)
        let show = |d: gpui::Stateful<gpui::Div>| if on { d } else { d.opacity(0.).group_hover("chrow", |st| st.opacity(1.)) };
        link = link
          .child(show(div().id(("cinv", id as usize))).tooltip(tip("Create Invite")).on_click(move |_, _, cx| { cx.stop_propagation(); si.update(cx, |s, cx| s.open_server_settings(gid, "invites", cx)) }).child(icon("invite", 16.).text_color(t::subtle())))
          .child(show(div().id(("cgear", id as usize))).tooltip(tip("Edit Channel")).on_click(move |_, _, cx| { cx.stop_propagation(); let m = edit_channel_modal(&sg, gid, &crow); sg.update(cx, |s, cx| s.open_modal(m, cx)) }).child(icon("gear", 16.).text_color(t::subtle())));
      }
      if is_muted && !on {
        link = link.opacity(0.4);
      }
      // wrapper: margin-left 8 (36 for threads), 1 px padding top/bottom; unread pill at its left edge
      let mut wrap = div().flex_none().relative().ml(px(if c.thread { 36. } else { 8. })).py(px(1.)).child(link);
      let target = if u.n > 0 && !on { 8. } else { 0. };
      let from = self.pills.insert(id, target).unwrap_or(target);
      wrap = wrap.child(div().absolute().left(px(if c.thread { -36. } else { -8. })).top_0().h(px(34.)).w(px(8.)).child(pill(("cpill", id as usize), from, target, 34.)));
      if c.thread {
        wrap = wrap.child(div().absolute().left(px(-12.)).top(px(-6.)).w(px(10.)).h(px(23.)).border_l_2().border_b_2().border_color(t::spine()).rounded_bl(px(8.)));
      }
      list = list.child(wrap);
      for vm in members {
        let talking = speaking.contains(&vm.id) || (vm.id == me_id && self_talk);
        let face = vm.avatar.as_deref().and_then(|u| Images::shaped(cx, &http, u, 24., scale, Shape::Circle, viewer));
        let mut marks = div().flex().items_center().gap(px(4.));
        if vm.stream {
          marks = marks.child(div().px(px(5.)).h(px(16.)).flex().items_center().rounded(px(8.)).bg(t::badge()).text_size(px(10.)).font_weight(FontWeight::BOLD).text_color(t::white()).child("LIVE"));
        }
        if vm.deaf {
          marks = marks.child(icon("headOff", 16.).text_color(t::channel()));
        } else if vm.mute {
          marks = marks.child(icon("micOff", 16.).text_color(t::channel()));
        }
        let (vid, st) = (vm.id, self.store.clone());
        list = list.child(
          div()
            .id(("vm", vid as usize))
            .flex_none()
            .ml(px(36.))
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .text_color(t::channel())
            .hover(|st| st.bg(t::hover()).text_color(t::strong()))
            .on_click(move |_, window, cx| {
              let at = window.mouse_position();
              st.update(cx, |s, cx| s.open_profile(vid, at, cx));
            })
            .on_mouse_down(MouseButton::Right, {
              let st = self.store.clone();
              move |ev, _, cx| {
                let at = ev.position;
                let items = user_menu(&st, vid, at, cx);
                st.update(cx, |s, cx| s.open_menu(at, items, cx));
                cx.stop_propagation();
              }
            })
            .child(
              div()
                .relative()
                .size(px(24.))
                .flex_none()
                .child(match face {
                  Some(f) => img(f).size(px(24.)).into_any_element(),
                  None => div().size(px(24.)).rounded_full().bg(t::raise()).into_any_element(),
                })
                // ring drawn around the picture, not inside its box, so the face never shifts
                .when(talking, |d| d.child(div().absolute().top(px(-3.)).left(px(-3.)).size(px(30.)).rounded_full().border_2().border_color(t::good()))),
            )
            .child(div().flex_1().min_w_0().truncate().text_size(px(14.)).font_weight(FontWeight::MEDIUM).when_text(talking).child(vm.name.clone()))
            .child(marks),
        );
      }
    }

    let face = gicon.as_deref().and_then(|u| Images::shaped(cx, &http, u, 20., scale, Shape::Round(6), viewer));
    let mut head = div().h(px(49.)).flex_none().flex().items_center().gap(px(2.)).pl(px(16.)).pr(px(8.)).border_b_1().border_color(t::line());
    if dm {
      // Discord's DM header is a search box, not a title
      if let Some(i) = &self.dm_search {
        head = div().h(px(49.)).flex_none().flex().items_center().px(px(10.)).border_b_1().border_color(t::line()).child(
          div().w_full().h(px(28.)).px(px(8.)).flex().items_center().rounded(px(8.)).bg(t::raise()).text_size(px(14.)).text_color(t::text()).child(Input::new(i).appearance(false)),
        );
      }
    }
    let gid_now = self.store.read(cx).gid;
    let (hs, hs2) = (self.store.clone(), self.store.clone());
    let mut button = div().id("ghead").h(px(32.)).px(px(8.)).ml(px(-8.)).flex().items_center().gap(px(8.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(t::hover())).font_weight(FontWeight::MEDIUM).text_color(t::strong()).min_w_0();
    if let Some(f) = face {
      button = button.child(img(f).size(px(20.)));
    }
    button = button.child(div().min_w_0().truncate().child(title));
    if !dm {
      button = button.child(icon("caret", 16.).text_color(t::strong())).on_mouse_down(MouseButton::Left, move |ev, _, cx| {
        let items = server_menu(&hs, gid_now, cx);
        // Discord: always the same spot, just under the server name, whatever you click
        let _ = ev;
        let at = gpui::point(px(72. + 8.), px(32. + 49. - 4.));
        hs.update(cx, |s, cx| s.open_menu(at, items, cx));
        cx.stop_propagation();
      });
    }
    if !dm {
      head = head.child(button).child(div().flex_1());
    }
    if !dm {
      head = head.child(
        div()
          .id("ginv")
          .size(px(32.))
          .rounded(px(8.))
          .flex()
          .items_center()
          .justify_center()
          .cursor_pointer()
          .hover(|s| s.bg(t::hover()))
          .tooltip(tip("Invite People"))
          .on_click(move |_, _, cx| hs2.update(cx, |s, cx| s.open_server_settings(gid_now, "invites", cx)))
          .child(icon("invite", 18.).text_color(t::subtle())),
      );
    }
    // Discord's new layout: the channel list is a panel with a rounded top-left corner
    div()
      .font(ui_font())
      .flex()
      .flex_col()
      .w(px(SIDE_W()))
      .h_full()
      .flex_none()
      .border_t_1()
      .border_l_1()
      .border_color(t::line())
      .rounded_tl(px(12.))
      .child(head)
      .child(list)
  }
}

// ---------------------------------------------------------------------------- user panel

pub struct UserPanel {
  store: Entity<Store>,
  _sub: Subscription,
}

impl UserPanel {
  pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
    let _sub = cx.subscribe(&store, |_, _, ev, cx| {
      if matches!(ev, StoreEvent::Guilds | StoreEvent::Voice) {
        cx.notify();
      }
    });
    UserPanel { store, _sub }
  }
}

impl Render for UserPanel {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let s = self.store.read(cx);
    let http = s.http.clone();
    let (me_avatar, me_name, online) = (s.me_avatar.clone(), s.me_name.clone(), s.online);
    let (me_status, me_line) = s.presence.clone();
    let (muted, deaf) = (s.vsettings.muted, s.vsettings.deaf);
    let (noise_on, sharing) = (s.vsettings.noise, s.sharing.is_some());
    let in_vc = s.in_vc.and_then(|c| s.channel(c).map(|ch| (c, ch.name.clone(), s.guild(s.guild_of(c)).map(|g| g.name.clone()).unwrap_or_default())));
    let (vc_up, vc_since) = (s.vc_up, s.vc_since);
    let me_face = me_avatar.as_deref().and_then(|u| Images::shaped(cx, &http, u, 32., scale, Shape::Circle, viewer));
    let sub: SharedString = if !online {
      "Reconnecting".into()
    } else {
      me_line.unwrap_or_else(|| match me_status {
        Status::Online => "Online".into(),
        Status::Idle => "Idle".into(),
        Status::Dnd => "Do Not Disturb".into(),
        Status::Offline => "Invisible".into(),
      })
    };
    let btn = |id: &'static str, name: &str, on: bool| {
      div().id(id).size(px(32.)).rounded(px(8.)).flex().items_center().justify_center().cursor_pointer().hover(|st| st.bg(t::active())).child(icon(name, 20.).text_color(if on { t::bad() } else { t::subtle() }))
    };
    let (sm, sd, sl) = (self.store.clone(), self.store.clone(), self.store.clone());
    let so = self.store.clone();
    let voice_bar = in_vc.map(|(vcid, chan, guild)| {
      // Discord's voice panel: status icon box, "Voice Connected", channel / server, timer; then a row of four
      let (state, col) = if vc_up { ("Voice Connected", t::good()) } else { ("RTC Connecting", t::idle()) };
      let timer = vc_since.map(|t0| {
        let e = t0.elapsed().as_secs();
        format!("{:02}:{:02}:{:02}", e / 3600, e / 60 % 60, e % 60).trim_start_matches("00:").to_string()
      });
      let sq = |id: &'static str| div().id(id).size(px(32.)).flex_none().rounded(px(8.)).flex().items_center().justify_center().cursor_pointer().hover(|st| st.bg(t::active()));
      let wide = |id: &'static str| div().id(id).flex_1().h(px(32.)).rounded(px(8.)).flex().items_center().justify_center().bg(t::raise()).cursor_pointer().hover(|st| st.bg(t::active()));
      let (sn, ssh) = (self.store.clone(), self.store.clone());
      div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .px(px(8.))
        .pb(px(8.))
        .mb(px(4.))
        .border_b_1()
        .border_color(t::line())
        .child(
          div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().size(px(32.)).flex_none().rounded(px(8.)).bg(t::raise()).flex().items_center().justify_center().child(icon(if vc_up { "discord/ConnectionFineIcon" } else { "discord/ConnectionUnknownIcon" }, 20.).text_color(col)))
            .child(
              div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(col).child(state))
                .child(
                  div()
                    .id("vchan")
                    .truncate()
                    .cursor_pointer()
                    .hover(|st| st.underline())
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(t::subtle())
                    .on_click(move |_, _, cx| so.update(cx, |s, cx| s.join_voice(vcid, cx)))
                    .child(format!("{chan} / {guild}")),
                )
                .children(timer.map(|t| div().text_size(px(12.)).line_height(px(16.)).text_color(t::subtle()).child(t))),
            )
            .child(
              sq("vnoise")
                .tooltip(tip(if noise_on { "Noise Suppression: on" } else { "Noise Suppression: off" }))
                .on_click(move |_, _, cx| sn.update(cx, |s, cx| { let mut v = s.vsettings.clone(); v.noise = !v.noise; s.set_voice_settings(v, cx); }))
                .child(icon(if noise_on { "discord/WaveformIcon" } else { "discord/WaveformSlashIcon" }, 20.).text_color(t::subtle())),
            )
            .child(sq("vleave").tooltip(tip("Disconnect")).on_click(move |_, _, cx| sl.update(cx, |s, cx| s.leave_voice(cx))).child(icon("leave", 20.).text_color(t::strong()))),
        )
        .child(
          div()
            .flex()
            .gap(px(8.))
            .child(
              wide("vshare")
                .when(sharing, |d| d.bg(t::accent()))
                .tooltip(tip(if sharing { "Stop sharing audio" } else { "Share an app's audio" }))
                .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                  let at = ev.position;
                  ssh.update(cx, |s, cx| s.share_menu(at, cx));
                  cx.stop_propagation();
                })
                .child(icon("discord/ScreenArrowIcon", 20.).text_color(t::strong())),
            )
            .child({
              let st = self.store.clone();
              wide("vsb").tooltip(tip("Soundboard")).on_mouse_down(MouseButton::Left, move |ev, _, cx| {
                // open above the panel, like Discord's
                let at = gpui::point(ev.position.x - px(60.), ev.position.y - px(470.));
                st.update(cx, |s, cx| s.open_soundboard(at, cx));
                cx.stop_propagation();
              })
              .child(icon("discord/SoundboardIcon", 20.).text_color(t::strong()))
            }),
        )
    });
    let account = div()
      .font(ui_font())
      .h(px(56.))
      .flex()
      .items_center()
      .gap(px(8.))
      .px(px(8.))
      .rounded(px(8.))
      .bg(t::bg())
      
      .outline(t::line_faint())
      .child(
        div()
          .id("me")
          .flex_1()
          .min_w_0()
          .flex()
          .items_center()
          .gap(px(8.))
          .px(px(4.))
          .py(px(5.))
          .rounded(px(4.))
          .cursor_pointer()
          .hover(|st| st.bg(t::active()))
          .child(
            div()
              .relative()
              .size(px(32.))
              .flex_none()
              .child(match me_face {
                Some(f) => img(f).size(px(32.)).into_any_element(),
                None => div().size(px(32.)).rounded_full().bg(t::raise()).into_any_element(),
              })
              .child(status_mark(if online { me_status } else { Status::Offline }, 10., t::bg()).absolute().right(px(-3.)).bottom(px(-3.))),
          )
          .child(
            div()
              .flex_1()
              .min_w_0()
              .flex()
              .flex_col()
              .child(div().truncate().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(me_name))
              .child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(t::subtle()).child(sub)),
          ),
      )
      .child(
        div()
          .flex()
          .items_center()
          .gap(px(8.))
          .child(btn("umic", if muted { "micOff" } else { "mic" }, muted).on_click(move |_, _, cx| sm.update(cx, |s, cx| s.toggle_mute(cx))))
          .child(btn("uhead", if deaf { "headOff" } else { "head" }, deaf).on_click(move |_, _, cx| sd.update(cx, |s, cx| s.toggle_deaf(cx))))
          .child(btn("ugear", "gear", false).tooltip(tip("User Settings")).on_click({
            let st = self.store.clone();
            move |_, _, cx| st.update(cx, |s, cx| s.open_user_settings("my-account", cx))
          })),
      );
    // occlude: clicks on the panel must not reach the channel row underneath it
    div().occlude().flex().flex_col().pt(px(if voice_bar.is_some() { 8. } else { 0. })).rounded(px(8.)).bg(t::bg()).outline(t::line_faint()).children(voice_bar).child(account)
  }
}

// ---------------------------------------------------------------------------- members

pub struct Members {
  store: Entity<Store>,
  _sub: Subscription,
}

impl Members {
  pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
    let _sub = cx.subscribe(&store, |_, store, ev, cx| {
      let gid = store.read(cx).gid;
      match ev {
        StoreEvent::Members(g) if *g == gid => cx.notify(),
        StoreEvent::Selected => cx.notify(),
        _ => {}
      }
    });
    Members { store, _sub }
  }
}

impl Render for Members {
  fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let s = self.store.read(cx);
    let items: Arc<Vec<MemberItem>> = s.channel_members();
    let http = s.http.clone();
    let store = self.store.clone();
    let n = items.len();
    div().font(ui_font()).w(px(MEMBERS_W())).h_full().flex_none().border_l_1().border_t_1().border_color(t::line()).child(
      uniform_list(
        "members",
        n,
        cx.processor(move |_this, range: std::ops::Range<usize>, window, cx| {
          let scale = window.scale_factor();
          let viewer = cx.entity_id();
          range
            .map(|i| match &items[i] {
              MemberItem::Header(h) => div()
                .h(px(44.))
                .flex()
                .items_end()
                .pt(px(20.))
                .pr(px(4.))
                .pb(px(4.))
                .pl(px(16.))
                .text_size(px(12.))
                .line_height(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t::channel())
                .child(h.clone())
                .into_any_element(),
              MemberItem::Member(m) => {
                let av = m.avatar.as_deref().and_then(|u| Images::shaped(cx, &http, u, 32., scale, Shape::Circle, viewer));
                let off = m.status == Status::Offline;
                let mut nrow = div().flex().items_center().gap(px(4.)).min_w_0().child(div().min_w_0().truncate().text_size(px(16.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(m.color.unwrap_or(t::channel())).child(m.name.clone()));
                if let Some((tag, badge)) = &m.clan {
                  let b = badge.as_deref().and_then(|u| Images::get(cx, &http, u, 12., 12., scale, false, viewer));
                  nrow = nrow.child(
                    div()
                      .flex_none()
                      .flex()
                      .items_center()
                      .gap(px(2.))
                      .h(px(16.))
                      .px(px(4.))
                      .my(px(1.))
                      .rounded(px(4.))
                      .bg(t::line_strong())
                      .text_size(px(12.))
                      .line_height(px(16.))
                      .font_weight(FontWeight::SEMIBOLD)
                      .text_color(t::strong())
                      .children(b.map(|b| img(b).size(px(12.))))
                      .child(tag.clone()),
                  );
                }
                for (k, p) in m.platforms.iter().enumerate() {
                  let label = match *p {
                    "web" => "Web",
                    "mobile" => "Mobile",
                    _ => "Desktop",
                  };
                  nrow = nrow.child(div().id(("mplat", i * 8 + k)).tooltip(tip_owned(label.into())).child(icon(p, 14.).text_color(status_color(m.status))));
                }
                let mut who = div().flex_1().min_w_0().overflow_hidden().flex().flex_col().child(nrow);
                if let Some(sub) = &m.sub {
                  let one: SharedString = sub.lines().next().unwrap_or("").to_string().into();
                  who = who.child(div().mt(px(-2.)).truncate().whitespace_nowrap().text_size(px(12.)).line_height(px(16.)).text_color(t::channel()).child(one));
                }
                let (uid, st) = (m.id, store.clone());
                div()
                  .id(("mem", i))
                  .h(px(44.))
                  .ml(px(8.))
                  .mr(px(8.))
                  .py(px(1.))
                  .child(
                    div()
                      .id(("memrow", i))
                      .h(px(42.))
                      .px(px(8.))
                      .flex()
                      .items_center()
                      .rounded(px(8.))
                      .cursor_pointer()
                      // Discord: offline people sit at 30 % and come up to full on hover
                      .opacity(if off { 0.3 } else { 1. })
                      .hover(|st| st.bg(t::hover()).opacity(1.))
                      .child(
                        div()
                          .relative()
                          .size(px(32.))
                          .mr(px(12.))
                          .flex_none()
                          .child(match av {
                            Some(a) => img(a).size(px(32.)).into_any_element(),
                            None => div().size(px(32.)).rounded_full().bg(t::raise()).into_any_element(),
                          })
                          .child(status_mark(m.status, 10., t::bg()).absolute().right(px(-3.)).bottom(px(-3.))),
                      )
                      .child(who),
                  )
                  .on_mouse_down(MouseButton::Right, {
                    let st = st.clone();
                    move |ev, _, cx| {
                      let items = user_menu(&st, uid, ev.position, cx);
                      let at = ev.position;
                      st.update(cx, |s, cx| s.open_menu(at, items, cx));
                    }
                  })
                  .on_click(move |_, window, cx| {
                    let at = window.mouse_position();
                    st.update(cx, |s, cx| s.open_profile(uid, at, cx));
                  })
                  .into_any_element()
              }
            })
            .collect::<Vec<AnyElement>>()
        }),
      )
      .pb(px(10.))
      .size_full(),
    )
  }
}

// ---------------------------------------------------------------------------- composer

/// The suggestion card: only as wide as its rows, joined to the top of the message bar.
fn ac_card(rows: gpui::Stateful<gpui::Div>) -> gpui::Div {
  div().absolute().left(px(8.)).bottom_full().max_w(px(560.)).min_w(px(240.)).p(px(4.)).rounded_t(px(8.)).bg(t::composer()).border_b_1().border_color(t::line_faint()).child(rows)
}

pub struct Composer {
  store: Entity<Store>,
  input: Entity<InputState>,
  last_typing: std::time::Instant,
  /// @-autocomplete: candidates, highlighted row, and where the "@…" token starts in the text.
  ac: Vec<(u64, String, String, Option<String>)>,
  ac_sel: usize,
  ac_at: usize,
  /// keeps the highlighted suggestion in view as Tab / arrows move
  ac_scroll: gpui::ScrollHandle,
  /// '@' (people, roles) or '#' (channels): what the open list inserts.
  ac_prefix: char,
  /// `:emo` suggestions: (what to insert, `:name:`, custom emoji image).
  ac_emoji: Vec<(String, String, Option<String>)>,
  /// Files waiting to go with the next message: name, bytes, preview for images.
  files: Vec<(String, Arc<Vec<u8>>, Option<Arc<gpui::RenderImage>>)>,
  _subs: Vec<Subscription>,
}

impl Composer {
  pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Message"));
    let mut subs = vec![];
    subs.push(cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, window, cx| match ev {
      InputEvent::PressEnter { shift: false, .. } => {
        if !this.ac.is_empty() || !this.ac_emoji.is_empty() {
          this.pick_ac(this.ac_sel, window, cx);
          return;
        }
        let text = input.read(cx).value().trim().to_string();
        if text.is_empty() && this.files.is_empty() {
          return;
        }
        let text = this.store.read(cx).resolve_mentions(&text);
        let files: Vec<(String, Arc<Vec<u8>>)> = this.files.drain(..).map(|f| (f.0, f.1)).collect();
        let compose = this.store.read(cx).compose.clone();
        if let Some(chat) = this.store.read(cx).current_chat() {
          match compose {
            Some(Compose::Edit { id, .. }) => chat.update(cx, |c, cx| c.edit(id, text, cx)),
            Some(Compose::Reply { id, .. }) => chat.update(cx, |c, cx| c.send(text, Some(id), files, cx)),
            None => chat.update(cx, |c, cx| c.send(text, None, files, cx)),
          }
          input.update(cx, |i, cx| i.clean(window, cx));
          this.store.update(cx, |s, cx| s.set_compose(None, cx));
        }
      }
      InputEvent::Change => {
        this.update_ac(cx);
        if this.last_typing.elapsed() > Duration::from_secs(8) && !input.read(cx).value().is_empty() {
          this.last_typing = std::time::Instant::now();
          let s = this.store.read(cx);
          if let Some(cid) = s.cid {
            s.api.act(reqwest::Method::POST, format!("/channels/{cid}/typing"), None, s.errors.clone());
          }
        }
      }
      _ => {}
    }));
    subs.push(cx.subscribe_in(&store, window, |this, store, ev, window, cx| {
      if let StoreEvent::Insert(text) = ev {
        let text = text.clone();
        this.input.update(cx, |i, cx| {
          let v = format!("{}{text}", i.value());
          i.set_value(v, window, cx);
          i.focus(window, cx);
        });
      }
      if matches!(ev, StoreEvent::Compose) {
        if let Some(Compose::Edit { text, .. }) = store.read(cx).compose.clone() {
          this.input.update(cx, |i, cx| {
            i.set_value(text, window, cx);
            i.focus(window, cx);
          });
        } else {
          this.input.update(cx, |i, cx| i.focus(window, cx));
        }
        cx.notify();
      }
      if matches!(ev, StoreEvent::Selected) {
        let s = store.read(cx);
        let name = s.cid.and_then(|c| s.channel(c)).map(|c| if c.kind == Kind::Dm { format!("Message @{}", c.name) } else { format!("Message #{}", c.name) }).unwrap_or_default();
        this.input.update(cx, |i, cx| {
          i.set_placeholder(name, window, cx);
          i.focus(window, cx);
        });
      }
    }));
    Composer { store, input, last_typing: std::time::Instant::now() - Duration::from_secs(60), ac: vec![], ac_sel: 0, ac_at: 0, ac_scroll: gpui::ScrollHandle::new(), ac_prefix: '@', ac_emoji: vec![], files: vec![], _subs: subs }
  }

  /// Add files to the next message (picker, drop). Discord's limit: 10 files.
  pub fn add_paths(&mut self, paths: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
    let scale = window.scale_factor();
    let job = crate::api::rt().spawn(async move {
      let mut out = vec![];
      for p in paths.into_iter().take(10) {
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        match tokio::fs::read(&p).await {
          Ok(b) if b.len() > 10 << 20 => out.push(Err(format!("{name} is over 10 MB"))),
          Ok(b) => {
            let b = Arc::new(b);
            let b2 = b.clone();
            let th = tokio::task::spawn_blocking(move || crate::images::thumb(&b2, 200., 200., scale).map(Arc::new)).await.ok().flatten();
            out.push(Ok((name, b, th)));
          }
          Err(e) => out.push(Err(format!("{name}: {e}"))),
        }
      }
      out
    });
    cx.spawn(async move |this, cx| {
      let got = job.await.unwrap_or_default();
      this.update(cx, |c, cx| {
        for f in got {
          match f {
            Ok(f) if c.files.len() < 10 => c.files.push(f),
            Ok(_) => {}
            Err(e) => c.store.update(cx, |s, cx| s.notice(e, cx)),
          }
        }
        cx.notify();
      })
      .ok();
    })
    .detach();
  }

  fn add_image(&mut self, bytes: Vec<u8>, ext: &str, window: &mut Window, cx: &mut Context<Self>) {
    let th = crate::images::thumb(&bytes, 200., 200., window.scale_factor()).map(Arc::new);
    if self.files.len() < 10 {
      self.files.push((format!("image.{ext}"), Arc::new(bytes), th));
    }
    cx.notify();
  }

  pub fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Upload".into()) });
    cx.spawn_in(window, async move |this, cx| {
      if let Ok(Ok(Some(paths))) = rx.await {
        this.update_in(cx, |c, window, cx| c.add_paths(paths, window, cx)).ok();
      }
    })
    .detach();
  }

  /// Recompute @-suggestions from the word being typed (the text after the last space).
  fn update_ac(&mut self, cx: &mut Context<Self>) {
    let text = self.input.read(cx).value().to_string();
    let start = text.rfind(char::is_whitespace).map(|i| i + text[i..].chars().next().map_or(1, |c| c.len_utf8())).unwrap_or(0);
    let tok = &text[start..];
    let was = !self.ac.is_empty() || !self.ac_emoji.is_empty();
    self.ac.clear();
    self.ac_emoji.clear();
    // Discord: ":" + two letters lists matching emoji
    if let Some(q) = tok.strip_prefix(':').filter(|q| q.len() >= 2 && !q.contains(':')) {
      let q = q.to_lowercase();
      let s = self.store.read(cx);
      let mut hits: Vec<(u8, (String, String, Option<String>))> = vec![];
      let mut gs: Vec<_> = s.guilds.iter().collect();
      gs.sort_by_key(|g| g.id != s.gid);
      for g in gs {
        for (id, name, anim) in g.emojis.iter() {
          let n = name.to_lowercase();
          if n.contains(&q) {
            let url = format!("https://cdn.discordapp.com/emojis/{id}.{}?size=48", if *anim { "gif" } else { "webp" });
            hits.push((if n.starts_with(&q) { 1 } else { 3 }, (format!(":{name}:"), format!(":{name}:"), Some(url))));
          }
        }
      }
      for e in emojis::iter().filter(|e| e.skin_tone().is_none_or(|t| t == emojis::SkinTone::Default)) {
        for code in e.shortcodes() {
          if code.contains(&q) {
            hits.push((if code == q { 0 } else if code.starts_with(&q) { 1 } else { 2 }, (e.as_str().to_string(), format!(":{code}:"), None)));
            break;
          }
        }
      }
      hits.sort_by_key(|h| h.0);
      self.ac_emoji = hits.into_iter().map(|h| h.1).take(40).collect();
      self.ac_at = start;
      self.ac_sel = 0;
    }
    if let Some(q) = tok.strip_prefix('#').filter(|_| self.store.read(cx).gid != DMS) {
      // Discord's #channel suggestions: this server's channels (not categories)
      let q = q.to_lowercase();
      let s = self.store.read(cx);
      let mut hits: Vec<(u8, (u64, String, String, Option<String>))> = vec![];
      if let Some(g) = s.guild(s.gid) {
        for c in g.channels.iter().filter(|c| c.kind != Kind::Category) {
          let n = c.name.to_lowercase();
          let rank = if n.starts_with(&q) { 0 } else if n.contains(&q) { 1 } else { continue };
          let cat = c.parent.and_then(|p| g.channels.iter().find(|x| x.id == p)).map(|x| x.name.to_string()).unwrap_or_default();
          hits.push((rank, (c.id, c.name.to_string(), cat, None)));
        }
      }
      hits.sort_by_key(|h| h.0);
      self.ac = hits.into_iter().map(|h| h.1).take(60).collect();
      self.ac_prefix = '#';
      self.ac_at = start;
      self.ac_sel = 0;
    } else if let Some(q) = tok.strip_prefix('@') {
      self.ac_prefix = '@';
      let q = q.to_lowercase();
      let mut c: Vec<(u8, (u64, String, String, Option<String>))> = self
        .store
        .read(cx)
        .mentionables()
        .into_iter()
        .filter_map(|m| {
          let (n, u) = (m.1.to_lowercase(), m.2.to_lowercase());
          let rank = if n.starts_with(&q) || u.starts_with(&q) { 0 } else if n.contains(&q) || u.contains(&q) { 1 } else { return None };
          Some((rank, m))
        })
        .collect();
      c.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1 .1.to_lowercase().cmp(&b.1 .1.to_lowercase())));
      // Discord also offers @everyone, @here and roles
      let s = self.store.read(cx);
      let mut extra: Vec<(u64, String, String, Option<String>)> = vec![];
      if s.gid != DMS {
        for (name, what) in [("everyone", "Notify everyone who has permission to view this channel."), ("here", "Notify everyone online who has permission to view this channel.")] {
          if name.starts_with(&q) {
            extra.push((0, name.to_string(), what.to_string(), None));
          }
        }
        for (id, name, _) in s.mention_roles() {
          if name.to_lowercase().contains(&q) {
            extra.push((id, name, "Role".to_string(), None));
          }
        }
      }
      let people = c.into_iter().map(|x| x.1).take(100);
      self.ac = people.chain(extra).collect();
      self.ac_at = start;
      self.ac_sel = 0;
    }
    if was || !self.ac.is_empty() || !self.ac_emoji.is_empty() {
      cx.notify();
    }
  }

  fn pick_emoji(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
    let Some((ins, _, _)) = self.ac_emoji.get(i).cloned() else { return };
    let text = self.input.read(cx).value().to_string();
    let v = format!("{}{ins} ", &text[..self.ac_at.min(text.len())]);
    self.ac_emoji.clear();
    self.input.update(cx, |inp, cx| {
      inp.set_value(v, window, cx);
      inp.focus(window, cx);
    });
    cx.notify();
  }

  /// Whichever suggestion list is open: pick its highlighted row.
  fn pick_ac(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
    if !self.ac_emoji.is_empty() {
      self.pick_emoji(i, window, cx)
    } else {
      self.pick_mention(i, window, cx)
    }
  }

  fn pick_mention(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
    let Some((_, name, _, _)) = self.ac.get(i).cloned() else { return };
    let text = self.input.read(cx).value().to_string();
    let v = format!("{}{}{name} ", &text[..self.ac_at.min(text.len())], self.ac_prefix);
    self.ac.clear();
    self.input.update(cx, |inp, cx| {
      inp.set_value(v, window, cx);
      inp.focus(window, cx);
    });
    self.ac.clear();
    cx.notify();
  }
}

impl Render for Composer {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    // narrow (beside a call, or a small window): Discord drops buttons so the text box keeps its room
    let main_w = {
      let s = self.store.read(cx);
      let vw = f32::from(window.viewport_size().width);
      let members = if s.gid != DMS && s.show_members { MEMBERS_W() } else { 0. };
      vw - 72. - SIDE_W() - members
    };
    let narrow = { let s = self.store.read(cx); s.cid.and_then(|c| s.channel(c)).is_some_and(|c| matches!(c.kind, Kind::Voice | Kind::Stage)) } || main_w < 640.;
    let mid = !narrow && main_w < 860.;
    let bar = self.store.read(cx).compose.clone().map(|c| {
      let label: SharedString = match c {
        Compose::Reply { name, .. } => format!("Replying to {name}").into(),
        Compose::Edit { .. } => "Editing message".into(),
      };
      let store = self.store.clone();
      div()
        .flex()
        .items_center()
        .px(px(16.))
        .h(px(34.))
        .rounded_t(px(8.))
        .bg(t::menu())
        
        .outline(t::line())
        .text_size(px(14.))
        .text_color(t::subtle())
        .child(div().flex_1().child(label))
        .child(div().id("cancel-compose").cursor_pointer().on_click(move |_, _, cx| store.update(cx, |s, cx| s.set_compose(None, cx))).child(icon("x", 16.).text_color(t::subtle())))
    });
    let btn = |id: &'static str, name: &str| div().id(id).size(px(32.)).rounded(px(8.)).flex().items_center().justify_center().cursor_pointer().hover(|s| s.bg(t::line_strong())).child(icon(name, 20.).text_color(t::subtle()));
    // Discord's autocomplete: a card above the composer, "MEMBERS" header, 40 px rows
    let emoji_popup = (!self.ac_emoji.is_empty()).then(|| {
      let (scale, viewer) = (window.scale_factor(), cx.entity_id());
      let http = self.store.read(cx).http.clone();
      let q = self.ac_emoji.first().map(|_| ()).map(|_| "").unwrap_or("");
      let _ = q;
      let mut card = div().id("acm-list").flex().flex_col().gap(px(1.)).max_h(px(8. * 33.)).overflow_y_scroll().track_scroll(&self.ac_scroll);
      for (i, (ins, label, url)) in self.ac_emoji.clone().into_iter().enumerate() {
        let face = match &url {
          Some(u) => Images::get_ex(cx, &http, u, 20., 20., scale, false, false, viewer).map(|f| img(f).size(px(20.)).into_any_element()).unwrap_or_else(|| div().size(px(20.)).into_any_element()),
          None => div().text_size(px(20.)).font_family("Apple Color Emoji").child(ins.clone()).into_any_element(),
        };
        card = card.child(
          div()
            .id(("acm", i))
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(i == self.ac_sel, |d| d.bg(t::hover()))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
              this.pick_emoji(i, window, cx);
              cx.stop_propagation();
            }))
            .child(div().w(px(24.)).flex_none().flex().justify_center().child(face))
            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(label)),
        );
      }
      ac_card(card)
    });
    let popup = (!self.ac.is_empty()).then(|| {
      let (scale, viewer) = (window.scale_factor(), cx.entity_id());
      let http = self.store.read(cx).http.clone();
      // grows out of the message bar: same fill, joined edge, compact rows
      let mut card = div().id("acm-list").flex().flex_col().gap(px(1.)).max_h(px(8. * 33.)).overflow_y_scroll().track_scroll(&self.ac_scroll);
      for (i, (_, name, user, av)) in self.ac.clone().into_iter().enumerate() {
        let face = av.as_deref().and_then(|u| Images::shaped(cx, &http, u, 20., scale, Shape::Circle, viewer));
        card = card.child(
          div()
            .id(("ac", i))
            .h(px(32.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(i == self.ac_sel, |d| d.bg(t::hover()))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
              this.pick_mention(i, window, cx);
              cx.stop_propagation();
            }))
            .child(match face {
              Some(f) => img(f).size(px(20.)).into_any_element(),
              None => div().size(px(20.)).rounded_full().bg(t::raise()).flex().items_center().justify_center().child(icon(if self.ac_prefix == '#' { "hash" } else { "discord/AtIcon" }, 12.).text_color(t::subtle())).into_any_element(),
            })
            .child(div().flex_none().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(name))
            .child(div().flex_1().min_w(px(16.)))
            .child(div().min_w_0().max_w(px(300.)).truncate().text_size(px(12.)).text_color(t::muted()).child(user)),
        );
      }
      ac_card(card)
    });
    div()
      .font(ui_font())
      .relative()
      .px(px(8.))
      .pb(px(8.))
      // Ctrl+C with chat text selected copies that, not the (empty) input selection
      .capture_action(cx.listener(|_, _: &gpui_component::input::Copy, window, cx| {
        if gpui_base::TextSelection::has_selection(window, cx) {
          let text = gpui_base::TextSelection::selected_text(window, cx).trim().to_string();
          if !text.is_empty() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            cx.stop_propagation();
          }
        }
      }))
      // Ctrl+V with a picture on the clipboard attaches it; text pastes go on to the input
      .capture_action(cx.listener(|this, _: &gpui_component::input::Paste, window, cx| {
        if let Some(item) = cx.read_from_clipboard() {
          for e in item.entries() {
            if let gpui::ClipboardEntry::Image(im) = e {
              let ext = format!("{:?}", im.format).to_lowercase();
              this.add_image(im.bytes.clone(), &ext, window, cx);
              cx.stop_propagation();
              return;
            }
          }
        }
      }))
      .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
        if this.ac.is_empty() && this.ac_emoji.is_empty() {
          return;
        }
        let n = this.ac.len().max(this.ac_emoji.len());
        match ev.keystroke.key.as_str() {
          "up" => this.ac_sel = (this.ac_sel + n - 1) % n,
          "down" => this.ac_sel = (this.ac_sel + 1) % n,
          // Tab / Shift+Tab move through the list; Enter picks
          "tab" if ev.keystroke.modifiers.shift => this.ac_sel = (this.ac_sel + n - 1) % n,
          "tab" => this.ac_sel = (this.ac_sel + 1) % n,
          "escape" => {
            this.ac.clear();
            this.ac_emoji.clear();
          }
          _ => return,
        }
        this.ac_scroll.scroll_to_item(this.ac_sel);
        cx.stop_propagation();
        cx.notify();
      }))
      .children(popup)
      .children(emoji_popup)
      .children(bar)
      .children((!self.files.is_empty()).then(|| {
        // Discord's upload tray: 216 px cards in a row above the text, name under the preview, trash on hover
        let mut tray = div().id("tray").flex().gap(px(24.)).p(px(16.)).pb(px(8.)).rounded_t(px(8.)).bg(t::composer()).overflow_x_scroll();
        for (i, (name, _, th)) in self.files.iter().enumerate() {
          tray = tray.child(
            div()
              .relative()
              .flex_none()
              .w(px(216.))
              .h(px(216.))
              .p(px(8.))
              .flex()
              .flex_col()
              .gap(px(8.))
              .rounded(px(8.))
              .bg(t::card())
              .child(div().flex_1().min_h_0().flex().items_center().justify_center().child(match th {
                Some(im) => gpui::StyledImage::object_fit(img(im.clone()).size(px(200.)), gpui::ObjectFit::Cover).into_any_element(),
                None => icon("file", 64.).text_color(t::subtle()).into_any_element(),
              }))
              .child(div().truncate().text_size(px(14.)).text_color(t::text()).child(name.clone()))
              .child(
                div()
                  .id(("frm", i))
                  .absolute()
                  .top(px(-12.))
                  .right(px(-12.))
                  .size(px(32.))
                  .rounded(px(8.))
                  .flex()
                  .items_center()
                  .justify_center()
                  .cursor_pointer()
                  .bg(t::menu())
                  .shadow_sm()
                  .hover(|s| s.bg(t::active()))
                  .tooltip(tip("Remove Attachment"))
                  .on_click(cx.listener(move |this, _, _, cx| {
                    if i < this.files.len() {
                      this.files.remove(i);
                    }
                    cx.notify();
                  }))
                  .child(icon("trash", 20.).text_color(t::bad())),
              ),
          );
        }
        tray
      }))
      .child(
      div()
        .flex()
        .items_center()
        .h(px(56.))
        .when(self.files.is_empty() && self.ac.is_empty() && self.ac_emoji.is_empty(), |d| d.rounded(px(8.)))
        .when(!self.files.is_empty() || !self.ac.is_empty() || !self.ac_emoji.is_empty(), |d| d.rounded_b(px(8.)))
        .bg(t::composer())
        
        .outline(t::line_faint())
        .pl(px(15.))
        .child(div().ml(px(-6.)).mr(px(10.)).child(btn("cplus", "plus").on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx)))))
        .child(div().flex_1().min_w(px(120.)).font_family(crate::theme::FONT).text_size(px(16.)).line_height(px(22.)).text_color(t::text()).child(Input::new(&self.input).appearance(false)))
        .child(if narrow { div().flex().items_center().gap(px(8.)).mr(px(6.)).child(btn("cemoji", "smile").on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| { let at = gpui::point(ev.position.x - px(498.), ev.position.y - px(452.)); this.store.update(cx, |s, cx| s.open_picker(at, crate::store::PickFor::Composer, cx)); cx.stop_propagation(); }))) } else if mid { div().flex().items_center().gap(px(8.)).mr(px(6.)).child(btn("cgif", "gif").on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| { let at = gpui::point(ev.position.x - px(498.), ev.position.y - px(452.)); this.store.update(cx, |s, cx| s.open_picker_on(at, crate::store::PickFor::Composer, 0, cx)); cx.stop_propagation(); }))).child(btn("cstick", "sticker").on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| { let at = gpui::point(ev.position.x - px(498.), ev.position.y - px(452.)); this.store.update(cx, |s, cx| s.open_picker_on(at, crate::store::PickFor::Composer, 1, cx)); cx.stop_propagation(); }))).child(btn("cemoji", "smile").on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| { let at = gpui::point(ev.position.x - px(498.), ev.position.y - px(452.)); this.store.update(cx, |s, cx| s.open_picker(at, crate::store::PickFor::Composer, cx)); cx.stop_propagation(); }))) } else { div().flex().items_center().gap(px(8.)).mr(px(6.)).child(btn("csched", "clock")).child(btn("csilent", "bellOff").relative().child(div().absolute().inset_0().flex().items_center().justify_center().child(icon("slash", 20.).text_color(t::bad())))).child(btn("ctrans", "translate")).child(btn("cgif", "gif").on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| { let at = gpui::point(ev.position.x - px(498.), ev.position.y - px(452.)); this.store.update(cx, |s, cx| s.open_picker_on(at, crate::store::PickFor::Composer, 0, cx)); cx.stop_propagation(); }))).child(btn("cstick", "sticker").on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| { let at = gpui::point(ev.position.x - px(498.), ev.position.y - px(452.)); this.store.update(cx, |s, cx| s.open_picker_on(at, crate::store::PickFor::Composer, 1, cx)); cx.stop_propagation(); }))).child(btn("cemoji", "smile").on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| { let at = gpui::point(ev.position.x - px(498.), ev.position.y - px(452.)); this.store.update(cx, |s, cx| s.open_picker(at, crate::store::PickFor::Composer, cx)); cx.stop_propagation(); }))) }),
    )
  }
}

// ---------------------------------------------------------------------------- root

pub struct Root {
  store: Entity<Store>,
  bar: Entity<TitleBar>,
  rail: Entity<Rail>,
  side: Entity<Side>,
  panel: Entity<UserPanel>,
  members: Entity<Members>,
  composer: Entity<Composer>,
  profile: Entity<crate::profile::ProfileCard>,
  call: Entity<crate::call::Call>,
  settings: Option<(u64, Entity<crate::settings::ServerSettings>)>,
  user_settings: Option<Entity<crate::usersettings::UserSettings>>,
  /// The open modal's text fields (made when it opens), picked choice, and which modal they belong to.
  modal_inputs: Vec<Entity<InputState>>,
  modal_choice: usize,
  modal_key: usize,
  modal_subs: Vec<Subscription>,
  popout_at: gpui::Point<gpui::Pixels>,
  /// Image viewer state: which picture, zoom, pan, drag in progress, focus for its keys.
  lb_key: String,
  lb_zoom: f32,
  lb_pan: gpui::Point<gpui::Pixels>,
  lb_drag: Option<gpui::Point<gpui::Pixels>>,
  lb_down: Option<gpui::Point<gpui::Pixels>>,
  lb_focus: gpui::FocusHandle,
  picker: Option<Entity<crate::picker::Picker>>,
  ai: Option<Entity<crate::ai::AiPanel>>,
  notice: Option<SharedString>,
  _sub: Subscription,
}

impl Root {
  pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    load_widths();
    let bar = cx.new(|cx| TitleBar::new(store.clone(), cx));
    let rail = cx.new(|cx| Rail::new(store.clone(), cx));
    let side = cx.new(|cx| Side::new(store.clone(), cx));
    let panel = cx.new(|cx| UserPanel::new(store.clone(), cx));
    let members = cx.new(|cx| Members::new(store.clone(), cx));
    let composer = cx.new(|cx| Composer::new(store.clone(), window, cx));
    let call = cx.new(|cx| crate::call::Call::new(store.clone(), cx));
    // made up front (drawn only when open) so V1's approve requests reach it even before first use
    let ai = Some(cx.new(|cx| crate::ai::AiPanel::new(store.clone(), window, cx)));
    // debug: UP_OPEN=<channel id> opens that channel on start (lets a call view be checked without joining)
    if let Some(c) = std::env::var("UP_OPEN").ok().and_then(|v| v.parse::<u64>().ok()) {
      store.update(cx, |s, cx| s.open_channel(c, cx));
    }
    let profile = cx.new(|cx| crate::profile::ProfileCard::new(store.clone(), cx));
    let _sub = cx.subscribe(&store, |this, store, ev, cx| match ev {
      StoreEvent::Selected | StoreEvent::Profile | StoreEvent::Overlay => cx.notify(),
      StoreEvent::Typing(c) if Some(*c) == store.read(cx).cid => cx.notify(),
      StoreEvent::Notice(n) => {
        this.notice = Some(n.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
          cx.background_executor().timer(Duration::from_secs(5)).await;
          this
            .update(cx, |this, cx| {
              this.notice = None;
              cx.notify();
            })
            .ok();
        })
        .detach();
      }
      _ => {}
    });
    let gid = store.read(cx).gid;
    store.update(cx, |s, cx| s.open_guild(gid, cx));
    if std::env::var("UP_BENCH").is_ok() {
      crate::bench::run(store.clone(), window, cx);
    }
    Root { store, bar, rail, side, panel, members, composer, profile, call, settings: None, user_settings: None, modal_inputs: vec![], modal_choice: 0, modal_key: 0, modal_subs: vec![], popout_at: gpui::Point::default(), lb_key: String::new(), lb_zoom: 1., lb_pan: gpui::Point::default(), lb_drag: None, lb_down: None, lb_focus: cx.focus_handle(), picker: None, ai, notice: None, _sub }
  }
}

impl Root {
  /// Discord's image viewer: dark scrim, the picture fitted to the window, "Open in Browser" below.
  /// The image viewer: fit to the window; wheel zooms (to 8×), drag pans, click toggles 2.5×,
  /// ←/→ step through the channel's pictures, Esc closes.
  fn lightbox(&mut self, lb: Lightbox, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    if self.lb_key != lb.url {
      self.lb_key = lb.url.clone();
      self.lb_zoom = 1.;
      self.lb_pan = gpui::Point::default();
      self.lb_drag = None;
    }
    if !self.lb_focus.is_focused(window) {
      window.focus(&self.lb_focus, cx);
    }
    let vp = window.viewport_size();
    let (maxw, maxh) = (f32::from(vp.width) - 160., f32::from(vp.height) - 180.);
    let s = (maxw / lb.w).min(maxh / lb.h);
    let (w, h) = ((lb.w * s).round(), (lb.h * s).round());
    let z = self.lb_zoom;
    // decode sharper when zoomed (2× buckets), never bigger than 2× the fitted size
    let dz = if z > 1.4 { 2. } else { 1. };
    let http = self.store.read(cx).http.clone();
    let viewer = cx.entity_id();
    let pic = Images::get_ex(cx, &http, &lb.url, w * dz, h * dz, window.scale_factor(), false, lb.anim, viewer)
      .or_else(|| Images::get_ex(cx, &http, &lb.url, w, h, window.scale_factor(), false, lb.anim, viewer));
    // never blow a small picture up past its real size (Discord): the dark area round it closes the viewer
    let (w, h) = match &pic {
      Some(p) => {
        let sz = p.size(0);
        let (nw, nh) = (sz.width.0 as f32 / window.scale_factor(), sz.height.0 as f32 / window.scale_factor());
        if nw + 1. < w * dz && nh + 1. < h * dz { (nw.min(w), nh.min(h)) } else { (w, h) }
      }
      None => (w, h),
    };
    let (store, store2, open) = (self.store.clone(), self.store.clone(), lb.open.clone());
    let (count, ix) = (lb.gallery.len(), lb.ix);
    let arrow = |id: &'static str, name: &'static str, delta: i32, store: Entity<Store>| {
      div()
        .id(id)
        .size(px(40.))
        .rounded_full()
        .bg(gpui::rgba(0x0000008f))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(gpui::rgba(0x000000cc)))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
          cx.stop_propagation();
          store.update(cx, |s, cx| s.lightbox_step(delta, cx));
        })
        .child(icon(name, 24.).text_color(t::white()))
    };
    let (sa, sb, sk) = (self.store.clone(), self.store.clone(), self.store.clone());
    div()
      .id("lightbox")
      .track_focus(&self.lb_focus)
      .absolute()
      .inset_0()
      .bg(gpui::rgba(0x000000d9))
      .flex()
      .flex_col()
      .items_center()
      .justify_center()
      .gap(px(12.))
      .overflow_hidden()
      .on_key_down(cx.listener(move |_, ev: &gpui::KeyDownEvent, _, cx| match ev.keystroke.key.as_str() {
        "left" => sk.update(cx, |s, cx| s.lightbox_step(-1, cx)),
        "right" => sk.update(cx, |s, cx| s.lightbox_step(1, cx)),
        "escape" => sk.update(cx, |s, cx| s.close_overlays(cx)),
        _ => {}
      }))
      .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, window, cx| {
        let dy = f32::from(ev.delta.pixel_delta(window.line_height()).y);
        let z = (this.lb_zoom * (1.0015f32).powf(dy)).clamp(1., 8.);
        this.lb_zoom = z;
        if z <= 1.01 {
          this.lb_pan = gpui::Point::default();
        }
        cx.notify();
      }))
      .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
        if let Some(from) = this.lb_drag {
          this.lb_pan = this.lb_pan + (ev.position - from);
          this.lb_drag = Some(ev.position);
          cx.notify();
        }
      }))
      .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| {
        this.lb_drag = None;
        cx.notify();
      }))
      .on_mouse_down(MouseButton::Left, move |_, _, cx| store.update(cx, |s, cx| s.close_overlays(cx)))
      .child(
        div()
          .id("lb-pic")
          .relative()
          .left(self.lb_pan.x)
          .top(self.lb_pan.y)
          .cursor(if z > 1. { gpui::CursorStyle::ClosedHand } else { gpui::CursorStyle::PointingHand })
          .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
            cx.stop_propagation();
            this.lb_drag = Some(ev.position);
            this.lb_down = Some(ev.position);
          }))
          .on_mouse_up(MouseButton::Left, cx.listener(|this, ev: &gpui::MouseUpEvent, _, cx| {
            // a click (not a drag) toggles zoom
            if this.lb_down.take().is_some_and(|d| (f32::from(d.x - ev.position.x)).abs() + (f32::from(d.y - ev.position.y)).abs() < 4.) {
              if this.lb_zoom > 1.01 {
                this.lb_zoom = 1.;
                this.lb_pan = gpui::Point::default();
              } else {
                this.lb_zoom = 2.5;
              }
            }
            this.lb_drag = None;
            cx.notify();
          }))
          .child(match pic {
            Some(p) => img(p).w(px(w * z)).h(px(h * z)).rounded(px(8.)).into_any_element(),
            None => div().w(px(w)).h(px(h)).rounded(px(8.)).bg(t::raise()).into_any_element(),
          }),
      )
      .child(
        div()
          .flex()
          .items_center()
          .gap(px(16.))
          .when(count > 1, |d| d.child(div().text_size(px(14.)).text_color(t::subtle()).child(format!("{} / {count}", ix + 1))))
          .child(
            div()
              .id("lb-open")
              .text_size(px(14.))
              .font_weight(FontWeight::MEDIUM)
              .text_color(t::strong())
              .cursor_pointer()
              .hover(|s| s.underline())
              .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&open);
                store2.update(cx, |s, cx| s.close_overlays(cx));
              })
              .child("Open in Browser"),
          ),
      )
      .when(count > 1, |d| {
        d.child(div().absolute().left(px(24.)).top_0().bottom_0().flex().items_center().child(arrow("lb-prev", "discord/ArrowSmallLeftIcon", -1, sa)))
          .child(div().absolute().right(px(24.)).top_0().bottom_0().flex().items_center().child(arrow("lb-next", "discord/ArrowSmallRightIcon", 1, sb)))
      })
      .into_any_element()
  }
}

impl Root {
  /// Discord's Pinned Messages / Threads popouts: 420 wide, radius 8, header + scrolling list.
  fn popout_el(&mut self, kind: crate::store::Popout, cid: u64, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let s = self.store.read(cx);
    let http = s.http.clone();
    let title = match kind {
      crate::store::Popout::Pins => "Pinned Messages",
      crate::store::Popout::Threads => "Threads",
      crate::store::Popout::Soundboard => "Soundboard",
    };
    let mut list = div().id("poplist").flex().flex_col().gap(px(8.)).p(px(16.)).max_h(px(560.)).overflow_y_scroll();
    match kind {
      crate::store::Popout::Pins => match s.pins.clone() {
        None => list = list.child(div().p(px(16.)).text_color(t::muted()).child("Loading…")),
        Some(Err(e)) => list = list.child(div().p(px(16.)).text_color(t::bad()).child(e)),
        Some(Ok(ms)) if ms.is_empty() => {
          list = list.child(div().py(px(32.)).flex().flex_col().items_center().gap(px(8.)).child(icon("pin", 40.).text_color(t::muted())).child(div().text_color(t::muted()).child("This channel doesn't have any pinned messages... yet.")))
        }
        Some(Ok(ms)) => {
          for (i, m) in ms.iter().enumerate() {
            let face = m.author.avatar.clone();
            let face = face.as_deref().and_then(|u| Images::shaped(cx, &http, u, 40., scale, Shape::Circle, viewer));
            let when = chrono::TimeZone::timestamp_millis_opt(&chrono::Local, m.ts).single().map(|d| d.format("%d/%m/%Y %H:%M").to_string()).unwrap_or_default();
            let (store, mid) = (self.store.clone(), m.id.clone());
            let mut body = div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(
              div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().font_weight(FontWeight::MEDIUM).text_color(crate::store::color(m.author.color.as_deref()).unwrap_or(t::strong())).child(m.author.name.clone()))
                .child(div().text_size(px(12.)).text_color(t::stamp()).child(when)),
            );
            if !m.content.is_empty() {
              body = body.child(div().text_size(px(16.)).line_height(px(22.)).text_color(t::text()).child(m.content.clone()));
            }
            if !m.attachments.is_empty() {
              body = body.child(div().text_size(px(14.)).text_color(t::link()).child(format!("{} attachment{}", m.attachments.len(), if m.attachments.len() == 1 { "" } else { "s" })));
            }
            list = list.child(
              div()
                .id(("pin", i))
                .flex()
                .gap(px(16.))
                .p(px(16.))
                .rounded(px(8.))
                .bg(t::card())
                .child(match face {
                  Some(f) => img(f).size(px(40.)).flex_none().into_any_element(),
                  None => div().size(px(40.)).flex_none().rounded_full().bg(t::raise()).into_any_element(),
                })
                .child(body)
                .child(
                  div()
                    .id(("pinx", i))
                    .flex_none()
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(t::raise())
                    .hover(|s| s.bg(t::active()))
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t::strong())
                    .tooltip(tip("Unpin"))
                    .on_click(move |_, _, cx| {
                      let path = format!("/channels/{cid}/messages/{mid}/pin");
                      store.update(cx, |s, cx| {
                        s.call(reqwest::Method::DELETE, path, None, "Unpinned", cx);
                        if let Some(Ok(v)) = s.pins.as_mut() {
                          v.retain(|x| x.id != mid);
                        }
                        cx.emit(StoreEvent::Overlay);
                      });
                    })
                    .child(icon("x", 14.).text_color(t::subtle())),
                ),
            );
          }
        }
      },
      crate::store::Popout::Soundboard => {
        // your own sounds (~/Soundboard): a grid of thumbnails; click plays it into the call
        let mut grid = div().flex().flex_wrap().gap(px(8.));
        for (i, (name, path, thumb)) in Store::sounds().into_iter().enumerate() {
          let pic = thumb.as_deref().and_then(|u| Images::get_ex(cx, &http, u, 120., 68., scale, true, false, viewer));
          let st = self.store.clone();
          grid = grid.child(
            div()
              .id(("sb", i))
              .w(px(120.))
              .flex()
              .flex_col()
              .gap(px(4.))
              .p(px(4.))
              .rounded(px(8.))
              .cursor_pointer()
              .hover(|s| s.bg(t::hover()))
              .on_click(move |_, _, cx| st.update(cx, |s, cx| s.play_sound(path.clone(), cx)))
              .child(match pic {
                Some(p) => img(p).w(px(112.)).h(px(63.)).rounded(px(6.)).into_any_element(),
                None => div().w(px(112.)).h(px(63.)).rounded(px(6.)).bg(t::section()).flex().items_center().justify_center().child(icon("discord/SoundboardIcon", 24.).text_color(t::subtle())).into_any_element(),
              })
              .child(div().truncate().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(name)),
          );
        }
        list = list.child(grid);
      }
      crate::store::Popout::Threads => {
        let threads: Vec<ChannelRow> = match s.guild(cid) {
          Some(g) => g.channels.iter().filter(|c| c.thread).cloned().collect(),
          None => s.guild(s.guild_of(cid)).map(|g| g.channels.iter().filter(|c| c.thread && c.parent == Some(cid)).cloned().collect()).unwrap_or_default(),
        };
        if threads.is_empty() {
          list = list.child(div().py(px(32.)).flex().flex_col().items_center().gap(px(8.)).child(icon("threads", 40.).text_color(t::muted())).child(div().text_color(t::muted()).child("There are no active threads.")));
        }
        for (i, th) in threads.into_iter().enumerate() {
          let (store, tid) = (self.store.clone(), th.id);
          list = list.child(
            div()
              .id(("thr", i))
              .flex()
              .items_center()
              .gap(px(12.))
              .p(px(16.))
              .rounded(px(8.))
              .bg(t::card())
              .cursor_pointer()
              .hover(|s| s.bg(t::hover()))
              .on_click(move |_, _, cx| store.update(cx, |s, cx| s.open_channel(tid, cx)))
              .child(icon("threads", 20.).text_color(t::subtle()))
              .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(th.name.clone())),
          );
        }
      }
    }
    div()
      .w(px(420.))
      .rounded(px(8.))
      .bg(t::menu())
      .shadow_lg()
      .font(ui_font())
      .text_size(px(14.))
      .line_height(px(18.))
      .flex()
      .flex_col()
      .child(div().h(px(48.)).px(px(16.)).flex().items_center().gap(px(8.)).border_b_1().border_color(t::line()).child(icon(match kind { crate::store::Popout::Pins => "pin", crate::store::Popout::Threads => "threads", crate::store::Popout::Soundboard => "discord/SoundboardIcon" }, 20.).text_color(t::subtle()))
          .child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(title))
          .when(kind == crate::store::Popout::Soundboard, |d| {
            let st = self.store.clone();
            d.child(
              div()
                .id("sbstop")
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(8.))
                .cursor_pointer()
                .bg(t::raise())
                .hover(|s| s.bg(t::active()))
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t::strong())
                .on_click(move |_, _, cx| st.update(cx, |s, _| crate::voice::stop_sounds(&s.voice)))
                .child(icon("discord/StopIcon", 14.).text_color(t::strong()))
                .child("Stop"),
            )
          }))
      .child(list)
      .into_any_element()
  }

  fn submit_modal(&mut self, cx: &mut Context<Self>) {
    let Some(m) = self.store.read(cx).modal.clone() else { return };
    if !m.targets.is_empty() && self.modal_choice >= m.targets.len() {
      return;
    }
    let vals: Vec<String> = self.modal_inputs.iter().map(|i| i.read(cx).value().to_string()).collect();
    let pick = self.modal_choice;
    self.store.update(cx, |s, cx| s.close_modal(cx));
    (m.action)(vals, pick, cx);
  }

  /// Discord's modal: dimmed backdrop, 440 wide card (radius 12), title, body, fields, Cancel + action.
  fn modal_el(&mut self, m: &Modal, cx: &mut Context<Self>) -> AnyElement {
    let (close, close2) = (self.store.clone(), self.store.clone());
    let mut inner = div().flex().flex_col().gap(px(16.)).p(px(24.)).pb(px(16.));
    inner = inner.child(div().text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(m.title.clone()));
    if let Some(b) = &m.body {
      inner = inner.child(div().text_size(px(16.)).line_height(px(20.)).text_color(t::text()).child(b.clone()));
    }
    if !m.choices.is_empty() {
      let mut list = div().flex().flex_col().gap(px(8.)).child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child("Channel Type"));
      for (i, c) in m.choices.iter().enumerate() {
        let on = i == self.modal_choice;
        let ic = match c.as_ref() { "Voice" => "speaker", "Announcement" => "announce", "Forum" => "forum", "Stage" => "speaker", _ => "hash" };
        list = list.child(
          div()
            .id(("mch", i))
            .h(px(52.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(8.))
            .cursor_pointer()
            .bg(if on { t::sel() } else { t::raise() })
            .hover(|s| s.bg(t::active()))
            .on_click(cx.listener(move |this, _, _, cx| {
              this.modal_choice = i;
              cx.notify();
            }))
            .child(icon(ic, 24.).text_color(t::subtle()))
            .child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(c.clone()))
            .child(div().size(px(20.)).rounded_full().border_2().border_color(if on { t::white() } else { t::subtle() }).flex().items_center().justify_center().when(on, |d| d.child(div().size(px(10.)).rounded_full().bg(t::white())))),
        );
      }
      inner = inner.child(list);
    }
    for (i, (label, _)) in m.fields.iter().enumerate() {
      if !m.targets.is_empty() && i == 0 {
        continue; // drawn with the list below
      }
      if let Some(inp) = self.modal_inputs.get(i) {
        inner = inner.child(
          div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(label.clone()))
            .child(div().h(px(40.)).px(px(12.)).flex().items_center().rounded(px(8.)).bg(t::bg()).text_size(px(16.)).text_color(t::text()).child(Input::new(inp).appearance(false))),
        );
      }
    }
    if !m.targets.is_empty() {
      let q = self.modal_inputs.first().map(|i| i.read(cx).value().to_lowercase()).unwrap_or_default();
      let mut list = div().id("mtargets").flex().flex_col().max_h(px(320.)).overflow_y_scroll();
      let mut shown = 0;
      for (i, (_, label, sub)) in m.targets.iter().enumerate() {
        if !q.is_empty() && !label.to_lowercase().contains(&q) && !sub.to_lowercase().contains(&q) {
          continue;
        }
        shown += 1;
        if shown > 60 {
          break;
        }
        let on = i == self.modal_choice;
        list = list.child(
          div()
            .id(("mt", i))
            .flex_none()
            .h(px(44.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .when(on, |d| d.bg(t::sel()))
            .hover(|s| s.bg(t::hover()))
            .on_click(cx.listener(move |this, _, _, cx| {
              this.modal_choice = i;
              cx.notify();
            }))
            .child(div().flex_1().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(label.clone()))
            .child(div().text_size(px(12.)).text_color(t::muted()).child(sub.clone()))
            .child(div().size(px(20.)).rounded(px(6.)).border_2().border_color(if on { t::accent() } else { t::subtle() }).when(on, |d| d.bg(t::accent()))),
        );
      }
      if let Some(inp) = self.modal_inputs.first() {
        inner = inner.child(div().h(px(40.)).px(px(12.)).flex().items_center().gap(px(8.)).rounded(px(8.)).bg(t::bg()).text_size(px(16.)).text_color(t::text()).child(icon("search", 16.).text_color(t::subtle())).child(div().flex_1().child(Input::new(inp).appearance(false))));
      }
      inner = inner.child(list);
    }
    let btn = |id: &'static str| div().id(id).h(px(38.)).px(px(16.)).flex().items_center().justify_center().rounded(px(8.)).cursor_pointer().text_size(px(14.)).font_weight(FontWeight::MEDIUM);
    let foot = div()
      .flex()
      .justify_end()
      .gap(px(8.))
      .p(px(16.))
      .child(btn("mcancel").bg(t::raise()).hover(|s| s.bg(t::active())).text_color(t::strong()).on_click(move |_, _, cx| close.update(cx, |s, cx| s.close_modal(cx))).child("Cancel"))
      .child(
        btn("mok")
          .bg(if m.danger { gpui::rgb(0xd12e38).into() } else { t::accent() })
          .hover(move |s| s.bg(if m.danger { gpui::rgb(0xa8242e) } else { gpui::rgb(0x4752c4) }))
          .text_color(t::white())
          .on_click(cx.listener(|this, _, _, cx| this.submit_modal(cx)))
          .child(m.ok.clone()),
      );
    let danger = m.danger;
    let _ = danger;
    div()
      .id("modal")
      .absolute()
      .inset_0()
      .bg(gpui::rgba(0x000000b3))
      .flex()
      .items_center()
      .justify_center()
      .on_mouse_down(MouseButton::Left, move |_, _, cx| close2.update(cx, |s, cx| s.close_modal(cx)))
      .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
        if ev.keystroke.key == "escape" {
          this.store.update(cx, |s, cx| s.close_modal(cx));
        }
      }))
      .child(
        div()
          .id("modal-card")
          .occlude()
          .w(px(440.))
          .rounded(px(12.))
          .bg(t::menu())
          .shadow_lg()
          .font(ui_font())
          .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
          .child(inner)
          .child(foot),
      )
      .into_any_element()
  }
}

impl Render for Root {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let _ = window;
    let s = self.store.read(cx);
    let chat = s.current_chat();
    let ch = s.cid.and_then(|c| s.channel(c)).cloned();
    let dm = s.gid == DMS;
    let in_call_view = ch.as_ref().is_some_and(|c| matches!(c.kind, Kind::Voice | Kind::Stage));
    let call_chat = s.call_chat;
    let typing: Vec<SharedString> = s.cid.and_then(|c| s.typing.get(&c)).map(|l| l.iter().filter(|x| x.0 != s.me).map(|x| x.1.clone()).collect()).unwrap_or_default();
    let typing_line: SharedString = match typing.len() {
      0 => "".into(),
      1 => format!("{} is typing…", typing[0]).into(),
      2 | 3 => format!("{} are typing…", typing.join(", ")).into(),
      _ => "Several people are typing…".into(),
    };
    let mut header = div().h(px(49.)).flex_none().flex().items_center().pl(px(16.)).pr(px(8.)).border_b_1().border_color(t::line()).text_size(px(16.)).line_height(px(20.));
    if let Some(c) = &ch {
      header = header
        .child(div().ml(px(-1.)).mr(px(9.)).child(if c.kind == Kind::Dm { icon("at", 20.).text_color(t::channel()) } else { icon(channel_icon(c), 20.).text_color(t::channel()) }))
        .child(div().mr(px(8.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(c.name.clone()));
      if let Some(topic) = &c.topic {
        header = header.child(div().w(px(1.)).h(px(16.)).bg(t::line())).child(div().ml(px(8.)).flex_1().min_w_0().truncate().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(t::muted()).child(topic.clone()));
      } else {
        header = header.child(div().flex_1());
      }
      if !dm {
        let (cid_now, muted, members_on, pop) = (c.id, s.muted.contains(&c.id), s.show_members, s.popout.map(|p| p.0));
        let tb = |id: &'static str, name: &str, on: bool, tipt: &'static str| {
          div()
            .id(id)
            .size(px(32.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(t::hover()))
            .tooltip(tip(tipt))
            .child(icon(name, 20.).text_color(if on { t::white() } else { t::subtle() }))
        };
        let (a, b, d, e) = (self.store.clone(), self.store.clone(), self.store.clone(), self.store.clone());
        header = header.child(
          div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(8.))
            .child(tb("hthreads", "threads", pop == Some(crate::store::Popout::Threads), "Threads").on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
              this.popout_at = ev.position;
              a.update(cx, |s, cx| s.toggle_popout(crate::store::Popout::Threads, cx));
              cx.stop_propagation();
            })))
            .child({
              let bell = tb("hbell", "bell", false, if muted { "Unmute Channel" } else { "Mute Channel" }).on_click(move |_, _, cx| b.update(cx, |s, cx| s.toggle_mute_channel(cid_now, cx)));
              if muted { bell.relative().child(div().absolute().inset_0().flex().items_center().justify_center().child(icon("slash", 20.).text_color(t::bad()))) } else { bell }
            })
            .child(tb("hpin", "pin", pop == Some(crate::store::Popout::Pins), "Pinned Messages").on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
              this.popout_at = ev.position;
              d.update(cx, |s, cx| s.toggle_popout(crate::store::Popout::Pins, cx));
              cx.stop_propagation();
            })))
            .child(tb("hmem", "people", members_on, if members_on { "Hide Member List" } else { "Show Member List" }).on_click(move |_, _, cx| e.update(cx, |s, cx| s.toggle_members(cx))))
            .child({
              let st = self.store.clone();
              let on = self.store.read(cx).ai_open;
              tb("hai", "discord/SparklesIcon", on, "Ask up's ai").on_click(move |_, _, cx| st.update(cx, |s, cx| s.toggle_ai(cx)))
            }),
        );
      }
    }
    let composer_drop = self.composer.clone();
    let chat_col = div()
      .id("chatcol")
      .border_t_1()
      .border_color(t::line())
      .on_drop(move |paths: &gpui::ExternalPaths, window, cx| {
        let p = paths.paths().to_vec();
        composer_drop.update(cx, |c, cx| c.add_paths(p, window, cx));
      })
      .flex()
      .flex_col()
      .flex_1()
      .min_w_0()
      .h_full()
      .when(!in_call_view, |d| d.child(header))
      .child(
        div()
          .flex_1()
          .min_h_0()
          .relative()
          .children(chat.map(|c| c.into_any_element()))
          .child(
            div()
              .absolute()
              .left_0()
              .right_0()
              .bottom_0()
              .flex()
              .flex_col()
              .child(div().h(px(24.)).px(px(16.)).flex().items_center().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(t::subtle()).child(typing_line))
              .child(self.composer.clone()),
          ),
      );
    let main = if in_call_view {
      let mut row = div().flex().flex_1().min_w_0().h_full().child(self.call.clone());
      if call_chat {
        let (name, close) = (ch.as_ref().map(|c| c.name.clone()).unwrap_or_default(), self.store.clone());
        let head = div()
          .h(px(49.))
          .flex_none()
          .flex()
          .items_center()
          .gap(px(8.))
          .px(px(16.))
          .border_b_1()
          .border_color(t::line())
          .child(icon("speaker", 20.).text_color(t::channel()))
          .child(div().flex_1().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(name))
          .child(div().id("ccx").size(px(32.)).rounded(px(8.)).flex().items_center().justify_center().cursor_pointer().hover(|s| s.bg(t::hover())).on_click(move |_, _, cx| close.update(cx, |s, cx| s.toggle_call_chat(cx))).child(icon("x", 20.).text_color(t::subtle())));
        row = row.child(div().w(px(CALL_CHAT_W)).flex_none().h_full().flex().flex_col().border_l_1().border_color(t::line()).bg(t::bg()).child(head).child(chat_col));
      }
      row.into_any_element()
    } else {
      chat_col.into_any_element()
    };
    // rail + channel list share a column; the user panel floats over their bottom (Discord's layout)
    // drag handles on the channel list's right edge and the member list's left edge (Discord lets you resize both)
    let handle = |id: &'static str, which: u8| {
      div().id(id).absolute().top_0().bottom_0().w(px(6.)).cursor(gpui::CursorStyle::ResizeLeftRight).on_mouse_down(MouseButton::Left, move |_, _, cx| {
        RESIZING.store(which, std::sync::atomic::Ordering::Relaxed);
        cx.stop_propagation();
      })
    };
    let left = div()
      .relative()
      .h_full()
      .flex()
      .flex_none()
      .child(self.rail.clone())
      .child(self.side.clone())
      .child(div().absolute().left(px(8.)).right(px(8.)).bottom(px(8.)).child(self.panel.clone()))
      .child(handle("side-resize", 1).right(px(-3.)));
    let mut body = div().flex_1().min_h_0().flex().child(left).child(main);
    if !dm && !in_call_view && self.store.read(cx).show_members {
      body = body.child(div().relative().h_full().flex_none().child(self.members.clone()).child(handle("members-resize", 2).left(px(-3.))));
    }
    let mut root = div()
      .id("root")
      .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
        let which = RESIZING.load(std::sync::atomic::Ordering::Relaxed);
        if which == 0 {
          return;
        }
        let x = f32::from(ev.position.x);
        let vw = f32::from(window.viewport_size().width);
        if which == 1 {
          SIDE_W_PX.store((x - 72.).clamp(200., 420.) as u32, std::sync::atomic::Ordering::Relaxed);
          this.side.update(cx, |_, cx| cx.notify());
          this.panel.update(cx, |_, cx| cx.notify());
        } else {
          MEMBERS_W_PX.store((vw - x).clamp(200., 420.) as u32, std::sync::atomic::Ordering::Relaxed);
          this.members.update(cx, |_, cx| cx.notify());
        }
        this.composer.update(cx, |_, cx| cx.notify());
        cx.notify();
      }))
      .on_mouse_up(MouseButton::Left, cx.listener(|_, _, _, _| {
        match RESIZING.swap(0, std::sync::atomic::Ordering::Relaxed) {
          1 => crate::prefs::set_u64("side_w", SIDE_W() as u64),
          2 => crate::prefs::set_u64("members_w", MEMBERS_W() as u64),
          _ => {}
        }
      }))
      .size_full()
      .relative()
      .flex()
      .flex_col()
      .bg(t::bg())
      .text_color(t::text())
      .font(ui_font())
      .text_size(px(16.))
      .line_height(px(22.))
      .child(self.bar.clone())
      .child(body);
    if let Some((_, at, _)) = self.store.read(cx).profile.clone() {
      let store = self.store.clone();
      root = root.child(div().id("profile-scrim").absolute().inset_0().on_mouse_down(MouseButton::Left, move |_, _, cx| store.update(cx, |s, cx| s.close_profile(cx))));
      root = root.child(gpui::deferred(gpui::anchored().position(at).snap_to_window_with_margin(gpui::Edges::all(px(12.))).child(div().occlude().child(self.profile.clone()))).with_priority(2));
    }
    if let Some((at, items)) = self.store.read(cx).menu.clone() {
      let store = self.store.clone();
      root = root.child(div().id("menu-scrim").absolute().inset_0().on_mouse_down(MouseButton::Left, move |_, _, cx| store.update(cx, |s, cx| s.close_overlays(cx))).on_mouse_down(MouseButton::Right, {
        let store = self.store.clone();
        move |_, _, cx| store.update(cx, |s, cx| s.close_overlays(cx))
      }));
      root = root.child(gpui::deferred(gpui::anchored().position(at).snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(div().occlude().child(menu_el(&self.store, items, &self.store.read(cx).vsettings.gains)))).with_priority(3));
    }
    if let Some(lb) = self.store.read(cx).lightbox.clone() {
      root = root.child(self.lightbox(lb, window, cx));
    }
    // header popouts (pins, threads)
    if let Some((kind, pcid)) = self.store.read(cx).popout {
      let store = self.store.clone();
      root = root.child(div().id("pop-scrim").absolute().inset_0().on_mouse_down(MouseButton::Left, move |_, _, cx| store.update(cx, |s, cx| s.close_popout(cx))));
      let at = self.store.read(cx).popout_pos.unwrap_or(gpui::point(self.popout_at.x - px(420. - 24.), self.popout_at.y + px(28.)));
      let el = self.popout_el(kind, pcid, window, cx);
      root = root.child(gpui::deferred(gpui::anchored().position(at).snap_to_window_with_margin(gpui::Edges::all(px(12.))).child(div().occlude().child(el))).with_priority(2));
    }
    // AI panel: kept alive once made so a conversation survives closing it
    if self.store.read(cx).ai_open {
      if let Some(a) = &self.ai {
        root = root.child(a.clone());
      }
    }
    // emoji picker
    match self.store.read(cx).picker {
      Some((at, _)) => {
        if self.picker.is_none() {
          let store = self.store.clone();
          self.picker = Some(cx.new(|cx| crate::picker::Picker::new(store, window, cx)));
        }
        let store = self.store.clone();
        root = root.child(div().id("pick-scrim").absolute().inset_0().on_mouse_down(MouseButton::Left, move |_, _, cx| store.update(cx, |s, cx| s.close_picker(cx))));
        if let Some(p) = &self.picker {
          root = root.child(gpui::deferred(gpui::anchored().position(at).snap_to_window_with_margin(gpui::Edges::all(px(12.))).child(div().occlude().child(p.clone()))).with_priority(3));
        }
      }
      None => self.picker = None,
    }
    // modal dialogs (confirm / prompt), above everything
    match self.store.read(cx).modal.clone() {
      Some(m) => {
        let key = std::rc::Rc::as_ptr(&m.action) as *const u8 as usize;
        if self.modal_key != key {
          self.modal_key = key;
          self.modal_choice = if m.targets.is_empty() { 0 } else { usize::MAX };
          self.modal_subs.clear();
          self.modal_inputs = m
            .fields
            .iter()
            .map(|(_, v)| {
              let v = v.clone();
              let st = cx.new(|cx| InputState::new(window, cx));
              st.update(cx, |i, cx| i.set_value(v, window, cx));
              st
            })
            .collect();
          for st in self.modal_inputs.clone() {
            self.modal_subs.push(cx.subscribe_in(&st, window, |this, _, ev: &InputEvent, _, cx| {
              match ev {
                InputEvent::PressEnter { .. } => this.submit_modal(cx),
                InputEvent::Change => cx.notify(),
                _ => {}
              }
            }));
          }
          if let Some(first) = self.modal_inputs.first() {
            first.update(cx, |i, cx| i.focus(window, cx));
          }
        }
        root = root.child(self.modal_el(&m, cx));
      }
      None => {
        if self.modal_key != 0 {
          self.modal_key = 0;
          self.modal_inputs.clear();
          self.modal_subs.clear();
        }
      }
    }
    // User Settings: same full-window layer
    match self.store.read(cx).user_settings.clone() {
      Some(section) => {
        if self.user_settings.is_none() {
          let store = self.store.clone();
          self.user_settings = Some(cx.new(|cx| crate::usersettings::UserSettings::new(store, &section, window, cx)));
        }
        if let Some(v) = &self.user_settings {
          root = root.child(div().absolute().inset_0().occlude().child(v.clone()));
        }
      }
      None => self.user_settings = None,
    }
    // Server Settings: a full-window layer, its view kept while it stays open for the same server
    match self.store.read(cx).server_settings.clone() {
      Some((gid, section)) => {
        if self.settings.as_ref().is_none_or(|(g, _)| *g != gid) {
          let store = self.store.clone();
          self.settings = Some((gid, cx.new(|cx| crate::settings::ServerSettings::new(store, gid, &section, window, cx))));
        }
        if let Some((_, v)) = &self.settings {
          root = root.child(div().absolute().inset_0().occlude().child(v.clone()));
        }
      }
      None => self.settings = None,
    }
    if let Some(n) = &self.notice {
      root = root.child(div().absolute().top(px(44.)).left(px(320.)).right(px(320.)).flex().justify_center().child(div().px(px(14.)).py(px(8.)).rounded(px(8.)).bg(t::card()).outline(t::bad()).child(n.clone())));
    }
    root
  }
}
