//! App data: servers, channels, DMs, members, unread state, and the live event feed.

use std::{
  collections::{HashMap, HashSet, VecDeque},
  sync::{Arc, RwLock},
};

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Hsla, SharedString};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{
  api::Api,
  chat::Chat,
  md::Names,
  wire::{self, hex, sf},
};

pub const DMS: u64 = 0;
const KEEP_CHATS: usize = 40;

#[derive(Default)]
pub struct NameMaps {
  pub users: HashMap<String, String>,
  /// Presence per user id (from member lists), for platform icons in chat.
  pub status: HashMap<String, Status>,
  pub channels: HashMap<String, String>,
  pub roles: HashMap<String, String>,
  /// Avatars by user id, for mention pills.
  pub avatars: HashMap<String, String>,
}

/// Shared, thread-safe name lookup used by the markdown parser.
#[derive(Clone, Default)]
pub struct NameBook(pub Arc<RwLock<NameMaps>>);

impl Names for NameBook {
  fn user(&self, id: &str) -> Option<String> {
    self.0.read().ok()?.users.get(id).cloned()
  }
  fn channel(&self, id: &str) -> Option<String> {
    self.0.read().ok()?.channels.get(id).cloned()
  }
  fn role(&self, id: &str) -> Option<String> {
    self.0.read().ok()?.roles.get(id).cloned()
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
  Text,
  News,
  Voice,
  Stage,
  Forum,
  Category,
  Dm,
}

#[derive(Clone, Debug)]
pub struct ChannelRow {
  pub id: u64,
  pub name: SharedString,
  pub kind: Kind,
  pub parent: Option<u64>,
  pub pos: i64,
  pub thread: bool,
  pub topic: Option<SharedString>,
  pub send: bool,
  pub icon: Option<String>,
  pub private: bool,
  pub rules: bool,
  pub last: u64,
  pub locked: bool,
  /// Voice channels: when the current call started (unix ms), for the timer.
  pub since: Option<i64>,
  /// V1 may manage this channel (purge) / its threads (close, lock, delete).
  pub manage: bool,
  pub thread_manage: bool,
}

#[derive(Clone, Debug)]
pub struct GuildRow {
  pub id: u64,
  pub name: SharedString,
  pub icon: Option<String>,
  /// Display order, categories expanded, threads under their parent.
  pub channels: Vec<ChannelRow>,
  /// Who's in each voice channel.
  pub voice: HashMap<u64, Vec<VoiceRow>>,
  pub online: u64,
  pub total: u64,
  /// Custom emoji: (id, name, animated); stickers: (id, name, url).
  pub emojis: Arc<Vec<(u64, SharedString, bool)>>,
  pub stickers: Arc<Vec<(u64, SharedString, String)>>,
}

#[derive(Clone, Debug)]
pub struct VoiceRow {
  pub id: u64,
  pub name: SharedString,
  pub avatar: Option<String>,
  pub mute: bool,
  pub deaf: bool,
  pub stream: bool,
}

fn voice_row(u: &wire::VoiceUser) -> VoiceRow {
  VoiceRow { id: sf(&u.user.id), name: u.user.name.clone().into(), avatar: u.user.avatar.clone(), mute: u.mute, deaf: u.deaf, stream: u.stream }
}

#[derive(Clone, Debug)]
pub struct MemberRow {
  pub id: u64,
  pub name: SharedString,
  pub avatar: Option<String>,
  pub color: Option<Hsla>,
  pub status: Status,
  pub sub: Option<SharedString>,
  pub clan: Option<(SharedString, Option<String>)>,
  pub platforms: Vec<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
  Online,
  Idle,
  Dnd,
  Offline,
}

#[derive(Clone, Debug)]
pub enum MemberItem {
  Header(SharedString),
  Member(MemberRow),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Unread {
  pub n: u32,
  pub mentions: u32,
}

#[derive(Clone, Debug)]
pub enum Compose {
  Reply { cid: u64, id: u64, name: SharedString },
  Edit { cid: u64, id: u64, text: String },
}

/// One right-click menu entry.
#[derive(Clone)]
pub struct MenuItem {
  pub label: SharedString,
  pub danger: bool,
  /// Renders as Discord's "User Volume" slider for this user instead of a plain row.
  pub volume: Option<u64>,
  /// Discord's right-hand icon (an icons/ name), or a checkbox state.
  pub icon: Option<&'static str>,
  pub check: Option<bool>,
  pub action: std::rc::Rc<dyn Fn(&mut App)>,
}

/// Whether Shift was held on the last menu click (Discord: Shift+Delete skips the confirm).
pub static SHIFT_CLICK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl MenuItem {
  pub fn new(label: impl Into<SharedString>, action: impl Fn(&mut App) + 'static) -> Self {
    MenuItem { label: label.into(), danger: false, volume: None, icon: None, check: None, action: std::rc::Rc::new(action) }
  }
  /// A divider line.
  pub fn sep() -> Self {
    Self::new("-", |_| {})
  }
  pub fn volume(uid: u64) -> Self {
    MenuItem { volume: Some(uid), ..Self::new("User Volume", |_| {}) }
  }
  pub fn danger(mut self) -> Self {
    self.danger = true;
    self
  }
  pub fn icon(mut self, name: &'static str) -> Self {
    self.icon = Some(name);
    self
  }
  pub fn checked(mut self, on: bool) -> Self {
    self.check = Some(on);
    self
  }
  /// Copies `text` to the clipboard.
  pub fn copy(label: impl Into<SharedString>, text: String) -> Self {
    Self::new(label, move |cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone())))
  }
}

/// Discord's small modal: title, optional body, text fields, optional choice list, Cancel + action.
#[derive(Clone)]
pub struct Modal {
  pub title: SharedString,
  pub body: Option<SharedString>,
  /// (label, starting text)
  pub fields: Vec<(SharedString, String)>,
  pub choices: Vec<SharedString>,
  /// A searchable destination list (id, label, sub), filtered by the first field; the pick is its index.
  pub targets: Vec<(u64, SharedString, SharedString)>,
  pub ok: SharedString,
  pub danger: bool,
  /// Gets the field texts and the picked choice.
  pub action: std::rc::Rc<dyn Fn(Vec<String>, usize, &mut App)>,
}

