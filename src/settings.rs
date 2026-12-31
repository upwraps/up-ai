//! Server Settings: Discord's full-window settings layer (Onyx), over V1's
//! `/guilds/{gid}/manage/*` API. Every fetch and write runs in `cx.spawn_in`; the UI never waits.

use std::{
  collections::{BTreeSet, HashSet},
  sync::Arc,
  time::{Duration, Instant},
};

use gpui::{
  AnyElement, AppContext as _, ClipboardItem, Context, Div, ElementId, Entity, FocusHandle, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
  KeyDownEvent, MouseButton, ParentElement as _, PathPromptOptions, Render, RenderImage, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _,
  Styled as _, StyledText, Subscription, Task, Window, anchored, deferred, div, img, point, prelude::FluentBuilder as _, px, rgb, rgba,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
  images::{Images, Shape},
  store::{Kind, Store},
  theme as t,
  ui::{icon, tip, ui_font},
};

// ---------------------------------------------------------------------------- look

/// Input / select fill: Discord's input-background on Onyx sits just above the black page.
pub(crate) fn field_bg() -> Hsla {
  t::menu()
}
pub(crate) fn green() -> Hsla {
  rgb(0x248046).into()
}
fn green_hover() -> Hsla {
  rgb(0x1a6334).into()
}
pub(crate) fn red() -> Hsla {
  rgb(0xd22d39).into()
}
fn red_hover() -> Hsla {
  rgb(0xa12829).into()
}
pub(crate) fn brand_hover() -> Hsla {
  rgb(0xcf3f84).into()
}
const DEFAULT_ROLE: &str = "#99aab5";
const DEFAULT_AVATAR: &str = "https://cdn.discordapp.com/embed/avatars/0.png";
/// Discord's role colour presets (two rows of ten).
const SWATCHES: [&str; 20] = [
  "#1abc9c", "#2ecc71", "#3498db", "#9b59b6", "#e91e63", "#f1c40f", "#e67e22", "#e74c3c", "#95a5a6", "#607d8b", "#11806a", "#1f8b4c", "#206694", "#71368a", "#ad1457",
  "#c27c0e", "#a84300", "#992d22", "#979c9f", "#546e7a",
];

fn hex(s: &str) -> Option<Hsla> {
  let h = s.trim().trim_start_matches('#');
  if h.len() != 6 {
    return None;
  }
  u32::from_str_radix(h, 16).ok().map(|n| rgb(n).into())
}

fn norm_hex(s: &str) -> Option<String> {
  hex(s).map(|_| format!("#{}", s.trim().trim_start_matches('#').to_ascii_lowercase()))
}

pub(crate) fn h1(text: impl Into<SharedString>) -> Div {
  div().mb(px(20.)).text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(text.into())
}

pub(crate) fn label(text: impl Into<SharedString>) -> Div {
  div().mb(px(8.)).text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::muted()).child(text.into().to_uppercase())
}

pub(crate) fn note(text: impl Into<SharedString>) -> Div {
  div().text_size(px(14.)).line_height(px(18.)).text_color(t::subtle()).child(text.into())
}

pub(crate) fn divider() -> Div {
  div().my(px(28.)).h(px(1.)).bg(t::line())
}

pub(crate) fn field() -> Div {
  div().h(px(40.)).px(px(12.)).rounded(px(8.)).bg(field_bg()).flex().items_center().text_size(px(16.)).text_color(t::text())
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Btn {
  Brand,
  Grey,
  Red,
  Green,
  Link,
  RedLink,
}

pub(crate) fn button(id: impl Into<ElementId>, text: impl Into<SharedString>, kind: Btn) -> Stateful<Div> {
  let (bg, hov, fg): (Hsla, Hsla, Hsla) = match kind {
    Btn::Brand => (t::accent(), brand_hover(), t::white()),
    Btn::Grey => (t::raise(), t::sel(), t::strong()),
    Btn::Red => (red(), red_hover(), t::white()),
    Btn::Green => (green(), green_hover(), t::white()),
    Btn::Link => (gpui::transparent_black(), gpui::transparent_black(), t::strong()),
    Btn::RedLink => (gpui::transparent_black(), gpui::transparent_black(), t::bad()),
  };
  let link = matches!(kind, Btn::Link | Btn::RedLink);
  div()
    .id(id)
    .flex_none()
    .h(px(38.))
    .px(px(16.))
    .min_w(px(60.))
    .rounded(px(8.))
    .flex()
    .items_center()
    .justify_center()
    .text_size(px(14.))
    .line_height(px(16.))
    .font_weight(FontWeight::MEDIUM)
    .bg(bg)
    .text_color(fg)
    .cursor_pointer()
    .hover(move |s| if link { s.underline() } else { s.bg(hov) })
    .child(text.into())
}

/// Discord's switch: 40×24 track, white 18 px knob.
pub(crate) fn switch(id: impl Into<ElementId>, on: bool, enabled: bool) -> Stateful<Div> {
  div()
    .id(id)
    .flex_none()
    .relative()
    .w(px(40.))
    .h(px(24.))
    .rounded_full()
    .bg(if on { t::accent() } else { t::off() })
    .when(enabled, |d| d.cursor_pointer())
    .when(!enabled, |d| d.opacity(0.3))
    .child(div().absolute().top(px(3.)).left(px(if on { 19. } else { 3. })).size(px(18.)).rounded_full().bg(t::white()))
}

/// The round icon button rows show on hover (red X to revoke / delete).
fn row_x(id: impl Into<ElementId>, tooltip: &'static str) -> Stateful<Div> {
  div()
    .id(id)
    .flex_none()
    .size(px(24.))
    .rounded_full()
    .bg(red())
    .flex()
    .items_center()
    .justify_center()
    .cursor_pointer()
    .opacity(0.)
    .group_hover("ssrow", |s| s.opacity(1.))
    .tooltip(tip(tooltip))
    .child(icon("x", 14.).text_color(t::white()))
}

fn initials(name: &str) -> String {
  name.split_whitespace().filter_map(|w| w.chars().next()).take(3).collect()
}

fn when(ms: i64) -> String {
  use chrono::{Local, TimeZone as _};
  let Some(at) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
  let today = Local::now().date_naive();
  let d = at.date_naive();
  if d == today {
    format!("Today at {}", at.format("%H:%M"))
  } else if Some(d) == today.pred_opt() {
    format!("Yesterday at {}", at.format("%H:%M"))
  } else {
    at.format("%d/%m/%Y %H:%M").to_string()
  }
}

fn date(ms: i64) -> String {
  use chrono::{Local, TimeZone as _};
  Local.timestamp_millis_opt(ms).single().map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_default()
}

fn left(ms: Option<i64>) -> String {
  let Some(ms) = ms else { return "∞".into() };
  let s = (ms - chrono::Utc::now().timestamp_millis()) / 1000;
  if s <= 0 {
    return "Expired".into();
  }
  // Discord's countdown: dd:hh:mm:ss
  format!("{:02}:{:02}:{:02}:{:02}", s / 86400, s % 86400 / 3600, s % 3600 / 60, s % 60)
}

// ---------------------------------------------------------------------------- base64 + images

pub(crate) fn b64(data: &[u8]) -> String {
  const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
  for c in data.chunks(3) {
    let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
    s.push(T[(n >> 18 & 63) as usize] as char);
    s.push(T[(n >> 12 & 63) as usize] as char);
    s.push(if c.len() > 1 { T[(n >> 6 & 63) as usize] as char } else { '=' });
    s.push(if c.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
  }
  s
}

pub(crate) fn mime(path: &std::path::Path) -> &'static str {
  match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
    Some("jpg" | "jpeg") => "image/jpeg",
    Some("gif") => "image/gif",
    Some("webp") => "image/webp",
    _ => "image/png",
  }
}

/// A picked icon, decoded to a `px`-sized circle for the preview (BGRA, like images.rs).
pub(crate) fn preview(bytes: &[u8], px_: u32) -> Option<Arc<RenderImage>> {
  let img = image::load_from_memory(bytes).ok()?.resize_to_fill(px_, px_, image::imageops::FilterType::CatmullRom);
  let mut rgba = img.into_rgba8();
  let r = px_ as f32 / 2.;
  for (x, y, p) in rgba.enumerate_pixels_mut() {
    let (dx, dy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
    let cov = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0., 1.);
    p.0[3] = (p.0[3] as f32 * cov) as u8;
    p.0.swap(0, 2);
  }
  Some(Arc::new(RenderImage::new([image::Frame::new(rgba)])))
}

// ---------------------------------------------------------------------------- API shapes

fn nstr<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
  Ok(Option::<Value>::deserialize(d)?.map(|v| match v {
    Value::String(s) => s,
    Value::Null => String::new(),
    o => o.to_string(),
  }).unwrap_or_default())
}
fn nnum<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
  Ok(Option::<f64>::deserialize(d)?.map(|f| f as i64).unwrap_or(0))
}
fn onum<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
  Ok(Option::<f64>::deserialize(d)?.map(|f| f as i64))
}
fn nbool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
  Ok(Option::<bool>::deserialize(d)?.unwrap_or(false))
}

