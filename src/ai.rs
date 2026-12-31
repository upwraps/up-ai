//! AI panel: Claude Code (the local `claude` CLI, on your subscription) with the bot's tools and the
//! up notes through up's ai's MCP server (app/up-mcp.mjs, built in), plus web search and fetch, and nothing else. A floating window over the
//! app: drag it by its header, resize it from any edge; place, size, chat session, model and the
//! moderation switch are remembered.
//! Based on V1 Client's Claude panel (web/app.js toggleClaude / clSend, app/src/main.rs claude_ask).

use std::{
  collections::HashMap,
  io::{BufRead as _, BufReader},
  path::PathBuf,
  process::{Child, Command, Stdio},
  sync::{Arc, Mutex},
  time::Duration,
};

use gpui::{
  AnyElement, App, AppContext as _, Context, CursorStyle, Entity, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, Render,
  ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, px, relative, rgb, rgba,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
  md::Block,
  store::{DMS, Kind, MenuItem, Store, StoreEvent},
  theme as t,
  ui::{icon, tip, tip_owned, ui_font},
};

const MIN_W: f32 = 300.;
const MIN_H: f32 = 260.;
/// Keeps the app's own title bar (window buttons) reachable.
const TOP: f32 = 36.;
/// Haiku first: the panel is a quick note-taker and helper, and Haiku is fast and light on usage.
const MODELS: &[(&str, &str)] = &[("haiku", "Haiku"), ("sonnet", "Sonnet"), ("opus", "Opus")];
/// The MCP server, compiled in and written next to the panel's scratch folder on first use.
const MCP_JS: &str = include_str!("../app/up-mcp.mjs");
/// The bot's moderation tools (each one waits for Allow in this panel); dropped when moderation is off.
const MOD_TOOLS: &[&str] = &["timeout_member", "kick_member", "ban_member", "unban_user", "delete_message", "purge_messages", "set_role", "set_nickname"];

fn panel_bg() -> Hsla {
  rgb(0x0e0e10).into()
}
fn field_bg() -> Hsla {
  rgb(0x1a1a1e).into()
}
fn soft_bg() -> Hsla {
  rgba(0x97979f14).into()
}
fn spark() -> Hsla {
  rgb(t::PINK).into()
}

// edges a drag moves (none = the whole window)
const L: u8 = 1;
const T: u8 = 2;
const R: u8 = 4;
const B: u8 = 8;

#[derive(Clone, Copy, PartialEq)]
enum Step {
  Run,
  Ok,
  Bad,
  Denied,
}

#[derive(Clone, Copy, PartialEq)]
enum Approval {
  Waiting,
  Allowed,
  Denied,
  Gone,
}

enum Item {
  Me(SharedString),
  Ai { text: String, blocks: Vec<Block> },
  /// One step, or the same tool several times in a row stacked into one line.
  Tool { tool: String, labs: Vec<String>, lab: String, n: usize, left: usize, step: Step, err: Option<SharedString> },
  Err(SharedString),
  Approve { id: String, text: SharedString, state: Approval },
}

/// What the CLI runner sends back.
enum Ev {
  Line(String),
  Stderr(String),
  Done(Option<i32>),
  Fail(String),
}

struct Drag {
  edges: u8,
  at: Point<Pixels>,
  rect: (f32, f32, f32, f32),
}

/// The floating window: place, size and the move / resize drag. Only this redraws while the
/// window moves; the conversation inside is its own view, drawn again from last frame.
pub struct AiPanel {
  chat: Entity<AiChat>,
  // window: x None = against the right edge
  x: Option<f32>,
  y: f32,
  w: f32,
  h: f32,
  vp: (f32, f32),
  drag: Option<Drag>,
}

/// The conversation: header, log and composer.
struct AiChat {
  frame: WeakEntity<AiPanel>,
  store: Entity<Store>,
  input: Entity<TextareaState>,
  scroll: ScrollHandle,
  items: Vec<Item>,
  /// tool_use id → its chip in `items`
  chips: HashMap<String, usize>,
  /// the reply being streamed into, if any
  cur: Option<usize>,
  /// any text streamed this turn (else the final `result` is shown)
  wrote: bool,
  got_result: bool,
  busy: bool,
  status: Option<SharedString>,
  /// bumped per run and on New chat; events from an older run are dropped
  run_id: u64,
  child: Option<Arc<Mutex<Option<Child>>>>,
  session: String,
  model: String,
  moderate: bool,
  menu: bool,
  was_open: bool,
  _subs: Vec<Subscription>,
}

impl AiPanel {
  pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let frame = cx.entity().downgrade();
    let chat = cx.new(|cx| AiChat::new(frame, store, window, cx));
    let win = crate::prefs::get_json("ai_win").unwrap_or(Value::Null);
    let f = |k: &str| win.get(k).and_then(|v| v.as_f64()).map(|v| v as f32);
    if std::env::var("UP_AI_TEST").is_ok() {
      let me = cx.entity();
      window.defer(cx, move |window, cx| drag_bench(me, window, cx));
    }
    AiPanel { chat, x: f("x"), y: f("y").unwrap_or(80.), w: f("w").unwrap_or(400.).max(MIN_W), h: f("h").unwrap_or(560.).max(MIN_H), vp: (1400., 900.), drag: None }
  }
}