impl Modal {
  pub fn new(title: impl Into<SharedString>, ok: impl Into<SharedString>, action: impl Fn(Vec<String>, usize, &mut App) + 'static) -> Self {
    Modal { title: title.into(), body: None, fields: vec![], choices: vec![], targets: vec![], ok: ok.into(), danger: false, action: std::rc::Rc::new(action) }
  }
  pub fn body(mut self, b: impl Into<SharedString>) -> Self {
    self.body = Some(b.into());
    self
  }
  pub fn field(mut self, label: impl Into<SharedString>, value: impl Into<String>) -> Self {
    self.fields.push((label.into(), value.into()));
    self
  }
  pub fn choices(mut self, c: &[&'static str]) -> Self {
    self.choices = c.iter().map(|x| SharedString::from(*x)).collect();
    self
  }
  pub fn danger(mut self) -> Self {
    self.danger = true;
    self
  }
  pub fn targets(mut self, t: Vec<(u64, SharedString, SharedString)>) -> Self {
    self.targets = t;
    self
  }
}

#[derive(Clone)]
pub struct Lightbox {
  pub url: String,
  pub w: f32,
  pub h: f32,
  pub anim: bool,
  pub open: String,
  /// Every picture in the channel (url, w, h, anim, open) and which one this is: ←/→ step through.
  pub gallery: Arc<Vec<(String, f32, f32, bool, String)>>,
  pub ix: usize,
}

pub enum StoreEvent {
  Voice,
  Overlay,
  Insert(String),
  Profile,
  Compose,
  Guilds,
  Channels(u64),
  Members(u64),
  Selected,
  Typing(u64),
  Notice(SharedString),
  /// V1 asks the AI panel's user to allow / it withdrew an action: the raw event (`approve`, `approveGone`).
  Ai(Value),
}

pub struct Store {
  pub api: Api,
  pub http: reqwest::Client,
  pub names: NameBook,
  pub me: u64,
  pub me_name: SharedString,
  pub me_avatar: Option<String>,
  pub guilds: Vec<GuildRow>,
  pub dms: Vec<ChannelRow>,
  /// DM channel → the other person's user id.
  pub dm_users: HashMap<u64, u64>,
  pub members: HashMap<u64, Arc<Vec<MemberItem>>>,
  /// who can see each channel (None = everyone in the server); fetched when the channel opens
  viewers: HashMap<u64, Option<Arc<HashSet<u64>>>>,
  viewers_loading: HashSet<u64>,
  /// the member list cut down to the open channel's viewers: (channel, source list, result)
  members_view: std::cell::RefCell<Option<(u64, usize, Arc<Vec<MemberItem>>)>>,
  members_raw: HashMap<u64, wire::Members>,
  members_dirty: HashSet<u64>,
  members_loading: HashSet<u64>,
  pub unread: HashMap<u64, Unread>,
  pub typing: HashMap<u64, Vec<(u64, SharedString, std::time::Instant)>>,
  pub gid: u64,
  pub cid: Option<u64>,
  last_in: HashMap<u64, u64>,
  /// Last message id read per channel (persisted), like Discord's read state.
  read: HashMap<u64, u64>,
  pub shut: std::collections::HashSet<u64>,
  pub back: Vec<u64>,
  pub fwd: Vec<u64>,
  moving: bool,
  chats: HashMap<u64, Entity<Chat>>,
  chat_lru: VecDeque<u64>,
  pub errors: mpsc::UnboundedSender<Value>,
  pub online: bool,
  pub compose: Option<Compose>,
  /// V1's own presence: status and the line under its name.
  pub presence: (Status, Option<SharedString>),
  /// Profile popout: who, where it was opened, and the data once loaded.
  pub profile: Option<(u64, gpui::Point<gpui::Pixels>, Option<wire::Profile>)>,
  pub menu: Option<(gpui::Point<gpui::Pixels>, Vec<MenuItem>)>,
  pub lightbox: Option<Lightbox>,
  pub voice: Arc<crate::voice::Voice>,
  /// The voice channel we're connected to through V1.
  pub in_vc: Option<u64>,
  pub speaking: HashSet<u64>,
  pub self_speaking: bool,
  pub vsettings: crate::voice::Settings,
  /// V1 confirmed it's in the call (until then the panel says "RTC Connecting").
  pub vc_up: bool,
  pub vc_since: Option<std::time::Instant>,
  vc_tick: u64,
  /// Text chat beside the call view.
  pub call_chat: bool,
  /// The app whose audio we're sharing into the call.
  pub sharing: Option<String>,
  /// Server Settings open for (guild, section).
  pub server_settings: Option<(u64, String)>,
  pub modal: Option<Modal>,
  /// Header popout: Pins or Threads for a channel. Pins data arrives later.
  pub popout: Option<(Popout, u64)>,
  pub pins: Option<Result<Vec<wire::Message>, String>>,
  pub show_members: bool,
  /// Channels whose notifications are muted (Discord dims them).
  pub muted: HashSet<u64>,
  /// Emoji picker: where it opens, and whether it inserts into the composer or reacts to a message.
  pub picker: Option<(gpui::Point<gpui::Pixels>, PickFor)>,
  /// Which picker tab to open on: 0 GIFs, 1 Stickers, 2 Emoji.
  pub picker_tab: u8,
  /// The AI panel (Claude with V1's tools) is open.
  pub ai_open: bool,
  /// Discord's "Hide Muted Channels".
  pub hide_muted: bool,
  /// Where a popout opens when it isn't under the button that was clicked.
  pub popout_pos: Option<gpui::Point<gpui::Pixels>>,
  /// Per channel: the last message you'd read before opening it (for NEW / "N new messages").
  pub seen_before: HashMap<u64, u64>,
  /// User Settings open at this section (my-account, profiles, voice, chat, notifications, appearance, keybinds, advanced).
  pub user_settings: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PickFor {
  Composer,
  /// (channel, message)
  React(u64, u64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Popout {
  Pins,
  Threads,
  /// The custom soundboard (sounds from ~/Soundboard).
  Soundboard,
}

impl EventEmitter<StoreEvent> for Store {}

pub fn color(c: Option<&str>) -> Option<Hsla> {
  hex(c).map(|v| gpui::rgb(v).into())
}

fn px_f(v: f32) -> gpui::Pixels {
  gpui::px(v)
}

fn kind_of(c: &wire::Channel) -> Kind {
  match c.kind {
    2 => Kind::Voice,
    13 => Kind::Stage,
    4 => Kind::Category,
    5 => Kind::News,
    15 | 16 => Kind::Forum,
    1 | 3 => Kind::Dm,
    _ => Kind::Text,
  }
}

fn guild_row(g: &wire::Guild, names: &NameBook) -> GuildRow {
  let mut chans: Vec<&wire::Channel> = g.channels.iter().collect();
  let voiceish = |c: &wire::Channel| matches!(c.kind, 2 | 13);
  chans.sort_by(|a, b| (voiceish(a), a.pos, &a.id).cmp(&(voiceish(b), b.pos, &b.id)));
  let row = |c: &wire::Channel| ChannelRow {
    id: sf(&c.id),
    name: c.name.clone().into(),
    kind: kind_of(c),
    parent: c.parent.as_deref().map(sf),
    pos: c.pos,
    thread: c.thread,
    topic: c.topic.clone().map(Into::into),
    send: c.send,
    icon: None,
    private: c.private,
    rules: c.rules,
    last: c.last.as_deref().map(sf).unwrap_or(0),
    locked: c.locked,
    since: c.since,
    manage: c.manage,
    thread_manage: c.thread_manage,
  };
  let mut out = Vec::new();
  let push_with_threads = |c: &wire::Channel, out: &mut Vec<ChannelRow>| {
    out.push(row(c));
    for t in chans.iter().filter(|t| t.thread && t.parent.as_deref() == Some(c.id.as_str())) {
      out.push(row(t));
    }
  };
  for c in chans.iter().filter(|c| c.kind != 4 && c.parent.is_none() && !c.thread) {
    push_with_threads(c, &mut out);
  }
  let mut cats: Vec<&&wire::Channel> = chans.iter().filter(|c| c.kind == 4).collect();
  cats.sort_by_key(|c| c.pos);
  for cat in cats {
    let kids: Vec<&&wire::Channel> = chans.iter().filter(|c| !c.thread && c.parent.as_deref() == Some(cat.id.as_str())).collect();
    if kids.is_empty() {
      continue;
    }
    out.push(row(cat));
    for k in kids {
      push_with_threads(k, &mut out);
    }
  }
  if let Ok(mut n) = names.0.write() {
    for c in &g.channels {
      n.channels.insert(c.id.clone(), c.name.clone());
    }
    for (id, r) in &g.roles {
      if let Some(name) = r.get("name").and_then(|x| x.as_str()).or_else(|| r.as_str()) {
        n.roles.insert(id.clone(), name.to_string());
      }
    }
  }
  let voice = g.voice.iter().map(|(c, us)| (sf(c), us.iter().map(voice_row).collect())).collect();
  GuildRow { id: sf(&g.id), name: g.name.clone().into(), icon: g.icon.clone(), channels: out, voice,
    online: g.online.unwrap_or(0),
    total: g.total.unwrap_or(0),
    emojis: Arc::new(g.emojis.iter().map(|e| (sf(&e.id), SharedString::from(e.name.clone()), e.animated)).collect()),
    stickers: Arc::new(g.stickers.iter().map(|e| (sf(&e.id), SharedString::from(e.name.clone()), e.url.clone())).collect()),
  }
}

fn dm_row(d: &wire::Dm) -> ChannelRow {
  ChannelRow {
    id: sf(&d.id),
    name: d.user.name.clone().into(),
    kind: Kind::Dm,
    parent: None,
    pos: 0,
    thread: false,
    topic: None,
    send: true,
    icon: d.user.avatar.clone(),
    private: false,
    rules: false,
    last: d.last.as_deref().map(sf).unwrap_or(0),
    locked: false,
    since: None,
    manage: false,
    thread_manage: false,
  }
}

/// Like Discord: desktop alone isn't shown; web and mobile are.
pub fn activity_line(a: &wire::Activity) -> String {
  let verb = match a.kind {
    1 => "Streaming",
    2 => "Listening to",
    3 => "Watching",
    5 => "Competing in",
    4 => return a.state.clone().unwrap_or_default(),
    _ => "Playing",
  };
  format!("{verb} {}", a.name)
}

pub fn platforms(p: &[String]) -> Vec<&'static str> {
  let only_desktop = p.len() == 1 && p[0] == "desktop";
  p.iter()
    .filter_map(|x| match x.as_str() {
      "web" => Some("web"),
      "mobile" => Some("mobile"),
      "desktop" if !only_desktop => Some("desktop"),
      _ => None,
    })
    .collect()
}

pub fn status_of(s: &str) -> Status {
  status(s)
}

fn status(s: &str) -> Status {
  match s {
    "online" => Status::Online,
    "idle" => Status::Idle,
    "dnd" => Status::Dnd,
    _ => Status::Offline,
  }
}

fn member_sub(m: &wire::Member) -> Option<SharedString> {
  if let Some(c) = &m.custom {
    return Some(c.clone().into());
  }
  let verb = match m.act_type.unwrap_or(0) {
    1 => "Streaming",
    2 => "Listening to",
    3 => "Watching",
    5 => "Competing in",
    _ => "Playing",
  };
  m.activity.as_ref().map(|a| format!("{verb} {a}").into())
}

/// Discord's member list: hoisted roles (online only) by rank, then Online, then Offline.
fn member_items(ms: &wire::Members, names: &NameBook) -> Vec<MemberItem> {
  let mut groups: Vec<(String, Vec<MemberRow>)> = ms.roles.iter().map(|r| (r.name.clone(), vec![])).collect();
  let (mut online, mut offline) = (vec![], vec![]);
  if let Ok(mut n) = names.0.write() {
    for m in &ms.members {
      n.users.insert(m.user.id.clone(), m.user.name.clone());
      if let Some(a) = &m.user.avatar {
        n.avatars.insert(m.user.id.clone(), a.clone());
      }
      n.status.insert(m.user.id.clone(), status(&m.status));
    }
  }
  for m in &ms.members {
    let row = MemberRow {
      id: sf(&m.user.id),
      name: m.user.name.clone().into(),
      avatar: m.user.avatar.clone(),
      color: color(m.user.color.as_deref()),
      status: status(&m.status),
      sub: member_sub(m),
      clan: m.user.clan.as_ref().filter(|c| !c.tag.is_empty()).map(|c| (c.tag.clone().into(), c.badge.clone())),
      platforms: platforms(&m.user.platforms),
    };
    if row.status == Status::Offline {
      offline.push(row);
    } else if let Some(i) = m.hoist.as_ref().and_then(|h| ms.roles.iter().position(|r| &r.id == h)) {
      groups[i].1.push(row);
    } else {
      online.push(row);
    }
  }
  groups.push(("Online".into(), online));
  groups.push(("Offline".into(), offline));
  let mut out = Vec::new();
  for (name, mut list) in groups {
    if list.is_empty() {
      continue;
    }
    list.sort_by_cached_key(|m| m.name.to_lowercase());
    out.push(MemberItem::Header(format!("{name} — {}", list.len()).into()));
    out.extend(list.into_iter().map(MemberItem::Member));
  }
  out
}

impl Store {
  pub async fn load(api: Api) -> anyhow::Result<(wire::State, wire::Dms)> {
    let (s, d) = futures_util::join!(api.get::<wire::State>("/state"), api.get::<wire::Dms>("/dms"));
    Ok((s?, d.unwrap_or_default()))
  }

  pub fn new(api: Api, state: wire::State, dms: wire::Dms, cx: &mut Context<Self>) -> Self {
    let names = NameBook::default();
    let guilds: Vec<GuildRow> = state.guilds.iter().map(|g| guild_row(g, &names)).collect();
    let home = state.home.as_deref().map(sf).filter(|h| guilds.iter().any(|g| g.id == *h));
    let gid = crate::prefs::get_u64("gid").filter(|g| *g == DMS || guilds.iter().any(|x| x.id == *g)).or(home).or(guilds.first().map(|g| g.id)).unwrap_or(DMS);
    let (tx, rx) = mpsc::unbounded_channel::<Value>();
    api.live(tx.clone());
    let (api_base, api_key) = (api.base.clone(), api.key());
    let http = api.http();
    let mut store = Store {
      api,
      http,
      names,
      me: sf(&state.me.id),
      me_name: state.me.name.clone().into(),
      me_avatar: state.me.avatar.clone(),
      guilds,
      dms: dms.dms.iter().map(dm_row).collect(),
      dm_users: dms.dms.iter().map(|d| (sf(&d.id), sf(&d.user.id))).collect(),
      members: HashMap::new(),
      viewers: HashMap::new(),
      viewers_loading: HashSet::new(),
      members_view: std::cell::RefCell::new(None),
      members_raw: HashMap::new(),
      members_dirty: HashSet::new(),
      members_loading: HashSet::new(),
      unread: HashMap::new(),
      typing: HashMap::new(),
      gid,
      cid: None,
      last_in: crate::prefs::get_map("last_in"),
      read: crate::prefs::get_map("read"),
      shut: crate::prefs::get_map("shut").into_keys().collect(),
      back: vec![],
      fwd: vec![],
      moving: false,
      chats: HashMap::new(),
      chat_lru: VecDeque::new(),
      errors: tx,
      online: true,
      compose: None,
      presence: (Status::Online, None),
      profile: None,
      menu: None,
      lightbox: None,
      voice: Arc::new(crate::voice::Voice::new(api_base, api_key)),
      in_vc: None,
      speaking: HashSet::new(),
      self_speaking: false,
      vsettings: crate::prefs::get_json("voice").and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default(),
      vc_up: false,
      vc_since: None,
      vc_tick: 0,
      call_chat: crate::prefs::get_bool("call_chat").unwrap_or(false),
      sharing: None,
      server_settings: None,
      modal: None,
      popout: None,
      pins: None,
      show_members: crate::prefs::get_bool("show_members").unwrap_or(true),
      muted: crate::prefs::get_map("muted").into_keys().collect(),
      picker: None,
      picker_tab: 2,
      ai_open: crate::prefs::get_bool("ai_open").unwrap_or(false),
      hide_muted: crate::prefs::get_bool("hide_muted").unwrap_or(false),
      popout_pos: None,
      seen_before: HashMap::new(),
      user_settings: None,
    };
    crate::voice::voice_set(&store.voice, store.vsettings.clone());
    crate::voice::start_ptt(store.voice.shared());
    store.poll_voice(cx);
    store.seed_unread();
    store.load_presence(cx);
    // every server's member list, a little later: DM presence and platform icons need them
    let gids: Vec<u64> = store.guilds.iter().map(|g| g.id).collect();
    cx.spawn(async move |this, cx| {
      cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
      for g in gids {
        this.update(cx, |s, cx| s.ensure_members(g, cx)).ok();
        cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
      }
    })
    .detach();
    store.pump(rx, cx);
    store
  }

  /// Unread on start-up: anything whose newest message is past what we last read.
  /// First run: everything counts as read.
  fn seed_unread(&mut self) {
    let first_run = self.read.is_empty();
    let all: Vec<(u64, u64)> = self.guilds.iter().flat_map(|g| g.channels.iter()).chain(self.dms.iter()).filter(|c| c.kind != Kind::Category && c.last > 0).map(|c| (c.id, c.last)).collect();
    for (id, last) in all {
      match self.read.get(&id) {
        None => {
          self.read.insert(id, last);
        }
        Some(r) if !first_run && last > *r => {
          self.unread.insert(id, Unread { n: 1, mentions: 0 });
        }
        _ => {}
      }
    }
    crate::prefs::set_map("read", &self.read);
  }

  pub fn mark_read(&mut self, cid: u64, id: u64) {
    if self.read.get(&cid).is_none_or(|r| *r < id) {
      self.read.insert(cid, id);
      crate::prefs::set_map("read", &self.read);
    }
  }

  pub fn load_presence(&mut self, cx: &mut Context<Self>) {
    let req = self.api.get::<wire::Presence>("/presence");
    cx.spawn(async move |this, cx| {
      if let Ok(p) = req.await {
        this
          .update(cx, |this, cx| {
            this.presence = (status(&p.status), p.activity.map(|a| activity_line(&a).into()));
            cx.emit(StoreEvent::Guilds);
          })
          .ok();
      }
    })
    .detach();
  }

  pub fn open_profile(&mut self, uid: u64, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
    self.profile = Some((uid, at, None));
    cx.emit(StoreEvent::Profile);
    let gid = self.gid;
    let req = self.api.get::<wire::Profile>(if gid == DMS { format!("/users/{uid}") } else { format!("/users/{uid}?guild={gid}") });
    cx.spawn(async move |this, cx| {
      let got = req.await;
      this
        .update(cx, |this, cx| {
          if let (Some(p), Ok(data)) = (this.profile.as_mut(), got) {
            if p.0 == uid {
              p.2 = Some(data);
              cx.emit(StoreEvent::Profile);
            }
          }
        })
        .ok();
    })
    .detach();
  }

  pub fn open_menu(&mut self, at: gpui::Point<gpui::Pixels>, items: Vec<MenuItem>, cx: &mut Context<Self>) {
    self.profile = None;
    self.menu = Some((at, items));
    cx.emit(StoreEvent::Overlay);
  }

  pub fn close_overlays(&mut self, cx: &mut Context<Self>) {
    if self.menu.take().is_some() | self.lightbox.take().is_some() {
      cx.emit(StoreEvent::Overlay);
    }
  }

  pub fn lightbox_step(&mut self, delta: i32, cx: &mut Context<Self>) {
    let Some(lb) = self.lightbox.as_mut() else { return };
    let n = lb.gallery.len() as i32;
    if n < 2 {
      return;
    }
    let ix = (lb.ix as i32 + delta).rem_euclid(n) as usize;
    let (url, w, h, anim, open) = lb.gallery[ix].clone();
    *lb = Lightbox { url, w, h, anim, open, gallery: lb.gallery.clone(), ix };
    cx.emit(StoreEvent::Overlay);
  }

  pub fn open_lightbox(&mut self, l: Lightbox, cx: &mut Context<Self>) {
    self.lightbox = Some(l);
    cx.emit(StoreEvent::Overlay);
  }

  /// Marks a channel read up to its newest message and clears its badge.
  pub fn mark_channel_read(&mut self, cid: u64, cx: &mut Context<Self>) {
    if let Some(last) = self.channel(cid).map(|c| c.last) {
      self.mark_read(cid, last);
    }
    self.unread.remove(&cid);
    cx.emit(StoreEvent::Channels(self.guild_of(cid)));
    cx.emit(StoreEvent::Guilds);
  }

  pub fn mark_guild_read(&mut self, gid: u64, cx: &mut Context<Self>) {
    let ids: Vec<u64> = if gid == DMS { self.dms.iter().map(|c| c.id).collect() } else { self.guild(gid).map(|g| g.channels.iter().map(|c| c.id).collect()).unwrap_or_default() };
    for id in ids {
      self.mark_channel_read(id, cx);
    }
  }

  pub fn insert_text(&mut self, text: String, cx: &mut Context<Self>) {
    cx.emit(StoreEvent::Insert(text));
  }

  pub fn close_profile(&mut self, cx: &mut Context<Self>) {
    if self.profile.take().is_some() {
      cx.emit(StoreEvent::Profile);
    }
  }

  pub fn set_compose(&mut self, c: Option<Compose>, cx: &mut Context<Self>) {
    self.compose = c;
    cx.emit(StoreEvent::Compose);
  }

  /// The voice channel we're in, if any.
  pub fn voice_channel(&self) -> Option<u64> {
    self.in_vc
  }

  /// Discord's click on a voice channel: join it and show the call.
  pub fn join_voice(&mut self, cid: u64, cx: &mut Context<Self>) {
    if self.cid != Some(cid) {
      self.open_channel(cid, cx);
    }
    if self.in_vc == Some(cid) {
      return;
    }
    if self.in_vc.is_some() {
      self.leave_voice(cx);
    }
    match crate::voice::voice_join(&self.voice, cid.to_string()) {
      Ok(()) => {
        self.in_vc = Some(cid);
        self.vc_up = false;
      }
      Err(e) => self.notice(format!("Voice: {e}"), cx),
    }
    cx.emit(StoreEvent::Voice);
    cx.emit(StoreEvent::Channels(self.guild_of(cid)));
    cx.emit(StoreEvent::Guilds);
  }

  /// Per-person playback volume, 0–2 (Discord's 0–200%).
  pub fn set_gain(&mut self, uid: u64, g: f32, cx: &mut Context<Self>) {
    let g = (g * 100.).round() / 100.;
    if (g - 1.).abs() < 0.005 {
      self.vsettings.gains.remove(&uid.to_string());
    } else {
      self.vsettings.gains.insert(uid.to_string(), g);
    }
    self.save_voice(cx);
    cx.emit(StoreEvent::Overlay);
  }

  /// Opens Server Settings at `section` (overview, roles, emojis, stickers, invites, bans, audit, webhooks).
  pub fn open_server_settings(&mut self, gid: u64, section: &str, cx: &mut Context<Self>) {
    self.menu = None;
    self.profile = None;
    self.server_settings = Some((gid, section.to_string()));
    cx.emit(StoreEvent::Overlay);
  }

  /// Opens (creating if needed) the DM with `uid`.
  pub fn open_dm(&mut self, uid: u64, cx: &mut Context<Self>) {
    if let Some((&cid, _)) = self.dm_users.iter().find(|(_, u)| **u == uid) {
      self.open_channel(cid, cx);
      return;
    }
    let job = self.api.send(reqwest::Method::POST, "/dms", Some(serde_json::json!({ "userId": uid.to_string() })));
    cx.spawn(async move |this, cx| {
      let r = job.await;
      this.update(cx, |s, cx| match r.ok().and_then(|v| serde_json::from_value::<wire::Dm>(v["dm"].clone()).ok()) {
        Some(dm) => {
          let row = dm_row(&dm);
          let cid = row.id;
          if !s.dms.iter().any(|c| c.id == cid) {
            s.dm_users.insert(cid, sf(&dm.user.id));
            s.dms.insert(0, row);
          }
          cx.emit(StoreEvent::Channels(DMS));
          s.open_channel(cid, cx);
        }
        None => s.notice("Couldn't open a DM with them", cx),
      })
      .ok();
    })
    .detach();
  }

  pub fn toggle_ai(&mut self, cx: &mut Context<Self>) {
    self.ai_open = !self.ai_open;
    crate::prefs::set_json("ai_open", serde_json::Value::Bool(self.ai_open));
    cx.emit(StoreEvent::Overlay);
  }

  pub fn open_picker(&mut self, at: gpui::Point<gpui::Pixels>, f: PickFor, cx: &mut Context<Self>) {
    self.open_picker_on(at, f, 2, cx);
  }

  pub fn open_picker_on(&mut self, at: gpui::Point<gpui::Pixels>, f: PickFor, tab: u8, cx: &mut Context<Self>) {
    self.picker_tab = tab;
    self.menu = None;
    self.picker = Some((at, f));
    cx.emit(StoreEvent::Overlay);
  }

  pub fn close_picker(&mut self, cx: &mut Context<Self>) {
    if self.picker.take().is_some() {
      cx.emit(StoreEvent::Overlay);
    }
  }

  /// An emoji was picked: `key` is the character, or `name:id` for a custom one.
  pub fn picked_emoji(&mut self, key: String, keep_open: bool, cx: &mut Context<Self>) {
    let Some((_, f)) = self.picker else { return };
    let mut freq = crate::prefs::get_json("emoji_freq").and_then(|v| serde_json::from_value::<HashMap<String, u32>>(v).ok()).unwrap_or_default();
    *freq.entry(key.clone()).or_default() += 1;
    crate::prefs::set_json("emoji_freq", serde_json::to_value(&freq).unwrap_or_default());
    match f {
      PickFor::Composer => {
        let text = match key.split_once(':') {
          Some((name, _)) => format!(":{name}: "),
          None => key.clone(),
        };
        self.insert_text(text, cx);
      }
      PickFor::React(cid, mid) => {
        let path = format!("/channels/{cid}/messages/{mid}/reactions/{}", crate::chat::pct(&key));
        self.api.act(reqwest::Method::PUT, path, None, self.errors.clone());
      }
    }
    if !keep_open {
      self.close_picker(cx);
    }
  }

  /// Custom emoji by name for sending: this server's first, then any server V1 is in.
  pub fn custom_emoji(&self, name: &str) -> Option<(u64, bool)> {
    let here = self.guild(self.gid).into_iter();
    let rest = self.guilds.iter().filter(|g| g.id != self.gid);
    here.chain(rest).flat_map(|g| g.emojis.iter()).find(|e| e.1.as_ref() == name).map(|e| (e.0, e.2))
  }

  pub fn open_soundboard(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
    if matches!(self.popout, Some((Popout::Soundboard, _))) {
      self.popout = None;
    } else {
      self.menu = None;
      self.popout = Some((Popout::Soundboard, 0));
      self.popout_pos = Some(at);
    }
    cx.emit(StoreEvent::Overlay);
  }

  /// ~/Soundboard, ordered by the number in front of each name ("101 vine boom.mp3").
  pub fn sounds() -> Vec<(String, std::path::PathBuf, Option<String>)> {
    let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Soundboard");
    let mut v: Vec<(u32, String, std::path::PathBuf, Option<String>)> = std::fs::read_dir(&dir)
      .into_iter()
      .flatten()
      .flatten()
      .filter_map(|e| {
        let p = e.path();
        let ext = p.extension()?.to_str()?.to_lowercase();
        if !matches!(ext.as_str(), "mp3" | "ogg" | "wav" | "m4a" | "opus" | "flac" | "webm") {
          return None;
        }
        let stem = p.file_stem()?.to_str()?.to_string();
        let (num, name) = stem.split_once(' ').map(|(a, b)| (a.parse().unwrap_or(u32::MAX), b.to_string())).unwrap_or((u32::MAX, stem.clone()));
        let thumb = dir.join(".thumbs").join(format!("{stem}.jpg"));
        Some((num, name, p, thumb.exists().then(|| thumb.to_string_lossy().to_string())))
      })
      .collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| (x.1, x.2, x.3)).collect()
  }

  pub fn play_sound(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
    if self.in_vc.is_none() {
      self.notice("Join a voice channel to use the soundboard", cx);
      return;
    }
    crate::voice::play_sound(&self.voice, path);
  }

  pub fn toggle_hide_muted(&mut self, cx: &mut Context<Self>) {
    self.hide_muted = !self.hide_muted;
    crate::prefs::set_json("hide_muted", serde_json::Value::Bool(self.hide_muted));
    cx.emit(StoreEvent::Channels(self.gid));
  }

  /// Every thread in a server, from the server dropdown.
  pub fn open_server_threads(&mut self, gid: u64, cx: &mut Context<Self>) {
    self.menu = None;
    self.popout = Some((Popout::Threads, gid));
    self.popout_pos = Some(gpui::point(gpui::px(72. + 8.), gpui::px(32. + 49. - 4.)));
    cx.emit(StoreEvent::Overlay);
  }

  pub fn toggle_popout(&mut self, p: Popout, cx: &mut Context<Self>) {
    self.popout_pos = None;
    let Some(cid) = self.cid else { return };
    if self.popout == Some((p, cid)) {
      self.popout = None;
      cx.emit(StoreEvent::Overlay);
      return;
    }
    self.menu = None;
    self.popout = Some((p, cid));
    if p == Popout::Pins {
      self.pins = None;
      let job = self.api.get::<serde_json::Value>(format!("/channels/{cid}/pins"));
      cx.spawn(async move |this, cx| {
        let r = job.await;
        this.update(cx, |s, cx| {
          if s.popout == Some((Popout::Pins, cid)) {
            s.pins = Some(match r {
              Ok(v) => Ok(serde_json::from_value(v["messages"].clone()).unwrap_or_default()),
              Err(e) => Err(e.to_string()),
            });
            cx.emit(StoreEvent::Overlay);
          }
        })
        .ok();
      })
      .detach();
    }
    cx.emit(StoreEvent::Overlay);
  }

  pub fn close_popout(&mut self, cx: &mut Context<Self>) {
    if self.popout.take().is_some() {
      cx.emit(StoreEvent::Overlay);
    }
  }

  pub fn toggle_members(&mut self, cx: &mut Context<Self>) {
    self.show_members = !self.show_members;
    crate::prefs::set_json("show_members", serde_json::Value::Bool(self.show_members));
    cx.emit(StoreEvent::Selected);
    cx.notify();
  }

  pub fn toggle_mute_channel(&mut self, cid: u64, cx: &mut Context<Self>) {
    if !self.muted.remove(&cid) {
      self.muted.insert(cid);
    }
    let m: HashMap<u64, u64> = self.muted.iter().map(|c| (*c, 1)).collect();
    crate::prefs::set_map("muted", &m);
    let gid = self.guild_of(cid);
    cx.emit(StoreEvent::Channels(gid));
    cx.emit(StoreEvent::Guilds);
    cx.emit(StoreEvent::Selected);
  }

  /// People who can be @mentioned here: (id, display name, username, avatar). DMs: the other person.
  pub fn mentionables(&self) -> Vec<(u64, String, String, Option<String>)> {
    if self.gid == DMS {
      let Some(uid) = self.cid.and_then(|c| self.dm_users.get(&c)).copied() else { return vec![] };
      let name = self.cid.and_then(|c| self.channel(c)).map(|c| c.name.to_string()).unwrap_or_default();
      let av = self.cid.and_then(|c| self.channel(c)).and_then(|c| c.icon.clone());
      return vec![(uid, name.clone(), name, av)];
    }
    let see = self.cid.and_then(|c| self.viewers.get(&c)).cloned().flatten();
    self
      .members_raw
      .get(&self.gid)
      .map(|m| m.members.iter().filter(|x| see.as_ref().is_none_or(|s| s.contains(&sf(&x.user.id)))).map(|x| (sf(&x.user.id), x.user.name.clone(), x.user.username.clone(), x.user.avatar.clone())).collect())
      .unwrap_or_default()
  }

  /// `:name:` of a custom emoji → `<:name:id>` / `<a:name:id>` (unicode shortcodes are left for Discord's own parsing).
  fn resolve_custom_emoji(&self, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(':') {
      let (before, after) = rest.split_at(i);
      out.push_str(before);
      let after = &after[1..];
      match after.find(':') {
        Some(j) if j > 1 && !before.ends_with('<') && !before.ends_with("<a") && after[..j].chars().all(|c| c.is_alphanumeric() || c == '_' || c == '~') => {
          let name = &after[..j];
          if let Some((id, anim)) = self.custom_emoji(name).filter(|_| emojis::get_by_shortcode(name).is_none()) {
            out.push_str(&format!("<{}:{name}:{id}>", if anim { "a" } else { "" }));
            rest = &after[j + 1..];
            continue;
          }
          out.push(':');
          rest = after;
        }
        _ => {
          out.push(':');
          rest = after;
        }
      }
    }
    out.push_str(rest);
    out
  }

  /// Roles that can be @mentioned here: (id, name, colour).
  pub fn mention_roles(&self) -> Vec<(u64, String, Option<String>)> {
    self.members_raw.get(&self.gid).map(|m| m.roles.iter().filter(|r| r.name != "@everyone").map(|r| (sf(&r.id), r.name.clone(), r.color.clone())).collect()).unwrap_or_default()
  }

  /// Discord's send-side conversion: `@name` / `@username` → `<@id>`, `#channel` → `<#id>` (longest name wins).
  pub fn resolve_mentions(&self, text: &str) -> String {
    // people and roles share the @ namespace; roles become <@&id> (marked with the high bit here)
    let mut people: Vec<(String, u64)> = self.mentionables().into_iter().flat_map(|(id, n, u, _)| [(n.to_lowercase(), id), (u.to_lowercase(), id)]).filter(|(n, _)| !n.is_empty() && n != "everyone" && n != "here").collect();
    people.extend(self.mention_roles().into_iter().map(|(id, n, _)| (n.to_lowercase(), id | (1 << 63))));
    people.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
    let chans: Vec<(String, u64)> = {
      let mut v: Vec<(String, u64)> = self.guild(self.gid).map(|g| g.channels.iter().filter(|c| c.kind != Kind::Category).map(|c| (c.name.to_lowercase(), c.id)).collect()).unwrap_or_default();
      v.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
      v
    };
    let text = &self.resolve_custom_emoji(text);
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
      return text.to_string(); // case-folding changed byte offsets; leave it alone rather than mangle it
    }
    let (b, mut out, mut i) = (text.as_bytes(), String::with_capacity(text.len()), 0usize);
    let mut in_code = false;
    while i < b.len() {
      let ch = b[i];
      if ch == b'`' {
        in_code = !in_code;
      }
      let at_start = i == 0 || (b[i - 1] as char).is_whitespace() || b[i - 1] == b'(';
      if !in_code && at_start && (ch == b'@' || ch == b'#') {
        let rest = &lower[i + 1..];
        let list = if ch == b'@' { &people } else { &chans };
        let hit = list.iter().find(|(n, _)| {
          rest.starts_with(n.as_str()) && rest[n.len()..].chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
        });
        if let Some((n, id)) = hit {
          out.push_str(&if ch == b'#' { format!("<#{id}>") } else if id & (1 << 63) != 0 { format!("<@&{}>", id & !(1 << 63)) } else { format!("<@{id}>") });
          i += 1 + n.len();
          continue;
        }
      }
      let c = text[i..].chars().next().unwrap();
      out.push(c);
      i += c.len_utf8();
    }
    out
  }