#[derive(Deserialize, Clone, Default)]
#[serde(default, rename_all = "camelCase")]
struct Overview {
  #[serde(deserialize_with = "nstr")]
  name: String,
  description: Option<String>,
  icon: Option<String>,
  #[serde(deserialize_with = "nnum")]
  afk_timeout: i64,
  afk_channel: Option<String>,
  system_channel: Option<String>,
  #[serde(deserialize_with = "nnum")]
  verification_level: i64,
  #[serde(deserialize_with = "nnum")]
  explicit_content_filter: i64,
  #[serde(deserialize_with = "nnum")]
  default_message_notifications: i64,
  #[serde(deserialize_with = "nnum")]
  members: i64,
  #[serde(deserialize_with = "nnum")]
  boosts: i64,
  #[serde(deserialize_with = "nnum")]
  tier: i64,
  #[serde(deserialize_with = "nnum")]
  created: i64,
  perms: Vec<String>,
  all_perms: Vec<String>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Role {
  #[serde(deserialize_with = "nstr")]
  id: String,
  #[serde(deserialize_with = "nstr")]
  name: String,
  color: Option<String>,
  #[serde(deserialize_with = "nnum")]
  members: i64,
  #[serde(deserialize_with = "nbool")]
  managed: bool,
  #[serde(deserialize_with = "nbool")]
  editable: bool,
  #[serde(deserialize_with = "nbool")]
  hoist: bool,
  #[serde(deserialize_with = "nbool")]
  mentionable: bool,
  perms: Vec<String>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Emoji {
  #[serde(deserialize_with = "nstr")]
  id: String,
  #[serde(deserialize_with = "nstr")]
  name: String,
  #[serde(deserialize_with = "nbool")]
  animated: bool,
  by: Option<String>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Sticker {
  #[serde(deserialize_with = "nstr")]
  id: String,
  #[serde(deserialize_with = "nstr")]
  name: String,
  #[serde(deserialize_with = "nstr")]
  url: String,
  #[serde(deserialize_with = "nstr")]
  tags: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Invite {
  #[serde(deserialize_with = "nstr")]
  code: String,
  channel: Option<String>,
  by: Option<String>,
  #[serde(deserialize_with = "nnum")]
  uses: i64,
  #[serde(deserialize_with = "nnum")]
  max: i64,
  #[serde(deserialize_with = "onum")]
  expires: Option<i64>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Ban {
  #[serde(deserialize_with = "nstr")]
  id: String,
  #[serde(deserialize_with = "nstr")]
  name: String,
  #[serde(deserialize_with = "nstr")]
  username: String,
  avatar: Option<String>,
  reason: Option<String>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Change {
  #[serde(deserialize_with = "nstr")]
  key: String,
  old: Value,
  new: Value,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default, rename_all = "camelCase")]
struct Entry {
  #[serde(deserialize_with = "nstr")]
  id: String,
  #[serde(deserialize_with = "nnum")]
  action: i64,
  #[serde(deserialize_with = "nstr")]
  action_type: String,
  #[serde(deserialize_with = "nstr")]
  target_type: String,
  by: Option<String>,
  by_avatar: Option<String>,
  #[serde(deserialize_with = "nstr")]
  target: String,
  reason: Option<String>,
  #[serde(deserialize_with = "nnum")]
  at: i64,
  changes: Vec<Change>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
struct Webhook {
  #[serde(deserialize_with = "nstr")]
  id: String,
  #[serde(deserialize_with = "nstr")]
  name: String,
  avatar: Option<String>,
  channel: Option<String>,
  by: Option<String>,
}

/// One section's data: kept while it refetches; an error shows inline.
struct Slot<T> {
  data: Option<T>,
  err: Option<SharedString>,
}

impl<T> Default for Slot<T> {
  fn default() -> Self {
    Slot { data: None, err: None }
  }
}

impl<T> Slot<T> {
  fn set(&mut self, r: Result<T, SharedString>) {
    match r {
      Ok(d) => {
        self.data = Some(d);
        self.err = None;
      }
      Err(e) => self.err = Some(e),
    }
  }
}

fn parse<T: DeserializeOwned>(got: &anyhow::Result<Value>, key: Option<&str>) -> Result<T, SharedString> {
  match got {
    Ok(v) => {
      let v = match key {
        Some(k) => v.get(k).cloned().unwrap_or(Value::Array(vec![])),
        None => v.clone(),
      };
      serde_json::from_value(v).map_err(|e| SharedString::from(format!("Bad reply from V1: {e}")))
    }
    Err(e) => Err(e.to_string().into()),
  }
}

// ---------------------------------------------------------------------------- permissions

type Perm = (&'static str, &'static str, &'static str);

/// Discord's permission editor, group by group.
const PERM_GROUPS: &[(&str, &[Perm])] = &[
  (
    "General Server Permissions",
    &[
      ("ViewChannel", "View Channels", "Allows members to view channels by default (excluding private channels)."),
      ("ManageChannels", "Manage Channels", "Allows members to create, edit, or delete channels."),
      ("ManageRoles", "Manage Roles", "Allows members to create new roles and edit or delete roles lower than their highest role. Also allows members to change permissions of individual channels that they have access to."),
      ("CreateGuildExpressions", "Create Expressions", "Allows members to add custom emoji, stickers, and sounds in this server."),
      ("ManageGuildExpressions", "Manage Expressions", "Allows members to edit or remove custom emoji, stickers, and sounds in this server."),
      ("ViewAuditLog", "View Audit Log", "Allows members to view a record of who made which changes in this server."),
      ("ViewGuildInsights", "View Server Insights", "Allows members to view Server Insights, which shows data on community growth, engagement, and more."),
      ("ManageWebhooks", "Manage Webhooks", "Allows members to create, edit, or delete webhooks, which can post messages from other apps or sites into this server."),
      ("ManageGuild", "Manage Server", "Allows members to change this server's name, view all invites, add apps to this server and create and update AutoMod rules."),
    ],
  ),
  (
    "Membership Permissions",
    &[
      ("CreateInstantInvite", "Create Invite", "Allows members to invite new people to this server."),
      ("ChangeNickname", "Change Nickname", "Allows members to change their own nickname, a custom name for just this server."),
      ("ManageNicknames", "Manage Nicknames", "Allows members to change the nicknames of other members."),
      ("KickMembers", "Kick Members", "Kick will remove other members from this server. Kicked members will be able to rejoin if they have another invite."),
      ("BanMembers", "Ban Members", "Allows members to permanently ban and delete the message history of other members from this server."),
      ("ModerateMembers", "Time out members", "When you put a user in timeout they will not be able to send messages in chat, reply within threads, react to messages, or speak in voice or Stage channels."),
    ],
  ),
  (
    "Text Channel Permissions",
    &[
      ("SendMessages", "Send Messages and Create Posts", "Allows members to send messages in text channels and create posts in forum channels."),
      ("SendMessagesInThreads", "Send Messages in Threads and Posts", "Allows members to send messages in threads and in posts on forum channels."),
      ("CreatePublicThreads", "Create Public Threads", "Allows members to create threads that everyone in a channel can view."),
      ("CreatePrivateThreads", "Create Private Threads", "Allows members to create invite-only threads."),
      ("EmbedLinks", "Embed Links", "Allows links that members share to show embedded content in text channels."),
      ("AttachFiles", "Attach Files", "Allows members to upload files or media in text channels."),
      ("AddReactions", "Add Reactions", "Allows members to add new emoji reactions to a message."),
      ("UseExternalEmojis", "Use External Emoji", "Allows members to use emoji from other servers, if they're a Discord Nitro member."),
      ("UseExternalStickers", "Use External Stickers", "Allows members to use stickers from other servers, if they're a Discord Nitro member."),
      ("MentionEveryone", "Mention @everyone, @here, and All Roles", "Allows members to use @everyone (everyone in the server) or @here (only online members in that channel). They can also @mention all roles, even if the role's \"Allow anyone to mention this role\" permission is disabled."),
      ("ManageMessages", "Manage Messages", "Allows members to delete messages by other members."),
      ("PinMessages", "Pin Messages", "Allows members to pin or unpin any message."),
      ("BypassSlowmode", "Bypass Slowmode", "Allows members to send messages without being affected by slowmode."),
      ("ManageThreads", "Manage Threads and Posts", "Allows members to rename, delete, close, and turn on slow mode for threads and posts."),
      ("ReadMessageHistory", "Read Message History", "Allows members to read previous messages sent in channels."),
      ("SendTTSMessages", "Send Text-to-Speech Messages", "Allows members to send text-to-speech messages by starting a message with /tts."),
      ("SendVoiceMessages", "Send Voice Messages", "Allows members to send voice messages."),
      ("SendPolls", "Create Polls", "Allows members to create polls."),
    ],
  ),
  (
    "Voice Channel Permissions",
    &[
      ("Connect", "Connect", "Allows members to join voice channels and hear others."),
      ("Speak", "Speak", "Allows members to talk in voice channels."),
      ("Stream", "Video", "Allows members to share their video, screen share, or stream a game in this server."),
      ("UseSoundboard", "Use Soundboard", "Allows members to send sounds from server soundboard."),
      ("UseExternalSounds", "Use External Sounds", "Allows members to use sounds from other servers, if they're a Discord Nitro member."),
      ("UseVAD", "Use Voice Activity", "Allows members to speak in voice channels by simply talking. If disabled, members are required to use Push-to-talk."),
      ("PrioritySpeaker", "Priority Speaker", "Allows members to be more easily heard in voice channels."),
      ("MuteMembers", "Mute Members", "Allows members to mute other members in voice channels for everyone."),
      ("DeafenMembers", "Deafen Members", "Allows members to deafen other members in voice channels."),
      ("MoveMembers", "Move Members", "Allows members to disconnect or move other members between voice channels that the member with this permission has access to."),
      ("SetVoiceChannelStatus", "Set Voice Channel Status", "Allows members to create and edit voice channel status."),
    ],
  ),
  (
    "Apps Permissions",
    &[
      ("UseApplicationCommands", "Use Application Commands", "Allows members to use commands from applications, including slash commands and context menu commands."),
      ("UseEmbeddedActivities", "Use Activities", "Allows members to use Activities in this server."),
      ("UseExternalApps", "Use External Apps", "Allows apps that members have added to their account to post messages in this server."),
    ],
  ),
  ("Stage Channel Permissions", &[("RequestToSpeak", "Request to Speak", "Allow requests to speak in Stage channels. Stage moderators manually approve or deny each request.")]),
  (
    "Events Permissions",
    &[
      ("CreateEvents", "Create Events", "Allows members to create events."),
      ("ManageEvents", "Manage Events", "Allows members to edit and cancel events."),
    ],
  ),
  (
    "Advanced Permissions",
    &[(
      "Administrator",
      "Administrator",
      "Members with this permission will have every permission and will also bypass all channel specific permissions or restrictions (for example, these members would get access to all private channels). This is a dangerous permission to grant.",
    )],
  ),
];

/// discord.js reports one bit under two names; toggle them together.
fn alias(p: &str) -> Option<&'static str> {
  match p {
    "ManageGuildExpressions" => Some("ManageEmojisAndStickers"),
    _ => None,
  }
}

// ---------------------------------------------------------------------------- state

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sec {
  Overview,
  Roles,
  Emojis,
  Stickers,
  Webhooks,
  Audit,
  Bans,
  Invites,
}

impl Sec {
  fn key(self) -> &'static str {
    match self {
      Sec::Overview => "overview",
      Sec::Roles => "roles",
      Sec::Emojis => "emojis",
      Sec::Stickers => "stickers",
      Sec::Webhooks => "webhooks",
      Sec::Audit => "audit",
      Sec::Bans => "bans",
      Sec::Invites => "invites",
    }
  }
  fn from(k: &str) -> Self {
    match k {
      "roles" => Sec::Roles,
      "emojis" | "emoji" => Sec::Emojis,
      "stickers" => Sec::Stickers,
      "webhooks" | "integrations" => Sec::Webhooks,
      "audit" => Sec::Audit,
      "bans" => Sec::Bans,
      "invites" => Sec::Invites,
      _ => Sec::Overview,
    }
  }
  fn nav(self) -> &'static str {
    match self {
      Sec::Overview => "Overview",
      Sec::Roles => "Roles",
      Sec::Emojis => "Emoji",
      Sec::Stickers => "Stickers",
      Sec::Webhooks => "Integrations",
      Sec::Audit => "Audit Log",
      Sec::Bans => "Bans",
      Sec::Invites => "Invites",
    }
  }
}

/// Discord's settings sidebar groups (None = the server's name).
const NAV: &[(Option<&str>, &[Sec])] = &[
  (None, &[Sec::Overview, Sec::Roles, Sec::Emojis, Sec::Stickers]),
  (Some("Apps"), &[Sec::Webhooks]),
  (Some("Moderation"), &[Sec::Audit, Sec::Bans]),
  (Some("User Management"), &[Sec::Invites]),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dd {
  AfkCh,
  AfkT,
  SysCh,
  InvCh,
  InvAge,
}

const AFK_TIMES: [(i64, &str); 5] = [(60, "1 minute"), (300, "5 minutes"), (900, "15 minutes"), (1800, "30 minutes"), (3600, "1 hour")];
const INV_AGES: [(i64, &str); 7] = [(1800, "30 minutes"), (3600, "1 hour"), (21600, "6 hours"), (43200, "12 hours"), (86400, "1 day"), (604800, "7 days"), (0, "Never")];

#[derive(Clone, PartialEq, Default)]
struct OvForm {
  afk: String,
  afk_t: i64,
  sys: String,
  notif: i64,
  verif: i64,
  explicit: i64,
}

impl OvForm {
  fn of(o: &Overview) -> Self {
    OvForm {
      afk: o.afk_channel.clone().unwrap_or_default(),
      afk_t: o.afk_timeout,
      sys: o.system_channel.clone().unwrap_or_default(),
      notif: o.default_message_notifications,
      verif: o.verification_level,
      explicit: o.explicit_content_filter,
    }
  }
}

#[derive(Clone, PartialEq, Default)]
struct RoleForm {
  color: Option<String>,
  hoist: bool,
  mentionable: bool,
  perms: BTreeSet<String>,
}

impl RoleForm {
  fn of(r: &Role) -> Self {
    RoleForm { color: r.color.as_deref().and_then(norm_hex), hoist: r.hoist, mentionable: r.mentionable, perms: r.perms.iter().cloned().collect() }
  }
}

#[derive(Clone, Copy, PartialEq)]
enum RoleTab {
  Display,
  Perms,
}

#[derive(Clone)]
enum Act {
  DeleteRole(String),
  DeleteEmoji(String),
  DeleteSticker(String),
  RenameEmoji(String),
  Upload(Sec, String),
  RevokeInvite(String),
  Unban(String),
  DeleteWebhook(String),
}

struct Modal {
  title: SharedString,
  label: Option<SharedString>,
  body: Option<SharedString>,
  input: Option<SharedString>,
  ok: SharedString,
  cancel: SharedString,
  danger: bool,
  act: Act,
}

#[derive(Clone, Copy)]
enum Pick {
  Icon,
  Emoji,
  Sticker,
}

pub struct ServerSettings {
  store: Entity<Store>,
  gid: u64,
  sec: Sec,
  focus: FocusHandle,
  scroll: ScrollHandle,
  busy: HashSet<&'static str>,
  saving: bool,

  overview: Slot<Overview>,
  roles: Slot<Vec<Role>>,
  emojis: Slot<Vec<Emoji>>,
  stickers: Slot<Vec<Sticker>>,
  invites: Slot<Vec<Invite>>,
  bans: Slot<Vec<Ban>>,
  audit: Slot<Vec<Entry>>,
  webhooks: Slot<Vec<Webhook>>,

  o_name: Entity<InputState>,
  o_desc: Entity<TextareaState>,
  o_form: OvForm,
  o_icon: Option<(String, Arc<RenderImage>)>,

  role_open: Option<String>,
  role_tab: RoleTab,
  r_name: Entity<InputState>,
  r_hex: Entity<InputState>,
  r_form: RoleForm,

  q_roles: Entity<InputState>,
  q_perms: Entity<InputState>,
  q_bans: Entity<InputState>,

  inv_ch: Option<String>,
  inv_age: i64,
  inv_made: Option<String>,
  inv_modal: bool,

  audit_open: HashSet<String>,
  dd: Option<Dd>,
  dd_closed: Option<(Dd, Instant)>,
  nag: Option<Instant>,
  modal: Option<Modal>,
  m_input: Entity<InputState>,
  _tick: Task<()>,
  _subs: Vec<Subscription>,
}

impl ServerSettings {
  pub fn new(store: Entity<Store>, gid: u64, section: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let focus = cx.focus_handle();
    window.focus(&focus, cx);
    let input = |ph: &str, window: &mut Window, cx: &mut Context<Self>| {
      let ph = ph.to_string();
      cx.new(|cx| InputState::new(window, cx).placeholder(ph))
    };
    let o_name = input("", window, cx);
    let o_desc = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8).placeholder("Tell people what this server is about"));
    let r_name = input("", window, cx);
    let r_hex = input("#99aab5", window, cx);
    let q_roles = input("Search Roles", window, cx);
    let q_perms = input("Search permissions", window, cx);
    let q_bans = input("Search Bans by User ID or Username", window, cx);
    let m_input = input("", window, cx);
    let mut subs = vec![];
    for e in [&o_name, &r_name, &q_roles, &q_perms, &q_bans] {
      subs.push(cx.subscribe_in(e, window, |_, _, ev: &InputEvent, _, cx| {
        if matches!(ev, InputEvent::Change) {
          cx.notify();
        }
      }));
    }
    subs.push(cx.subscribe_in(&o_desc, window, |_, _, ev: &InputEvent, _, cx| {
      if matches!(ev, InputEvent::Change) {
        cx.notify();
      }
    }));
    subs.push(cx.subscribe_in(&r_hex, window, |this, input, ev: &InputEvent, _, cx| {
      if matches!(ev, InputEvent::Change) {
        if let Some(h) = norm_hex(&input.read(cx).value()) {
          this.r_form.color = Some(h);
          cx.notify();
        }
      }
    }));
    subs.push(cx.subscribe_in(&m_input, window, |this, _, ev: &InputEvent, window, cx| {
      if matches!(ev, InputEvent::PressEnter { .. }) {
        this.confirm(window, cx);
      }
    }));
    // invite expiry countdowns tick every second while Invites is open
    let tick = cx.spawn(async move |this, cx| {
      loop {
        cx.background_executor().timer(Duration::from_millis(1000)).await;
        let alive = this.update(cx, |this, cx| {
          if this.sec == Sec::Invites && this.invites.data.as_ref().is_some_and(|l| l.iter().any(|i| i.expires.is_some())) {
            cx.notify();
          }
        });
        if alive.is_err() {
          break;
        }
      }
    });
    let sec = Sec::from(section);
    let inv_ch = {
      let s = store.read(cx);
      s.cid.filter(|c| s.guild(gid).is_some_and(|g| g.channels.iter().any(|x| x.id == *c && matches!(x.kind, Kind::Text | Kind::News)))).map(|c| c.to_string())
    };
    let mut this = ServerSettings {
      store,
      gid,
      sec,
      focus,
      scroll: ScrollHandle::new(),
      busy: HashSet::new(),
      saving: false,
      overview: Slot::default(),
      roles: Slot::default(),
      emojis: Slot::default(),
      stickers: Slot::default(),
      invites: Slot::default(),
      bans: Slot::default(),
      audit: Slot::default(),
      webhooks: Slot::default(),
      o_name,
      o_desc,
      o_form: OvForm::default(),
      o_icon: None,
      role_open: None,
      role_tab: RoleTab::Display,
      r_name,
      r_hex,
      r_form: RoleForm::default(),
      q_roles,
      q_perms,
      q_bans,
      inv_ch,
      inv_age: 604800,
      inv_made: None,
      inv_modal: false,
      audit_open: HashSet::new(),
      dd: None,
      dd_closed: None,
      nag: None,
      modal: None,
      m_input,
      _tick: tick,
      _subs: subs,
    };
    this.load(sec, window, cx);
    this
  }

  fn close(&mut self, cx: &mut Context<Self>) {
    self.store.update(cx, |s, cx| s.close_server_settings(cx));
  }

  fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    window.focus(&self.focus, cx);
    if self.dd.take().is_some() {
      cx.notify();
    } else if self.modal.take().is_some() || std::mem::take(&mut self.inv_modal) {
      cx.notify();
    } else if !self.blocked(cx) {
      self.close(cx);
    }
  }

  fn dirty(&self, cx: &Context<Self>) -> bool {
    match self.sec {
      Sec::Overview => self.overview_dirty(cx),
      Sec::Roles => self.role_open.is_some() && self.role_dirty(cx),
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

  fn notice(&self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
    let text = text.into();
    self.store.update(cx, |s, cx| s.notice(text, cx));
  }

  fn go(&mut self, sec: Sec, window: &mut Window, cx: &mut Context<Self>) {
    if self.blocked(cx) {
      return;
    }
    self.sec = sec;
    self.role_open = None;
    self.dd = None;
    self.inv_made = None;
    self.inv_modal = false;
    self.scroll.set_offset(point(px(0.), px(0.)));
    self.load(sec, window, cx);
    cx.notify();
  }

  fn load(&mut self, sec: Sec, window: &mut Window, cx: &mut Context<Self>) {
    if sec == Sec::Roles && self.overview.data.is_none() {
      self.load(Sec::Overview, window, cx);
    }
    if !self.busy.insert(sec.key()) {
      return;
    }
    let fut = self.store.read(cx).api.get::<Value>(format!("/guilds/{}/manage/{}", self.gid, sec.key()));
    cx.spawn_in(window, async move |this, cx| {
      let got = fut.await;
      this
        .update_in(cx, |this, window, cx| {
          this.busy.remove(sec.key());
          this.loaded(sec, got, window, cx);
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  fn loaded(&mut self, sec: Sec, got: anyhow::Result<Value>, window: &mut Window, cx: &mut Context<Self>) {
    match sec {
      Sec::Overview => {
        let r = parse::<Overview>(&got, None);
        if let Ok(o) = &r {
          self.fill_overview(o, window, cx);
        }
        self.overview.set(r);
      }
      Sec::Roles => self.roles.set(parse(&got, Some("roles"))),
      Sec::Emojis => self.emojis.set(parse(&got, Some("emojis"))),
      Sec::Stickers => self.stickers.set(parse(&got, Some("stickers"))),
      Sec::Invites => self.invites.set(parse(&got, Some("invites"))),
      Sec::Bans => self.bans.set(parse(&got, Some("bans"))),
      Sec::Audit => self.audit.set(parse(&got, Some("entries"))),
      Sec::Webhooks => self.webhooks.set(parse(&got, Some("webhooks"))),
    }
  }

  /// A write under `/guilds/{gid}/manage/`; `ok` runs with the reply, failures become a toast.
  fn send(&mut self, method: reqwest::Method, path: String, body: Option<Value>, window: &mut Window, cx: &mut Context<Self>, ok: impl FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static) {
    let fut = self.store.read(cx).api.send(method, format!("/guilds/{}/manage/{path}", self.gid), body);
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

  // ------------------------------------------------------------ overview

  fn fill_overview(&mut self, o: &Overview, window: &mut Window, cx: &mut Context<Self>) {
    self.o_form = OvForm::of(o);
    self.o_icon = None;
    let (name, desc) = (o.name.clone(), o.description.clone().unwrap_or_default());
    self.o_name.update(cx, |i, cx| i.set_value(name, window, cx));
    self.o_desc.update(cx, |i, cx| i.set_value(desc, window, cx));
  }

  fn overview_dirty(&self, cx: &Context<Self>) -> bool {
    let Some(o) = &self.overview.data else { return false };
    self.o_icon.is_some()
      || self.o_form != OvForm::of(o)
      || self.o_name.read(cx).value().as_ref() != o.name
      || self.o_desc.read(cx).value().as_ref() != o.description.as_deref().unwrap_or("")
  }

  fn save_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let Some(o) = self.overview.data.clone() else { return };
    let name = self.o_name.read(cx).value().trim().to_string();
    if name.len() < 2 {
      return self.notice("Server name must be at least 2 characters", cx);
    }
    let desc = self.o_desc.read(cx).value().to_string();
    let was = OvForm::of(&o);
    let f = self.o_form.clone();
    // only what changed, so untouched settings are never rewritten
    let mut b = serde_json::Map::new();
    if name != o.name {
      b.insert("name".into(), json!(name));
    }
    if desc != o.description.clone().unwrap_or_default() {
      b.insert("description".into(), json!(desc));
    }
    if let Some((data, _)) = &self.o_icon {
      b.insert("icon".into(), json!(data));
    }
    if f.afk != was.afk {
      b.insert("afkChannel".into(), json!(f.afk));
    }
    if f.afk_t != was.afk_t {
      b.insert("afkTimeout".into(), json!(f.afk_t));
    }
    if f.sys != was.sys {
      b.insert("systemChannel".into(), json!(f.sys));
    }
    if f.notif != was.notif {
      b.insert("defaultMessageNotifications".into(), json!(f.notif));
    }
    if f.verif != was.verif {
      b.insert("verificationLevel".into(), json!(f.verif));
    }
    if f.explicit != was.explicit {
      b.insert("explicitContentFilter".into(), json!(f.explicit));
    }
    self.send(reqwest::Method::PATCH, "overview".into(), Some(Value::Object(b)), window, cx, |this, v, window, cx| {
      let r = parse::<Overview>(&Ok(v), None);
      if let Ok(o) = &r {
        this.fill_overview(o, window, cx);
      }
      this.overview.set(r);
      this.notice("Saved", cx);
    });
  }

  fn pick_image(&mut self, what: Pick, window: &mut Window, cx: &mut Context<Self>) {
    let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Select".into()) });
    let scale = window.scale_factor();
    cx.spawn_in(window, async move |this, cx| {
      let Ok(Ok(Some(paths))) = rx.await else { return };
      let Some(path) = paths.into_iter().next() else { return };
      let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("emoji").chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).take(32).collect::<String>();
      let job = cx.background_executor().spawn(async move {
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let data = format!("data:{};base64,{}", mime(&path), b64(&bytes));
        let pv = if matches!(what, Pick::Icon) { preview(&bytes, (100. * scale).ceil() as u32) } else { None };
        Ok::<_, String>((data, pv, bytes.len()))
      });
      let got = job.await;
      this
        .update_in(cx, |this, window, cx| {
          match got {
            Err(e) => this.notice(e, cx),
            Ok((data, pv, len)) => match what {
              Pick::Icon => match pv {
                Some(pv) => this.o_icon = Some((data, pv)),
                None => this.notice("That file isn't an image", cx),
              },
              Pick::Emoji | Pick::Sticker => {
                let (sec, cap, noun) = if matches!(what, Pick::Emoji) { (Sec::Emojis, 256, "Emoji") } else { (Sec::Stickers, 512, "Sticker") };
                if len > cap * 1024 {
                  this.notice(format!("{noun} must be under {cap} KB"), cx);
                } else {
                  this.open_modal(
                    Modal {
                      title: format!("Upload {noun}").into(),
                      label: Some("Name".into()),
                      body: None,
                      input: Some(stem.into()),
                      ok: "Upload".into(),
                      cancel: "Cancel".into(),
                      danger: false,
                      act: Act::Upload(sec, data),
                    },
                    window,
                    cx,
                  );
                }
              }
            },
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  // ------------------------------------------------------------ roles

  fn open_role(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
    if self.role_open.as_ref() != Some(&id) && self.blocked(cx) {
      return;
    }
    let Some(r) = self.roles.data.as_ref().and_then(|rs| rs.iter().find(|r| r.id == id)).cloned() else { return };
    self.fill_role(&r, window, cx);
    self.role_tab = if r.id == self.gid.to_string() { RoleTab::Perms } else { RoleTab::Display };
    self.role_open = Some(id);
    self.q_perms.update(cx, |i, cx| i.set_value("", window, cx));
    self.scroll.set_offset(point(px(0.), px(0.)));
    cx.notify();
  }

  fn fill_role(&mut self, r: &Role, window: &mut Window, cx: &mut Context<Self>) {
    self.r_form = RoleForm::of(r);
    let (name, hx) = (r.name.clone(), self.r_form.color.clone().unwrap_or_default());
    self.r_name.update(cx, |i, cx| i.set_value(name, window, cx));
    self.r_hex.update(cx, |i, cx| i.set_value(hx, window, cx));
  }

  fn cur_role(&self) -> Option<&Role> {
    let id = self.role_open.as_ref()?;
    self.roles.data.as_ref()?.iter().find(|r| &r.id == id)
  }

  fn role_dirty(&self, cx: &Context<Self>) -> bool {
    let Some(r) = self.cur_role() else { return false };
    self.r_form != RoleForm::of(r) || (r.id != self.gid.to_string() && self.r_name.read(cx).value().trim() != r.name)
  }

  fn save_role(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let Some(r) = self.cur_role().cloned() else { return };
    let everyone = r.id == self.gid.to_string();
    let mut b = json!({ "perms": self.r_form.perms.iter().collect::<Vec<_>>() });
    if !everyone {
      let name = self.r_name.read(cx).value().trim().to_string();
      if name.is_empty() {
        return self.notice("Role name can't be empty", cx);
      }
      b["name"] = json!(name);
      b["color"] = json!(self.r_form.color.clone().unwrap_or_default());
      b["hoist"] = json!(self.r_form.hoist);
      b["mentionable"] = json!(self.r_form.mentionable);
    }
    self.send(reqwest::Method::PATCH, format!("roles/{}", r.id), Some(b), window, cx, |this, v, window, cx| {
      if let Ok(nr) = serde_json::from_value::<Role>(v) {
        if let Some(list) = &mut this.roles.data {
          if let Some(slot) = list.iter_mut().find(|x| x.id == nr.id) {
            *slot = nr.clone();
          }
        }
        if this.role_open.as_deref() == Some(nr.id.as_str()) {
          this.fill_role(&nr, window, cx);
        }
      }
      this.notice("Saved", cx);
    });
  }

  fn create_role(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.send(reqwest::Method::POST, "roles".into(), Some(json!({ "name": "new role" })), window, cx, |this, v, window, cx| {
      if let Ok(nr) = serde_json::from_value::<Role>(v) {
        let id = nr.id.clone();
        // new roles sit just above @everyone
        let list = this.roles.data.get_or_insert_with(Vec::new);
        let at = list.len().saturating_sub(1);
        list.insert(at, nr);
        this.open_role(id, window, cx);
      }
      this.load(Sec::Roles, window, cx);
    });
  }

  // ------------------------------------------------------------ modal

  fn open_modal(&mut self, m: Modal, window: &mut Window, cx: &mut Context<Self>) {
    if let Some(v) = &m.input {
      let v = v.clone();
      self.m_input.update(cx, |i, cx| {
        i.set_value(v, window, cx);
        i.focus(window, cx);
      });
    } else {
      window.focus(&self.focus, cx);
    }
    self.modal = Some(m);
    cx.notify();
  }

  fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let Some(m) = self.modal.take() else { return };
    window.focus(&self.focus, cx);
    let name = self.m_input.read(cx).value().trim().to_string();
    use reqwest::Method as M;
    let reload = |sec: Sec, msg: Option<&'static str>| {
      move |this: &mut Self, _: Value, window: &mut Window, cx: &mut Context<Self>| {
        if let Some(m) = msg {
          this.notice(m, cx);
        }
        this.load(sec, window, cx);
      }
    };
    match m.act {
      Act::DeleteRole(id) => self.send(M::DELETE, format!("roles/{id}"), None, window, cx, |this, _, window, cx| {
        this.role_open = None;
        this.notice("Role deleted", cx);
        this.load(Sec::Roles, window, cx);
      }),
      Act::DeleteEmoji(id) => self.send(M::DELETE, format!("emojis/{id}"), None, window, cx, reload(Sec::Emojis, None)),
      Act::DeleteSticker(id) => self.send(M::DELETE, format!("stickers/{id}"), None, window, cx, reload(Sec::Stickers, None)),
      Act::RenameEmoji(id) => {
        if name.chars().count() < 2 {
          return self.notice("Emoji names must be at least 2 characters long", cx);
        }
        self.send(M::PATCH, format!("emojis/{id}"), Some(json!({ "name": name })), window, cx, reload(Sec::Emojis, None))
      }
      Act::Upload(sec, data) => {
        if name.chars().count() < 2 {
          return self.notice("Names must be at least 2 characters long", cx);
        }
        self.send(M::POST, sec.key().into(), Some(json!({ "name": name, "image": data })), window, cx, reload(sec, Some("Uploaded")))
      }
      Act::RevokeInvite(code) => self.send(M::DELETE, format!("invites/{code}"), None, window, cx, reload(Sec::Invites, None)),
      Act::Unban(id) => self.send(M::DELETE, format!("bans/{id}"), None, window, cx, reload(Sec::Bans, Some("Ban revoked"))),
      Act::DeleteWebhook(id) => self.send(M::DELETE, format!("webhooks/{id}"), None, window, cx, reload(Sec::Webhooks, None)),
    }
  }

  fn ask(&mut self, title: impl Into<SharedString>, body: impl Into<SharedString>, ok: &str, act: Act, window: &mut Window, cx: &mut Context<Self>) {
    self.open_modal(Modal { title: title.into(), label: None, body: Some(body.into()), input: None, ok: ok.to_string().into(), cancel: "Cancel".into(), danger: true, act }, window, cx);
  }

  // ------------------------------------------------------------ dropdowns

  fn toggle_dd(&mut self, d: Dd, cx: &mut Context<Self>) {
    // the click that closed it (mouse-down outside) shouldn't reopen it
    if let Some((c, at)) = self.dd_closed.take() {
      if c == d && at.elapsed() < Duration::from_millis(400) {
        return;
      }
    }
    self.dd = if self.dd == Some(d) { None } else { Some(d) };
    cx.notify();
  }

  fn pick(&mut self, d: Dd, v: &str) {
    let n = v.parse::<i64>().unwrap_or(0);
    match d {
      Dd::AfkCh => self.o_form.afk = v.to_string(),
      Dd::AfkT => self.o_form.afk_t = n,
      Dd::SysCh => self.o_form.sys = v.to_string(),
      Dd::InvCh => self.inv_ch = Some(v.to_string()),
      Dd::InvAge => self.inv_age = n,
    }
  }

  fn select(&self, d: Dd, w: f32, opts: Vec<(String, SharedString)>, cur: &str, cx: &mut Context<Self>) -> AnyElement {
    let shown = opts.iter().find(|(v, _)| v == cur).map(|(_, l)| l.clone()).unwrap_or_else(|| "Select".into());
    let open = self.dd == Some(d);
    let name: &'static str = match d {
      Dd::AfkCh => "dd-afk",
      Dd::AfkT => "dd-afkt",
      Dd::SysCh => "dd-sys",
      Dd::InvCh => "dd-ich",
      Dd::InvAge => "dd-iage",
    };
    let mut wrap = div().w(px(w)).flex_none().relative().flex().flex_col().child(
      field()
        .id(name)
        .cursor_pointer()
        .gap(px(8.))
        .when(self.inv_modal, |f| f.bg(t::bg()))
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_dd(d, cx)))
        .child(div().flex_1().min_w_0().truncate().child(shown))
        .child(icon("caret", 18.).text_color(t::subtle()).when(open, |s| s.with_transformation(gpui::Transformation::rotate(gpui::radians(std::f32::consts::PI))))),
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
          .rounded(px(4.))
          .cursor_pointer()
          .when(on, |s| s.bg(t::sel()).text_color(t::white()))
          .when(!on, |s| s.text_color(t::text()).hover(|s| s.bg(t::hover())))
          .on_click(cx.listener(move |this, _, _, cx| {
            this.pick(d, &v);
            this.dd = None;
            cx.notify();
          }))
          .child(div().flex_1().min_w_0().truncate().child(l))
      });
      // anchored takes its origin from this absolutely placed box, 4 px under the field
      wrap = wrap.child(div().absolute().left_0().top(px(44.)).child(
        deferred(
          anchored().snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(
            div()
              .id((name, 9999usize))
              .occlude()
              .w(px(w))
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

  // ------------------------------------------------------------ pieces

  fn input_field(&self, e: &Entity<InputState>, disabled: bool) -> Div {
    field().child(div().flex_1().min_w_0().child(Input::new(e).appearance(false).text_size(px(16.)).px(px(0.)).disabled(disabled)))
  }

  fn search_field(&self, e: &Entity<InputState>) -> Div {
    field().gap(px(8.)).child(div().flex_1().min_w_0().child(Input::new(e).appearance(false).text_size(px(16.)).px(px(0.)))).child(icon("search", 18.).text_color(t::subtle()))
  }

  fn radio(&self, id: (&'static str, usize), on: bool, title: &str, desc: Option<&str>, f: impl Fn(&mut Self) + 'static, cx: &mut Context<Self>) -> AnyElement {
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
      .on_click(cx.listener(move |this, _, _, cx| {
        f(this);
        cx.notify();
      }))
      .child(if on {
        div().flex_none().size(px(20.)).rounded_full().bg(t::accent()).flex().items_center().justify_center().child(div().size(px(8.)).rounded_full().bg(t::white()))
      } else {
        div().flex_none().size(px(20.)).rounded_full().border_2().border_color(t::subtle())
      })
      .child(
        div()
          .flex()
          .flex_col()
          .child(div().font_weight(FontWeight::MEDIUM).text_color(if on { t::white() } else { t::strong() }).child(title.to_string()))
          .children(desc.map(|d| note(d.to_string()).mt(px(2.)))),
      )
      .into_any_element()
  }

  fn face(&self, url: Option<&str>, size: f32, shape: Shape, window: &Window, cx: &mut Context<Self>) -> AnyElement {
    let http = self.store.read(cx).http.clone();
    let viewer = cx.entity_id();
    let im = url.filter(|u| !u.is_empty()).and_then(|u| Images::shaped(cx, &http, u, size, window.scale_factor(), shape, viewer));
    match im {
      Some(i) => img(i).size(px(size)).flex_none().into_any_element(),
      None => div().size(px(size)).flex_none().rounded_full().bg(t::raise()).into_any_element(),
    }
  }

  fn status<T>(&self, slot: &Slot<T>) -> Option<AnyElement> {
    match (&slot.data, &slot.err) {
      (None, None) => Some(note("Loading…").into_any_element()),
      (None, Some(e)) => Some(self.err_box(e.clone()).into_any_element()),
      _ => None,
    }
  }

  fn err_box(&self, e: SharedString) -> Div {
    div().mb(px(16.)).p(px(12.)).rounded(px(8.)).bg(rgba(0xda3e4429)).text_size(px(14.)).text_color(t::strong()).child(e)
  }

  fn table_head(cols: &[(&'static str, Option<f32>)]) -> Div {
    let mut row = div().flex().items_center().gap(px(16.)).px(px(8.)).pb(px(8.)).mb(px(4.)).border_b_1().border_color(t::line());
    for (name, w) in cols {
      let c = div().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::muted()).child(name.to_uppercase());
      row = row.child(match w {
        Some(w) => c.w(px(*w)).flex_none(),
        None => c.flex_1().min_w_0(),
      });
    }
    row
  }

  fn save_bar(&self, which: Sec, cx: &mut Context<Self>) -> AnyElement {
    let saving = self.saving;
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
      .child(button("ss-reset", "Reset", Btn::Link).on_click(cx.listener(move |this, _, window, cx| {
        if which == Sec::Overview {
          if let Some(o) = this.overview.data.clone() {
            this.fill_overview(&o, window, cx);
          }
        } else if let Some(r) = this.cur_role().cloned() {
          this.fill_role(&r, window, cx);
        }
        cx.notify();
      })))
      .child(button("ss-save", if saving { "Saving…" } else { "Save Changes" }, Btn::Green).on_click(cx.listener(move |this, _, window, cx| {
        if this.saving {
          return;
        }
        if which == Sec::Overview { this.save_overview(window, cx) } else { this.save_role(window, cx) }
      })))
      .into_any_element()
  }

  // ------------------------------------------------------------ sections

  fn sec_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Server Overview").into_any_element()];
    if let Some(s) = self.status(&self.overview) {
      out.push(s);
      return out;
    }
    if let Some(e) = self.overview.err.clone() {
      out.push(self.err_box(e).into_any_element());
    }
    let o = self.overview.data.clone().unwrap_or_default();
    let (voice, text): (Vec<(String, SharedString)>, Vec<(String, SharedString)>) = {
      let s = self.store.read(cx);
      let g = s.guild(self.gid);
      let chs = |f: fn(Kind) -> bool| g.map(|g| g.channels.iter().filter(|c| !c.thread && f(c.kind)).map(|c| (c.id.to_string(), c.name.clone())).collect::<Vec<_>>()).unwrap_or_default();
      (chs(|k| k == Kind::Voice), chs(|k| matches!(k, Kind::Text | Kind::News)))
    };
    // icon
    let face = match &self.o_icon {
      Some((_, pv)) => img(pv.clone()).size(px(100.)).into_any_element(),
      None => match o.icon.as_deref() {
        Some(u) => self.face(Some(u), 100., Shape::Circle, window, cx),
        None => div().size(px(100.)).rounded_full().bg(t::accent()).flex().items_center().justify_center().text_size(px(28.)).font_weight(FontWeight::SEMIBOLD).text_color(t::white()).child(initials(&o.name)).into_any_element(),
      },
    };
    let icon_box = div()
      .id("ov-icon")
      .group("ovicon")
      .relative()
      .size(px(100.))
      .flex_none()
      .cursor_pointer()
      .on_click(cx.listener(|this, _, window, cx| this.pick_image(Pick::Icon, window, cx)))
      .child(face)
      .child(
        div()
          .absolute()
          .inset_0()
          .rounded_full()
          .bg(rgba(0x000000a0))
          .flex()
          .items_center()
          .justify_center()
          .text_size(px(10.))
          .line_height(px(12.))
          .font_weight(FontWeight::BOLD)
          .text_color(t::white())
          .opacity(0.)
          .group_hover("ovicon", |s| s.opacity(1.))
          .child("CHANGE ICON"),
      )
      .child(div().absolute().top_0().right_0().size(px(28.)).rounded_full().bg(t::strong()).flex().items_center().justify_center().child(icon("image", 16.).text_color(t::bg())));
    out.push(
      div()
        .flex()
        .gap(px(20.))
        .child(div().flex().flex_col().items_center().gap(px(8.)).child(icon_box).child(div().text_size(px(12.)).text_color(t::muted()).child("Minimum Size: 128x128")))
        .child(
          div()
            .w(px(180.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(note("We recommend an image of at least 512x512 for the server."))
            .child(div().flex().child(button("ov-up", "Upload Image", Btn::Grey).on_click(cx.listener(|this, _, window, cx| this.pick_image(Pick::Icon, window, cx))))),
        )
        .child(div().flex_1().min_w_0().flex().flex_col().child(label("Server Name")).child(self.input_field(&self.o_name, false)))
        .into_any_element(),
    );
    out.push(divider().into_any_element());
    out.push(label("Server Description").into_any_element());
    out.push(div().px(px(12.)).py(px(10.)).rounded(px(8.)).bg(field_bg()).child(Textarea::new(&self.o_desc).appearance(false).text_size(px(16.)).p(px(0.))).into_any_element());
    out.push(divider().into_any_element());
    // inactive channel
    let mut afk_opts = vec![(String::new(), SharedString::from("No Inactive Channel"))];
    afk_opts.extend(voice);
    let afk_t = AFK_TIMES.iter().map(|(v, l)| (v.to_string(), SharedString::from(*l))).collect();
    let (afk, afk_tv) = (self.o_form.afk.clone(), self.o_form.afk_t.to_string());
    out.push(
      div()
        .flex()
        .gap(px(20.))
        .child(div().flex().flex_col().child(label("Inactive Channel")).child(self.select(Dd::AfkCh, 320., afk_opts, &afk, cx)))
        .child(div().flex().flex_col().child(label("Inactive Timeout")).child(self.select(Dd::AfkT, 320., afk_t, &afk_tv, cx)))
        .into_any_element(),
    );
    out.push(note("Automatically move members to this channel and mute them when they have been idle for longer than the inactive timeout. This does not affect browsers.").mt(px(8.)).into_any_element());
    out.push(divider().into_any_element());
    // system messages
    let mut sys_opts = vec![(String::new(), SharedString::from("No System Messages"))];
    sys_opts.extend(text);
    let sys = self.o_form.sys.clone();
    out.push(label("System Messages Channel").into_any_element());
    out.push(self.select(Dd::SysCh, 320., sys_opts, &sys, cx));
    out.push(note("This is the channel we send system event messages to. These can be turned off at any time.").mt(px(8.)).into_any_element());
    out.push(divider().into_any_element());
    // notifications
    out.push(label("Default Notification Settings").into_any_element());
    out.push(note("This will determine whether members who have not explicitly set their notification settings receive a notification for every message sent in this server or not.").mb(px(16.)).into_any_element());
    let n = self.o_form.notif;
    out.push(self.radio(("ov-n", 0), n == 0, "All Messages", None, |t| t.o_form.notif = 0, cx));
    out.push(self.radio(("ov-n", 1), n == 1, "Only @mentions", None, |t| t.o_form.notif = 1, cx));
    out.push(divider().into_any_element());
    // verification
    out.push(label("Verification Level").into_any_element());
    out.push(note("Members of the server must meet the following criteria before they can send messages in text channels, or initiate a direct message conversation. If a member has an assigned role this does not apply.").mb(px(16.)).into_any_element());
    const VER: [(&str, &str); 5] = [
      ("None", "Unrestricted"),
      ("Low", "Must have a verified email on their Discord account."),
      ("Medium", "Must also be registered on Discord for longer than 5 minutes."),
      ("High", "Must also be a member of this server for longer than 10 minutes."),
      ("Highest", "Must have a verified phone on their Discord account."),
    ];
    let v = self.o_form.verif;
    for (i, (t_, d)) in VER.iter().enumerate() {
      out.push(self.radio(("ov-v", i), v == i as i64, t_, Some(d), move |t| t.o_form.verif = i as i64, cx));
    }
    out.push(divider().into_any_element());
    // explicit media
    out.push(label("Explicit Image Filter").into_any_element());
    out.push(note("Automatically scan and delete media sent in this server that contains explicit content.").mb(px(16.)).into_any_element());
    const EXP: [(&str, &str); 3] = [
      ("Don't scan any media content", "Not recommended for any public server."),
      ("Scan media content from members without a role", "Recommended for servers that use roles for trusted members."),
      ("Scan media content from all members", "Recommended for when you want that squeaky clean shine."),
    ];
    let x = self.o_form.explicit;
    for (i, (t_, d)) in EXP.iter().enumerate() {
      out.push(self.radio(("ov-x", i), x == i as i64, t_, Some(d), move |t| t.o_form.explicit = i as i64, cx));
    }
    out.push(divider().into_any_element());
    out.push(label("Server Info").into_any_element());
    let stat = |k: &str, v: String| div().flex_1().p(px(12.)).rounded(px(8.)).bg(t::section()).flex().flex_col().gap(px(2.)).child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(t::muted()).child(k.to_uppercase())).child(div().font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(v));
    out.push(
      div()
        .flex()
        .gap(px(12.))
        .child(stat("Members", o.members.to_string()))
        .child(stat("Boosts", format!("{} (Level {})", o.boosts, o.tier)))
        .child(stat("Created", date(o.created)))
        .into_any_element(),
    );
    out
  }

  fn sec_roles(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    if self.role_open.is_some() && self.cur_role().is_some() {
      return self.sec_role_edit(window, cx);
    }
    let mut out = vec![h1("Roles").into_any_element(), note("Use roles to group your server members and assign permissions.").mb(px(20.)).into_any_element()];
    if let Some(s) = self.status(&self.roles) {
      out.push(s);
      return out;
    }
    if let Some(e) = self.roles.err.clone() {
      out.push(self.err_box(e).into_any_element());
    }
    let roles = self.roles.data.clone().unwrap_or_default();
    let everyone = self.gid.to_string();
    out.push(
      div()
        .id("role-everyone")
        .mb(px(24.))
        .p(px(16.))
        .rounded(px(8.))
        .bg(t::section())
        .flex()
        .items_center()
        .gap(px(16.))
        .cursor_pointer()
        .hover(|s| s.bg(t::menu()))
        .on_click(cx.listener({
          let id = everyone.clone();
          move |this, _, window, cx| this.open_role(id.clone(), window, cx)
        }))
        .child(div().size(px(40.)).flex_none().rounded_full().bg(t::raise()).flex().items_center().justify_center().child(icon("people", 22.).text_color(t::strong())))
        .child(div().flex_1().flex().flex_col().child(div().font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child("Default Permissions")).child(note("@everyone · applies to all server members")))
        .child(icon("caret", 20.).text_color(t::subtle()).with_transformation(gpui::Transformation::rotate(gpui::radians(-std::f32::consts::FRAC_PI_2))))
        .into_any_element(),
    );
    out.push(
      div()
        .flex()
        .gap(px(16.))
        .mb(px(16.))
        .child(self.search_field(&self.q_roles).flex_1())
        .child(button("role-new", "Create Role", Btn::Brand).h(px(40.)).on_click(cx.listener(|this, _, window, cx| this.create_role(window, cx))))
        .into_any_element(),
    );
    out.push(note("Members use the colour of the highest role they have on this list.").mb(px(16.)).into_any_element());
    let q = self.q_roles.read(cx).value().to_lowercase();
    let list: Vec<Role> = roles.into_iter().filter(|r| r.id != everyone && (q.is_empty() || r.name.to_lowercase().contains(&q))).collect();
    // Discord: "Roles – 13" over the list, members column on the right, a divider above every row
    let n = list.len();
    out.push(
      div()
        .flex()
        .items_center()
        .gap(px(16.))
        .px(px(8.))
        .pb(px(12.))
        .text_size(px(14.))
        .line_height(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t::strong())
        .child(div().flex_1().child(format!("Roles – {n}")))
        .child(div().w(px(120.)).flex_none().child("Members"))
        .child(div().w(px(32.)).flex_none())
        .into_any_element(),
    );
    if list.is_empty() {
      out.push(note("No roles found").p(px(8.)).into_any_element());
    }
    for (i, r) in list.into_iter().enumerate() {
      // no colour (0) shows Discord's default grey, as Discord does
      let col = r.color.as_deref().filter(|c| norm_hex(c).as_deref() != Some("#000000")).and_then(hex).unwrap_or_else(|| hex(DEFAULT_ROLE).unwrap());
      let id = r.id.clone();
      out.push(
        div()
          .id(("role", i))
          .group("ssrow")
          .h(px(64.))
          .px(px(8.))
          .border_t_1()
          .border_color(t::line())
          .flex()
          .items_center()
          .gap(px(16.))
          .cursor_pointer()
          .hover(|s| s.bg(t::hover()))
          .on_click(cx.listener(move |this, _, window, cx| this.open_role(id.clone(), window, cx)))
          .child(
            div()
              .flex_1()
              .min_w_0()
              .flex()
              .items_center()
              .gap(px(12.))
              .child(icon("discord/ShieldUserIcon", 24.).text_color(col))
              .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(r.name.clone()))
              .when(r.managed, |d| d.child(div().flex_none().px(px(4.)).rounded(px(3.)).bg(t::accent()).text_size(px(10.)).line_height(px(15.)).font_weight(FontWeight::BOLD).text_color(t::white()).child("APP"))),
          )
          .child(div().w(px(120.)).flex_none().flex().items_center().gap(px(6.)).text_color(t::subtle()).child(r.members.to_string()).child(icon("people1", 16.).text_color(t::subtle())))
          .child(div().w(px(32.)).flex_none().flex().justify_center().opacity(0.).group_hover("ssrow", |s| s.opacity(1.)).child(div().size(px(32.)).rounded_full().bg(t::raise()).flex().items_center().justify_center().child(icon("edit", 16.).text_color(t::strong()))))
          .into_any_element(),
      );
    }
    out
  }

  fn sec_role_edit(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let Some(role) = self.cur_role().cloned() else { return vec![] };
    let roles = self.roles.data.clone().unwrap_or_default();
    let everyone = role.id == self.gid.to_string();
    // left: role list
    let mut side = div().w(px(180.)).flex_none().flex().flex_col().pr(px(16.)).child(
      div()
        .flex()
        .items_center()
        .mb(px(12.))
        .child(
          div()
            .id("role-back")
            .flex_1()
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t::subtle())
            .hover(|s| s.text_color(t::strong()))
            .on_click(cx.listener(|this, _, _, cx| {
              if !this.blocked(cx) {
                this.role_open = None;
                cx.notify();
              }
            }))
            .child(icon("back", 16.).text_color(t::subtle()))
            .child("BACK"),
        )
        .child(div().id("role-plus").size(px(24.)).rounded(px(4.)).flex().items_center().justify_center().cursor_pointer().hover(|s| s.bg(t::hover())).tooltip(tip("Create Role")).on_click(cx.listener(|this, _, window, cx| this.create_role(window, cx))).child(icon("plus", 16.).text_color(t::subtle()))),
    );
    for (i, r) in roles.iter().enumerate() {
      let on = r.id == role.id;
      let col = r.color.as_deref().and_then(hex).unwrap_or_else(|| hex(DEFAULT_ROLE).unwrap());
      let id = r.id.clone();
      side = side.child(
        div()
          .id(("role-side", i))
          .h(px(34.))
          .px(px(8.))
          .mb(px(2.))
          .rounded(px(8.))
          .flex()
          .items_center()
          .gap(px(8.))
          .cursor_pointer()
          .text_size(px(14.))
          .font_weight(FontWeight::MEDIUM)
          .when(on, |s| s.bg(t::sel()).text_color(t::white()))
          .when(!on, |s| s.text_color(t::subtle()).hover(|s| s.bg(t::hover()).text_color(t::strong())))
          .on_click(cx.listener(move |this, _, window, cx| this.open_role(id.clone(), window, cx)))
          .child(div().size(px(12.)).flex_none().rounded_full().bg(col))
          .child(div().min_w_0().truncate().child(r.name.clone())),
      );
    }
    // right: editor
    let mut main = div().flex_1().min_w_0().flex().flex_col().child(label(format!("Edit Role — {}", role.name)));
    let tabs: Vec<(RoleTab, &str)> = if everyone { vec![(RoleTab::Perms, "Permissions")] } else { vec![(RoleTab::Display, "Display"), (RoleTab::Perms, "Permissions")] };
    let mut bar = div().flex().gap(px(28.)).mb(px(24.)).border_b_1().border_color(t::line());
    for (tab, name) in tabs {
      let on = self.role_tab == tab;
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
            this.role_tab = tab;
            cx.notify();
          }))
          .child(name),
      );
    }
    main = main.child(bar);
    if !role.editable || role.managed {
      main = main.child(self.err_box(if role.managed { "This role is managed by an app and can't be changed here.".into() } else { "This role is above V1's highest role, so V1 can't change it.".into() }));
    }
    let can = role.editable && !role.managed;
    if self.role_tab == RoleTab::Display && !everyone {
      main = main.child(label("Role Name")).child(self.input_field(&self.r_name, !can)).child(divider());
      main = main.child(label("Role Colour")).child(note("Members use the colour of the highest role they have on the roles list.").mb(px(16.)));
      let cur = self.r_form.color.clone();
      let big = |id: &'static str, c: Hsla, on: bool, name: &'static str| {
        div()
          .flex()
          .flex_col()
          .items_center()
          .gap(px(6.))
          .child(div().id(id).w(px(66.)).h(px(50.)).rounded(px(4.)).bg(c).flex().items_center().justify_center().cursor_pointer().when(on, |d| d.child(icon("read", 22.).text_color(t::white()))))
          .child(div().text_size(px(12.)).text_color(t::subtle()).child(name))
      };
      let custom_on = cur.as_ref().is_some_and(|c| !SWATCHES.contains(&c.as_str()));
      let mut grid = div().flex().flex_col().gap(px(10.));
      for row in 0..2 {
        let mut r = div().flex().gap(px(10.));
        for k in 0..10 {
          let sw = SWATCHES[row * 10 + k];
          let on = cur.as_deref() == Some(sw);
          r = r.child(
            div()
              .id(("sw", row * 10 + k))
              .size(px(20.))
              .rounded(px(4.))
              .bg(hex(sw).unwrap())
              .cursor_pointer()
              .flex()
              .items_center()
              .justify_center()
              .when(on, |d| d.child(icon("read", 14.).text_color(t::white())))
              .when(can, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| {
                  this.r_form.color = Some(sw.to_string());
                  this.r_hex.update(cx, |i, cx| i.set_value(sw, window, cx));
                  cx.notify();
                }))
              }),
          );
        }
        grid = grid.child(r);
      }
      let custom_col = cur.as_deref().and_then(hex).filter(|_| custom_on).unwrap_or_else(|| t::raise());
      main = main.child(
        div()
          .flex()
          .gap(px(16.))
          .items_start()
          .child(big("sw-def", hex(DEFAULT_ROLE).unwrap(), cur.is_none(), "Default").when(can, |d| {
            d.on_any_mouse_down(cx.listener(|this, _, window, cx| {
              this.r_form.color = None;
              this.r_hex.update(cx, |i, cx| i.set_value("", window, cx));
              cx.notify();
            }))
          }))
          .child(big("sw-cus", custom_col, custom_on, "Custom"))
          .child(grid),
      );
      main = main.child(div().mt(px(16.)).flex().items_center().gap(px(12.)).child(div().w(px(140.)).child(self.input_field(&self.r_hex, !can))).child(note("Hex colour, e.g. #5865f2")));
      main = main.child(divider());
      let (h, m) = (self.r_form.hoist, self.r_form.mentionable);
      let row = |id: &'static str, title: &'static str, desc: Option<&'static str>, on: bool, f: fn(&mut RoleForm)| {
        div()
          .flex()
          .flex_col()
          .mb(px(20.))
          .child(
            div()
              .flex()
              .items_center()
              .gap(px(16.))
              .child(div().flex_1().font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(title))
              .child(switch(id, on, can).when(can, |s| {
                s.on_click(cx.listener(move |this, _, _, cx| {
                  f(&mut this.r_form);
                  cx.notify();
                }))
              })),
          )
          .children(desc.map(|d| note(d).mt(px(4.))))
      };
      main = main.child(row("sw-hoist", "Display role members separately from online members", None, h, |f| f.hoist = !f.hoist));
      main = main.child(row(
        "sw-ment",
        "Allow anyone to @mention this role",
        Some("Note: Members with the \"Mention @everyone, @here, and All Roles\" permission will always be able to ping this role."),
        m,
        |f| f.mentionable = !f.mentionable,
      ));
      if can {
        let (id, name) = (role.id.clone(), role.name.clone());
        main = main.child(divider()).child(div().flex().child(button("role-del", "Delete Role", Btn::Red).on_click(cx.listener(move |this, _, window, cx| {
          this.ask("Delete Role", format!("Are you sure you want to delete the role \"{name}\"? This cannot be undone."), "Delete", Act::DeleteRole(id.clone()), window, cx)
        }))));
      }
    } else {
      let (all, mine) = self.overview.data.as_ref().map(|o| (o.all_perms.clone(), o.perms.clone())).unwrap_or_default();
      let admin = mine.iter().any(|p| p == "Administrator");
      main = main.child(
        div()
          .flex()
          .items_center()
          .gap(px(16.))
          .mb(px(8.))
          .child(self.search_field(&self.q_perms).flex_1())
          .child(button("perm-clear", "Clear permissions", Btn::Link).when(can, |b| {
            b.on_click(cx.listener(|this, _, _, cx| {
              this.r_form.perms.clear();
              cx.notify();
            }))
          })),
      );
      if all.is_empty() {
        main = main.child(note(if self.overview.err.is_some() { "Couldn't load the permission list." } else { "Loading…" }));
      }
      let q = self.q_perms.read(cx).value().to_lowercase();
      let mut idx = 0usize;
      for (group, perms) in PERM_GROUPS {
        let shown: Vec<&Perm> = perms.iter().filter(|(k, n, _)| all.iter().any(|a| a == k) && (q.is_empty() || n.to_lowercase().contains(&q))).collect();
        if shown.is_empty() {
          continue;
        }
        main = main.child(label(*group).mt(px(24.)).mb(px(4.)));
        for (k, n, d) in shown {
          let on = self.r_form.perms.contains(*k);
          let grant = can && (admin || mine.iter().any(|p| p == k));
          let key = *k;
          idx += 1;
          main = main.child(
            div()
              .py(px(16.))
              .border_b_1()
              .border_color(t::line())
              .flex()
              .flex_col()
              .gap(px(6.))
              .child(
                div().flex().items_center().gap(px(16.)).child(div().flex_1().font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(*n)).child(switch(("perm", idx), on, grant).when(grant, |s| {
                  s.on_click(cx.listener(move |this, _, _, cx| {
                    let p = &mut this.r_form.perms;
                    if p.contains(key) {
                      p.remove(key);
                      if let Some(a) = alias(key) {
                        p.remove(a);
                      }
                    } else {
                      p.insert(key.to_string());
                    }
                    cx.notify();
                  }))
                })),
              )
              .child(note(*d)),
          );
        }
      }
    }
    vec![div().flex().child(side).child(main).into_any_element()]
  }

  fn sec_emojis(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![
      h1("Emoji").into_any_element(),
      note("Add up to 50 custom emoji that anyone can use in this server. Animated GIF emoji may be used by members with Discord Nitro. Emoji names must be at least 2 characters long and can only contain alphanumeric characters and underscores. Emoji must be under 256 KB in size.").mb(px(16.)).into_any_element(),
      div().flex().child(button("emo-up", "Upload Emoji", Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.pick_image(Pick::Emoji, window, cx)))).into_any_element(),
      divider().into_any_element(),
    ];
    if let Some(s) = self.status(&self.emojis) {
      out.push(s);
      return out;
    }
    if let Some(e) = self.emojis.err.clone() {
      out.push(self.err_box(e).into_any_element());
    }
    let list = self.emojis.data.clone().unwrap_or_default();
    out.push(label(format!("Emoji — {}", list.len())).mb(px(16.)).into_any_element());
    out.push(Self::table_head(&[("Image", Some(64.)), ("Name", None), ("Uploaded By", Some(200.)), ("", Some(24.))]).into_any_element());
    if list.is_empty() {
      out.push(note("No emoji yet").p(px(8.)).into_any_element());
    }
    let http = self.store.read(cx).http.clone();
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    for (i, e) in list.into_iter().enumerate() {
      let url = format!("https://cdn.discordapp.com/emojis/{}.{}?size=96", e.id, if e.animated { "gif" } else { "webp" });
      let im = Images::get(cx, &http, &url, 32., 32., scale, false, viewer);
      let (id1, id2, nm) = (e.id.clone(), e.id.clone(), e.name.clone());
      out.push(
        div()
          .id(("emo", i))
          .group("ssrow")
          .h(px(56.))
          .px(px(8.))
          .flex()
          .items_center()
          .gap(px(16.))
          .border_b_1()
          .border_color(t::line())
          .child(div().w(px(64.)).flex_none().child(match im {
            Some(im) => img(im).size(px(32.)).into_any_element(),
            None => div().size(px(32.)).into_any_element(),
          }))
          .child(
            div().flex_1().min_w_0().child(
              div()
                .id(("emo-name", i))
                .h(px(32.))
                .px(px(8.))
                .rounded(px(4.))
                .bg(field_bg())
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(|s| s.bg(t::section()))
                .tooltip(tip("Rename"))
                .on_click(cx.listener(move |this, _, window, cx| {
                  this.open_modal(
                    Modal { title: "Rename Emoji".into(), label: Some("Name".into()), body: None, input: Some(nm.clone().into()), ok: "Save".into(), cancel: "Cancel".into(), danger: false, act: Act::RenameEmoji(id1.clone()) },
                    window,
                    cx,
                  )
                }))
                .child(div().truncate().text_color(t::strong()).child(format!(":{}:", e.name))),
            ),
          )
          .child(div().w(px(200.)).flex_none().truncate().text_color(t::subtle()).child(e.by.clone().unwrap_or_default()))
          .child(row_x(("emo-x", i), "Delete").on_click(cx.listener(move |this, _, window, cx| {
            this.ask("Delete Emoji", "Delete this emoji for everyone? This cannot be undone.", "Delete", Act::DeleteEmoji(id2.clone()), window, cx)
          })))
          .into_any_element(),
      );
    }
    out
  }

  fn sec_stickers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![
      h1("Stickers").into_any_element(),
      note("Stickers can be used by anyone in this server. Upload a PNG, APNG or GIF under 512 KB; it will be shown at 320x320.").mb(px(16.)).into_any_element(),
      div().flex().child(button("stk-up", "Upload Sticker", Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.pick_image(Pick::Sticker, window, cx)))).into_any_element(),
      divider().into_any_element(),
    ];
    if let Some(s) = self.status(&self.stickers) {
      out.push(s);
      return out;
    }
    if let Some(e) = self.stickers.err.clone() {
      out.push(self.err_box(e).into_any_element());
    }
    let list = self.stickers.data.clone().unwrap_or_default();
    out.push(label(format!("Stickers — {}", list.len())).mb(px(16.)).into_any_element());
    if list.is_empty() {
      out.push(note("No stickers yet").into_any_element());
    }
    let http = self.store.read(cx).http.clone();
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let mut grid = div().flex().flex_wrap().gap(px(16.));
    for (i, s) in list.into_iter().enumerate() {
      let im = Images::get(cx, &http, &s.url, 96., 96., scale, false, viewer);
      let id = s.id.clone();
      grid = grid.child(
        div()
          .id(("stk", i))
          .group("ssrow")
          .relative()
          .w(px(152.))
          .p(px(12.))
          .rounded(px(8.))
          .bg(t::section())
          .flex()
          .flex_col()
          .items_center()
          .gap(px(8.))
          .child(div().size(px(96.)).flex().items_center().justify_center().children(im.map(|im| img(im).max_w(px(96.)).max_h(px(96.)))))
          .child(div().w_full().truncate().text_center().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(s.name.clone()))
          .child(div().w_full().truncate().text_center().text_size(px(12.)).text_color(t::subtle()).child(format!(":{}:", s.tags)))
          .child(div().absolute().top(px(6.)).right(px(6.)).child(row_x(("stk-x", i), "Delete").on_click(cx.listener(move |this, _, window, cx| {
            this.ask("Delete Sticker", "Delete this sticker for everyone? This cannot be undone.", "Delete", Act::DeleteSticker(id.clone()), window, cx)
          })))),
      );
    }
    out.push(grid.into_any_element());
    out
  }

  fn create_invite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if self.saving {
      return;
    }
    let Some(ch) = self.inv_ch.clone() else { return self.notice("Pick a channel", cx) };
    let body = json!({ "channel": ch, "maxAge": self.inv_age });
    self.send(reqwest::Method::POST, "invites".into(), Some(body), window, cx, |this, v, window, cx| {
      let url = v.get("url").and_then(|u| u.as_str()).map(String::from).or_else(|| v.get("code").and_then(|c| c.as_str()).map(|c| format!("https://discord.gg/{c}")));
      if let Some(u) = url {
        cx.write_to_clipboard(ClipboardItem::new_string(u.clone()));
        this.inv_made = Some(u);
        this.notice("Invite link copied", cx);
      }
      this.load(Sec::Invites, window, cx);
    });
  }

  fn invite_channels(&self, cx: &Context<Self>) -> Vec<(String, SharedString)> {
    let s = self.store.read(cx);
    s.guild(self.gid).map(|g| g.channels.iter().filter(|c| !c.thread && matches!(c.kind, Kind::Text | Kind::News)).map(|c| (c.id.to_string(), SharedString::from(format!("#{}", c.name)))).collect()).unwrap_or_default()
  }

  /// V1's invite list has names only: find faces in the member list (username or display name).
  fn inviter_faces(&self, cx: &Context<Self>) -> std::collections::HashMap<String, String> {
    let s = self.store.read(cx);
    let mut m = std::collections::HashMap::new();
    if let Some(a) = &s.me_avatar {
      m.insert(s.me_name.to_lowercase(), a.clone());
    }
    if let Some(list) = s.members.get(&self.gid) {
      for it in list.iter() {
        if let crate::store::MemberItem::Member(r) = it {
          if let Some(a) = &r.avatar {
            m.entry(r.name.to_lowercase()).or_insert_with(|| a.clone());
          }
        }
      }
    }
    if s.gid == self.gid {
      for (_, name, user, av) in s.mentionables() {
        if let Some(a) = av {
          m.insert(user.to_lowercase(), a.clone());
          m.entry(name.to_lowercase()).or_insert(a);
        }
      }
    }
    m
  }

  fn sec_invites(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![
      h1("Invites").mb(px(8.)).into_any_element(),
      div().mb(px(32.)).text_size(px(16.)).line_height(px(20.)).text_color(t::text()).child("Create an invite link that anyone can use to join, or invite friends directly.").into_any_element(),
      // V1 has no way to pause invites, so Discord's "Pause Invites" is left out
      div()
        .mb(px(24.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(div().flex_1().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::MEDIUM).text_color(t::subtle()).child("Active invite links"))
        .child(button("inv-new", "Create Invite Link", Btn::Brand).h(px(40.)).on_click(cx.listener(|this, _, window, cx| {
          if this.inv_ch.is_none() {
            this.inv_ch = this.invite_channels(cx).first().map(|c| c.0.clone());
          }
          this.inv_made = None;
          this.inv_modal = true;
          window.focus(&this.focus, cx);
          cx.notify();
        })))
        .into_any_element(),
    ];
    if let Some(s) = self.status(&self.invites) {
      out.push(s);
      return out;
    }
    if let Some(e) = self.invites.err.clone() {
      out.push(self.err_box(e).into_any_element());
    }
    let list = self.invites.data.clone().unwrap_or_default();
    let head = |t_: &'static str| div().text_size(px(16.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(t_);
    out.push(
      div()
        .flex()
        .items_center()
        .gap(px(16.))
        .pb(px(12.))
        .child(head("Inviter").flex_1().min_w_0())
        .child(head("Invite Code").w(px(150.)).flex_none())
        .child(head("Uses").w(px(70.)).flex_none())
        .child(head("Expires").w(px(120.)).flex_none())
        .child(div().w(px(24.)).flex_none())
        .into_any_element(),
    );
    if list.is_empty() {
      out.push(note("No invites yet").py(px(16.)).border_t_1().border_color(t::line()).into_any_element());
    }
    let faces = self.inviter_faces(cx);
    for (i, v) in list.into_iter().enumerate() {
      let code = v.code.clone();
      let by = v.by.clone().unwrap_or_else(|| "Unknown".into());
      let face = self.face(Some(faces.get(&by.to_lowercase()).map(String::as_str).unwrap_or(DEFAULT_AVATAR)), 24., Shape::Circle, window, cx);
      out.push(
        div()
          .id(("inv", i))
          .group("ssrow")
          .h(px(68.))
          .flex()
          .items_center()
          .gap(px(16.))
          .when(i > 0, |d| d.border_t_1().border_color(t::line()))
          .child(
            div()
              .flex_1()
              .min_w_0()
              .flex()
              .items_center()
              .gap(px(12.))
              .child(face)
              .child(
                div()
                  .min_w_0()
                  .flex()
                  .flex_col()
                  .child(div().truncate().text_size(px(16.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(by))
                  .child(div().truncate().text_size(px(12.)).line_height(px(16.)).text_color(t::subtle()).child(format!("#{}", v.channel.clone().unwrap_or_default()))),
              ),
          )
          .child(div().w(px(150.)).flex_none().truncate().font_family(crate::theme::MONO).text_size(px(14.)).text_color(t::text()).child(v.code.clone()))
          .child(div().w(px(70.)).flex_none().font_family(crate::theme::MONO).text_size(px(14.)).text_color(t::text()).child(if v.max > 0 { format!("{}/{}", v.uses, v.max) } else { v.uses.to_string() }))
          .child(div().w(px(120.)).flex_none().font_family(crate::theme::MONO).text_size(px(14.)).text_color(t::text()).child(left(v.expires)))
          .child(row_x(("inv-x", i), "Revoke").on_click(cx.listener(move |this, _, window, cx| {
            this.ask("Revoke Invite", format!("Revoke the invite discord.gg/{code}? Anyone with this link won't be able to join with it."), "Revoke", Act::RevokeInvite(code.clone()), window, cx)
          })))
          .into_any_element(),
      );
    }
    out
  }

  /// "Create Invite Link": channel + expiry, then the new link with Copy.
  fn invite_modal_el(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let gname = self.store.read(cx).guild(self.gid).map(|g| g.name.to_string()).unwrap_or_default();
    let chans = self.invite_channels(cx);
    let ich = self.inv_ch.clone().unwrap_or_default();
    let ages = INV_AGES.iter().map(|(v, l)| (v.to_string(), SharedString::from(*l))).collect();
    let age = self.inv_age.to_string();
    let made = self.inv_made.clone();
    let mut body = div().px(px(16.)).pb(px(16.)).flex().flex_col();
    let mut foot = div().p(px(16.)).flex().justify_end().gap(px(8.));
    match made {
      None => {
        body = body
          .child(label("Channel").mt(px(8.)))
          .child(self.select(Dd::InvCh, 408., chans, &ich, cx))
          .child(label("Expire After").mt(px(20.)))
          .child(self.select(Dd::InvAge, 408., ages, &age, cx));
        foot = foot
          .child(button("im-cancel", "Cancel", Btn::Link).on_click(cx.listener(|this, _, _, cx| {
            this.inv_modal = false;
            this.dd = None;
            cx.notify();
          })))
          .child(button("im-ok", if self.saving { "Creating…" } else { "Create Link" }, Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.create_invite(window, cx))));
      }
      Some(u) => {
        let u2 = u.clone();
        let exp = INV_AGES.iter().find(|(v, _)| *v == self.inv_age).map(|(_, l)| *l).unwrap_or("7 days");
        body = body
          .child(label("Send a server invite link to a friend").mt(px(8.)))
          .child(field().bg(t::bg()).pr(px(4.)).child(div().flex_1().min_w_0().truncate().text_color(t::strong()).child(u)).child(button("im-copy", "Copy", Btn::Brand).h(px(32.)).on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(u2.clone()));
            this.notice("Copied", cx);
          }))))
          .child(note(if self.inv_age == 0 { "Your invite link will never expire.".to_string() } else { format!("Your invite link expires in {exp}.") }).mt(px(8.)));
        foot = foot.child(button("im-done", "Done", Btn::Brand).on_click(cx.listener(|this, _, _, cx| {
          this.inv_modal = false;
          this.inv_made = None;
          cx.notify();
        })));
      }
    }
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
        cx.listener(|this, _, _, cx| {
          this.inv_modal = false;
          this.dd = None;
          cx.notify();
        }),
      )
      .child(
        div()
          .id("inv-modal")
          .occlude()
          .w(px(440.))
          .rounded(px(12.))
          .bg(t::menu())
          .shadow_lg()
          .flex()
          .flex_col()
          .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
          .child(div().p(px(16.)).pb(px(4.)).text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child("Create Invite Link"))
          .child(div().px(px(16.)).text_size(px(14.)).line_height(px(18.)).text_color(t::subtle()).child(format!("Invite friends to {gname}")))
          .child(body)
          .child(foot),
      )
      .into_any_element()
  }

  fn sec_bans(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Bans").into_any_element(), note("Bans by default are by account and IP. A user can circumvent an IP ban by using a proxy.").mb(px(16.)).into_any_element()];
    if let Some(s) = self.status(&self.bans) {
      out.push(s);
      return out;
    }
    if let Some(e) = self.bans.err.clone() {
      out.push(self.err_box(e).into_any_element());
    }
    let list = self.bans.data.clone().unwrap_or_default();
    out.push(self.search_field(&self.q_bans).mb(px(16.)).into_any_element());
    let q = self.q_bans.read(cx).value().to_lowercase();
    let shown: Vec<Ban> = list.iter().filter(|b| q.is_empty() || format!("{} {} {}", b.name, b.username, b.id).to_lowercase().contains(&q)).cloned().collect();
    out.push(label(format!("{} Bans", list.len())).mb(px(8.)).into_any_element());
    if shown.is_empty() {
      out.push(note(if list.is_empty() { "Nobody is banned" } else { "No bans match" }).p(px(8.)).into_any_element());
    }
    for (i, b) in shown.into_iter().enumerate() {
      let face = self.face(b.avatar.as_deref(), 32., Shape::Circle, window, cx);
      let (id, name, reason) = (b.id.clone(), b.name.clone(), b.reason.clone().unwrap_or_else(|| "No reason given.".into()));
      out.push(
        div()
          .id(("ban", i))
          .h(px(48.))
          .px(px(8.))
          .rounded(px(8.))
          .flex()
          .items_center()
          .gap(px(12.))
          .cursor_pointer()
          .hover(|s| s.bg(t::hover()))
          .on_click(cx.listener(move |this, _, window, cx| {
            this.open_modal(
              Modal { title: format!("@{name}").into(), label: Some("Ban Reason".into()), body: Some(reason.clone().into()), input: None, ok: "Revoke Ban".into(), cancel: "Done".into(), danger: true, act: Act::Unban(id.clone()) },
              window,
              cx,
            )
          }))
          .child(face)
          .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(b.name.clone()))
          .child(div().min_w_0().truncate().text_size(px(14.)).text_color(t::subtle()).child(b.username.clone()))
          .into_any_element(),
      );
    }
    out
  }

  fn sec_audit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![h1("Audit Log").into_any_element()];
    if let Some(s) = self.status(&self.audit) {
      out.push(s);
      return out;
    }
    if let Some(e) = self.audit.err.clone() {
      out.push(self.err_box(e).into_any_element());
    }
    let list = self.audit.data.clone().unwrap_or_default();
    if list.is_empty() {
      out.push(note("No logs yet").into_any_element());
    }
    for (i, e) in list.into_iter().enumerate() {
      let open = self.audit_open.contains(&e.id);
      let (line, bold) = audit_line(&e);
      let hl = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), color: Some(t::strong()), ..Default::default() };
      let text = StyledText::new(line).with_highlights(bold.into_iter().map(move |r| (r, hl)));
      let changes: Vec<&Change> = e.changes.iter().filter(|c| !c.key.starts_with('$')).collect();
      let expandable = !changes.is_empty() || e.reason.is_some();
      let id = e.id.clone();
      let face = self.face(Some(e.by_avatar.as_deref().unwrap_or(DEFAULT_AVATAR)), 40., Shape::Circle, window, cx);
      let mut card = div()
        .id(("audit", i))
        .mb(px(8.))
        .rounded(px(8.))
        .bg(t::section())
        .flex()
        .flex_col()
        .child(
          div()
            .id(("audit-h", i))
            .p(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .when(expandable, |d| {
              d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                if !this.audit_open.remove(&id) {
                  this.audit_open.insert(id.clone());
                }
                cx.notify();
              }))
            })
            .child(face)
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().text_color(t::text()).child(text)).child(div().text_size(px(12.)).text_color(t::subtle()).child(when(e.at))))
            .when(expandable, |d| d.child(icon("caret", 18.).text_color(t::subtle()).when(!open, |s| s.with_transformation(gpui::Transformation::rotate(gpui::radians(-std::f32::consts::FRAC_PI_2)))))),
        );
      if open {
        let mut body = div().px(px(16.)).pb(px(12.)).pt(px(4.)).ml(px(52.)).flex().flex_col().gap(px(4.)).text_size(px(14.));
        if let Some(r) = &e.reason {
          body = body.child(div().text_color(t::text()).child(format!("Reason: {r}")));
        }
        for c in changes {
          body = body.child(div().text_color(t::subtle()).child(change_line(c)));
        }
        card = card.child(body);
      }
      out.push(card.into_any_element());
    }
    out
  }

  fn sec_webhooks(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
    let mut out = vec![
      div()
        .mb(px(20.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(20.))
        .line_height(px(24.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(div().text_color(t::subtle()).child("Integrations"))
        .child(icon("caret", 18.).text_color(t::subtle()).with_transformation(gpui::Transformation::rotate(gpui::radians(-std::f32::consts::FRAC_PI_2))))
        .child(div().text_color(t::strong()).child("Webhooks"))
        .into_any_element(),
      note("Webhooks are a simple way to post messages from other apps and websites into Discord using internet magic.").mb(px(20.)).into_any_element(),
    ];
    if let Some(s) = self.status(&self.webhooks) {
      out.push(s);
      return out;
    }
    if let Some(e) = self.webhooks.err.clone() {
      out.push(self.err_box(e).into_any_element());
    }
    let list = self.webhooks.data.clone().unwrap_or_default();
    if list.is_empty() {
      out.push(note("No webhooks").into_any_element());
    }
    for (i, w) in list.into_iter().enumerate() {
      let face = self.face(Some(w.avatar.as_deref().unwrap_or(DEFAULT_AVATAR)), 40., Shape::Circle, window, cx);
      let (id, name) = (w.id.clone(), w.name.clone());
      let sub = match (&w.channel, &w.by) {
        (Some(c), Some(b)) => format!("#{c} · Created by {b}"),
        (Some(c), None) => format!("#{c}"),
        (None, Some(b)) => format!("Created by {b}"),
        _ => String::new(),
      };
      out.push(
        div()
          .id(("wh", i))
          .mb(px(8.))
          .p(px(16.))
          .rounded(px(8.))
          .bg(t::section())
          .flex()
          .items_center()
          .gap(px(16.))
          .child(face)
          .child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(w.name.clone())).child(div().truncate().text_size(px(14.)).text_color(t::subtle()).child(sub)))
          .child(button(("wh-del", i), "Delete Webhook", Btn::RedLink).on_click(cx.listener(move |this, _, window, cx| {
            this.ask("Delete Webhook", format!("Are you sure you want to delete {name}? This action cannot be undone."), "Delete", Act::DeleteWebhook(id.clone()), window, cx)
          })))
          .into_any_element(),
      );
    }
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
        cx.listener(|this, _, _, cx| {
          this.modal = None;
          cx.notify();
        }),
      )
      .child(
        div()
          .id("ss-modal")
          .occlude()
          .w(px(440.))
          .rounded(px(12.))
          .bg(t::menu())
          .shadow_lg()
          .flex()
          .flex_col()
          .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
          .child(div().p(px(16.)).pb(px(8.)).text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(m.title.clone()))
          .child(
            div()
              .px(px(16.))
              .pb(px(16.))
              .flex()
              .flex_col()
              .children(m.label.clone().map(|l| label(l).mt(px(8.))))
              .children(m.body.clone().map(|b| div().text_color(t::text()).child(b)))
              .when(m.input.is_some(), |d| d.child(self.input_field(&self.m_input, false).bg(t::bg()))),
          )
          .child(
            div()
              .p(px(16.))
              .flex()
              .justify_end()
              .gap(px(8.))
              .child(button("m-cancel", m.cancel.clone(), Btn::Link).on_click(cx.listener(|this, _, window, cx| {
                this.modal = None;
                window.focus(&this.focus, cx);
                cx.notify();
              })))
              .child(button("m-ok", m.ok.clone(), if m.danger { Btn::Red } else { Btn::Brand }).on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx)))),
          ),
      )
      .into_any_element()
  }
}