impl AiChat {
  fn new(frame: WeakEntity<AiPanel>, store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 8).submit_on_enter(true).placeholder("Ask up's ai, or say \"todo: …\", \"bug: …\""));
    let mut subs = vec![];
    subs.push(cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| match ev {
      InputEvent::PressEnter { shift: false, .. } => this.send(window, cx),
      InputEvent::Change => cx.notify(),
      _ => {}
    }));
    subs.push(cx.subscribe_in(&store, window, |this, store, ev, window, cx| match ev {
      StoreEvent::Ai(v) => this.on_ws(v.clone(), cx),
      StoreEvent::Overlay => {
        let open = store.read(cx).ai_open;
        if open && !this.was_open {
          this.input.update(cx, |i, cx| i.focus(window, cx));
          this.scroll.scroll_to_bottom();
        }
        this.was_open = open;
      }
      _ => {}
    }));
    input.update(cx, |i, cx| i.focus(window, cx));
    let scroll = ScrollHandle::new();
    scroll.scroll_to_bottom();
    AiChat {
      frame,
      store,
      input,
      scroll,
      items: vec![],
      chips: HashMap::new(),
      cur: None,
      wrote: false,
      got_result: false,
      busy: false,
      status: None,
      run_id: 0,
      child: None,
      session: crate::prefs::get_json("ai_session").and_then(|v| v.as_str().map(String::from)).unwrap_or_default(),
      model: crate::prefs::get_json("ai_model").and_then(|v| v.as_str().map(String::from)).filter(|m| !m.is_empty()).unwrap_or_else(|| "haiku".into()),
      moderate: crate::prefs::get_bool("ai_moderate").unwrap_or(true),
      menu: false,
      was_open: true,
      _subs: subs,
    }
  }

  // ---- talking to Claude Code ---------------------------------------------------------

  fn context(&self, cx: &Context<Self>) -> String {
    let s = self.store.read(cx);
    let c = s.cid.and_then(|c| s.channel(c));
    let g = if s.gid == DMS { None } else { s.guild(s.gid) };
    let here = match c {
      Some(c) if c.kind == Kind::Dm => format!("a DM with {} (channel id {})", c.name, c.id),
      Some(c) => format!("#{} (channel id {})", c.name, c.id),
      None => "nothing".into(),
    };
    let server = g.map(|g| format!(" in the server \"{}\" (server id {})", g.name, g.id)).unwrap_or_default();
    let moderation = if self.moderate {
      "Moderation tools (timeout, kick, ban, unban, delete, purge, roles, nicknames) each show the owner an Allow/Deny card and only run if they click Allow; use them only when asked, and if one is denied, don't retry."
    } else {
      "Moderation tools (timeout, kick, ban, unban, delete, purge, roles, nicknames) are switched off in this panel; if asked to moderate, say they need to turn on \"Let Claude moderate\" first."
    };
    let now = chrono::Local::now().format("%d/%m/%Y, %H:%M:%S");
    format!(
      "You are up's ai, the assistant panel inside up's ai: a Discord client that lets the owner of the bot \"{name}\" (user id {id}) use Discord as that bot. Use the up tools to read and act on Discord; everything you send goes out as the bot, publicly. Keep replies short and plain.\nYou are also their note-taker: when they say something to remember (\"todo: …\", a bug, a fix, an idea, a note), file it with notes_add (one call per item) and say its id in one line; \"done T4\" / \"fixed B3\" means notes_done (a fix that names a bug: notes_add kind fix with closes). \"B3 is back\" means notes_reopen, and notes_edit rewords one. For \"what's on my todo?\" or \"open bugs?\" use notes_list; to find one by its words, notes_search. These are the same notes the Discord note-taker keeps.\nOnly post, reply, react or DM when they ask you to; for questions, just answer. After you act, say what you did in one line. {moderation}\nThey are currently looking at {here}{server}. \"Here\" or \"this channel\" means that one. Time now: {now}.",
      name = s.me_name,
      id = s.me,
    )
  }

  fn args(&self, prompt: String, context: String) -> Vec<String> {
    let mcp_path = std::env::var("UP_MCP").unwrap_or_else(|_| mcp_script().to_string_lossy().into_owned());
    let mcp = json!({ "mcpServers": { "up": { "command": "node", "args": [mcp_path], "env": { "UP_MCP_MOD": if self.moderate { "1" } else { "0" } } } } }).to_string();
    let mut a: Vec<String> = vec![
      "-p".into(),
      prompt,
      "--output-format".into(),
      "stream-json".into(),
      "--verbose".into(),
      "--include-partial-messages".into(),
      "--mcp-config".into(),
      mcp,
      "--strict-mcp-config".into(),
      "--setting-sources".into(),
      "project".into(),
      "--allowedTools".into(),
      "mcp__up".into(),
      "WebSearch".into(),
      "WebFetch".into(),
      "--disallowedTools".into(),
    ];
    for x in ["Bash", "Edit", "Write", "Read", "Glob", "Grep", "NotebookEdit", "Task", "TodoWrite"] {
      a.push(x.into());
    }
    if !self.moderate {
      a.extend(MOD_TOOLS.iter().map(|x| format!("mcp__up__{x}")));
    }
    a.push("--append-system-prompt".into());
    a.push(context);
    if !self.session.is_empty() {
      a.push("--resume".into());
      a.push(self.session.clone());
    }
    if !self.model.is_empty() {
      a.push("--model".into());
      a.push(self.model.clone());
    }
    a
  }

  fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let q = self.input.read(cx).value().trim().to_string();
    if q.is_empty() || self.busy {
      return;
    }
    self.input.update(cx, |i, cx| i.clean(window, cx));
    self.items.push(Item::Me(q.clone().into()));
    let args = self.args(q, self.context(cx));
    self.busy = true;
    self.cur = None;
    self.wrote = false;
    self.got_result = false;
    self.menu = false;
    self.status = Some("Thinking…".into());
    self.run_id += 1;
    let run_id = self.run_id;
    let (mut rx, child) = run_claude(args);
    self.child = Some(child);
    self.scroll.scroll_to_bottom();
    cx.notify();
    cx.spawn(async move |this, cx| {
      while let Some(ev) = rx.recv().await {
        if this.update(cx, |this, cx| this.on_ev(run_id, ev, cx)).is_err() {
          break;
        }
      }
    })
    .detach();
  }

  fn stop(&mut self) {
    if let Some(c) = &self.child {
      if let Some(ch) = c.lock().unwrap().as_mut() {
        let _ = ch.kill();
      }
    }
  }

  fn new_chat(&mut self, cx: &mut Context<Self>) {
    if self.busy {
      self.stop();
      self.finish();
    }
    self.run_id += 1;
    self.session.clear();
    crate::prefs::set_json("ai_session", Value::String(String::new()));
    self.items.clear();
    self.chips.clear();
    cx.notify();
  }

  fn finish(&mut self) {
    self.busy = false;
    self.cur = None;
    self.status = None;
    self.child = None;
  }

  fn set_session(&mut self, s: &str) {
    if !s.is_empty() && s != self.session {
      self.session = s.to_string();
      crate::prefs::set_json("ai_session", Value::String(self.session.clone()));
    }
  }

  /// Near the bottom before a change: stay pinned to it after.
  fn follow(&self) {
    let (off, max) = (self.scroll.offset().y, self.scroll.max_offset().y);
    if f32::from(max + off) < 60. {
      self.scroll.scroll_to_bottom();
    }
  }

  fn on_ev(&mut self, run_id: u64, ev: Ev, cx: &mut Context<Self>) {
    if run_id != self.run_id {
      return;
    }
    self.follow();
    match ev {
      Ev::Fail(e) => {
        self.items.push(Item::Err(e.into()));
        self.finish();
      }
      Ev::Stderr(e) => {
        let l = e.to_lowercase();
        if l.contains("not logged in") || l.contains("login") || l.contains("auth") {
          self.items.push(Item::Err("Claude Code isn't logged in on this machine. Run claude in a terminal once and log in.".into()));
        }
      }
      Ev::Done(code) => {
        if let Some(c) = code.filter(|c| *c != 0) {
          if !self.got_result {
            self.items.push(Item::Err(format!("Claude Code stopped early (exit {c}).").into()));
          }
        }
        self.finish();
      }
      Ev::Line(l) => {
        let Ok(d) = serde_json::from_str::<Value>(&l) else { return };
        self.on_line(d, cx);
      }
    }
    cx.notify();
  }

  fn on_line(&mut self, d: Value, cx: &mut Context<Self>) {
    match d["type"].as_str().unwrap_or("") {
      "system" => {
        if let Some(s) = d["session_id"].as_str() {
          self.set_session(s);
        }
      }
      "stream_event" => {
        let e = &d["event"];
        if e["type"] == "content_block_delta" && e["delta"]["type"] == "text_delta" {
          let Some(piece) = e["delta"]["text"].as_str() else { return };
          let ix = match self.cur {
            Some(ix) => ix,
            None => {
              self.items.push(Item::Ai { text: String::new(), blocks: vec![] });
              self.cur = Some(self.items.len() - 1);
              self.items.len() - 1
            }
          };
          if let Some(Item::Ai { text, blocks }) = self.items.get_mut(ix) {
            text.push_str(piece);
            *blocks = crate::md::parse(text, &self.store.read(cx).names);
          }
          self.wrote = true;
          self.status = Some("Writing…".into());
        }
      }
      "assistant" => {
        let Some(content) = d["message"]["content"].as_array() else { return };
        for b in content {
          if b["type"] != "tool_use" {
            continue;
          }
          let name = b["name"].as_str().unwrap_or("").trim_start_matches("mcp__up__").to_string();
          if name.starts_with("ToolSearch") || name.starts_with("ListMcpResources") || name.starts_with("ReadMcpResource") {
            continue;
          }
          let lab = self.tool_label(&name, &b["input"], cx);
          let id = b["id"].as_str().unwrap_or("").to_string();
          // the same step again right after itself stacks into one line with a count
          let last = self.items.len().checked_sub(1);
          match last.and_then(|i| self.items.get_mut(i)) {
            Some(Item::Tool { tool, labs, lab: shown, n, left, step, .. }) if *tool == name && matches!(step, Step::Run | Step::Ok) => {
              *n += 1;
              *left += 1;
              *step = Step::Run;
              if !labs.contains(&lab) {
                labs.push(lab.clone());
              }
              let verb = lab.split(' ').next().unwrap_or("").to_string();
              let same = labs.iter().all(|l| l.split(' ').next() == Some(verb.as_str()));
              *shown = if labs.len() == 1 {
                lab
              } else if same {
                format!("{verb} {}", labs.iter().map(|l| l.split_once(' ').map(|x| x.1).unwrap_or("")).collect::<Vec<_>>().join(", "))
              } else {
                labs.join(", ")
              };
              self.chips.insert(id, last.unwrap());
            }
            _ => {
              self.items.push(Item::Tool { tool: name, labs: vec![lab.clone()], lab, n: 1, left: 1, step: Step::Run, err: None });
              self.chips.insert(id, self.items.len() - 1);
            }
          }
          self.cur = None;
          self.status = Some("Working…".into());
        }
      }
      "user" => {
        // tool results: settle each step's chip
        let Some(content) = d["message"]["content"].as_array() else { return };
        for b in content {
          if b["type"] != "tool_result" {
            continue;
          }
          let Some(ix) = b["tool_use_id"].as_str().and_then(|id| self.chips.remove(id)) else { continue };
          let txt = match &b["content"] {
            Value::Array(a) => a.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join(" "),
            Value::String(s) => s.clone(),
            _ => String::new(),
          };
          let denied = txt.contains("did not approve");
          let bad = b["is_error"].as_bool().unwrap_or(false) || txt.starts_with("Error:") || denied;
          if let Some(Item::Tool { left, step, err, .. }) = self.items.get_mut(ix) {
            *left = left.saturating_sub(1);
            // a failure in the stack stays shown
            if matches!(step, Step::Bad | Step::Denied) || (*left > 0 && !bad) {
              continue;
            }
            *step = if !bad {
              Step::Ok
            } else if denied {
              Step::Denied
            } else {
              *err = Some(txt.trim_start_matches("Error:").trim().chars().take(400).collect::<String>().into());
              Step::Bad
            };
          }
        }
      }
      "result" => {
        self.got_result = true;
        let res = d["result"].as_str().unwrap_or("");
        if d["is_error"].as_bool().unwrap_or(false) && !res.is_empty() {
          self.items.push(Item::Err(res.to_string().into()));
        } else if self.cur.is_none() && !res.is_empty() && !self.wrote {
          let blocks = crate::md::parse(res, &self.store.read(cx).names);
          self.items.push(Item::Ai { text: res.to_string(), blocks });
        }
        if let Some(s) = d["session_id"].as_str() {
          self.set_session(s);
        }
      }
      _ => {}
    }
  }

  fn tool_label(&self, name: &str, a: &Value, cx: &Context<Self>) -> String {
    let s = self.store.read(cx);
    let arg = |k: &str| match &a[k] {
      Value::String(x) => x.clone(),
      Value::Null => String::new(),
      v => v.to_string(),
    };
    let chan = |k: &str| {
      arg(k).parse::<u64>().ok().and_then(|id| s.channel(id)).map(|c| if c.kind == Kind::Dm { format!("@{}", c.name) } else { format!("#{}", c.name) }).unwrap_or_else(|| "a channel".into())
    };
    let who = |k: &str| s.names.0.read().ok().and_then(|n| n.users.get(&arg(k)).cloned()).unwrap_or_else(|| "someone".into());
    match name {
      "list_servers" => "Looking at the servers".into(),
      "read_messages" => format!("Reading {}", chan("channel_id")),
      "search_messages" => format!("Searching for “{}”", arg("query")),
      "find_members" if !arg("query").is_empty() => format!("Looking up “{}”", arg("query")),
      "find_members" => "Listing members".into(),
      "user_profile" => format!("Opening {}'s profile", who("user_id")),
      "send_message" => format!("Sending a message in {}", chan("channel_id")),
      "react" => format!("Reacting {}", arg("emoji")),
      "edit_own_message" => "Editing a message".into(),
      "open_dm" => format!("Opening a DM with {}", who("user_id")),
      "timeout_member" if a["minutes"].as_u64().unwrap_or(0) > 0 => format!("Timing out {} for {} min", who("user_id"), arg("minutes")),
      "timeout_member" => format!("Removing {}'s timeout", who("user_id")),
      "kick_member" => format!("Kicking {}", who("user_id")),
      "ban_member" => format!("Banning {}", who("user_id")),
      "unban_user" => "Unbanning someone".into(),
      "delete_message" => "Deleting a message".into(),
      "purge_messages" => format!("Deleting {} messages", arg("count")),
      "set_role" if a["add"].as_bool().unwrap_or(false) => format!("Giving a role to {}", who("user_id")),
      "set_role" => format!("Removing a role from {}", who("user_id")),
      "set_nickname" => format!("Renaming {}", who("user_id")),
      "notes_list" => "Reading your notes".into(),
      "notes_search" => format!("Looking for “{}” in your notes", arg("query")),
      "notes_add" => format!("Writing down a {}", arg("kind")),
      "notes_done" => format!("Marking {} done", arg("id")),
      "notes_reopen" => format!("Opening {} again", arg("id")),
      "notes_edit" => format!("Changing {}", arg("id")),
      "WebSearch" => format!("Searching the web for “{}”", arg("query")),
      "WebFetch" => format!("Reading {}", a["url"].as_str().unwrap_or("a web page")),
      _ => name.replace('_', " "),
    }
  }

  /// V1's approval requests (`approve`) and withdrawals (`approveGone`).
  fn on_ws(&mut self, d: Value, cx: &mut Context<Self>) {
    let id = match &d["id"] {
      Value::String(s) => s.clone(),
      Value::Null => return,
      v => v.to_string(),
    };
    match d["t"].as_str().unwrap_or("") {
      "approve" => {
        if !self.store.read(cx).ai_open {
          self.store.update(cx, |s, cx| s.toggle_ai(cx));
        }
        let text = d["text"].as_str().unwrap_or("do something").to_string();
        self.items.push(Item::Approve { id, text: text.into(), state: Approval::Waiting });
        self.scroll.scroll_to_bottom();
      }
      "approveGone" => {
        for it in &mut self.items {
          if let Item::Approve { id: i, state, .. } = it {
            if *i == id && *state == Approval::Waiting {
              *state = Approval::Gone;
            }
          }
        }
      }
      _ => return,
    }
    cx.notify();
  }

  fn answer(&mut self, ix: usize, ok: bool, cx: &mut Context<Self>) {
    let Some(Item::Approve { id, state, .. }) = self.items.get_mut(ix) else { return };
    if *state != Approval::Waiting {
      return;
    }
    *state = if ok { Approval::Allowed } else { Approval::Denied };
    let f = self.store.read(cx).api.send(reqwest::Method::POST, format!("/approve/{id}"), Some(json!({ "ok": ok })));
    crate::api::rt().spawn(async move {
      let _ = f.await;
    });
    cx.notify();
  }

  // ---- drawing ----------------------------------------------------------------------

  fn item_el(&self, ix: usize, it: &Item, cx: &mut Context<Self>) -> AnyElement {
    match it {
      Item::Me(q) => div()
        .flex()
        .justify_end()
        .child(
          div()
            .max_w(relative(0.85))
            .px(px(12.))
            .py(px(8.))
            .rounded_tl(px(12.))
            .rounded_tr(px(12.))
            .rounded_bl(px(12.))
            .rounded_br(px(4.))
            .bg(t::accent())
            .text_color(t::white())
            .child(q.clone()),
        )
        .into_any_element(),
      Item::Ai { text, blocks } => {
        let (store, copy) = (self.store.clone(), text.clone());
        div()
          .id(("aimsg", ix))
          .flex()
          .flex_col()
          .gap(px(4.))
          .text_color(t::text())
          .on_mouse_down(MouseButton::Right, move |ev: &MouseDownEvent, _, cx| {
            let items = vec![MenuItem::copy("Copy Text", copy.clone())];
            store.update(cx, |s, cx| s.open_menu(ev.position, items, cx));
          })
          .children(blocks.iter().enumerate().map(|(bi, b)| block_el(b, ix * 4096 + bi * 32)))
          .into_any_element()
      }
      Item::Tool { lab, n, step, err, .. } => {
        let cnt = if *n > 1 { format!(" ×{n}") } else { String::new() };
        let label = match step {
          Step::Run => format!("{lab}{cnt}…"),
          Step::Ok => format!("{lab}{cnt} ✓"),
          Step::Bad => format!("{lab}{cnt} — failed"),
          Step::Denied => format!("{lab}{cnt} — not done (denied)"),
        };
        let (ic, fg) = match step {
          Step::Run => (spark(), t::strong()),
          Step::Ok => (t::good(), t::strong()),
          Step::Bad | Step::Denied => (t::bad(), t::bad()),
        };
        div()
          .id(("aitool", ix))
          .flex()
          .items_start()
          .gap(px(6.))
          .text_size(px(13.))
          .line_height(px(18.))
          .font_weight(FontWeight::SEMIBOLD)
          .text_color(fg)
          .child(div().h(px(18.)).flex().items_center().child(icon("spark", 14.).text_color(ic)))
          .child(div().flex_1().min_w_0().child(label))
          .when_some(err.clone(), |d, e| d.tooltip(tip_owned(e)))
          .into_any_element()
      }
      Item::Err(e) => div().text_size(px(14.)).line_height(px(18.)).text_color(t::bad()).child(e.clone()).into_any_element(),
      Item::Approve { text, state, .. } => {
        let lead = "Claude wants to: ";
        let line = SharedString::from(format!("{lead}{text}"));
        let n = line.len();
        let q = div()
          .flex()
          .items_start()
          .gap(px(8.))
          .child(div().h(px(18.)).flex().items_center().child(icon("hammer", 18.).text_color(t::bad())))
          .child(div().flex_1().min_w_0().text_size(px(14.)).line_height(px(18.)).child(StyledText::new(line).with_highlights([(
            lead.len()..n,
            HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), color: Some(t::strong()), ..Default::default() },
          )])));
        let foot = match state {
          Approval::Waiting => {
            let btn = |id: &'static str| div().id((id, ix)).h(px(32.)).px(px(16.)).flex().items_center().justify_center().rounded(px(8.)).cursor_pointer().text_size(px(14.)).font_weight(FontWeight::MEDIUM);
            div()
              .flex()
              .gap(px(8.))
              .child(btn("aiallow").bg(t::bad()).hover(|s| s.bg(rgb(0xa12d32))).text_color(t::white()).on_click(cx.listener(move |this, _, _, cx| this.answer(ix, true, cx))).child("Allow"))
              .child(btn("aideny").bg(t::raise()).hover(|s| s.bg(t::active())).text_color(t::strong()).on_click(cx.listener(move |this, _, _, cx| this.answer(ix, false, cx))).child("Deny"))
          }
          s => {
            let (txt, c) = match s {
              Approval::Allowed => ("Allowed", t::good()),
              Approval::Denied => ("Denied", t::bad()),
              _ => ("Timed out, not done", t::subtle()),
            };
            div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(c).child(txt)
          }
        };
        let waiting = *state == Approval::Waiting;
        div()
          .flex()
          .flex_col()
          .gap(px(10.))
          .p(px(12.))
          .rounded(px(8.))
          .bg(if waiting { rgba(0xf23f431a).into() } else { soft_bg() })
          .text_color(t::text())
          .child(q)
          .child(foot)
          .into_any_element()
      }
    }
  }

  fn settings_el(&self, cx: &mut Context<Self>) -> AnyElement {
    let row = |id: &'static str, i: usize| div().id((id, i)).h(px(32.)).px(px(8.)).flex().items_center().gap(px(8.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(t::hover()));
    let mut m = div()
      .id("aimenu")
      .absolute()
      .top(px(42.))
      .right(px(8.))
      .w(px(220.))
      .p(px(6.))
      .flex()
      .flex_col()
      .rounded(px(8.))
      .bg(t::menu())
      .shadow_lg()
      .text_size(px(14.))
      .line_height(px(18.))
      .font_weight(FontWeight::MEDIUM)
      .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
      .child(div().px(px(8.)).pt(px(4.)).pb(px(6.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(t::subtle()).child("Model"));
    for (i, (id, label)) in MODELS.iter().enumerate() {
      let on = self.model == *id;
      m = m.child(
        row("aimodel", i)
          .text_color(if on { t::strong() } else { t::text() })
          .on_click(cx.listener(move |this, _, _, cx| {
            this.model = id.to_string();
            crate::prefs::set_json("ai_model", Value::String(this.model.clone()));
            this.menu = false;
            cx.notify();
          }))
          .child(div().flex_1().child(*label))
          .when(on, |d| d.child(div().size(px(8.)).rounded_full().bg(t::accent()))),
      );
    }
    let on = self.moderate;
    m.child(div().my(px(4.)).mx(px(8.)).h(px(1.)).bg(t::line()))
      .child(
        row("aimod", 0)
          .text_color(t::text())
          .on_click(cx.listener(|this, _, _, cx| {
            this.moderate = !this.moderate;
            crate::prefs::set_json("ai_moderate", Value::Bool(this.moderate));
            cx.notify();
          }))
          .child(div().flex_1().child("Let Claude moderate"))
          .child(
            div()
              .w(px(32.))
              .h(px(18.))
              .p(px(2.))
              .rounded_full()
              .flex()
              .when(on, |d| d.justify_end())
              .bg(if on { t::accent() } else { rgb(0x4e5058).into() })
              .child(div().size(px(14.)).rounded_full().bg(t::white())),
          ),
      )
      .into_any_element()
  }
}

impl AiPanel {
  // ---- window placement -------------------------------------------------------------

  fn rect(&self) -> (f32, f32, f32, f32) {
    let (vw, vh) = self.vp;
    let w = self.w.min(vw - 16.).max(MIN_W.min(vw - 16.));
    let h = self.h.min(vh - TOP - 8.).max(MIN_H.min(vh - TOP - 8.));
    let x = match self.x {
      None => vw - w - 24.,
      Some(x) => x.min(vw - w - 8.).max(8.),
    };
    let y = self.y.min(vh - h - 8.).max(TOP);
    (x, y, w, h)
  }

  fn start_drag(&mut self, edges: u8, at: Point<Pixels>, cx: &mut Context<Self>) {
    self.drag = Some(Drag { edges, at, rect: self.rect() });
    cx.notify();
  }

  fn drag_to(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
    let Some(d) = &self.drag else { return };
    let (dx, dy) = (f32::from(p.x - d.at.x), f32::from(p.y - d.at.y));
    let (x0, y0, w0, h0) = d.rect;
    let (vw, vh) = self.vp;
    let (mut x, mut y, mut w, mut h) = d.rect;
    if d.edges == 0 {
      x = (x0 + dx).clamp(8., (vw - w0 - 8.).max(8.));
      y = (y0 + dy).clamp(TOP, (vh - h0 - 8.).max(TOP));
    } else {
      if d.edges & R != 0 {
        w = (w0 + dx).clamp(MIN_W, vw - 8. - x0);
      }
      if d.edges & L != 0 {
        let nw = (w0 - dx).clamp(MIN_W, x0 + w0 - 8.);
        x = x0 + w0 - nw;
        w = nw;
      }
      if d.edges & B != 0 {
        h = (h0 + dy).clamp(MIN_H, vh - 8. - y0);
      }
      if d.edges & T != 0 {
        let nh = (h0 - dy).clamp(MIN_H, y0 + h0 - TOP);
        y = y0 + h0 - nh;
        h = nh;
      }
    }
    (self.x, self.y, self.w, self.h) = (Some(x), y, w.max(MIN_W), h.max(MIN_H));
    cx.notify();
  }

  fn end_drag(&mut self, cx: &mut Context<Self>) {
    if self.drag.take().is_some() {
      crate::prefs::set_json("ai_win", json!({ "x": self.x, "y": self.y, "w": self.w, "h": self.h }));
      cx.notify();
    }
  }

}

/// One markdown block of a reply: paragraphs, headings, bullets, code blocks, quotes.
fn block_el(b: &Block, id: usize) -> AnyElement {
  let line = crate::chat::line_el;
  match b {
    Block::Text(l) => div().w_full().child(line(l, id, t::text(), FontWeight::NORMAL)).into_any_element(),
    Block::Heading(lvl, l) => {
      let s = match lvl {
        1 => 20.,
        2 => 18.,
        _ => 16.,
      };
      div().w_full().mt(px(4.)).text_size(px(s)).line_height(px(s * 1.3)).font_weight(FontWeight::BOLD).child(line(l, id, t::strong(), FontWeight::BOLD)).into_any_element()
    }
    Block::Subtext(l) => div().w_full().text_size(px(13.)).line_height(px(17.)).child(line(l, id, t::subtle(), FontWeight::NORMAL)).into_any_element(),
    Block::Bullet(l) => div().w_full().flex().gap(px(8.)).pl(px(4.)).child("•").child(div().flex_1().min_w_0().child(line(l, id, t::text(), FontWeight::NORMAL))).into_any_element(),
    Block::Code(c) => div()
      .w_full()
      .p(px(8.))
      .rounded(px(4.))
      .bg(t::code_bg())
      .text_color(t::strong())
      .font_family(crate::theme::MONO)
      .text_size(px(13.))
      .line_height(px(18.))
      .child(c.clone())
      .into_any_element(),
    Block::Quote(inner) => div()
      .w_full()
      .flex()
      .gap(px(10.))
      .child(div().w(px(4.)).flex_none().rounded(px(2.)).bg(t::spine()))
      .child(div().flex_1().min_w_0().flex().flex_col().gap(px(4.)).children(inner.iter().enumerate().map(|(i, b)| block_el(b, id + 1 + i))))
      .into_any_element(),
  }
}

/// Run the CLI on the network runtime's blocking pool; stdout lines come back on the channel.
fn run_claude(args: Vec<String>) -> (mpsc::UnboundedReceiver<Ev>, Arc<Mutex<Option<Child>>>) {
  let (tx, rx) = mpsc::unbounded_channel();
  let slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
  let slot2 = slot.clone();
  crate::api::rt().spawn_blocking(move || {
    let dir = crate::paths::cache().join("claude");
    let _ = std::fs::create_dir_all(&dir);
    let local = crate::paths::home().join(".local").join("bin").join(if cfg!(windows) { "claude.exe" } else { "claude" });
    let bin = if local.exists() { local } else { PathBuf::from("claude") };
    let mut cmd = Command::new(bin);
    cmd.args(&args).current_dir(&dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
      use std::os::windows::process::CommandExt;
      cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up over the app
    }
    let mut child = match cmd.spawn() {
      Ok(c) => c,
      Err(e) => {
        let _ = tx.send(Ev::Fail(format!("Could not start Claude Code: {e}")));
        return;
      }
    };
    let (out, err) = (child.stdout.take(), child.stderr.take());
    *slot2.lock().unwrap() = Some(child);
    // stderr on its own thread so neither pipe fills up; kept short
    let (etx, erx) = std::sync::mpsc::channel();
    if let Some(err) = err {
      std::thread::spawn(move || {
        let mut s = String::new();
        for l in BufReader::new(err).lines().map_while(Result::ok) {
          if s.len() < 2000 {
            s.push_str(&l);
            s.push('\n');
          }
        }
        let _ = etx.send(s);
      });
    }
    if let Some(out) = out {
      for l in BufReader::new(out).lines() {
        let Ok(l) = l else { break };
        if tx.send(Ev::Line(l)).is_err() {
          // the panel is gone
          if let Some(c) = slot2.lock().unwrap().as_mut() {
            let _ = c.kill();
          }
          break;
        }
      }
    }
    let status = slot2.lock().unwrap().take().and_then(|mut c| c.wait().ok());
    if let Ok(e) = erx.recv_timeout(Duration::from_secs(2)) {
      if !e.trim().is_empty() {
        let _ = tx.send(Ev::Stderr(e));
      }
    }
    let _ = tx.send(Ev::Done(status.and_then(|s| s.code())));
  });
  (rx, slot)
}

impl Drop for AiChat {
  fn drop(&mut self) {
    self.stop();
  }
}

impl AiChat {
  /// Starts moving / resizing the window around this view.
  fn start_drag(&mut self, edges: u8, at: Point<Pixels>, cx: &mut Context<Self>) {
    cx.stop_propagation();
    if self.menu {
      self.menu = false;
      cx.notify();
    }
    self.frame.update(cx, |f, cx| f.start_drag(edges, at, cx)).ok();
  }
}

impl Render for AiChat {
  fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let hbtn = |id: &'static str, name: &str, tipt: &'static str| {
      div()
        .id(id)
        .size(px(28.))
        .flex_none()
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(t::hover()))
        .tooltip(tip(tipt))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(name, 18.).text_color(t::subtle()))
    };
    let store = self.store.clone();
    let head = div()
      .id("aihead")
      .h(px(44.))
      .flex_none()
      .flex()
      .items_center()
      .gap(px(2.))
      .pl(px(14.))
      .pr(px(6.))
      .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _, cx| this.start_drag(0, ev.position, cx)))
      .child(icon("spark", 16.).text_color(spark()).mr(px(6.)))
      .child(div().text_size(px(16.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child("up's ai"))
      .child(div().flex_1().min_w_0().ml(px(8.)).truncate().text_size(px(13.)).text_color(t::text()).children(self.status.clone()))
      .child(hbtn("aiset", "gear", "Model and moderation").when(self.menu, |d| d.bg(t::active())).on_click(cx.listener(|this, _, _, cx| {
        this.menu = !this.menu;
        cx.notify();
      })))
      .child(hbtn("ainew", "plus", "New chat").on_click(cx.listener(|this, _, _, cx| this.new_chat(cx))))
      .child(hbtn("aiclose", "x", "Close").on_click(move |_, _, cx| store.update(cx, |s, cx| s.toggle_ai(cx))));

    let items: Vec<AnyElement> = (0..self.items.len()).map(|i| self.item_el(i, &self.items[i], cx)).collect();
    let log = div()
      .id("ailog")
      .flex_1()
      .min_h_0()
      .overflow_y_scroll()
      .track_scroll(&self.scroll)
      .child(div().flex().flex_col().gap(px(12.)).px(px(14.)).pt(px(4.)).pb(px(12.)).text_size(px(15.)).line_height(px(20.)).children(items));

    let has_text = !self.input.read(cx).value().trim().is_empty();
    let (send_icon, send_fg, send_tip) = if self.busy { ("discord/StopIcon", t::strong(), "Stop") } else { ("discord/SendMessageIcon", if has_text { t::accent() } else { t::muted() }, "Send") };
    let composer = div().flex_none().px(px(10.)).pb(px(10.)).child(
      div()
        .flex()
        .items_end()
        .gap(px(4.))
        .pl(px(12.))
        .pr(px(5.))
        .py(px(5.))
        .rounded(px(8.))
        .bg(field_bg())
        .child(div().flex_1().min_w_0().py(px(5.)).text_size(px(15.)).line_height(px(20.)).text_color(t::text()).child(Textarea::new(&self.input).appearance(false)))
        .child(
          div()
            .id("aisend")
            .size(px(30.))
            .flex_none()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(t::hover()))
            .tooltip(tip(send_tip))
            .on_click(cx.listener(|this, _, window, cx| {
              if this.busy {
                this.stop();
              } else {
                this.send(window, cx);
              }
            }))
            .child(icon(send_icon, 20.).text_color(send_fg)),
        ),
    );

    div()
      .id("aichat")
      .relative()
      .size_full()
      .flex()
      .flex_col()
      .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
        if this.menu {
          this.menu = false;
          cx.notify();
        }
      }))
      .child(head)
      .child(log)
      .child(composer)
      .when(self.menu, |d| d.child(self.settings_el(cx)))
  }
}