  pub fn open_modal(&mut self, m: Modal, cx: &mut Context<Self>) {
    self.menu = None;
    self.modal = Some(m);
    cx.emit(StoreEvent::Overlay);
  }

  pub fn close_modal(&mut self, cx: &mut Context<Self>) {
    if self.modal.take().is_some() {
      cx.emit(StoreEvent::Overlay);
    }
  }

  /// An action on V1 with a toast for the result ("Done" text, or the error).
  pub fn call(&self, method: reqwest::Method, path: impl Into<String>, body: Option<serde_json::Value>, done: impl Into<SharedString>, cx: &mut Context<Self>) {
    let (job, done) = (self.api.send(method, path, body), done.into());
    cx.spawn(async move |this, cx| {
      let r = job.await;
      this.update(cx, |s, cx| match r {
        Ok(_) => {
          if !done.is_empty() {
            s.notice(done, cx)
          }
        }
        Err(e) => s.notice(e.to_string(), cx),
      })
      .ok();
    })
    .detach();
  }

  pub fn open_user_settings(&mut self, section: &str, cx: &mut Context<Self>) {
    self.menu = None;
    self.profile = None;
    self.user_settings = Some(section.to_string());
    cx.emit(StoreEvent::Overlay);
  }

  pub fn close_user_settings(&mut self, cx: &mut Context<Self>) {
    if self.user_settings.take().is_some() {
      cx.emit(StoreEvent::Overlay);
    }
  }

