//! One channel's message log: history paging, live updates, and row rendering on a
//! virtual list (only rows on screen are laid out; the list keeps its place per channel).

use std::sync::Arc;

use chrono::{Datelike, Local, TimeZone};
use gpui::{
  prelude::FluentBuilder as _, AnyElement, App, Context, FontStyle, MouseButton, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, InteractiveText, IntoElement, ListAlignment,
  ListState, ObjectFit, ParentElement as _, Render, RenderImage, SharedString, StatefulInteractiveElement as _, StrikethroughStyle, Styled as _,
  StyledImage as _, StyledText, UnderlineStyle, WeakEntity, Window, div, img, list, px, svg,
};
use serde_json::{Value, json};

use crate::{
  api::Api,
  images::Images,
  md::{self, Block, Line},
  store::{NameBook, Store, color},
  theme::{self as t, Outline as _},
  wire::{self, sf},
};

const GROUP_MS: i64 = 7 * 60 * 1000;
const MAX_IMG_W: f32 = 400.;
const MAX_IMG_H: f32 = 300.;
/// Discord's own system accounts: shown with the OFFICIAL tag.
const OFFICIAL: &[u64] = &[643945264868098049, 669627189624307712, 1008776202191634432];
const AUTOMOD_ID: u64 = 1008776202191634432;

const JOINS: &[&str] = &[
  "{u} joined the party.",
  "{u} is here.",
  "Welcome, {u}. We hope you brought pizza.",
  "A wild {u} appeared.",
  "{u} just landed.",
  "{u} just slid into the server.",
  "{u} just showed up!",
  "Welcome {u}. Say hi!",
  "{u} hopped into the server.",
  "Everyone welcome {u}!",
  "Glad you're here, {u}.",
  "Good to see you, {u}.",
  "Yay you made it, {u}!",
];

pub fn clock(ts: i64) -> String {
  Local.timestamp_millis_opt(ts).single().map(|d| d.format("%I:%M %P").to_string()).unwrap_or_default()
}

/// Discord's header time: "4:05 pm", "Yesterday at 4:05 pm", "02/09/2026, 4:05 pm".
pub fn when(ts: i64) -> String {
  let Some(d) = Local.timestamp_millis_opt(ts).single() else { return String::new() };
  let days = Local::now().date_naive().num_days_from_ce() - d.date_naive().num_days_from_ce();
  match days {
    0 => clock(ts),
    1 => format!("Yesterday at {}", clock(ts)),
    _ => format!("{}, {}", d.format("%d/%m/%Y"), clock(ts)),
  }
}

fn ago(ms: i64) -> String {
  let m = (chrono::Utc::now().timestamp_millis() - ms) / 60_000;
  let pl = |n: i64| if n == 1 { "" } else { "s" };
  match m {
    m if m < 1 => "just now".into(),
    m if m < 60 => format!("{m} minute{} ago", pl(m)),
    m if m < 1440 => format!("{} hour{} ago", m / 60, pl(m / 60)),
    m if m < 43200 => format!("{} day{} ago", m / 1440, pl(m / 1440)),
    m if m < 525600 => format!("{} month{} ago", m / 43200, pl(m / 43200)),
    m => format!("{} year{} ago", m / 525600, pl(m / 525600)),
  }
}

#[derive(Clone)]
pub struct ImgRef {
  pub url: String,
  pub w: f32,
  pub h: f32,
  pub anim: bool,
  pub open: String,
}

#[derive(Clone)]
pub struct EmbedV {
  pub color: Option<Hsla>,
  pub provider: Option<SharedString>,
  pub author: Option<(SharedString, Option<String>)>,
  pub title: Option<Line>,
  pub url: Option<String>,
  pub desc: Vec<Block>,
  pub fields: Vec<(SharedString, Vec<Block>, bool)>,
  pub image: Option<ImgRef>,
  pub thumb: Option<ImgRef>,
  pub footer: Option<SharedString>,
  pub footer_icon: Option<String>,
  pub stamp: Option<SharedString>,
  /// gifv / image embeds: just the picture, no card.
  pub media_only: bool,
}

#[derive(Clone)]
pub struct ReactV {
  pub key: String,
  pub label: SharedString,
  pub image: Option<String>,
  pub count: u64,
  pub me: bool,
}

#[derive(Clone)]
pub enum Comp {
  Row(Vec<Comp>),
  Button { label: SharedString, emoji: Option<SharedString>, url: Option<String>, style: u8, disabled: bool },
  Select(SharedString),
  Text(Vec<Block>),
  Container(Option<Hsla>, Vec<Comp>),
  Media(Vec<ImgRef>),
  Sep,
}

#[derive(Clone)]
pub struct PollV {
  pub question: SharedString,
  pub answers: Vec<(SharedString, u64)>,
  pub total: u64,
  pub status: SharedString,
}

/// AutoMod's safety cards (type 24).
#[derive(Clone)]
pub struct AlertV {
  pub title: SharedString,
  pub good: bool,
  pub sub: SharedString,
  pub desc: SharedString,
  pub footer: Option<SharedString>,
  pub headline: Option<SharedString>,
}

#[derive(Clone)]
pub struct Msg {
  pub id: u64,
  pub nonce: Option<String>,
  pub pending: bool,
  pub failed: bool,
  pub author: u64,
  pub name: SharedString,
  pub color: Option<Hsla>,
  pub avatar: Option<String>,
  pub bot: bool,
  pub official: bool,
  pub author_id: String,
  pub platforms: Vec<&'static str>,
  pub ts: i64,
  pub day: i32,
  pub when: SharedString,
  pub clock: SharedString,
  pub edited: bool,
  /// Compact one-line notices (joins, pins, boosts, threads): `(icon, colour, text after the name)`.
  pub notice: Option<(&'static str, Hsla, SharedString)>,
  /// AutoMod-voiced lines (security actions) where the actor's name leads the body.
  pub actor_line: Option<(SharedString, Option<Hsla>, SharedString)>,
  pub alert: Option<AlertV>,
  pub blocks: Arc<Vec<Block>>,
  pub reply: Option<(SharedString, Option<Hsla>, SharedString, Option<String>)>,
  pub forwards: Vec<(Vec<Block>, Vec<ImgRef>)>,
  pub images: Vec<ImgRef>,
  pub files: Vec<SharedString>,
  pub embeds: Vec<EmbedV>,
  pub comps: Vec<Comp>,
  pub poll: Option<PollV>,
  pub thread: Option<(SharedString, u64)>,
  pub reactions: Vec<ReactV>,
  pub mentions_me: bool,
  /// The original markdown (for editing / copying).
  pub raw: String,
  pub pinned: bool,
  /// MessageLogger: deleted by someone else (kept, red), earlier versions of edited text, and the
  /// attachment ids V1 kept copies of (for pictures, in `images` order).
  pub deleted: bool,
  pub history: Vec<Arc<Vec<Block>>>,
  pub att_ids: Vec<String>,
  /// Translate: the English text (and source language).
  pub translated: Option<SharedString>,
}

fn fit(w: Option<u32>, h: Option<u32>, mw: f32, mh: f32) -> (f32, f32) {
  let (w, h) = (w.unwrap_or(320) as f32, h.unwrap_or(240) as f32);
  let s = (mw / w).min(mh / h).min(1.);
  ((w * s).round().max(16.), (h * s).round().max(16.))
}

fn is_gif(url: &str) -> bool {
  let path = url.split('?').next().unwrap_or("").to_ascii_lowercase();
  path.ends_with(".gif") || url.contains("format=gif")
}

/// Tenor / GIPHY send MP4s; V1 turns them into animated WebP at display width.
fn gif_from_video(api: &Api, src: &str, w: f32) -> String {
  let enc: String = src.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
  format!("{}/gif?u={enc}&w={}", api.base, (w.round() as u32).clamp(64, 640))
}

fn react_v(r: &wire::ReactionWire) -> ReactV {
  let (label, image) = match &r.id {
    Some(id) => (format!(":{}:", r.name.clone().unwrap_or_default()), Some(format!("https://cdn.discordapp.com/emojis/{id}.{}?size=48", if r.animated { "gif" } else { "webp" }))),
    None => (r.name.clone().unwrap_or_else(|| r.key.clone()), None),
  };
  ReactV { key: r.key.clone(), label: label.into(), image, count: r.count, me: r.me }
}

fn media(v: &Value) -> Option<ImgRef> {
  let url = v.get("proxy_url").or_else(|| v.get("url"))?.as_str()?.to_string();
  let open = v.get("url").and_then(|x| x.as_str()).unwrap_or(&url).to_string();
  let (w, h) = fit(v.get("width").and_then(|x| x.as_u64()).map(|x| x as u32), v.get("height").and_then(|x| x.as_u64()).map(|x| x as u32), MAX_IMG_W, MAX_IMG_H);
  Some(ImgRef { anim: is_gif(&url), url, w, h, open })
}

fn embed_v(e: &Value, names: &NameBook, api: &Api) -> EmbedV {
  let s = |k: &str| e.get(k).and_then(|x| x.as_str()).map(|x| x.to_string());
  let kind = s("type").unwrap_or_default();
  let mut image = e.get("image").and_then(media);
  let mut thumb = e.get("thumbnail").and_then(media);
  let mut media_only = false;
  if kind == "gifv" {
    if let Some(v) = e.get("video") {
      let src = v.get("proxy_url").or_else(|| v.get("url")).and_then(|x| x.as_str()).unwrap_or("");
      let (w, h) = fit(v.get("width").and_then(|x| x.as_u64()).map(|x| x as u32), v.get("height").and_then(|x| x.as_u64()).map(|x| x as u32), MAX_IMG_W, MAX_IMG_H);
      image = Some(ImgRef { url: gif_from_video(api, src, w), w, h, anim: true, open: s("url").unwrap_or_default() });
      thumb = None;
      media_only = true;
    }
  } else if kind == "image" {
    image = image.or(thumb.take());
    media_only = true;
  }
  EmbedV {
    color: e.get("color").and_then(|c| c.as_u64()).map(|c| gpui::rgb(c as u32).into()),
    provider: e.get("provider").and_then(|p| p.get("name")).and_then(|n| n.as_str()).map(|n| n.to_string().into()),
    author: e.get("author").and_then(|a| Some((a.get("name")?.as_str()?.to_string().into(), a.get("proxy_icon_url").or_else(|| a.get("icon_url")).and_then(|u| u.as_str()).map(String::from)))),
    title: s("title").map(|t| md::inline(&t, names)),
    url: s("url"),
    desc: s("description").map(|d| md::parse(&d, names)).unwrap_or_default(),
    fields: e
      .get("fields")
      .and_then(|f| f.as_array())
      .map(|a| a.iter().map(|f| (f["name"].as_str().unwrap_or("").to_string().into(), md::parse(f["value"].as_str().unwrap_or(""), names), f["inline"].as_bool().unwrap_or(false))).collect())
      .unwrap_or_default(),
    image,
    thumb: if matches!(kind.as_str(), "video" | "article" | "link" | "rich") { thumb } else { None },
    footer: e.get("footer").and_then(|f| f.get("text")).and_then(|t| t.as_str()).map(|t| md::inline(t, names).text.into()),
    footer_icon: e.get("footer").and_then(|f| f.get("proxy_icon_url").or_else(|| f.get("icon_url"))).and_then(|u| u.as_str()).map(String::from),
    stamp: s("timestamp").and_then(|t| iso_ms(&t)).map(|ms| when(ms).into()),
    media_only,
  }
}

fn comp_v(c: &Value, names: &NameBook) -> Option<Comp> {
  let ty = c.get("type")?.as_u64()?;
  let kids = |c: &Value| c.get("components").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| comp_v(x, names)).collect()).unwrap_or_default();
  Some(match ty {
    1 => Comp::Row(kids(c)),
    2 => Comp::Button {
      label: c.get("label").and_then(|x| x.as_str()).unwrap_or("").to_string().into(),
      emoji: c.get("emoji").and_then(|e| e.get("name")).and_then(|n| n.as_str()).map(|n| n.to_string().into()),
      url: c.get("url").and_then(|x| x.as_str()).map(String::from),
      style: c.get("style").and_then(|x| x.as_u64()).unwrap_or(2) as u8,
      disabled: c.get("disabled").and_then(|x| x.as_bool()).unwrap_or(false),
    },
    3 | 5 | 6 | 7 | 8 => Comp::Select(c.get("placeholder").and_then(|x| x.as_str()).unwrap_or("Make a selection").to_string().into()),
    10 => Comp::Text(md::parse(c.get("content").and_then(|x| x.as_str()).unwrap_or(""), names)),
    17 => Comp::Container(c.get("accent_color").and_then(|x| x.as_u64()).map(|x| gpui::rgb(x as u32).into()), kids(c)),
    9 => {
      let mut k: Vec<Comp> = kids(c);
      if let Some(a) = c.get("accessory").and_then(|a| comp_v(a, names)) {
        k.push(a);
      }
      Comp::Row(k)
    }
    11 => Comp::Media(c.get("media").and_then(media).into_iter().collect()),
    12 => Comp::Media(c.get("items").and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.get("media").and_then(media)).collect()).unwrap_or_default()),
    14 => Comp::Sep,
    _ => return None,
  })
}