impl Render for AiPanel {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let vp = window.viewport_size();
    self.vp = (f32::from(vp.width), f32::from(vp.height));
    let (x, y, w, h) = self.rect();

    // resize grips on every edge and corner (inside the window, over the content)
    let grip = |id: &'static str, edges: u8, cur: CursorStyle| div().id(id).absolute().cursor(cur).on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
      cx.stop_propagation();
      this.chat.update(cx, |c, cx| if c.menu {
        c.menu = false;
        cx.notify();
      });
      this.start_drag(edges, ev.position, cx)
    }));
    let (e, c) = (px(5.), px(12.));
    let grips = [
      grip("airl", L, CursorStyle::ResizeLeftRight).left_0().top(c).bottom(c).w(e),
      grip("airr", R, CursorStyle::ResizeLeftRight).right_0().top(c).bottom(c).w(e),
      grip("airt", T, CursorStyle::ResizeUpDown).top_0().left(c).right(c).h(e),
      grip("airb", B, CursorStyle::ResizeUpDown).bottom_0().left(c).right(c).h(e),
      grip("airtl", T | L, CursorStyle::ResizeUpLeftDownRight).top_0().left_0().size(c),
      grip("airbr", B | R, CursorStyle::ResizeUpLeftDownRight).bottom_0().right_0().size(c),
      grip("airtr", T | R, CursorStyle::ResizeUpRightDownLeft).top_0().right_0().size(c),
      grip("airbl", B | L, CursorStyle::ResizeUpRightDownLeft).bottom_0().left_0().size(c),
    ];

    let panel = div()
      .id("aipanel")
      .absolute()
      .left(px(x))
      .top(px(y))
      .w(px(w))
      .h(px(h))
      .rounded(px(8.))
      .bg(panel_bg())
      .shadow_lg()
      .overflow_hidden()
      .occlude()
      .font(ui_font())
      .text_color(t::text())
      .child(self.chat.clone())
      .children(grips);

    // while moving / resizing, a layer over the whole window takes the mouse
    let cursor = match self.drag.as_ref().map(|d| d.edges) {
      Some(0) | None => CursorStyle::Arrow,
      Some(e) if e == L || e == R => CursorStyle::ResizeLeftRight,
      Some(e) if e == T || e == B => CursorStyle::ResizeUpDown,
      Some(e) if e == T | L || e == B | R => CursorStyle::ResizeUpLeftDownRight,
      Some(_) => CursorStyle::ResizeUpRightDownLeft,
    };
    div().absolute().inset_0().child(panel).when(self.drag.is_some(), |d| {
      d.child(
        div()
          .id("aidrag")
          .absolute()
          .inset_0()
          .occlude()
          .cursor(cursor)
          // X11 doesn't always report the held button on moves: the drag ends on release (or any click)
          .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.drag_to(ev.position, cx)))
          .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx)))
          .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.end_drag(cx))),
      )
    })
  }
}