  /// Apply new voice settings (devices, mode, key, threshold, noise) and save them.
  pub fn set_voice_settings(&mut self, v: crate::voice::Settings, cx: &mut Context<Self>) {
    self.vsettings = v;
    self.save_voice(cx);
  }

  pub fn close_server_settings(&mut self, cx: &mut Context<Self>) {
    if self.server_settings.take().is_some() {
      cx.emit(StoreEvent::Overlay);
    }
  }

  pub fn toggle_call_chat(&mut self, cx: &mut Context<Self>) {
    self.call_chat = !self.call_chat;
    crate::prefs::set_json("call_chat", serde_json::Value::Bool(self.call_chat));
    cx.emit(StoreEvent::Voice);
    cx.notify();
  }

  /// Pick an app playing audio and mix it into what we send (or stop sharing).
  pub fn share_menu(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
    if self.sharing.take().is_some() {
      let _ = crate::voice::share_audio(&self.voice, None);
      self.notice("Stopped sharing audio", cx);
      cx.emit(StoreEvent::Voice);
      return;
    }
    let job = crate::api::rt().spawn_blocking(crate::voice::audio_apps);
    cx.spawn(async move |this, cx| {
      let apps = job.await.unwrap_or_default();
      this.update(cx, |this, cx| {
        let list = apps.as_array().cloned().unwrap_or_default();
        if list.is_empty() {
          this.notice("No app is playing audio right now. Start playback, then try again.", cx);
          return;
        }
        let me = cx.entity().downgrade();
        let items = list
          .iter()
          .take(10)
          .map(|a| {
            let (id, app) = (a["id"].as_u64(), a["app"].as_str().unwrap_or("App").to_string());
            let media = a["media"].as_str().map(|m| format!(" · {}", m.chars().take(40).collect::<String>())).unwrap_or_default();
            let me = me.clone();
            MenuItem::new(format!("{app}{media}"), move |cx| {
              let app = app.clone();
              me.update(cx, |s, cx| match crate::voice::share_audio(&s.voice, id) {
                Ok(_) => {
                  s.notice(format!("Sharing {app} into the call"), cx);
                  s.sharing = Some(app);
                  cx.emit(StoreEvent::Voice);
                }
                Err(e) => s.notice(e, cx),
              })
              .ok();
            })
          })
          .collect();
        let up = gpui::point(at.x, at.y - px_f(40. * list.len().min(10) as f32 + 16.));
        this.open_menu(up, items, cx);
      })
      .ok();
    })
    .detach();
  }