/// "**V1** added the **Member** role to **.jellyfish.**" with the bold ranges.
fn audit_line(e: &Entry) -> (String, Vec<std::ops::Range<usize>>) {
  let mut s = String::new();
  let mut bold = vec![];
  let mut push = |s: &mut String, t: &str, b: bool| {
    let a = s.len();
    s.push_str(t);
    if b {
      bold.push(a..s.len());
    }
  };
  push(&mut s, e.by.as_deref().unwrap_or("Someone"), true);
  let roles = |key: &str| -> Option<String> {
    let c = e.changes.iter().find(|c| c.key == key)?;
    let v: Value = match &c.new {
      Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
      v => v.clone(),
    };
    let names: Vec<String> = v.as_array()?.iter().filter_map(|r| r.get("name").and_then(|n| n.as_str()).map(String::from)).collect();
    if names.is_empty() { None } else { Some(names.join(", ")) }
  };
  let target = e.target.as_str();
  let (verb, mid, tail): (&str, Option<String>, &str) = match e.action {
    1 => ("updated the server", None, ""),
    10 => ("created channel ", None, ""),
    11 => ("updated channel ", None, ""),
    12 => ("deleted channel ", None, ""),
    13..=15 => ("changed channel permissions for ", None, ""),
    20 => ("kicked ", None, ""),
    21 => ("pruned members", None, ""),
    22 => ("banned ", None, ""),
    23 => ("unbanned ", None, ""),
    24 => ("updated ", None, ""),
    25 => match (roles("$add"), roles("$remove")) {
      (Some(a), _) => ("added the ", Some(a), " role to "),
      (None, Some(r)) => ("removed the ", Some(r), " role from "),
      _ => ("updated roles for ", None, ""),
    },
    26 => ("moved members in voice", None, ""),
    27 => ("disconnected members from voice", None, ""),
    28 => ("added the app ", None, ""),
    30 => ("created role ", None, ""),
    31 => ("updated role ", None, ""),
    32 => ("deleted role ", None, ""),
    40 => ("created invite ", None, ""),
    41 => ("updated invite ", None, ""),
    42 => ("deleted invite ", None, ""),
    50 => ("created webhook ", None, ""),
    51 => ("updated webhook ", None, ""),
    52 => ("deleted webhook ", None, ""),
    60 => ("created emoji ", None, ""),
    61 => ("updated emoji ", None, ""),
    62 => ("deleted emoji ", None, ""),
    72 => ("deleted a message by ", None, ""),
    73 => ("bulk deleted messages", None, ""),
    74 => ("pinned a message by ", None, ""),
    75 => ("unpinned a message by ", None, ""),
    90 => ("created sticker ", None, ""),
    91 => ("updated sticker ", None, ""),
    92 => ("deleted sticker ", None, ""),
    110 => ("created thread ", None, ""),
    111 => ("updated thread ", None, ""),
    112 => ("deleted thread ", None, ""),
    _ => ("", None, ""),
  };
  push(&mut s, " ", false);
  if verb.is_empty() {
    // fallback: "updated user", "created channel"
    let words = |t: &str| {
      let mut o = String::new();
      for (i, ch) in t.chars().enumerate() {
        if i > 0 && ch.is_uppercase() {
          o.push(' ');
        }
        o.extend(ch.to_lowercase());
      }
      o
    };
    push(&mut s, &format!("{} {} ", words(&e.action_type), words(&e.target_type)), false);
  } else {
    push(&mut s, verb, false);
  }
  if let Some(m) = mid {
    push(&mut s, &m, true);
    push(&mut s, tail, false);
  }
  if !target.is_empty() && !matches!(e.action, 1 | 21 | 26 | 27 | 73) {
    push(&mut s, target, true);
  }
  (s.trim_end().to_string(), bold)
}