// TEMP drag benchmark (removed before handing back)
fn fake_items(store: &Entity<Store>, cx: &App) -> Vec<Item> {
  let names = &store.read(cx).names;
  let mut v = vec![];
  for i in 0..40 {
    v.push(Item::Me(format!("question number {i}: what happened in the server today and who said what?").into()));
    let text = format!("## Summary {i}\n\nHere is a **long** reply with some `code` and a [link](https://example.com). It goes on for a while so the text wraps across several lines in the panel, like a real answer would.\n\n- first point about the channel\n- second point with more words in it\n- third point\n\n> a quote from someone in the chat\n\n```\nfn main() {{ println!(\"hi\"); }}\n```\n\nAnd a closing paragraph that is also quite long, to make the layout do real work on every frame.");
    let blocks = crate::md::parse(&text, names);
    v.push(Item::Ai { text, blocks });
    v.push(Item::Tool { tool: "read_messages".into(), labs: vec!["Reading #general".into()], lab: "Reading #general".into(), n: 1, left: 0, step: Step::Ok, err: None });
  }
  v
}

pub fn drag_bench(panel: Entity<AiPanel>, window: &mut Window, cx: &mut App) {
  let store = panel.read(cx).chat.read(cx).store.clone();
  let items = fake_items(&store, cx);
  panel.update(cx, |p, cx| p.chat.update(cx, |c, cx| { c.items = items; cx.notify(); }));
  if !store.read(cx).ai_open { store.update(cx, |s, cx| s.toggle_ai(cx)); }
  window.spawn(cx, async move |cx| {
    cx.background_executor().timer(Duration::from_secs(4)).await;
    for (label, edges) in [("move", 0u8), ("resize", R | B)] {
      let mut times = vec![];
      cx.update(|_, cx| panel.update(cx, |p, cx| { p.x = Some(200.); p.y = 80.; p.w = 400.; p.h = 560.; p.start_drag(edges, gpui::point(px(500.), px(300.)), cx) })).ok();
      for k in 0..120 {
        let t0 = std::time::Instant::now();
        let done = std::rc::Rc::new(std::cell::Cell::new(None::<Duration>));
        let d2 = done.clone();
        let off = (k % 60) as f32 * 3.;
        cx.update(|window, cx| {
          panel.update(cx, |p, cx| p.drag_to(gpui::point(px(500. + off), px(300. + off)), cx));
          window.on_next_frame(move |window, _| window.on_next_frame(move |_, _| d2.set(Some(t0.elapsed()))));
        }).ok();
        cx.background_executor().timer(Duration::from_millis(120)).await;
        if let Some(d) = done.get() { times.push(d.as_secs_f64() * 1000.); }
      }
      cx.update(|_, cx| panel.update(cx, |p, _| p.drag = None)).ok();
      times.sort_by(|a, b| a.partial_cmp(b).unwrap());
      let q = |p: f64| times.get(((times.len() as f64 - 1.) * p).round() as usize).copied().unwrap_or(0.);
      eprintln!("AIBENCH {label} n={} median={:.2}ms p90={:.2}ms max={:.2}ms", times.len(), q(0.5), q(0.9), q(1.0));
    }
    std::process::exit(0);
  }).detach();
}

/// Write the built-in MCP server to the cache folder (only when it changed) and return its path.
fn mcp_script() -> PathBuf {
  let path = crate::paths::cache().join("up-mcp.mjs");
  if std::fs::read_to_string(&path).ok().as_deref() != Some(MCP_JS) {
    let _ = std::fs::create_dir_all(crate::paths::cache());
    let _ = std::fs::write(&path, MCP_JS);
  }
  path
}