  pub fn leave_voice(&mut self, cx: &mut Context<Self>) {
    crate::voice::voice_leave(&self.voice);
    if self.sharing.take().is_some() {
      let _ = crate::voice::share_audio(&self.voice, None);
    }
    self.vc_up = false;
    self.vc_since = None;
    if let Some(c) = self.in_vc.take() {
      cx.emit(StoreEvent::Channels(self.guild_of(c)));
    }
    self.speaking.clear();
    self.self_speaking = false;
    cx.emit(StoreEvent::Voice);
    cx.emit(StoreEvent::Guilds);
  }

  fn save_voice(&mut self, cx: &mut Context<Self>) {
    crate::voice::voice_set(&self.voice, self.vsettings.clone());
    crate::prefs::set_json("voice", serde_json::to_value(&self.vsettings).unwrap_or_default());
    cx.emit(StoreEvent::Voice);
  }

  pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
    self.vsettings.muted = !self.vsettings.muted;
    if !self.vsettings.muted {
      self.vsettings.deaf = false;
    }
    self.save_voice(cx);
  }

  pub fn toggle_deaf(&mut self, cx: &mut Context<Self>) {
    self.vsettings.deaf = !self.vsettings.deaf;
    self.vsettings.muted = self.vsettings.deaf;
    self.save_voice(cx);
  }