fn change_line(c: &Change) -> String {
  let show = |v: &Value| match v {
    Value::Null => "–".to_string(),
    Value::String(s) if s.is_empty() => "–".to_string(),
    Value::String(s) => s.clone(),
    o => o.to_string(),
  };
  let key = {
    let mut o = String::new();
    for (i, ch) in c.key.chars().enumerate() {
      if ch == '_' {
        o.push(' ');
      } else if i > 0 && ch.is_uppercase() {
        o.push(' ');
        o.extend(ch.to_lowercase());
      } else if i == 0 {
        o.extend(ch.to_uppercase());
      } else {
        o.push(ch);
      }
    }
    o
  };
  match (&c.old, &c.new) {
    (Value::Null, n) => format!("{key} set to {}", show(n)),
    (o, Value::Null) => format!("{key} removed (was {})", show(o)),
    (o, n) => format!("{key}: {} → {}", show(o), show(n)),
  }
}

impl Render for ServerSettings {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let gname = self.store.read(cx).guild(self.gid).map(|g| g.name.to_string()).or_else(|| self.overview.data.as_ref().map(|o| o.name.clone())).unwrap_or_default();
    // nav
    let mut nav = div().w(px(218.)).flex_none().flex().flex_col().pt(px(60.)).pr(px(6.)).pb(px(60.)).pl(px(20.));
    for (gi, (head, items)) in NAV.iter().enumerate() {
      if gi > 0 {
        nav = nav.child(div().mx(px(10.)).my(px(8.)).h(px(1.)).bg(t::line()));
      }
      let head = head.map(|h| h.to_uppercase()).unwrap_or_else(|| gname.to_uppercase());
      nav = nav.child(div().px(px(10.)).py(px(6.)).truncate().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::muted()).child(head));
      for &sec in items.iter() {
        let on = self.sec == sec;
        nav = nav.child(
          div()
            .id(sec.key())
            .h(px(32.))
            .px(px(10.))
            .mb(px(2.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .text_size(px(16.))
            .line_height(px(20.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .when(on, |d| d.bg(t::sel()).text_color(t::white()))
            .when(!on, |d| d.text_color(t::subtle()).hover(|s| s.bg(t::hover()).text_color(t::strong())))
            .on_click(cx.listener(move |this, _, window, cx| this.go(sec, window, cx)))
            .child(sec.nav()),
        );
      }
    }
    let side = div().id("ss-nav").flex_grow(1.).flex_shrink_0().flex_basis(px(218.)).h_full().overflow_y_scroll().bg(t::bg()).flex().justify_end().items_start().child(nav);
    // content
    let body = match self.sec {
      Sec::Overview => self.sec_overview(window, cx),
      Sec::Roles => self.sec_roles(window, cx),
      Sec::Emojis => self.sec_emojis(window, cx),
      Sec::Stickers => self.sec_stickers(window, cx),
      Sec::Invites => self.sec_invites(window, cx),
      Sec::Bans => self.sec_bans(window, cx),
      Sec::Audit => self.sec_audit(window, cx),
      Sec::Webhooks => self.sec_webhooks(window, cx),
    };
    let dirty = if self.dirty(cx) { Some(self.sec) } else { None };
    let bar = dirty.map(|w| self.save_bar(w, cx));
    let column = div()
      .relative()
      .flex_1()
      .max_w(px(740.))
      .min_w(px(460.))
      .h_full()
      .child(div().id("ss-scroll").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(div().pt(px(60.)).px(px(40.)).pb(px(if dirty.is_some() { 140. } else { 80. })).flex().flex_col().children(body)))
      .children(bar);
    let tools = div().flex_none().w(px(57.)).pt(px(60.)).pr(px(21.)).child(
      div()
        .flex()
        .flex_col()
        .items_center()
        .w(px(36.))
        .child(
          div()
            .id("ss-close")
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
    let modal = match &self.modal {
      Some(m) => Some(self.modal_el(m, cx)),
      None if self.inv_modal => Some(self.invite_modal_el(cx)),
      None => None,
    };
    div()
      .id("server-settings")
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
        if ev.keystroke.key == "escape" {
          this.escape(window, cx);
          cx.stop_propagation();
        }
      }))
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