fn field<'a>(e: &'a Value, name: &str) -> Option<&'a str> {
  e.get("fields")?.as_array()?.iter().find(|f| f["name"] == name)?.get("value")?.as_str()
}

fn iso_ms(s: &str) -> Option<i64> {
  chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp_millis()).or_else(|| chrono::DateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f%:z").ok().map(|d| d.timestamp_millis()))
}

fn alert_v(m: &wire::Message, names: &NameBook) -> Option<AlertV> {
  let e = m.embeds.iter().find(|e| e.get("type").and_then(|t| t.as_str()) == Some("auto_moderation_notification"))?;
  if field(e, "notification_type") == Some("activity_alerts_enabled") {
    let by = field(e, "action_by_user_id").and_then(|id| names.0.read().ok()?.users.get(id).cloned()).unwrap_or_else(|| "someone".into());
    return Some(AlertV {
      title: "Activity Alerts Enabled".into(),
      good: true,
      sub: format!("Enabled by @{by} · {}", ago(m.ts)).into(),
      desc: "New and improved Activity Alerts are monitoring your server safety. AutoMod will send a message here if there is any DM or join activity that exceeds what's normal for your server.".into(),
      footer: None,
      headline: None,
    });
  }
  if let Some(kind) = field(e, "raid_type") {
    let dm = kind.contains("DM");
    let began = field(e, "raid_datetime").and_then(iso_ms).unwrap_or(m.ts);
    let n = field(e, if dm { "dms_sent" } else { "join_attempts" }).unwrap_or("?");
    let start = Local.timestamp_millis_opt(began).single().map(|d| d.format("%d/%m, %H:%M").to_string()).unwrap_or_default();
    let resolved = field(e, "resolved_reason").map(|r| {
      let r = r.replace('_', " ").to_lowercase();
      let mut c = r.chars();
      format!("Resolved: {}", c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default())
    });
    return Some(AlertV {
      title: if dm { "Unusual DM Activity Detected" } else { "Unusual Join Activity Detected" }.into(),
      good: false,
      sub: format!("~{n} {} · {}", if dm { "DMs Actioned" } else { "Joins Actioned" }, ago(began)).into(),
      desc: format!("Activity began on {start}. Discord is serving CAPTCHA to all joiners and blocks suspicious joins and DMs. Enable security actions and review members, if needed.").into(),
      footer: Some(format!("Actions{}", resolved.map(|r| format!("  ·  {r}")).unwrap_or_default()).into()),
      headline: Some("safety alert!".into()),
    });
  }
  let rule = field(e, "rule_name").unwrap_or("AutoMod rule");
  let ch = field(e, "channel_id").and_then(|id| names.0.read().ok()?.channels.get(id).cloned()).map(|c| format!(" in #{c}")).unwrap_or_default();
  Some(AlertV {
    title: format!("AutoMod has blocked a message{ch}").into(),
    good: false,
    sub: format!("Rule: {rule}{}", field(e, "keyword").map(|k| format!(" · Keyword: {k}")).unwrap_or_default()).into(),
    desc: m.content.clone().into(),
    footer: None,
    headline: None,
  })
}

fn learn_names(m: &wire::Message, names: &NameBook) {
  let Ok(mut n) = names.0.write() else { return };
  n.users.insert(m.author.id.clone(), m.author.name.clone());
  if let Some(a) = &m.author.avatar {
    n.avatars.insert(m.author.id.clone(), a.clone());
  }
  for (id, v) in &m.mentions.users {
    if let Some(name) = v.get("name").and_then(|x| x.as_str()).or_else(|| v.as_str()) {
      n.users.insert(id.clone(), name.to_string());
    }
  }
  for (id, v) in &m.mentions.roles {
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
      n.roles.insert(id.clone(), name.to_string());
    }
  }
  for (id, v) in &m.mentions.channels {
    if let Some(name) = v.as_str() {
      n.channels.insert(id.clone(), name.to_string());
    }
  }
}

fn attachments(list: &[wire::Attachment]) -> (Vec<ImgRef>, Vec<SharedString>) {
  let (mut images, mut files) = (vec![], vec![]);
  for a in list {
    let ty = a.content_type.as_deref().unwrap_or("");
    if ty.starts_with("image/") || (a.w.is_some() && !ty.starts_with("video/")) {
      let (w, h) = fit(a.w, a.h, MAX_IMG_W, MAX_IMG_H);
      let url = a.proxy.clone().unwrap_or_else(|| a.url.clone());
      images.push(ImgRef { anim: ty == "image/gif" || is_gif(&a.name), url, w, h, open: a.url.clone() });
    } else if ty.starts_with("video/") {
      files.push(format!("▶ {}", a.name).into());
    } else {
      files.push(format!("📎 {}", a.name).into());
    }
  }
  (images, files)
}

impl Msg {
  pub fn from_wire(m: &wire::Message, names: &NameBook, api: &Api, me: u64) -> Msg {
    learn_names(m, names);
    let local = Local.timestamp_millis_opt(m.ts).single().unwrap_or_else(Local::now);
    let (mut images, files) = attachments(&m.attachments);
    for s in &m.stickers {
      if let Some(u) = &s.url {
        images.push(ImgRef { url: u.clone(), w: 160., h: 160., anim: true, open: u.clone() });
      }
    }
    let author = sf(&m.author.id);
    let (aname, acol): (SharedString, Option<Hsla>) = (m.author.name.clone().into(), color(m.author.color.as_deref()));
    let date = |s: &str| iso_ms(s).and_then(|t| Local.timestamp_millis_opt(t).single()).map(|d| d.format("%d/%m/%Y, %H:%M").to_string()).unwrap_or_default();
    // Discord voices security actions as AutoMod, with the person who did it in the body
    let actor_line: Option<(SharedString, Option<Hsla>, SharedString)> = match m.kind {
      36 => Some((aname.clone(), acol, format!(" enabled security actions until {}.", date(&m.content)).into())),
      37 => Some((aname.clone(), acol, " disabled security actions.".into())),
      38 => Some((aname.clone(), acol, " reported a raid.".into())),
      39 => Some((aname.clone(), acol, " resolved an Activity Alert.".into())),
      _ => None,
    };
    let notice: Option<(&'static str, Hsla, SharedString)> = match m.kind {
      6 => Some(("pin", t::text(), " pinned a message to this channel.".into())),
      7 => {
        let unix_ms = (m.id.parse::<u64>().unwrap_or(0) >> 22) + 1_420_070_400_000;
        Some(("join", t::good(), JOINS[(unix_ms % JOINS.len() as u64) as usize].into()))
      }
      8 => Some(("boost", gpui::rgb(0xff73fa).into(), " just boosted the server!".into())),
      9..=11 => Some(("boost", gpui::rgb(0xff73fa).into(), format!(" just boosted the server! The server has achieved Level {}!", m.kind - 8).into())),
      12 => Some(("join", t::good(), " has added a channel to this channel. Its most important updates will show up here.".into())),
      18 => Some(("threads", t::text(), format!(" started a thread: {}.", m.content).into())),
      _ => None,
    };
    let alert = if m.kind == 24 { alert_v(m, names) } else { None };
    let automod = actor_line.is_some() || alert.is_some() || author == AUTOMOD_ID;
    let gif_only = m.embeds.len() == 1 && matches!(m.embeds[0].get("type").and_then(|x| x.as_str()), Some("gifv" | "image")) && m.embeds[0].get("url").and_then(|u| u.as_str()) == Some(m.content.trim());
    let no_text = gif_only || m.kind == 24 || (36..=39).contains(&m.kind) || notice.is_some();
    Msg {
      id: sf(&m.id),
      nonce: m.nonce_str(),
      pending: false,
      failed: false,
      author: if automod { AUTOMOD_ID } else { author },
      name: if automod { "AutoMod".into() } else { aname },
      color: if automod { None } else { acol },
      avatar: if automod { None } else { m.author.avatar.clone() },
      bot: m.author.bot,
      official: notice.is_none() && (automod || OFFICIAL.contains(&author)),
      author_id: m.author.id.clone(),
      platforms: if automod { vec![] } else { crate::store::platforms(&m.author.platforms) },
      ts: m.ts,
      day: local.num_days_from_ce(),
      when: when(m.ts).into(),
      clock: clock(m.ts).into(),
      edited: m.edited.is_some() && alert.is_none(),
      notice,
      actor_line,
      alert,
      blocks: Arc::new(if no_text { vec![] } else { md::parse(&m.content, names) }),
      reply: m.reply.as_ref().map(|r| {
        let name = r.author.as_ref().map(|a| a.name.clone()).unwrap_or_else(|| "Original message was deleted".into());
        let snippet = r.content.clone().unwrap_or_default().lines().next().unwrap_or("").chars().take(140).collect::<String>();
        (name.into(), r.author.as_ref().and_then(|a| color(a.color.as_deref())), snippet.into(), r.author.as_ref().and_then(|a| a.avatar.clone()))
      }),
      forwards: m.forwarded.iter().flatten().map(|f| (md::parse(&f.content, names), attachments(&f.attachments).0)).collect(),
      images,
      files,
      embeds: if m.kind == 24 { vec![] } else { m.embeds.iter().map(|e| embed_v(e, names, api)).collect() },
      comps: m.components.iter().filter_map(|c| comp_v(c, names)).collect(),
      poll: m.poll.as_ref().map(|p| {
        let total: u64 = p.answers.iter().map(|a| a.count).sum();
        let left = p.expires.map(|e| e - chrono::Utc::now().timestamp_millis()).unwrap_or(0);
        let status = if p.finalized || left <= 0 {
          "Poll closed".to_string()
        } else if left > 86_400_000 {
          format!("{}d left", left / 86_400_000)
        } else if left > 3_600_000 {
          format!("{}h left", left / 3_600_000)
        } else {
          format!("{}m left", (left / 60_000).max(1))
        };
        PollV {
          question: p.question.clone().into(),
          answers: p.answers.iter().map(|a| (format!("{}{}", a.emoji.as_ref().and_then(|e| e.name.clone()).map(|n| n + " ").unwrap_or_default(), a.text).into(), a.count)).collect(),
          total,
          status: status.into(),
        }
      }),
      thread: m.thread.as_ref().map(|t| (t.name.clone().into(), t.count)),
      reactions: m.reactions.iter().map(react_v).collect(),
      mentions_me: m.mentions_me || m.mentions.users.contains_key(&me.to_string()) || (m.everyone && !m.author.bot),
      raw: m.content.clone(),
      pinned: m.pinned,
      deleted: false,
      history: vec![],
      att_ids: m.attachments.iter().filter(|a| { let ty = a.content_type.as_deref().unwrap_or(""); ty.starts_with("image/") || (a.w.is_some() && !ty.starts_with("video/")) }).map(|a| a.id.clone()).collect(),
      translated: None,
    }
  }
}

pub struct Chat {
  pub cid: u64,
  store: WeakEntity<Store>,
  api: Api,
  http: reqwest::Client,
  names: NameBook,
  me: u64,
  pub msgs: Vec<Msg>,
  list: ListState,
  pub loaded: bool,
  older_busy: bool,
  top: bool,
  /// The "N new messages" bar was dismissed for this read position.
  bar_hidden: Option<u64>,
  pub error: Option<SharedString>,
  hovered: Option<usize>,
  name_hover: Option<usize>,
  /// the GIF under the mouse: only that one plays (the rest show their first frame)
  gif_hover: Option<String>,
}