  /// The audio engine runs on its own threads; pick up its state ~15 times a second.
  fn poll_voice(&mut self, cx: &mut Context<Self>) {
    cx.spawn(async move |this, cx| {
      loop {
        cx.background_executor().timer(std::time::Duration::from_millis(66)).await;
        let alive = this
          .update(cx, |this, cx| {
            let sh = this.voice.shared();
            for e in sh.take_events() {
              match e["t"].as_str() {
                Some("ended") => {
                  this.vc_up = false;
                  this.vc_since = None;
                  if this.sharing.take().is_some() {
                    let _ = crate::voice::share_audio(&this.voice, None);
                  }
                  if let Some(c) = this.in_vc.take() {
                    cx.emit(StoreEvent::Channels(this.guild_of(c)));
                  }
                  this.speaking.clear();
                  cx.emit(StoreEvent::Voice);
                  cx.emit(StoreEvent::Guilds);
                }
                Some("error") => this.notice(e["error"].as_str().unwrap_or("voice error").to_string(), cx),
                _ => {}
              }
            }
            let s = sh.sending();
            if s != this.self_speaking {
              this.self_speaking = s;
              if let Some(c) = this.in_vc {
                cx.emit(StoreEvent::Channels(this.guild_of(c)));
              }
              cx.emit(StoreEvent::Voice);
            }
            // the call timer in the voice panel
            if let Some(t0) = this.vc_since {
              let sec = t0.elapsed().as_secs();
              if sec != this.vc_tick {
                this.vc_tick = sec;
                cx.emit(StoreEvent::Voice);
              }
            }
          })
          .is_ok();
        if !alive {
          break;
        }
      }
    })
    .detach();
  }

  pub fn read_all(&mut self, cx: &mut Context<Self>) {
    let all: Vec<(u64, u64)> = self.guilds.iter().flat_map(|g| g.channels.iter()).chain(self.dms.iter()).map(|c| (c.id, c.last)).collect();
    for (id, last) in all {
      if last > 0 && self.read.get(&id).is_none_or(|r| *r < last) {
        self.read.insert(id, last);
      }
    }
    crate::prefs::set_map("read", &self.read);
    self.unread.clear();
    cx.emit(StoreEvent::Guilds);
    cx.emit(StoreEvent::Channels(self.gid));
  }

  pub fn toggle_category(&mut self, id: u64, cx: &mut Context<Self>) {
    if !self.shut.remove(&id) {
      self.shut.insert(id);
    }
    crate::prefs::set_map("shut", &self.shut.iter().map(|x| (*x, 1)).collect());
    cx.emit(StoreEvent::Channels(self.gid));
  }

  pub fn go_back(&mut self, cx: &mut Context<Self>) {
    if let Some(c) = self.back.pop() {
      if let Some(cur) = self.cid {
        self.fwd.push(cur);
      }
      self.moving = true;
      self.open_channel(c, cx);
      self.moving = false;
    }
  }

  pub fn go_fwd(&mut self, cx: &mut Context<Self>) {
    if let Some(c) = self.fwd.pop() {
      if let Some(cur) = self.cid {
        self.back.push(cur);
      }
      self.moving = true;
      self.open_channel(c, cx);
      self.moving = false;
    }
  }

  fn pump(&mut self, mut rx: mpsc::UnboundedReceiver<Value>, cx: &mut Context<Self>) {
    cx.spawn(async move |this, cx| {
      while let Some(first) = rx.recv().await {
        // drain bursts so a flood of events costs one pass, not one frame each
        let mut batch = vec![first];
        while let Ok(more) = rx.try_recv() {
          batch.push(more);
          if batch.len() > 256 {
            break;
          }
        }
        if this.update(cx, |this, cx| for ev in batch { this.on_event(ev, cx) }).is_err() {
          break;
        }
      }
    })
    .detach();
  }

  pub fn guild(&self, id: u64) -> Option<&GuildRow> {
    self.guilds.iter().find(|g| g.id == id)
  }

  pub fn channel(&self, id: u64) -> Option<&ChannelRow> {
    self.guilds.iter().flat_map(|g| g.channels.iter()).chain(self.dms.iter()).find(|c| c.id == id)
  }

  pub fn guild_of(&self, cid: u64) -> u64 {
    self.guilds.iter().find(|g| g.channels.iter().any(|c| c.id == cid)).map(|g| g.id).unwrap_or(DMS)
  }

  pub fn guild_unread(&self, gid: u64) -> Unread {
    let mut u = Unread::default();
    let ids: Vec<u64> = if gid == DMS { self.dms.iter().map(|c| c.id).collect() } else { self.guild(gid).map(|g| g.channels.iter().map(|c| c.id).collect()).unwrap_or_default() };
    for id in ids {
      if let Some(x) = self.unread.get(&id) {
        u.n += x.n;
        u.mentions += x.mentions;
      }
    }
    u
  }

  // ---- navigation -----------------------------------------------------------------

  pub fn open_guild(&mut self, gid: u64, cx: &mut Context<Self>) {
    if self.gid == gid && self.cid.is_some() {
      return;
    }
    self.gid = gid;
    crate::prefs::set_u64("gid", gid);
    let pick = self.last_in.get(&gid).copied().filter(|c| self.channel(*c).is_some_and(|c| c.kind != Kind::Category)).or_else(|| {
      if gid == DMS {
        self.dms.first().map(|c| c.id)
      } else {
        self.guild(gid).and_then(|g| g.channels.iter().find(|c| matches!(c.kind, Kind::Text | Kind::News)).map(|c| c.id))
      }
    });
    self.cid = None;
    if gid != DMS {
      self.ensure_members(gid, cx);
    }
    match pick {
      Some(c) => self.open_channel(c, cx),
      None => {
        cx.emit(StoreEvent::Selected);
        cx.notify();
      }
    }
  }

  pub fn open_channel(&mut self, cid: u64, cx: &mut Context<Self>) {
    let gid = self.guild_of(cid);
    if gid != self.gid {
      self.gid = gid;
      crate::prefs::set_u64("gid", gid);
    }
    if let Some(old) = self.cid.filter(|o| *o != cid && !self.moving) {
      self.back.push(old);
      if self.back.len() > 50 {
        self.back.remove(0);
      }
      self.fwd.clear();
    }
    if let Some(last) = self.channel(cid).map(|c| c.last) {
      // remember where you'd read up to: the chat draws the NEW line and "N new messages" bar from it
      let before = self.read.get(&cid).copied().unwrap_or(0);
      if before > 0 && before < last {
        self.seen_before.insert(cid, before);
      } else {
        self.seen_before.remove(&cid);
      }
      self.mark_read(cid, last);
    }
    self.cid = Some(cid);
    self.popout = None;
    self.last_in.insert(gid, cid);
    if gid != DMS {
      self.ensure_viewers(cid, cx);
    }
    crate::prefs::set_map("last_in", &self.last_in);
    self.unread.remove(&cid);
    if self.compose.as_ref().is_some_and(|c| !matches!(c, Compose::Reply { cid: x, .. } | Compose::Edit { cid: x, .. } if *x == cid)) {
      self.compose = None;
      cx.emit(StoreEvent::Compose);
    }
    self.chat(cid, cx);
    cx.emit(StoreEvent::Selected);
    cx.emit(StoreEvent::Channels(gid));
    cx.notify();
  }

  /// The chat for `cid`, created (and its history requested) on first use. Kept in an LRU.
  pub fn chat(&mut self, cid: u64, cx: &mut Context<Self>) -> Entity<Chat> {
    self.chat_lru.retain(|c| *c != cid);
    self.chat_lru.push_back(cid);
    if let Some(c) = self.chats.get(&cid) {
      return c.clone();
    }
    let (weak, api, http, names, me) = (cx.weak_entity(), self.api.clone(), self.http.clone(), self.names.clone(), self.me);
    let chat = cx.new(|cx| Chat::new(cid, weak, api, http, names, me, cx));
    self.chats.insert(cid, chat.clone());
    while self.chat_lru.len() > KEEP_CHATS {
      let old = self.chat_lru.pop_front().unwrap();
      if Some(old) != self.cid {
        self.chats.remove(&old);
      } else {
        self.chat_lru.push_back(old);
        break;
      }
    }
    chat
  }

  pub fn current_chat(&self) -> Option<Entity<Chat>> {
    self.cid.and_then(|c| self.chats.get(&c).cloned())
  }