pub fn pct(s: &str) -> String {
  s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~:".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

impl Chat {
  pub fn new(cid: u64, store: WeakEntity<Store>, api: Api, http: reqwest::Client, names: NameBook, me: u64, cx: &mut Context<Self>) -> Self {
    let list = ListState::new(0, ListAlignment::Bottom, px(1000.));
    let weak = cx.weak_entity();
    list.set_scroll_handler(move |ev, _w, cx| {
      if ev.visible_range.start < 10 {
        weak.update(cx, |this, cx| this.load_older(cx)).ok();
      }
    });
    let mut chat = Chat { cid, store, api, http, names, me, msgs: vec![], list, loaded: false, older_busy: false, top: false, error: None, hovered: None, name_hover: None, bar_hidden: None, gif_hover: None };
    chat.load(cx);
    chat
  }

  fn convert(&self, ms: &[wire::Message]) -> Vec<Msg> {
    ms.iter().map(|m| Msg::from_wire(m, &self.names, &self.api, self.me)).collect()
  }

  fn load(&mut self, cx: &mut Context<Self>) {
    let req = self.api.get::<wire::MessagePage>(format!("/channels/{}/messages?limit=50", self.cid));
    cx.spawn(async move |this, cx| {
      let got = req.await;
      this
        .update(cx, |this, cx| {
          match got {
            Ok(p) => {
              let pending: Vec<Msg> = this.msgs.iter().filter(|m| m.pending).cloned().collect();
              this.msgs = this.convert(&p.messages);
              this.msgs.extend(pending);
              this.top = p.messages.len() < 50;
              this.loaded = true;
              this.error = None;
              this.list.reset(this.msgs.len());
            }
            Err(e) => this.error = Some(e.to_string().into()),
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  pub fn resync(&mut self, cx: &mut Context<Self>) {
    self.load(cx);
  }

  fn load_older(&mut self, cx: &mut Context<Self>) {
    if self.older_busy || self.top || !self.loaded {
      return;
    }
    let Some(first) = self.msgs.iter().find(|m| !m.pending) else { return };
    self.older_busy = true;
    let req = self.api.get::<wire::MessagePage>(format!("/channels/{}/messages?limit=100&before={}", self.cid, first.id));
    cx.spawn(async move |this, cx| {
      let got = req.await;
      this
        .update(cx, |this, cx| {
          this.older_busy = false;
          if let Ok(p) = got {
            this.top = p.messages.len() < 100;
            let older = this.convert(&p.messages);
            let n = older.len();
            if n > 0 {
              this.msgs.splice(0..0, older);
              // the old first row may now group with the new rows above it
              this.list.splice(0..1, n + 1);
            }
            cx.notify();
          }
        })
        .ok();
    })
    .detach();
  }

  /// A message arrived or changed (from the socket).
  pub fn upsert(&mut self, m: wire::Message, is_new: bool, cx: &mut Context<Self>) {
    let v = Msg::from_wire(&m, &self.names, &self.api, self.me);
    let at = self.msgs.iter().position(|x| x.id == v.id).or_else(|| v.nonce.as_ref().and_then(|n| self.msgs.iter().position(|x| x.pending && x.nonce.as_deref() == Some(n.as_str()))));
    match at {
      Some(i) => {
        let mut v = v;
        let old = &self.msgs[i];
        // MessageLogger: keep what it said before an edit (not for V1's own messages)
        v.history = old.history.clone();
        if logger_on() && old.author != self.me && !old.pending && !old.raw.is_empty() && old.raw != v.raw {
          v.history.push(old.blocks.clone());
        }
        v.translated = if old.raw == v.raw { old.translated.clone() } else { None };
        v.deleted = old.deleted;
        self.msgs[i] = v;
        let end = (i + 2).min(self.msgs.len());
        self.list.splice(i..end, end - i);
      }
      None if is_new && self.loaded => {
        let mut i = self.msgs.len();
        while i > 0 && (self.msgs[i - 1].pending || self.msgs[i - 1].id > v.id) {
          i -= 1;
        }
        self.msgs.insert(i, v);
        let end = (i + 2).min(self.msgs.len());
        self.list.splice(i..end - 1, end - i);
      }
      None => return,
    }
    cx.notify();
  }

  pub fn remove(&mut self, id: u64, cx: &mut Context<Self>) {
    // MessageLogger: someone else's deleted message stays, red; its pictures come from V1's saved copies
    if let Some(i) = self.msgs.iter().position(|m| m.id == id && m.author != self.me && !m.pending).filter(|_| logger_on()) {
      let (base, key) = (self.api.base.clone(), self.api.key());
      let m = &mut self.msgs[i];
      m.deleted = true;
      for (k, att) in m.att_ids.clone().into_iter().enumerate() {
        if let Some(im) = m.images.get_mut(k) {
          im.url = format!("{base}/att/{att}?k={key}");
          im.open = im.url.clone();
        }
      }
      self.list.splice(i..i + 1, 1);
      cx.notify();
      return;
    }
    if let Some(i) = self.msgs.iter().position(|m| m.id == id) {
      self.msgs.remove(i);
      let next = (i < self.msgs.len()) as usize;
      self.list.splice(i..i + 1 + next, next);
      cx.notify();
    }
  }

  pub fn set_reaction(&mut self, id: u64, r: wire::ReactionWire, cx: &mut Context<Self>) {
    let Some(i) = self.msgs.iter().position(|m| m.id == id) else { return };
    let list = &mut self.msgs[i].reactions;
    match list.iter().position(|x| x.key == r.key) {
      Some(j) if r.count == 0 => {
        list.remove(j);
      }
      Some(j) => list[j] = react_v(&r),
      None if r.count > 0 => list.push(react_v(&r)),
      None => return,
    }
    self.list.splice(i..i + 1, 1);
    cx.notify();
  }

  pub fn edit(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
    if let Some(s) = self.store.upgrade() {
      let errors = s.read(cx).errors.clone();
      self.api.act(reqwest::Method::PATCH, format!("/channels/{}/messages/{id}", self.cid), Some(json!({ "content": text })), errors);
    }
  }

  fn delete(&mut self, id: u64, cx: &mut Context<Self>) {
    if let Some(s) = self.store.upgrade() {
      let errors = s.read(cx).errors.clone();
      self.api.act(reqwest::Method::DELETE, format!("/channels/{}/messages/{id}", self.cid), None, errors);
    }
  }

  pub fn send(&mut self, text: String, reply_to: Option<u64>, files: Vec<(String, std::sync::Arc<Vec<u8>>)>, cx: &mut Context<Self>) {
    let nonce = format!("{}", rand_nonce());
    let shown = if files.is_empty() { text.clone() } else { format!("{text}{}{}", if text.is_empty() { "" } else { "\n" }, files.iter().map(|f| format!("📎 {}", f.0)).collect::<Vec<_>>().join("\n")) };
    let mut pending = Msg::from_wire(&wire::Message { content: shown, ts: chrono::Utc::now().timestamp_millis(), ..Default::default() }, &self.names, &self.api, self.me);
    if let Some(s) = self.store.upgrade() {
      let s = s.read(cx);
      pending.name = s.me_name.clone();
      pending.avatar = s.me_avatar.clone();
    }
    pending.author = self.me;
    pending.pending = true;
    pending.id = u64::MAX;
    pending.nonce = Some(nonce.clone());
    self.msgs.push(pending);
    let n = self.msgs.len();
    self.list.splice(n - 1..n - 1, 1);
    self.list.scroll_to_end();
    let mut body = json!({ "content": text, "nonce": nonce });
    if let Some(r) = reply_to {
      body["replyTo"] = json!(r.to_string());
    }
    let (api, path) = (self.api.clone(), format!("/channels/{}/messages", self.cid));
    // base64 of big files happens off the UI thread
    let enc = crate::api::rt().spawn_blocking(move || {
      let mut body = body;
      if !files.is_empty() {
        body["files"] = Value::Array(files.iter().map(|(n, b)| json!({ "name": n, "data": crate::api::b64(b) })).collect());
      }
      body
    });
    cx.spawn(async move |this, cx| {
      let res = match enc.await {
        Ok(body) => api.send(reqwest::Method::POST, path, Some(body)).await,
        Err(e) => Err(anyhow::anyhow!(e)),
      };
      this
        .update(cx, |this, cx| {
          match res {
            Ok(v) => {
              if let Ok(m) = serde_json::from_value::<wire::Message>(v["m"].clone()) {
                this.upsert(m, true, cx);
              }
            }
            Err(e) => {
              if let Some(i) = this.msgs.iter().position(|m| m.nonce.as_deref() == Some(nonce.as_str()) && m.pending) {
                this.msgs[i].failed = true;
                this.list.splice(i..i + 1, 1);
              }
              this.error = Some(e.to_string().into());
            }
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
    cx.notify();
  }

  /// Client first: the chip changes at once (add or remove by its *current* state), then the API call;
  /// a failure puts it back.
  fn toggle_reaction(&mut self, ix: usize, key: String, _was: bool, cx: &mut Context<Self>) {
    let Some(m) = self.msgs.get_mut(ix) else { return };
    let mid = m.id;
    let me = m.reactions.iter().find(|r| r.key == key).is_some_and(|r| r.me);
    match m.reactions.iter().position(|r| r.key == key) {
      Some(j) if me => {
        m.reactions[j].count = m.reactions[j].count.saturating_sub(1);
        m.reactions[j].me = false;
        if m.reactions[j].count == 0 {
          m.reactions.remove(j);
        }
      }
      Some(j) => {
        m.reactions[j].count += 1;
        m.reactions[j].me = true;
      }
      None => {
        let w = wire::ReactionWire { key: key.clone(), name: Some(key.split(':').next().unwrap_or(&key).to_string()), id: key.split_once(':').map(|x| x.1.to_string()), animated: false, count: 1, me: true };
        m.reactions.push(react_v(&w));
      }
    }
    self.list.splice(ix..ix + 1, 1);
    cx.notify();
    let method = if me { reqwest::Method::DELETE } else { reqwest::Method::PUT };
    let job = self.api.send(method, format!("/channels/{}/messages/{}/reactions/{}", self.cid, mid, pct(&key)), None);
    cx.spawn(async move |this, cx| {
      if let Err(e) = job.await {
        this.update(cx, |c, cx| {
          // put it back as it was
          if let Some(i) = c.msgs.iter().position(|m| m.id == mid) {
            let m = &mut c.msgs[i];
            match m.reactions.iter().position(|r| r.key == key) {
              Some(j) if !me => {
                m.reactions[j].count = m.reactions[j].count.saturating_sub(1);
                m.reactions[j].me = false;
                if m.reactions[j].count == 0 {
                  m.reactions.remove(j);
                }
              }
              Some(j) => {
                m.reactions[j].count += 1;
                m.reactions[j].me = true;
              }
              None if me => {
                let w = wire::ReactionWire { key: key.clone(), name: Some(key.clone()), id: None, animated: false, count: 1, me: true };
                m.reactions.push(react_v(&w));
              }
              None => {}
            }
            c.list.splice(i..i + 1, 1);
          }
          if let Some(s) = c.store.upgrade() {
            s.update(cx, |s, cx| s.notice(format!("Reaction failed: {e}"), cx));
          }
          cx.notify();
        })
        .ok();
      }
    })
    .detach();
  }

  // ---- rendering ------------------------------------------------------------------

  /// Discord's hover bar: your three most used reactions | Add Reaction, Edit (yours) or Reply,
  /// Forward, Create Thread (servers), More (the full message menu). 20 px icons in 32 px buttons, no outline.
  fn toolbar(&self, ix: usize, m: &Msg, cx: &mut Context<Self>) -> AnyElement {
    let own = m.author == self.me;
    let tipped = |id: &'static str, tip: &'static str| div().id((id, ix)).size(px(32.)).flex().items_center().justify_center().rounded(px(6.)).cursor_pointer().hover(|s| s.bg(t::hover())).tooltip(crate::ui::tip(tip));
    let ico = |name: &str| svg().path(format!("icons/discord/{name}.svg")).size(px(20.)).text_color(t::subtle());
    let mut bar = div().absolute().top(px(-16.)).right(px(14.)).flex().items_center().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(t::card()).shadow_md();
    // frecent unicode reactions (the picker's "Frequently Used"), Discord's defaults until there are three
    let mut freq: Vec<(String, u32)> = crate::prefs::get_json("emoji_freq").and_then(|v| serde_json::from_value::<std::collections::HashMap<String, u32>>(v).ok()).unwrap_or_default().into_iter().filter(|(k, _)| !k.contains(':')).collect();
    freq.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut quick: Vec<String> = freq.into_iter().map(|f| f.0).take(3).collect();
    for d in ["👍", "❤️", "😂"] {
      if quick.len() < 3 && !quick.iter().any(|q| q == d) {
        quick.push(d.to_string());
      }
    }
    for (k, e) in quick.into_iter().enumerate() {
      let key = e.clone();
      bar = bar.child(
        div()
          .id(("qr", ix * 4 + k))
          .size(px(32.))
          .flex()
          .items_center()
          .justify_center()
          .rounded(px(6.))
          .cursor_pointer()
          .hover(|s| s.bg(t::hover()))
          .text_size(px(20.))
          .font_family("Apple Color Emoji")
          .on_click(cx.listener(move |this, _, _, cx| this.toggle_reaction(ix, key.clone(), false, cx)))
          .child(e),
      );
    }
    bar = bar.child(div().w(px(1.)).h(px(24.)).mx(px(2.)).bg(t::line()));
    let cid = self.cid;
    {
      let (store, mid) = (self.store.clone(), m.id);
      bar = bar.child(
        tipped("react", "Add Reaction")
          .on_mouse_down(gpui::MouseButton::Left, move |ev, _, cx| {
            cx.stop_propagation();
            let at = gpui::point(ev.position.x - px(498.), ev.position.y + px(20.));
            if let Some(s) = store.upgrade() {
              s.update(cx, |s, cx| s.open_picker(at, crate::store::PickFor::React(cid, mid), cx));
            }
          })
          .child(ico("ReactionIcon")),
      );
    }
    let (id, name) = (m.id, m.name.clone());
    if own && !m.raw.is_empty() {
      let (store, text) = (self.store.clone(), m.raw.clone());
      bar = bar.child(
        tipped("edit", "Edit")
          .on_click(move |_, _, cx| {
            if let Some(s) = store.upgrade() {
              s.update(cx, |s, cx| s.set_compose(Some(crate::store::Compose::Edit { cid, id, text: text.clone() }), cx));
            }
          })
          .child(ico("PencilIcon")),
      );
    } else {
      let store = self.store.clone();
      bar = bar.child(
        tipped("reply", "Reply")
          .on_click(move |_, _, cx| {
            if let Some(s) = store.upgrade() {
              s.update(cx, |s, cx| s.set_compose(Some(crate::store::Compose::Reply { cid, id, name: name.clone() }), cx));
            }
          })
          .child(ico("ArrowAngleLeftUpIcon")),
      );
    }
    if let Some(store) = self.store.upgrade() {
      let s2 = store.clone();
      bar = bar.child(
        tipped("fwd", "Forward")
          .on_click(move |_, _, cx| {
            let m = forward_modal(&s2, cid, id, cx);
            s2.update(cx, |s, cx| s.open_modal(m, cx));
          })
          .child(ico("ArrowAngleRightUpIcon")),
      );
      let in_server = store.read(cx).guild_of(cid) != crate::store::DMS;
      if in_server && m.thread.is_none() {
        let (s3, start) = (store.clone(), m.raw.chars().take(60).collect::<String>());
        let path = format!("/channels/{cid}/messages/{id}/thread");
        bar = bar.child(
          tipped("thr", "Create Thread")
            .on_click(move |_, _, cx| {
              let (st, path) = (s3.clone(), path.clone());
              let modal = crate::store::Modal::new("Create Thread", "Create", move |f, _, cx| {
                let name = f.first().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).unwrap_or_else(|| "Thread".into());
                st.update(cx, |s, cx| s.call(reqwest::Method::POST, path.clone(), Some(serde_json::json!({ "name": name })), "Thread created", cx));
              })
              .field("Thread name", if start.is_empty() { "Thread".to_string() } else { start.clone() });
              s3.update(cx, |s, cx| s.open_modal(modal, cx));
            })
            .child(ico("ThreadIcon")),
        );
      }
    }
    bar = bar.child(
      tipped("more", "More")
        .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
          cx.stop_propagation();
          this.open_msg_menu(ix, ev.position, cx);
        }))
        .child(ico("MoreHorizontalIcon")),
    );
    bar.into_any_element()
  }


  /// Discord's message menu (right-click, or the hover bar's More button) at `at`.
  fn open_msg_menu(&mut self, ix: usize, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
    let Some(m) = self.msgs.get(ix).cloned() else { return };
    let Some(store) = self.store.upgrade() else { return };
    let gid = store.read(cx).guild_of(self.cid);
    let link = if gid == crate::store::DMS { format!("https://discord.com/channels/@me/{}/{}", self.cid, m.id) } else { format!("https://discord.com/channels/{gid}/{}/{}", self.cid, m.id) };
    let (cid, id, name, own) = (self.cid, m.id, m.name.clone(), m.author == self.me);
    let (chan_kind, manage) = store.read(cx).channel(cid).map(|c| (c.kind, c.manage)).unwrap_or((crate::store::Kind::Text, false));
    use crate::store::{MenuItem, Modal};
    let st = || store.clone();
    let post = |path: String, method: reqwest::Method, done: &'static str| {
      let st = store.clone();
      move |cx: &mut gpui::App| st.update(cx, |s, cx| s.call(method.clone(), path.clone(), None, done, cx))
    };
    let base = format!("/channels/{cid}/messages/{id}");
    let mut items = vec![];
    {
      let (s0, at) = (st(), at);
      items.push(MenuItem::new("Add Reaction", move |cx| s0.update(cx, |s, cx| s.open_picker(at, crate::store::PickFor::React(cid, id), cx))));
    }
    if own && !m.raw.is_empty() {
      let (s2, text) = (st(), m.raw.clone());
      items.push(MenuItem::new("Edit Message", move |cx| s2.update(cx, |s, cx| s.set_compose(Some(crate::store::Compose::Edit { cid, id, text: text.clone() }), cx))));
    }
    let s1 = st();
    items.push(MenuItem::new("Reply", move |cx| s1.update(cx, |s, cx| s.set_compose(Some(crate::store::Compose::Reply { cid, id, name: name.clone() }), cx))));
    let s5 = st();
    items.push(MenuItem::new("Forward", move |cx| {
      let m = forward_modal(&s5, cid, id, cx);
      s5.update(cx, |s, cx| s.open_modal(m, cx));
    }));
    if gid != crate::store::DMS && m.thread.is_none() {
      let (s3, start) = (st(), m.raw.chars().take(60).collect::<String>());
      let path = format!("{base}/thread");
      items.push(MenuItem::new("Create Thread", move |cx| {
        let (st, path) = (s3.clone(), path.clone());
        let modal = Modal::new("Create Thread", "Create", move |f, _, cx| {
          let name = f.first().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).unwrap_or_else(|| "Thread".into());
          st.update(cx, |s, cx| s.call(reqwest::Method::POST, path.clone(), Some(serde_json::json!({ "name": name })), "Thread created", cx));
        })
        .field("Thread name", if start.is_empty() { "Thread".to_string() } else { start.clone() });
        s3.update(cx, |s, cx| s.open_modal(modal, cx));
      }));
    }
    if !m.raw.is_empty() {
      items.push(MenuItem::copy("Copy Text", m.raw.clone()));
      let w = cx.weak_entity();
      items.push(MenuItem::new("Translate", move |cx| { w.update(cx, |c, cx| c.translate(id, cx)).ok(); }).icon("discord/LanguageIcon"));
    }
    items.push(MenuItem::copy("Copy Message Link", link));
    if gid != crate::store::DMS {
      items.push(if m.pinned { MenuItem::new("Unpin Message", post(format!("{base}/pin"), reqwest::Method::DELETE, "Unpinned")) } else { MenuItem::new("Pin Message", post(format!("{base}/pin"), reqwest::Method::PUT, "Pinned")) });
    }
    if !m.embeds.is_empty() && (own || manage) {
      items.push(MenuItem::new("Remove Embeds", post(format!("{base}/noembeds"), reqwest::Method::POST, "")));
    }
    if chan_kind == crate::store::Kind::News {
      items.push(MenuItem::new("Publish", post(format!("{base}/publish"), reqwest::Method::POST, "Published")));
    }
    if own || manage {
      let weak = cx.weak_entity();
      let s4 = st();
      let preview = m.raw.chars().take(200).collect::<String>();
      items.push(
        MenuItem::new("Delete Message", move |cx| {
          // Discord: Shift skips the "are you sure"
          if crate::store::SHIFT_CLICK.load(std::sync::atomic::Ordering::Relaxed) {
            weak.update(cx, |c, cx| c.delete(id, cx)).ok();
            return;
          }
          let w2 = weak.clone();
          let modal = Modal::new("Delete Message", "Delete", move |_, _, cx| {
            w2.update(cx, |c, cx| c.delete(id, cx)).ok();
          })
          .body(if preview.is_empty() { "Are you sure you want to delete this message?".to_string() } else { format!("Are you sure you want to delete this message?\n\n{preview}") })
          .danger();
          s4.update(cx, |s, cx| s.open_modal(modal, cx));
        })
        .danger(),
      );
    }
    items.push(MenuItem::sep());
    items.push(MenuItem::copy("Copy Message ID", m.id.to_string()));
    store.update(cx, |s, cx| s.open_menu(at, items, cx));
  }

  fn set_name_hover(&mut self, ix: usize, on: bool, cx: &mut Context<Self>) {
    let next = if on { Some(ix) } else if self.name_hover == Some(ix) { None } else { self.name_hover };
    if next != self.name_hover {
      self.name_hover = next;
      cx.notify();
    }
  }

  /// Message menu / hover bar "Translate": Google's free endpoint, to English (what V1 Client does).
  pub fn translate(&mut self, id: u64, cx: &mut Context<Self>) {
    let Some(text) = self.msgs.iter().find(|m| m.id == id).map(|m| m.raw.clone()).filter(|t| !t.is_empty()) else { return };
    let http = self.http.clone();
    let job = crate::api::rt().spawn(async move {
      let url = format!("https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=en&dt=t&q={}", pct(&text));
      let v: Value = http.get(url).send().await?.json().await?;
      let out: String = v[0].as_array().map(|a| a.iter().filter_map(|x| x[0].as_str()).collect()).unwrap_or_default();
      let from = v[2].as_str().filter(|l| *l != "en").map(|l| format!(" (from {l})")).unwrap_or_default();
      anyhow::Ok(format!("{out}{from}"))
    });
    cx.spawn(async move |this, cx| {
      let r = job.await.map_err(anyhow::Error::from).and_then(|r| r);
      this.update(cx, |c, cx| {
        match r {
          Ok(t) => {
            if let Some(i) = c.msgs.iter().position(|m| m.id == id) {
              c.msgs[i].translated = Some(t.into());
              c.list.splice(i..i + 1, 1);
            }
          }
          Err(_) => {
            if let Some(s) = c.store.upgrade() {
              s.update(cx, |s, cx| s.notice("Translate failed", cx));
            }
          }
        }
        cx.notify();
      })
      .ok();
    })
    .detach();
  }

  /// Every picture loaded in this channel, oldest first, for the image viewer's ←/→.
  pub fn gallery(&self) -> Vec<(String, f32, f32, bool, String)> {
    let mut v = vec![];
    for m in &self.msgs {
      let fwd = m.forwards.iter().flat_map(|f| f.1.iter());
      let emb = m.embeds.iter().filter_map(|e| e.image.as_ref());
      for im in m.images.iter().chain(fwd).chain(emb) {
        v.push((im.url.clone(), im.w, im.h, im.anim, im.open.clone()));
      }
    }
    v
  }

  /// Where you'd read up to before opening this channel.
  fn seen(&self, cx: &App) -> Option<u64> {
    self.store.upgrade().and_then(|s| s.read(cx).seen_before.get(&self.cid).copied())
  }

  /// A row plus what Discord puts above it: the channel's start header, the red NEW line.
  fn row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let inner = self.row_inner(ix, window, cx);
    let seen = self.seen(cx);
    let is_new = seen.is_some_and(|r| self.msgs.get(ix).is_some_and(|m| m.id > r && !m.pending) && ix.checked_sub(1).and_then(|p| self.msgs.get(p)).is_none_or(|p| p.id <= r));
    let head = (ix == 0 && self.top).then(|| self.start_header(window, cx));
    if head.is_none() && !is_new {
      return inner;
    }
    div()
      .w_full()
      .flex()
      .flex_col()
      .children(head)
      .when(is_new, |d| {
        d.child(
          div()
            .w_full()
            .h(px(16.))
            .mt(px(8.))
            .pl(px(16.))
            .pr(px(14.))
            .flex()
            .items_center()
            .child(div().flex_1().h(px(1.)).bg(t::dnd()))
            .child(div().h(px(13.)).px(px(4.)).rounded(px(4.)).bg(t::dnd()).flex().items_center().text_size(px(10.)).line_height(px(13.)).font_weight(FontWeight::BOLD).text_color(t::white()).child("NEW")),
        )
      })
      .child(inner)
      .into_any_element()
  }

  /// Discord's "Welcome to #channel!" at the very top of a channel's history.
  fn start_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let Some(store) = self.store.upgrade() else { return div().into_any_element() };
    let s = store.read(cx);
    let Some(c) = s.channel(self.cid).cloned() else { return div().into_any_element() };
    let gid = s.guild_of(self.cid);
    let mut col = div().px(px(16.)).pt(px(16.)).pb(px(8.)).mb(px(8.)).flex().flex_col().gap(px(8.));
    if c.kind == crate::store::Kind::Dm {
      let (viewer, http) = (cx.entity_id(), self.http.clone());
      let face = c.icon.as_deref().and_then(|u| Images::shaped(cx, &http, u, 80., window.scale_factor(), crate::images::Shape::Circle, viewer));
      col = col
        .child(match face {
          Some(f) => img(f).size(px(80.)).into_any_element(),
          None => div().size(px(80.)).rounded_full().bg(t::raise()).into_any_element(),
        })
        .child(div().text_size(px(32.)).line_height(px(40.)).font_weight(FontWeight::BOLD).text_color(t::strong()).child(c.name.clone()))
        .child(div().text_size(px(16.)).line_height(px(20.)).text_color(t::subtle()).child(format!("This is the beginning of your direct message history with {}.", c.name)));
    } else {
      let (st, crow) = (store.clone(), c.clone());
      col = col
        .child(div().size(px(68.)).rounded_full().bg(t::section()).flex().items_center().justify_center().child(svg().path("icons/hash.svg").size(px(40.)).text_color(t::white())))
        .child(div().text_size(px(32.)).line_height(px(40.)).font_weight(FontWeight::BOLD).text_color(t::strong()).child(format!("Welcome to #{}!", c.name)))
        .child(div().text_size(px(16.)).line_height(px(20.)).text_color(t::subtle()).child(format!("This is the start of the #{} channel.", c.name)))
        .child(
          div()
            .id("start-edit")
            .mt(px(4.))
            .h(px(32.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(6.))
            .self_start()
            .rounded(px(8.))
            .cursor_pointer()
            .bg(t::raise())
            .hover(|s| s.bg(t::active()))
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t::strong())
            .on_click(move |_, _, cx| {
              let m = crate::ui::edit_channel_modal(&st, gid, &crow);
              st.update(cx, |s, cx| s.open_modal(m, cx));
            })
            .child(svg().path("icons/discord/PencilIcon.svg").size(px(16.)).text_color(t::strong()))
            .child("Edit Channel"),
        );
    }
    col.into_any_element()
  }

  fn row_inner(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let Some(m) = self.msgs.get(ix).cloned() else { return div().into_any_element() };
    let prev = ix.checked_sub(1).and_then(|p| self.msgs.get(p));
    let new_day = prev.is_none_or(|p| p.day != m.day);
    let plain = |x: &Msg| x.notice.is_none() && x.alert.is_none();
    let grouped = !new_day && prev.is_some_and(|p| p.author == m.author && m.ts - p.ts < GROUP_MS && m.reply.is_none() && plain(p) && plain(&m));
    let mut r = Rend { scale: window.scale_factor(), viewer: cx.entity_id(), http: self.http.clone(), ix, n: 0, fg: if m.failed { t::bad() } else { t::text() }, weight: FontWeight::NORMAL, store: self.store.clone(), chat: cx.weak_entity(), gif_hover: self.gif_hover.clone() };

    // compact notices: joins, pins, boosts, threads. `{u}` marks where the name goes.
    if let Some((icon, col, text)) = &m.notice {
      let icon_path = format!("icons/{}.svg", if *icon == "join" { "fwd" } else if *icon == "boost" { "star" } else { icon });
      let tpl = if text.contains("{u}") { text.to_string() } else { format!("{{u}}{text}") };
      let (pre, post) = tpl.split_once("{u}").unwrap_or(("", &tpl));
      let at = pre.len();
      let label = SharedString::from(format!("{pre}{}{post}", m.name));
      let row = div()
        .w_full()
        .flex()
        .items_center()
        .pl(px(16.))
        .pr(px(48.))
        .py(px(2.))
        .child(div().w(px(56.)).flex_none().flex().justify_center().child(svg().path(icon_path).size(px(18.)).text_color(*col)))
        .child(
          div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap(px(6.))
            .child({
              let (uid, st) = (m.author, self.store.clone());
              InteractiveText::new(("note", ix), StyledText::new(label).with_highlights([(at..at + m.name.len(), HighlightStyle { font_weight: Some(FontWeight::MEDIUM), color: m.color.or(Some(t::text())), underline: (self.name_hover == Some(ix)).then_some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }), ..Default::default() })])).on_hover({
                let (weak, nlen) = (cx.weak_entity(), m.name.len());
                move |hit, _, _, cx| { weak.update(cx, |this, cx| this.set_name_hover(ix, hit.is_some_and(|i| (at..at + nlen).contains(&i)), cx)).ok(); }
              }).on_click(vec![at..at + m.name.len()], move |_, window, cx| {
                let pos = window.mouse_position();
                if let Some(s) = st.upgrade() {
                  s.update(cx, |s, cx| s.open_profile(uid, pos, cx));
                }
              })
            })
            .child(div().text_size(px(12.)).child(m.when.clone())),
        );
      return wrap_day(new_day, if grouped { 0. } else { 8. }, m.ts, row.into_any_element());
    }

    let mut col = div().flex().flex_col().min_w_0().flex_1();
    if !grouped {
      if let Some((name, c, snippet, av)) = &m.reply {
        let face = av.as_deref().and_then(|u| r.round(u, 16., cx));
        col = col.child(
          div()
            .flex()
            .items_center()
            .gap(px(4.))
            .mb(px(4.))
            .text_size(px(14.))
            .line_height(px(18.))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(match face {
              Some(f) => img(f).size(px(16.)).into_any_element(),
              None => svg().path("icons/reply.svg").size(px(14.)).text_color(t::text()).into_any_element(),
            })
            .child(div().opacity(0.64).font_weight(FontWeight::MEDIUM).text_color(c.unwrap_or(t::strong())).child(format!("@{name}")))
            .child(div().truncate().child(snippet.clone())),
        );
      }
      let (uid, st) = (m.author, self.store.clone());
      let open = move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
        let at = window.mouse_position();
        if let Some(s) = st.upgrade() {
          s.update(cx, |s, cx| s.open_profile(uid, at, cx));
        }
      };
      let mut head = div().flex().items_center().gap(px(4.)).line_height(px(22.)).child(div().id(("name", ix)).cursor_pointer().on_click(open.clone()).on_hover(cx.listener(move |this, h: &bool, _, cx| this.set_name_hover(ix, *h, cx))).when(self.name_hover == Some(ix), |d| d.underline()).font_weight(FontWeight::MEDIUM).text_color(m.color.unwrap_or(t::strong())).child(m.name.clone()));
      if m.official {
        head = head.child(
          div()
            .flex()
            .items_center()
            .gap(px(2.))
            .h(px(16.))
            .px(px(4.))
            .rounded(px(4.))
            .bg(t::accent())
            .text_size(px(10.))
            .line_height(px(16.))
            .font_weight(FontWeight::BOLD)
            .child(svg().path("icons/read.svg").size(px(12.)).text_color(t::text()))
            .child("OFFICIAL"),
        );
      } else if m.bot {
        head = head.child(div().h(px(16.)).flex().items_center().px(px(4.)).rounded(px(4.)).bg(t::accent()).text_size(px(10.)).line_height(px(16.)).font_weight(FontWeight::BOLD).child("APP"));
      }
      if !m.platforms.is_empty() {
        let st = self.names.0.read().ok().and_then(|n| n.status.get(&m.author_id).copied()).unwrap_or(crate::store::Status::Online);
        for (k, p) in m.platforms.iter().enumerate() {
          let label = match *p {
            "web" => "Web",
            "mobile" => "Mobile",
            _ => "Desktop",
          };
          head = head.child(div().id(("plat", ix * 8 + k)).tooltip(crate::ui::tip_owned(gpui::SharedString::from(label))).child(svg().path(format!("icons/{p}.svg")).size(px(16.)).text_color(crate::ui::status_color(st))));
        }
      }
      if let Some(h) = m.alert.as_ref().and_then(|a| a.headline.clone()) {
        head = head.child(div().child(h));
      }
      head = head.child(div().ml(px(4.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t::stamp()).child(m.when.clone()));
      col = col.child(head);
    }

    let faded = m.pending && !m.failed;
    let mut body = div().w_full().flex().flex_col().text_color(if m.failed || m.deleted { t::bad() } else { t::text() });
    // MessageLogger: earlier versions, faded, above what it says now
    for old in m.history.iter() {
      let mut h = div().w_full().flex().flex_col().opacity(0.5);
      for b in old.iter() {
        h = h.child(r.block(b, false, cx));
      }
      body = body.child(h.child(div().text_size(px(10.)).line_height(px(14.)).text_color(t::stamp()).child("(edited)")));
    }
    if faded {
      body = body.opacity(0.5);
    }
    if let Some((name, c, rest)) = &m.actor_line {
      body = body.child(StyledText::new(SharedString::from(format!("{name}{rest}"))).with_highlights([(0..name.len(), HighlightStyle { color: c.or(Some(t::text())), font_weight: Some(FontWeight::MEDIUM), ..Default::default() })]));
    }
    let jumbo = m.blocks.len() == 1 && matches!(&m.blocks[0], Block::Text(l) if l.emoji_only());
    for b in m.blocks.iter() {
      body = body.child(r.block(b, jumbo, cx));
    }
    if let Some(tr) = &m.translated {
      body = body.child(div().mt(px(2.)).text_size(px(14.)).line_height(px(18.)).text_color(t::subtle()).child(StyledText::new(SharedString::from(format!("Translated  {tr}"))).with_highlights([(0..10, HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), color: Some(t::strong()), ..Default::default() })])));
    }
    if m.deleted {
      body = body.child(div().text_size(px(10.)).line_height(px(14.)).text_color(t::bad()).child("(deleted)"));
    }
    if m.edited && !m.blocks.is_empty() {
      body = body.child(div().text_size(px(10.)).line_height(px(14.)).text_color(t::stamp()).child("(edited)"));
    }
    col = col.child(body);

    if let Some(a) = &m.alert {
      col = col.child(alert_card(a));
    }
    for (blocks, imgs) in &m.forwards {
      let mut f = div().flex().flex_col().gap(px(4.)).mt(px(4.)).pl(px(12.)).border_l_4().border_color(t::quote_bar());
      f = f.child(div().flex().items_center().gap(px(4.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(svg().path("icons/fwdi.svg").size(px(14.)).text_color(t::text())).child("Forwarded"));
      for b in blocks {
        f = f.child(r.block(b, false, cx));
      }
      for im in imgs {
        f = f.child(r.picture(im, cx));
      }
      col = col.child(f);
    }
    for im in &m.images {
      col = col.child(div().mt(px(4.)).child(r.picture(im, cx)));
    }
    for f in &m.files {
      col = col.child(div().mt(px(8.)).p(px(16.)).rounded(px(8.)).bg(t::card()).outline(t::line()).w(px(432.)).text_color(t::link()).child(f.clone()));
    }
    for e in &m.embeds {
      col = col.child(r.embed(e, cx));
    }
    if !m.comps.is_empty() {
      let mut c = div().flex().flex_col().gap(px(8.)).mt(px(6.));
      for comp in &m.comps {
        c = c.child(r.comp(comp, cx));
      }
      col = col.child(c);
    }
    if let Some(p) = &m.poll {
      col = col.child(poll_card(p));
    }
    if let Some((name, count)) = &m.thread {
      col = col.child(
        div()
          .mt(px(6.))
          .flex()
          .items_center()
          .gap(px(8.))
          .px(px(12.))
          .py(px(8.))
          .rounded(px(8.))
          .bg(t::card())
          
          .outline(t::line())
          .max_w(px(432.))
          .child(svg().path("icons/threads.svg").size(px(16.)).text_color(t::text()))
          .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
          .child(div().text_size(px(13.)).child(format!("{count} message{}", if *count == 1 { "" } else { "s" }))),
      );
    }
    if !m.reactions.is_empty() {
      let mut row = div().flex().flex_wrap().gap(px(4.)).mt(px(4.));
      for (k, re) in m.reactions.iter().enumerate() {
        let content = match re.image.as_deref().and_then(|u| r.img(u, 20., 20., false, true, cx)) {
          Some(i) => img(i).size(px(20.)).my(px(2.)).into_any_element(),
          None => div().text_size(px(18.)).line_height(px(24.)).font_family("Apple Color Emoji").child(re.label.clone()).into_any_element(),
        };
        let (key, me) = (re.key.clone(), re.me);
        row = row.child(
          div()
            .id(("react", ix * 64 + k))
            .flex()
            .items_center()
            .gap(px(6.))
            .py(px(2.))
            .px(px(6.))
            .rounded(px(8.))
            .bg(if re.me { t::accent_soft() } else { t::raise() })
            
            .outline(if re.me { t::accent() } else { gpui::transparent_black() })
            .hover(|s| s.bg(t::active()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_reaction(ix, key.clone(), me, cx)))
            .child(content)
            .child(div().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(if re.me { t::my_count() } else { t::subtle() }).child(re.count.to_string())),
        );
      }
      col = col.child(row);
    }

    let left = if grouped {
      div().w(px(56.)).flex_none().into_any_element()
    } else {
      let av = if m.author == AUTOMOD_ID {
        Some(div().size(px(40.)).rounded_full().bg(t::accent()).flex().items_center().justify_center().child(svg().path("icons/shield.svg").size(px(22.)).text_color(t::text())).into_any_element())
      } else {
        m.avatar.as_deref().and_then(|u| r.round(u, 40., cx)).map(|a| img(a).size(px(40.)).into_any_element())
      };
      let (uid, st) = (m.author, self.store.clone());
      // only the 40 px picture opens the profile, not the empty gutter under it
      div()
        .w(px(56.))
        .flex_none()
        .pt(px(if m.reply.is_some() { 22. } else { 2. }))
        .child(
          div()
            .id(("av", ix))
            .size(px(40.))
            .rounded_full()
            .cursor_pointer()
            .on_click(move |_, window, cx| {
              let at = window.mouse_position();
              if let Some(s) = st.upgrade() {
                s.update(cx, |s, cx| s.open_profile(uid, at, cx));
              }
            })
            .child(av.unwrap_or_else(|| div().size(px(40.)).rounded_full().bg(t::raise()).into_any_element())),
        )
        .into_any_element()
    };

    let mut row = div()
      .id(("msg", ix))
      .when(m.deleted, |d| d.bg(gpui::rgba(0xf23f4314)))
      .w_full()
      .flex()
      .pl(px(16.))
      .pr(px(24.))
      .py(px(2.))
      .relative()
      .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
        this.open_msg_menu(ix, ev.position, cx);
        cx.stop_propagation();
      }))
      .on_hover(cx.listener(move |this, h: &bool, _, cx| {
        if *h {
          this.hovered = Some(ix);
        } else if this.hovered == Some(ix) {
          this.hovered = None;
        }
        cx.notify();
      }))
      .child(left)
      .child(col);
    if self.hovered == Some(ix) && !m.pending {
      row = row.child(self.toolbar(ix, &m, cx));
    }
    if m.reply.is_some() && !grouped {
      row = row.relative().child(div().absolute().left(px(35.)).top(px(11.)).w(px(33.)).h(px(13.)).border_l_2().border_t_2().border_color(t::spine()).rounded_tl(px(6.)));
    }
    if m.mentions_me {
      row = row.bg(t::mention_bg()).border_l_2().border_color(t::mention_bar());
    }
    wrap_day(new_day, if grouped { 0. } else { 17. }, m.ts, row.into_any_element())
  }
}