  /// Discord's member list only shows people who can see the channel.
  fn ensure_viewers(&mut self, cid: u64, cx: &mut Context<Self>) {
    if self.viewers.contains_key(&cid) || !self.viewers_loading.insert(cid) {
      return;
    }
    let req = self.api.get::<serde_json::Value>(format!("/channels/{cid}/viewers"));
    let gid = self.guild_of(cid);
    cx.spawn(async move |this, cx| {
      let got = req.await;
      this
        .update(cx, |this, cx| {
          this.viewers_loading.remove(&cid);
          let Ok(v) = got else { return };
          let set = (!v["all"].as_bool().unwrap_or(true)).then(|| Arc::new(v["ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()?.parse().ok()).collect()).unwrap_or_default()));
          this.viewers.insert(cid, set);
          cx.emit(StoreEvent::Members(gid));
        })
        .ok();
    })
    .detach();
  }

  /// Members who can see the open channel (the whole server's list when everyone can).
  pub fn channel_members(&self) -> Arc<Vec<MemberItem>> {
    let all = self.members.get(&self.gid).cloned().unwrap_or_default();
    let Some(cid) = self.cid else { return all };
    let Some(Some(ids)) = self.viewers.get(&cid).or_else(|| self.channel(cid).and_then(|c| c.parent).and_then(|p| self.viewers.get(&p))) else { return all };
    let key = Arc::as_ptr(&all) as usize;
    if let Some((c, k, v)) = self.members_view.borrow().as_ref() {
      if *c == cid && *k == key {
        return v.clone();
      }
    }
    let mut out: Vec<MemberItem> = vec![];
    let mut head: Option<(String, Vec<MemberItem>)> = None;
    let flush = |out: &mut Vec<MemberItem>, head: Option<(String, Vec<MemberItem>)>| {
      if let Some((name, rows)) = head.filter(|h| !h.1.is_empty()) {
        out.push(MemberItem::Header(format!("{name} — {}", rows.len()).into()));
        out.extend(rows);
      }
    };
    for it in all.iter() {
      match it {
        MemberItem::Header(h) => {
          flush(&mut out, head.take());
          head = Some((h.rsplit_once(" — ").map(|x| x.0).unwrap_or(h).to_string(), vec![]));
        }
        MemberItem::Member(m) if ids.contains(&m.id) => {
          if let Some((_, rows)) = head.as_mut() {
            rows.push(it.clone());
          }
        }
        _ => {}
      }
    }
    flush(&mut out, head);
    let out = Arc::new(out);
    *self.members_view.borrow_mut() = Some((cid, key, out.clone()));
    out
  }

  pub fn ensure_members(&mut self, gid: u64, cx: &mut Context<Self>) {
    if gid == DMS || self.members.contains_key(&gid) || !self.members_loading.insert(gid) {
      return;
    }
    let req = self.api.get::<wire::Members>(format!("/guilds/{gid}/members"));
    let names = self.names.clone();
    cx.spawn(async move |this, cx| {
      let got = req.await;
      this
        .update(cx, |this, cx| {
          this.members_loading.remove(&gid);
          if let Ok(ms) = got {
            this.members.insert(gid, Arc::new(member_items(&ms, &names)));
            this.members_raw.insert(gid, ms);
            cx.emit(StoreEvent::Members(gid));
            cx.emit(StoreEvent::Channels(DMS));
          }
        })
        .ok();
    })
    .detach();
  }

  pub fn notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
    cx.emit(StoreEvent::Notice(text.into()));
  }

  // ---- live events ------------------------------------------------------------------

  fn on_event(&mut self, d: Value, cx: &mut Context<Self>) {
    let t = d.get("t").and_then(|t| t.as_str()).unwrap_or("");
    match t {
      "msg" | "msgUpdate" => {
        let Ok(m) = serde_json::from_value::<wire::Message>(d["m"].clone()) else { return };
        let cid = sf(&m.channel_id);
        if let Some(chat) = self.chats.get(&cid).cloned() {
          chat.update(cx, |chat, cx| chat.upsert(m.clone(), t == "msg", cx));
        }
        if t == "msg" {
          let mid = sf(&m.id);
          for c in self.guilds.iter_mut().flat_map(|g| g.channels.iter_mut()).chain(self.dms.iter_mut()).filter(|c| c.id == cid) {
            c.last = c.last.max(mid);
          }
          if Some(cid) == self.cid || sf(&m.author.id) == self.me {
            self.mark_read(cid, mid);
          }
        }
        if t == "msg" && Some(cid) != self.cid && sf(&m.author.id) != self.me {
          let u = self.unread.entry(cid).or_default();
          u.n += 1;
          if d["m"]["mentionsMe"].as_bool() == Some(true) || self.dms.iter().any(|c| c.id == cid) {
            u.mentions += 1;
          }
          cx.emit(StoreEvent::Channels(self.guild_of(cid)));
          cx.emit(StoreEvent::Guilds);
        }
        if t == "msg" {
          if let Some(list) = self.typing.get_mut(&cid) {
            let a = sf(&m.author.id);
            list.retain(|x| x.0 != a);
            cx.emit(StoreEvent::Typing(cid));
          }
        }
      }
      "msgDelete" => {
        let cid = sf(d["channelId"].as_str().unwrap_or(""));
        let id = sf(d["id"].as_str().unwrap_or(""));
        if let Some(chat) = self.chats.get(&cid).cloned() {
          chat.update(cx, |chat, cx| chat.remove(id, cx));
        }
      }
      "reaction" => {
        let cid = sf(d["channelId"].as_str().unwrap_or(""));
        let id = sf(d["id"].as_str().unwrap_or(""));
        if let (Some(chat), Ok(mut r)) = (self.chats.get(&cid).cloned(), serde_json::from_value::<wire::ReactionWire>(d["r"].clone())) {
          // V1's own add/remove (no "by"): trust the action over V1's possibly stale cache flag
          if d["by"].is_null() {
            if let Some(added) = d["added"].as_bool() {
              r.me = added;
            }
          }
          chat.update(cx, |chat, cx| chat.set_reaction(id, r, cx));
        }
      }
      "typing" => {
        let cid = sf(d["channelId"].as_str().unwrap_or(""));
        let uid = sf(d["user"]["id"].as_str().unwrap_or(""));
        let name: SharedString = d["user"]["name"].as_str().unwrap_or("Someone").to_string().into();
        let list = self.typing.entry(cid).or_default();
        list.retain(|x| x.0 != uid);
        list.push((uid, name, std::time::Instant::now()));
        cx.emit(StoreEvent::Typing(cid));
        let gid = self.guild_of(cid);
        cx.emit(StoreEvent::Channels(gid));
        cx.spawn(async move |this, cx| {
          cx.background_executor().timer(std::time::Duration::from_millis(10_200)).await;
          this
            .update(cx, |this, cx| {
              if let Some(l) = this.typing.get_mut(&cid) {
                l.retain(|x| x.2.elapsed().as_millis() < 10_000);
              }
              cx.emit(StoreEvent::Typing(cid));
              cx.emit(StoreEvent::Channels(gid));
            })
            .ok();
        })
        .detach();
      }
      "presence" => {
        let gid = sf(d["guildId"].as_str().unwrap_or(""));
        let uid = d["userId"].as_str().unwrap_or("");
        if let Some(m) = self.members_raw.get_mut(&gid).and_then(|ms| ms.members.iter_mut().find(|m| m.user.id == uid)) {
          if let Some(s) = d["status"].as_str() {
            m.status = s.to_string();
          }
          m.activity = d["activity"].as_str().map(String::from);
          m.act_type = d["actType"].as_i64();
          m.custom = d["custom"].as_str().map(String::from);
          self.rebuild_members_soon(gid, cx);
          if let Ok(mut n) = self.names.0.write() {
            n.status.insert(uid.to_string(), status(d["status"].as_str().unwrap_or("offline")));
          }
          cx.emit(StoreEvent::Channels(DMS));
        }
      }
      "membersStale" => {
        let gid = sf(d["guildId"].as_str().unwrap_or(""));
        self.members.remove(&gid);
        self.members_raw.remove(&gid);
        self.ensure_members_soon(gid, cx);
      }
      "guild" => {
        if let Ok(g) = serde_json::from_value::<wire::Guild>(d["g"].clone()) {
          let row = guild_row(&g, &self.names);
          let gid = row.id;
          match self.guilds.iter_mut().find(|x| x.id == gid) {
            Some(x) => *x = row,
            None => self.guilds.push(row),
          }
          cx.emit(StoreEvent::Guilds);
          cx.emit(StoreEvent::Channels(gid));
        }
      }
      "voiceStates" => {
        let gid = sf(d["guildId"].as_str().unwrap_or(""));
        if let (Some(g), Some(v)) = (self.guilds.iter_mut().find(|g| g.id == gid), d["voice"].as_object()) {
          for (c, us) in v {
            let list = serde_json::from_value::<Vec<wire::VoiceUser>>(us.clone()).map(|v| v.iter().map(voice_row).collect()).unwrap_or_default();
            g.voice.insert(sf(c), list);
            let since = d["since"][c.as_str()].as_i64();
            if let Some(ch) = g.channels.iter_mut().find(|x| x.id == sf(c)) {
              ch.since = since;
            }
          }
          cx.emit(StoreEvent::Channels(gid));
        }
      }
      // V1's own voice state: set once it's really in the call, null when it leaves
      "voice" => {
        if d["v"].is_null() {
          if self.vc_up {
            self.vc_up = false;
            let why = d["why"].as_str().unwrap_or("");
            if !why.is_empty() && why != "left" {
              self.notice(format!("Voice {why}"), cx);
            }
          }
        } else if self.in_vc.is_some() {
          if !self.vc_up {
            self.vc_since = Some(std::time::Instant::now());
          }
          self.vc_up = true;
        }
        cx.emit(StoreEvent::Voice);
      }
      "speaking" => {
        let uid = sf(d["userId"].as_str().unwrap_or(""));
        if d["on"].as_bool() == Some(true) {
          self.speaking.insert(uid);
        } else {
          self.speaking.remove(&uid);
        }
        cx.emit(StoreEvent::Channels(self.gid));
      }
      "guildGone" => {
        let id = sf(d["id"].as_str().unwrap_or(""));
        self.guilds.retain(|g| g.id != id);
        cx.emit(StoreEvent::Guilds);
      }
      "dm" => {
        if let Ok(dm) = serde_json::from_value::<wire::Dm>(d["dm"].clone()) {
          let row = dm_row(&dm);
          if !self.dms.iter().any(|c| c.id == row.id) {
            self.dm_users.insert(row.id, sf(&dm.user.id));
            self.dms.insert(0, row);
            cx.emit(StoreEvent::Channels(DMS));
          }
        }
      }
      "approve" | "approveGone" => cx.emit(StoreEvent::Ai(d.clone())),
      "_up" => {
        if !self.online {
          self.online = true;
          // missed events while away: reload what's open
          for chat in self.chats.values() {
            chat.update(cx, |c, cx| c.resync(cx));
          }
          // who's in voice may have changed while the socket was down
          let job = self.api.get::<wire::State>("/state");
          cx.spawn(async move |this, cx| {
            let Ok(st) = job.await else { return };
            this.update(cx, |s, cx| {
              for g in &st.guilds {
                let row = guild_row(g, &s.names);
                if let Some(x) = s.guilds.iter_mut().find(|x| x.id == row.id) {
                  x.voice = row.voice;
                  for c in x.channels.iter_mut() {
                    if let Some(n) = row.channels.iter().find(|n| n.id == c.id) {
                      c.since = n.since;
                    }
                  }
                  cx.emit(StoreEvent::Channels(x.id));
                }
              }
              cx.emit(StoreEvent::Guilds);
            })
            .ok();
          })
          .detach();
        }
      }
      "_down" => self.online = false,
      "error" => {
        if let Some(e) = d["error"].as_str() {
          self.notice(e.to_string(), cx);
        }
      }
      _ => {}
    }
  }

  /// Presence changes come in bursts; regroup the list at most every 400 ms.
  fn rebuild_members_soon(&mut self, gid: u64, cx: &mut Context<Self>) {
    if !self.members_dirty.insert(gid) {
      return;
    }
    cx.spawn(async move |this, cx| {
      cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
      this
        .update(cx, |this, cx| {
          this.members_dirty.remove(&gid);
          if let Some(ms) = this.members_raw.get(&gid) {
            let items = member_items(ms, &this.names);
            this.members.insert(gid, Arc::new(items));
            cx.emit(StoreEvent::Members(gid));
          }
        })
        .ok();
    })
    .detach();
  }

  fn ensure_members_soon(&mut self, gid: u64, cx: &mut Context<Self>) {
    if self.members_loading.contains(&gid) {
      return;
    }
    cx.spawn(async move |this, cx| {
      cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
      this.update(cx, |this, cx| this.ensure_members(gid, cx)).ok();
    })
    .detach();
  }
}

pub fn store_of(cx: &App, e: &Entity<Store>) -> u64 {
  e.read(cx).me
}