/// Per-row rendering helpers (images need the window scale and the viewer to notify).
struct Rend {
  scale: f32,
  viewer: gpui::EntityId,
  http: reqwest::Client,
  ix: usize,
  n: usize,
  fg: Hsla,
  weight: FontWeight,
  store: WeakEntity<Store>,
  chat: WeakEntity<Chat>,
  gif_hover: Option<String>,
}

impl Rend {
  fn next_id(&mut self) -> usize {
    self.n += 1;
    self.ix * 4096 + self.n
  }

  fn img(&mut self, url: &str, w: f32, h: f32, cover: bool, anim: bool, cx: &mut App) -> Option<Arc<RenderImage>> {
    Images::get_ex(cx, &self.http, url, w, h, self.scale, cover, anim, self.viewer)
  }

  fn round(&mut self, url: &str, size: f32, cx: &mut App) -> Option<Arc<RenderImage>> {
    Images::shaped(cx, &self.http, url, size, self.scale, crate::images::Shape::Circle, self.viewer)
  }

  fn picture(&mut self, im: &ImgRef, cx: &mut App) -> AnyElement {
    // GIFs sit on their first frame and play while the mouse is on them
    let play = im.anim && self.gif_hover.as_deref() == Some(im.url.as_str());
    let pic = if play { self.img(&im.url, im.w, im.h, false, true, cx).or_else(|| self.img(&im.url, im.w, im.h, false, false, cx)) } else { self.img(&im.url, im.w, im.h, false, false, cx) };
    let el = match pic {
      Some(r) => img(r).w(px(im.w)).h(px(im.h)).rounded(px(8.)).object_fit(ObjectFit::Contain).into_any_element(),
      None => div().w(px(im.w)).h(px(im.h)).rounded(px(8.)).bg(t::raise()).into_any_element(),
    };
    let (url, w, h, anim, open, store) = (im.url.clone(), im.w, im.h, im.anim, im.open.clone(), self.store.clone());
    let (chat, hurl, row) = (self.chat.clone(), im.url.clone(), self.ix);
    div()
      .id(("img", self.next_id()))
      .when(im.anim, |d| {
        d.on_hover(move |on, _, cx| {
          let u = hurl.clone();
          chat
            .update(cx, |c, cx| {
              let next = if *on { Some(u.clone()) } else if c.gif_hover.as_deref() == Some(u.as_str()) { None } else { c.gif_hover.clone() };
              if next != c.gif_hover {
                c.gif_hover = next;
                c.list.remeasure_items(row..row + 1);
                cx.notify();
              }
            })
            .ok();
        })
      })
      .cursor_pointer()
      .on_click(move |_, _, cx| {
        if let Some(s) = store.upgrade() {
          let gallery = s.read(cx).current_chat().map(|c| c.read(cx).gallery()).unwrap_or_default();
          let ix = gallery.iter().position(|g| g.0 == url).unwrap_or(0);
          let gallery = if gallery.is_empty() { vec![(url.clone(), w, h, anim, open.clone())] } else { gallery };
          let lb = crate::store::Lightbox { url: url.clone(), w, h, anim, open: open.clone(), gallery: Arc::new(gallery), ix };
          s.update(cx, |s, cx| s.open_lightbox(lb, cx));
        }
      })
      .child(el)
      .into_any_element()
  }

  fn line(&mut self, l: &Line, size: Option<f32>, cx: &mut App) -> AnyElement {
    let id = self.next_id();
    if l.emojis.is_empty() && l.mentions.is_empty() {
      return line_el(l, id, self.fg, self.weight);
    }
    // custom emoji and mention pills: text segments and elements in a wrapping row
    let e = if size.is_none() && l.emoji_only() { 48. } else { 22. };
    enum Obj<'a> {
      Emoji(&'a String),
      Mention(char, &'a String),
    }
    let mut objs: Vec<(std::ops::Range<usize>, Obj)> = l.emojis.iter().map(|(r, u)| (r.clone(), Obj::Emoji(u))).chain(l.mentions.iter().map(|(r, k, i)| (r.clone(), Obj::Mention(*k, i)))).collect();
    objs.sort_by_key(|o| o.0.start);
    let mut row = div().w_full().flex().flex_wrap().items_center();
    let mut last = 0;
    for (k, (range, obj)) in objs.into_iter().enumerate() {
      if range.start < last {
        continue;
      }
      if range.start > last {
        row = self.words(row, l, last..range.start);
      }
      row = row.child(match obj {
        Obj::Emoji(url) => match self.img(url, e, e, false, true, cx) {
          Some(im) => img(im).size(px(e)).mx(px(1.)).into_any_element(),
          None => div().size(px(e)).into_any_element(),
        },
        Obj::Mention(kind, target) => self.pill(&l.text[range.clone()], kind, target, id * 64 + k, cx),
      });
      last = range.end;
    }
    if last < l.text.len() {
      row = self.words(row, l, last..l.text.len());
    }
    row.into_any_element()
  }

  /// Text between pills, one element per word so the row wraps like running text,
  /// and a full-width break at each newline (a block of several lines beside a pill wrapped wrongly).
  fn words(&mut self, mut row: gpui::Div, l: &Line, range: std::ops::Range<usize>) -> gpui::Div {
    let text = &l.text[range.clone()];
    let mut at = range.start;
    for (n, part) in text.split('\n').enumerate() {
      if n > 0 {
        row = row.child(div().w_full().h(px(0.)));
        at += 1;
      }
      for w in part.split_inclusive(' ') {
        let r = at..at + w.len();
        at += w.len();
        if w.trim().is_empty() && r.len() == 1 {
          row = row.child(div().w(px(4.)));
          continue;
        }
        let id = self.next_id();
        row = row.child(line_el(&slice(l, r), id, self.fg, self.weight));
      }
    }
    row
  }

  /// Discord's mention: radius 3, brand tint, weight 500; hover = solid brand + white.
  /// Users get their avatar in front (Vencord's MentionAvatars) and open their profile on click.
  fn pill(&mut self, label: &str, kind: char, target: &str, key: usize, cx: &mut App) -> AnyElement {
    let face = if kind == '@' {
      let url = self.store.upgrade().and_then(|s| s.read(cx).names.0.read().ok().and_then(|n| n.avatars.get(target).cloned()));
      url.and_then(|u| self.round(&u, 16., cx))
    } else {
      None
    };
    let (store, id) = (self.store.clone(), target.parse::<u64>().unwrap_or(0));
    let text = if face.is_some() { label.trim_start_matches('@').to_string() } else { label.to_string() };
    div()
      .id(("pill", key))
      .flex()
      .items_center()
      .gap(px(4.))
      .px(px(2.))
      .rounded(px(3.))
      .bg(t::accent_soft())
      .text_color(t::mention_fg())
      .font_weight(FontWeight::MEDIUM)
      .cursor_pointer()
      .hover(|s| s.bg(t::accent()).text_color(t::white()))
      .on_click(move |_, window, cx| {
        let at = window.mouse_position();
        if let Some(s) = store.upgrade() {
          match kind {
            '@' => s.update(cx, |s, cx| s.open_profile(id, at, cx)),
            '#' => s.update(cx, |s, cx| s.open_channel(id, cx)),
            _ => {}
          }
        }
      })
      .children(face.map(|f| img(f).size(px(16.)).flex_none()))
      .child(text)
      .into_any_element()
  }

  fn block(&mut self, b: &Block, jumbo: bool, cx: &mut App) -> AnyElement {
    match b {
      Block::Text(l) => {
        let size = if jumbo && l.emojis.is_empty() { Some(44.) } else { None };
        let el = self.line(l, size, cx);
        let mut d = div().w_full();
        if let Some(s) = size {
          d = d.text_size(px(s)).line_height(px(s + 8.));
        }
        d.child(el).into_any_element()
      }
      Block::Heading(lvl, l) => {
        let s = match lvl {
          1 => 24.,
          2 => 20.,
          _ => 16.,
        };
        let (fg, w) = (self.fg, self.weight);
        (self.fg, self.weight) = (t::strong(), FontWeight::BOLD);
        let el = self.line(l, None, cx);
        (self.fg, self.weight) = (fg, w);
        div().w_full().text_size(px(s)).line_height(px(s * 1.375)).font_weight(FontWeight::BOLD).text_color(t::strong()).mt(px(8.)).mb(px(4.)).child(el).into_any_element()
      }
      Block::Subtext(l) => {
        let fg = self.fg;
        self.fg = t::subtle();
        let el = self.line(l, None, cx);
        self.fg = fg;
        div().w_full().text_size(px(14.)).line_height(px(18.)).text_color(t::subtle()).child(el).into_any_element()
      }
      Block::Bullet(l) => {
        let el = self.line(l, None, cx);
        div().w_full().flex().gap(px(8.)).pl(px(4.)).child("•").child(div().flex_1().min_w_0().child(el)).into_any_element()
      }
      Block::Code(c) => div()
        .w_full()
        .mt(px(6.))
        .p(px(7.))
        .rounded(px(4.))
        .bg(t::code_bg())
        
        .outline(t::line_strong())
        .text_color(t::strong())
        .font_family(crate::theme::MONO)
        .text_size(px(14.))
        .line_height(px(18.))
        .child(c.clone())
        .into_any_element(),
      Block::Quote(inner) => {
        let mut q = div().w_full().my(px(4.)).flex().flex_col().pl(px(12.)).pr(px(8.)).border_l_4().border_color(t::spine()).text_color(t::subtle());
        let fg = self.fg;
        self.fg = t::subtle();
        for b in inner {
          q = q.child(self.block(b, false, cx));
        }
        self.fg = fg;
        q.into_any_element()
      }
    }
  }

  fn embed(&mut self, e: &EmbedV, cx: &mut App) -> AnyElement {
    if e.media_only {
      if let Some(im) = &e.image {
        return div().mt(px(4.)).child(self.picture(im, cx)).into_any_element();
      }
    }
    let mut c = div().flex().flex_col().gap(px(8.)).pt(px(8.)).pr(px(16.)).pb(px(16.)).pl(px(12.)).flex_1().min_w_0();
    if let Some(p) = &e.provider {
      c = c.child(div().text_size(px(12.)).text_color(t::subtle()).child(p.clone()));
    }
    if let Some((name, icon)) = &e.author {
      let mut a = div().flex().items_center().gap(px(8.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong());
      if let Some(i) = icon.as_deref().and_then(|u| self.round(u, 24., cx)) {
        a = a.child(img(i).size(px(24.)));
      }
      c = c.child(a.child(name.clone()));
    }
    if let Some(t0) = &e.title {
      let (fg, w) = (self.fg, self.weight);
      (self.fg, self.weight) = (if e.url.is_some() { t::link() } else { t::strong() }, FontWeight::SEMIBOLD);
      let el = self.line(t0, None, cx);
      (self.fg, self.weight) = (fg, w);
      let mut title = div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong());
      if let Some(u) = e.url.clone() {
        title = title.text_color(t::link());
        c = c.child(title.id(("et", self.next_id())).cursor_pointer().on_click(move |_, _, cx| cx.open_url(&u)).child(el));
      } else {
        c = c.child(title.child(el));
      }
    }
    if !e.desc.is_empty() {
      let mut d = div().w_full().flex().flex_col().text_size(px(14.)).line_height(px(18.));
      for b in &e.desc {
        d = d.child(self.block(b, false, cx));
      }
      c = c.child(d);
    }
    if !e.fields.is_empty() {
      let mut grid = div().w_full().flex().flex_wrap().gap(px(8.));
      for (name, value, inline) in &e.fields {
        let mut v = div().flex().flex_col().text_size(px(14.)).line_height(px(18.));
        for b in value {
          v = v.child(self.block(b, false, cx));
        }
        let f = div().flex().flex_col().gap(px(2.)).child(div().text_size(px(14.)).line_height(px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(name.clone())).child(v);
        grid = grid.child(if *inline { f.min_w(px(150.)).flex_1() } else { f.w_full() });
      }
      c = c.child(grid);
    }
    if let Some(im) = &e.image {
      let pic = self.picture(im, cx);
      c = c.child(div().mt(px(8.)).child(pic));
    }
    if e.footer.is_some() || e.stamp.is_some() {
      let mut f = div().flex().items_center().gap(px(8.)).text_size(px(12.)).line_height(px(16.));
      if let Some(i) = e.footer_icon.as_deref().and_then(|u| self.round(u, 20., cx)) {
        f = f.child(img(i).size(px(20.)));
      }
      let text = match (&e.footer, &e.stamp) {
        (Some(a), Some(b)) => format!("{a} • {b}"),
        (Some(a), None) => a.to_string(),
        (None, Some(b)) => b.to_string(),
        _ => String::new(),
      };
      c = c.child(f.child(text));
    }
    let mut card = div().mt(px(8.)).max_w(px(516.)).flex().rounded(px(4.)).bg(t::card()).outline(t::line()).overflow_hidden().child(div().w(px(4.)).flex_none().bg(e.color.unwrap_or(t::line_strong()))).child(c);
    if let Some(th) = &e.thumb {
      let (w, h) = fit(Some(th.w as u32), Some(th.h as u32), 80., 80.);
      let small = ImgRef { w, h, ..th.clone() };
      card = card.child(div().pt(px(16.)).pr(px(16.)).pl(px(16.)).flex_none().child(self.picture(&small, cx)));
    }
    card.into_any_element()
  }

  fn comp(&mut self, c: &Comp, cx: &mut App) -> AnyElement {
    match c {
      Comp::Row(kids) => {
        let mut r = div().flex().flex_wrap().gap(px(8.)).items_center();
        for k in kids {
          r = r.child(self.comp(k, cx));
        }
        r.into_any_element()
      }
      Comp::Button { label, emoji, url, style, disabled } => {
        let bg = match style {
          1 => t::accent(),
          3 => t::good(),
          4 => t::bad(),
          _ => t::raise(),
        };
        let mut b = div().id(("btn", self.next_id())).flex().items_center().justify_center().gap(px(4.)).h(px(32.)).min_w(px(60.)).px(px(11.)).py(px(3.)).rounded(px(8.)).bg(bg).text_size(px(14.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(t::strong());
        if *disabled {
          b = b.opacity(0.5);
        }
        if let Some(e) = emoji {
          b = b.child(e.clone());
        }
        b = b.child(label.clone());
        if let Some(u) = url.clone() {
          b = b.cursor_pointer().on_click(move |_, _, cx| cx.open_url(&u)).child(svg().path("icons/link.svg").size(px(14.)).text_color(t::text()));
        }
        b.into_any_element()
      }
      Comp::Select(p) => div().h(px(40.)).w(px(400.)).px(px(12.)).flex().items_center().rounded(px(4.)).bg(t::card()).outline(t::line()).child(p.clone()).into_any_element(),
      Comp::Text(blocks) => {
        let mut d = div().w_full().flex().flex_col();
        for b in blocks {
          d = d.child(self.block(b, false, cx));
        }
        d.into_any_element()
      }
      Comp::Container(accent, kids) => {
        let mut inner = div().flex().flex_col().gap(px(8.)).p(px(16.)).flex_1().min_w_0();
        for k in kids {
          inner = inner.child(self.comp(k, cx));
        }
        div().max_w(px(520.)).flex().rounded(px(8.)).bg(t::card()).outline(t::line()).overflow_hidden().children(accent.map(|a| div().w(px(4.)).flex_none().bg(a))).child(inner).into_any_element()
      }
      Comp::Media(items) => {
        let mut r = div().flex().flex_wrap().gap(px(4.));
        for im in items {
          r = r.child(self.picture(im, cx));
        }
        r.into_any_element()
      }
      Comp::Sep => div().h(px(1.)).w_full().bg(t::line()).into_any_element(),
    }
  }
}

fn slice(l: &Line, r: std::ops::Range<usize>) -> Line {
  let clip = |x: &std::ops::Range<usize>| -> Option<std::ops::Range<usize>> {
    let (a, b) = (x.start.max(r.start), x.end.min(r.end));
    (a < b).then(|| a - r.start..b - r.start)
  };
  Line {
    text: l.text[r.clone()].to_string(),
    runs: l.runs.iter().filter_map(|(x, s)| clip(x).map(|y| (y, *s))).collect(),
    links: l.links.iter().filter_map(|(x, u)| clip(x).map(|y| (y, u.clone()))).collect(),
    emojis: vec![],
    mentions: vec![],
  }
}

fn alert_card(a: &AlertV) -> AnyElement {
  let col = if a.good { t::good() } else { t::bad() };
  let mut c = div().mt(px(4.)).max_w(px(1100.)).flex().flex_col().rounded(px(8.)).bg(t::card()).outline(t::line()).overflow_hidden();
  c = c.child(
    div()
      .flex()
      .flex_col()
      .gap(px(4.))
      .p(px(12.))
      .child(div().flex().items_center().gap(px(6.)).text_color(col).font_weight(FontWeight::SEMIBOLD).child(svg().path(if a.good { "icons/shield.svg" } else { "icons/info.svg" }).size(px(18.)).text_color(col)).child(a.title.clone()))
      .child(div().text_size(px(12.)).child(a.sub.clone()))
      .child(div().text_size(px(15.)).child(a.desc.clone())),
  );
  if let Some(f) = &a.footer {
    c = c.child(div().flex().items_center().gap(px(6.)).px(px(12.)).py(px(8.)).bg(t::raise()).text_size(px(13.)).text_color(t::link()).child(svg().path("icons/shield.svg").size(px(14.)).text_color(t::link())).child(f.clone()));
  }
  c.into_any_element()
}

fn poll_card(p: &PollV) -> AnyElement {
  let mut c = div().mt(px(6.)).w(px(440.)).flex().flex_col().gap(px(8.)).p(px(16.)).rounded(px(8.)).bg(t::card()).outline(t::line());
  c = c.child(div().font_weight(FontWeight::SEMIBOLD).child(p.question.clone()));
  for (text, n) in &p.answers {
    let share = if p.total > 0 { *n as f32 / p.total as f32 } else { 0. };
    c = c.child(
      div()
        .relative()
        .h(px(40.))
        .rounded(px(8.))
        .bg(t::raise())
        .overflow_hidden()
        .child(div().absolute().left_0().top_0().bottom_0().w(gpui::relative(share)).bg(t::accent_soft()))
        .child(div().absolute().inset_0().px(px(12.)).flex().items_center().justify_between().child(text.clone()).child(format!("{}%", (share * 100.).round()))),
    );
  }
  c.child(div().text_size(px(13.)).child(format!("{} vote{} · {}", p.total, if p.total == 1 { "" } else { "s" }, p.status))).into_any_element()
}

/// Every list row's root: the gap above it is padding, because the virtual list measures
/// an item without its margins (margins made rows overlap).
/// Discord's Forward dialog: search, pick a destination, send.
fn forward_modal(store: &gpui::Entity<Store>, cid: u64, id: u64, cx: &App) -> crate::store::Modal {
  let s = store.read(cx);
  let mut targets: Vec<(u64, SharedString, SharedString)> = s.dms.iter().map(|d| (d.id, SharedString::from(format!("@{}", d.name)), SharedString::from("Direct Message"))).collect();
  for g in &s.guilds {
    for c in g.channels.iter().filter(|c| c.send && !matches!(c.kind, crate::store::Kind::Category | crate::store::Kind::Forum)) {
      targets.push((c.id, SharedString::from(if matches!(c.kind, crate::store::Kind::Voice | crate::store::Kind::Stage) { c.name.to_string() } else { format!("#{}", c.name) }), g.name.clone()));
    }
  }
  let st = store.clone();
  let list = targets.clone();
  crate::store::Modal::new("Forward To", "Send", move |_, pick, cx| {
    if let Some((to, _, _)) = list.get(pick) {
      st.update(cx, |s, cx| s.call(reqwest::Method::POST, format!("/channels/{cid}/messages/{id}/forward"), Some(json!({ "to": to.to_string() })), "Forwarded", cx));
    }
  })
  .field("Search", "")
  .targets(targets)
}

/// Wheel speed multiplier for the chat (Settings → Appearance → Scroll Speed).
static SCROLL_SPEED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000); // 1.0

pub fn set_scroll_speed(v: f32) {
  SCROLL_SPEED.store(v.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

fn scroll_speed() -> f32 {
  f32::from_bits(SCROLL_SPEED.load(std::sync::atomic::Ordering::Relaxed))
}

/// MessageLogger is on unless switched off in settings (pref "logger").
fn logger_on() -> bool {
  crate::prefs::get_bool("logger").unwrap_or(true)
}

fn wrap_day(new_day: bool, gap: f32, ts: i64, row: AnyElement) -> AnyElement {
  if !new_day {
    return div().w_full().pt(px(gap)).child(row).into_any_element();
  }
  let label = Local.timestamp_millis_opt(ts).single().map(|d| d.format("%-d %B %Y").to_string()).unwrap_or_default();
  div()
    .w_full()
    .flex()
    .flex_col()
    .child(
      div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(4.))
        .pl(px(16.))
        .pr(px(14.))
        .pt(px(24.))
        .pb(px(8.))
        .child(div().h(px(1.)).flex_1().bg(t::line()))
        .child(div().px(px(4.)).text_size(px(12.)).line_height(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t::subtle()).child(label))
        .child(div().h(px(1.)).flex_1().bg(t::line())),
    )
    .child(row)
    .into_any_element()
}

pub fn highlight(s: &md::Style) -> HighlightStyle {
  let mut h = HighlightStyle::default();
  if s.bold {
    h.font_weight = Some(FontWeight::BOLD);
  }
  if s.italic {
    h.font_style = Some(FontStyle::Italic);
  }
  if s.underline || s.link {
    h.underline = Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false });
  }
  if s.strike {
    h.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
  }
  if s.code {
    h.background_color = Some(t::code_bg());
  }
  if s.link {
    h.color = Some(t::link());
  }
  if s.mention {
    h.color = Some(t::mention_fg());
    h.background_color = Some(t::accent_soft());
  }
  if s.spoiler {
    h.background_color = Some(t::spoiler());
    h.color = Some(t::spoiler());
  }
  h
}

fn font(family: &'static str, weight: FontWeight, italic: bool) -> gpui::Font {
  gpui::Font {
    family: family.into(),
    features: Default::default(),
    fallbacks: None,
    weight,
    style: if italic { FontStyle::Italic } else { FontStyle::Normal },
  }
}

/// Text runs for a parsed line. Emoji get their own runs in Apple Color Emoji (GPUI's font
/// fallback picked outline glyphs from DejaVu / Noto Symbols); inline code is gg sans mono.
pub fn text_runs(l: &Line, fg: Hsla, weight: FontWeight) -> Vec<gpui::TextRun> {
  use unicode_segmentation::UnicodeSegmentation;
  let mut out: Vec<gpui::TextRun> = vec![];
  for (r, st) in &l.runs {
    let h = highlight(st);
    let w = h.font_weight.unwrap_or(weight);
    let italic = st.italic;
    let base = if st.code { font(crate::theme::MONO, w, italic) } else { font(crate::theme::FONT, w, italic) };
    let mut push = |len: usize, emoji: bool, out: &mut Vec<gpui::TextRun>| {
      if len == 0 {
        return;
      }
      let f = if emoji { font("Apple Color Emoji", FontWeight::NORMAL, false) } else { base.clone() };
      if let Some(last) = out.last_mut() {
        if last.font == f && last.color == h.color.unwrap_or(fg) && last.background_color == h.background_color {
          last.len += len;
          return;
        }
      }
      out.push(gpui::TextRun { len, font: f, color: h.color.unwrap_or(fg), background_color: h.background_color, underline: h.underline, strikethrough: h.strikethrough });
    };
    let seg = &l.text[r.clone()];
    let (mut acc, mut acc_emoji) = (0usize, false);
    for g in seg.graphemes(true) {
      let e = g.chars().any(|c| c as u32 >= 0x2190) && (emojis::get(g).is_some() || emojis::get(g.trim_end_matches('\u{fe0f}')).is_some());
      if e != acc_emoji && acc > 0 {
        push(acc, acc_emoji, &mut out);
        acc = 0;
      }
      acc_emoji = e;
      acc += g.len();
    }
    push(acc, acc_emoji, &mut out);
  }
  out
}

pub fn line_el(l: &Line, id: usize, fg: Hsla, weight: FontWeight) -> AnyElement {
  let text: SharedString = l.text.clone().into();
  SelText::new(("txt", id), text, text_runs(l, fg, weight), l.links.clone(), id as u64).into_any_element()
}

fn rand_nonce() -> u64 {
  // a snowflake-ish number: Discord nonces must fit 25 chars
  let t = chrono::Utc::now().timestamp_millis() as u64;
  ((t - 1_420_070_400_000) << 22) | (std::process::id() as u64 & 0x3fffff)
}

impl Render for Chat {
  fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    if !self.loaded {
      let msg = self.error.clone().unwrap_or_else(|| "".into());
      return div().size_full().flex().items_center().justify_center().child(msg).into_any_element();
    }
    // Discord's "N new messages since …" bar over the top of the chat
    let bar = self.seen(cx).filter(|r| self.bar_hidden != Some(*r)).and_then(|r| {
      let first = self.msgs.iter().position(|m| m.id > r && !m.pending)?;
      let n = self.msgs.len() - first;
      let more = first == 0 && !self.top;
      let when = Local.timestamp_millis_opt(self.msgs[first].ts).single().map(|d| d.format("%-I:%M %P").to_string()).unwrap_or_default();
      let label = format!("{n}{} new message{} since {when}", if more { "+" } else { "" }, if n == 1 && !more { "" } else { "s" });
      Some(
        div()
          .absolute()
          .top_0()
          .left(px(16.))
          .right(px(16.))
          .h(px(32.))
          .px(px(12.))
          .flex()
          .items_center()
          .rounded_b(px(8.))
          .bg(t::accent())
          .text_size(px(14.))
          .font_weight(FontWeight::MEDIUM)
          .text_color(t::white())
          .child(
            div()
              .id("newbar")
              .flex_1()
              .cursor_pointer()
              .on_click(cx.listener(move |this, _, _, cx| {
                this.list.scroll_to_reveal_item(first);
                cx.notify();
              }))
              .child(label),
          )
          .child(
            div()
              .id("newbar-read")
              .flex()
              .items_center()
              .gap(px(6.))
              .cursor_pointer()
              .on_click(cx.listener(move |this, _, _, cx| {
                // Discord hides the bar; the NEW line stays until you leave
                this.bar_hidden = Some(r);
                cx.notify();
              }))
              .child("Mark as Read")
              .child(svg().path("icons/discord/ChatCheckIcon.svg").size(px(16.)).text_color(t::white())),
          ),
      )
    });
    // bottom room for the floating composer + typing line
    div()
      .relative()
      .size_full()
      .font(crate::ui::ui_font())
      // the list scrolls by the wheel itself; this adds (speed - 1) × the same delta on top
      .on_scroll(cx.listener(|this, ev: &gpui::ScrollWheelEvent, window, cx| {
        let k = scroll_speed();
        let dy = ev.delta.pixel_delta(window.line_height()).y;
        if (k - 1.).abs() > 0.01 {
          this.list.scroll_by(-dy * (k - 1.));
        }
        // scrolling down onto the very bottom reads the new messages: the bar goes
        if dy < px(0.) && this.list.is_scrolled_to_end() == Some(true) {
          if let Some(r) = this.seen(cx) {
            if this.bar_hidden != Some(r) {
              this.bar_hidden = Some(r);
              cx.notify();
            }
          }
        }
      }))
      .child(list(self.list.clone(), cx.processor(|this, ix, window, cx| this.row(ix, window, cx))).size_full().pb(px(92.)))
      .child(div().absolute().top_0().right_0().bottom(px(92.)).w(px(12.)).child(gpui_component::scroll::Scrollbar::vertical(&self.list)))
      .children(bar)
      .into_any_element()
  }
}

/// A message line you can drag-select and copy (Ctrl+C), through gpui-base's window text selection,
/// keeping our styled runs; a plain click on a link still opens it.
pub struct SelText {
  id: gpui::ElementId,
  text: SharedString,
  styled: StyledText,
  links: Vec<(std::ops::Range<usize>, String)>,
  /// Reading order across the window (copying a multi-message selection keeps it).
  order: u64,
}

impl SelText {
  pub fn new(id: impl Into<gpui::ElementId>, text: SharedString, runs: Vec<gpui::TextRun>, links: Vec<(std::ops::Range<usize>, String)>, order: u64) -> Self {
    SelText { id: id.into(), styled: StyledText::new(text.clone()).with_runs(runs), text, links, order }
  }
}

impl IntoElement for SelText {
  type Element = Self;
  fn into_element(self) -> Self {
    self
  }
}

impl gpui::Element for SelText {
  type RequestLayoutState = gpui_base::TextSelectionHandle;
  type PrepaintState = gpui::Hitbox;

  fn id(&self) -> Option<gpui::ElementId> {
    Some(self.id.clone())
  }

  fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
    None
  }

  fn request_layout(&mut self, gid: Option<&gpui::GlobalElementId>, iid: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (gpui::LayoutId, Self::RequestLayoutState) {
    let text = self.text.clone();
    let handle = window.with_element_state(gid.expect("SelText needs an id"), |kept: Option<gpui_base::TextSelectionHandle>, _| {
      let h = kept.unwrap_or_else(|| gpui_base::TextSelectionHandle::new(text.to_string(), cx));
      (h.clone(), h)
    });
    let (layout, ()) = gpui::Element::request_layout(&mut self.styled, gid, iid, window, cx);
    (layout, handle)
  }

  fn prepaint(&mut self, gid: Option<&gpui::GlobalElementId>, iid: Option<&gpui::InspectorElementId>, bounds: gpui::Bounds<gpui::Pixels>, handle: &mut Self::RequestLayoutState, window: &mut Window, cx: &mut App) -> gpui::Hitbox {
    gpui::Element::prepaint(&mut self.styled, gid, iid, bounds, &mut (), window, cx);
    let hitbox = window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal);
    let reg = gpui_base::TextSelectionRegistration::new(hitbox.clone(), bounds).with_document_order(self.order).with_text_bounds(vec![bounds]).with_rendered_element(handle, window, cx);
    handle.register(reg, window, cx);
    hitbox
  }

  fn paint(&mut self, gid: Option<&gpui::GlobalElementId>, iid: Option<&gpui::InspectorElementId>, bounds: gpui::Bounds<gpui::Pixels>, handle: &mut Self::RequestLayoutState, hitbox: &mut gpui::Hitbox, window: &mut Window, cx: &mut App) {
    let layout = self.styled.layout().clone();
    let projection = handle.update_runs(&[gpui_base::TextSelectionRun::new(self.text.clone(), layout.clone(), bounds).with_document_order(self.order)], cx);
    let selected: Vec<std::ops::Range<usize>> = projection.ranges().iter().flatten().cloned().collect();
    let color: Hsla = gpui::rgba(0xe8559b59).into();
    for r in &selected {
      let (Some(a), Some(b)) = (layout.position_for_index(r.start), layout.position_for_index(r.end)) else { continue };
      let lh = layout.line_height();
      let quads = if a.y == b.y {
        vec![gpui::Bounds::from_corners(a, gpui::point(b.x, b.y + lh))]
      } else {
        let mut q = vec![gpui::Bounds::from_corners(a, gpui::point(bounds.right(), a.y + lh))];
        if b.y > a.y + lh {
          q.push(gpui::Bounds::from_corners(gpui::point(bounds.left(), a.y + lh), gpui::point(bounds.right(), b.y)));
        }
        q.push(gpui::Bounds::from_corners(gpui::point(bounds.left(), b.y), gpui::point(b.x, b.y + lh)));
        q
      };
      for q in quads {
        window.paint_quad(gpui::fill(q, color));
      }
    }
    // links: pointer cursor over them, open on a click that didn't select anything
    if !self.links.is_empty() {
      let over_link = |pos: gpui::Point<gpui::Pixels>, links: &[(std::ops::Range<usize>, String)], layout: &gpui::TextLayout| layout.index_for_position(pos).ok().and_then(|i| links.iter().find(|(r, _)| r.contains(&i)).map(|l| l.1.clone()));
      if hitbox.is_hovered(window) && over_link(window.mouse_position(), &self.links, &layout).is_some() {
        window.set_cursor_style(gpui::CursorStyle::PointingHand, hitbox);
      }
      let (links, layout2, hb, nothing_selected) = (self.links.clone(), layout.clone(), hitbox.clone(), selected.is_empty());
      window.on_mouse_event(move |ev: &gpui::MouseUpEvent, phase, window, cx| {
        if phase.bubble() && ev.button == MouseButton::Left && nothing_selected && hb.is_hovered(window) {
          if let Some(url) = over_link(ev.position, &links, &layout2) {
            cx.open_url(&url);
          }
        }
      });
    }
    gpui::Element::paint(&mut self.styled, gid, iid, bounds, &mut (), &mut (), window, cx);
  }
}
