//! Discord's emoji picker: search, category rail, Frequently Used, every server's custom emoji,
//! then the Unicode groups; a preview bar at the bottom. Rows are virtualised (uniform_list).

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui::{
  AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
  StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle, Window, div, img, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::{
  images::{Images, Shape},
  store::Store,
  theme as t,
  ui::icon,
};

const COLS: usize = 9;
const CELL: f32 = 48.;
const W: f32 = 498.;
const RAIL: f32 = 48.;

#[derive(Clone)]
struct Item {
  /// What gets sent: the character, or `name:id` for a custom emoji.
  key: String,
  /// `:name:`
  label: SharedString,
  /// Custom emoji image.
  url: Option<String>,
}

#[derive(Clone)]
enum Row {
  Head(SharedString),
  Cells(Vec<Item>),
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
  Gifs,
  Stickers,
  Emoji,
}

#[derive(Clone, serde::Deserialize)]
struct Gif {
  url: String,
  #[serde(default)]
  gif: Option<String>,
  #[serde(default)]
  src: String,
  #[serde(default)]
  w: f32,
  #[serde(default)]
  h: f32,
}

pub struct Picker {
  store: Entity<Store>,
  tab: Tab,
  /// GIF tab: trending categories (name, image) or a result list; and which tile is hovered (it animates).
  gif_cats: Vec<(String, String)>,
  gif_list: Option<Vec<Gif>>,
  gif_hover: Option<usize>,
  gif_seq: u64,
  search: Entity<InputState>,
  rows: Arc<Vec<Row>>,
  /// Section start rows for the rail: (row, icon emoji or guild icon url, title).
  sections: Vec<(usize, Option<String>, SharedString, Option<String>)>,
  hover: Option<Item>,
  scroll: UniformListScrollHandle,
  _subs: Vec<Subscription>,
}

const GROUPS: [(emojis::Group, &str, &str); 9] = [
  (emojis::Group::SmileysAndEmotion, "Smileys & Emotion", "😀"),
  (emojis::Group::PeopleAndBody, "People", "👋"),
  (emojis::Group::AnimalsAndNature, "Nature", "🐱"),
  (emojis::Group::FoodAndDrink, "Food", "🍔"),
  (emojis::Group::TravelAndPlaces, "Travel", "✈️"),
  (emojis::Group::Activities, "Activities", "⚽"),
  (emojis::Group::Objects, "Objects", "💡"),
  (emojis::Group::Symbols, "Symbols", "❤️"),
  (emojis::Group::Flags, "Flags", "🏳️"),
];

fn uni(e: &'static emojis::Emoji) -> Item {
  Item { key: e.as_str().to_string(), label: format!(":{}:", e.shortcode().unwrap_or(e.name())).into(), url: None }
}

impl Picker {
  pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find the perfect emoji"));
    search.update(cx, |i, cx| i.focus(window, cx));
    let mut subs = vec![];
    subs.push(cx.subscribe_in(&search, window, |this, _, ev: &InputEvent, _, cx| match ev {
      InputEvent::Change => {
        if this.tab == Tab::Gifs {
          this.gif_search(cx);
        } else {
          this.rebuild(cx);
        }
        cx.notify();
      }
      InputEvent::PressEnter { .. } => {
        // Enter picks the first match, like Discord
        let first = this.rows.iter().find_map(|r| if let Row::Cells(c) = r { c.first().cloned() } else { None });
        if let Some(it) = first {
          this.store.update(cx, |s, cx| s.picked_emoji(it.key, false, cx));
        }
      }
      _ => {}
    }));
    let react = matches!(store.read(cx).picker, Some((_, crate::store::PickFor::React(..))));
    let mut p = Picker { store, tab: Tab::Emoji, gif_cats: vec![], gif_list: None, gif_hover: None, gif_seq: 0, search, rows: Arc::new(vec![]), sections: vec![], hover: None, scroll: UniformListScrollHandle::new(), _subs: subs };
    let _ = react;
    p.rebuild(cx);
    match p.store.read(cx).picker_tab {
      0 => p.set_tab(Tab::Gifs, window, cx),
      1 => p.set_tab(Tab::Stickers, window, cx),
      _ => {}
    }
    p
  }

  fn set_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
    self.tab = tab;
    let ph = match tab {
      Tab::Gifs => "Search Klipy",
      Tab::Stickers => "Find stickers",
      Tab::Emoji => "Find the perfect emoji",
    };
    self.search.update(cx, |i, cx| {
      i.set_value("", window, cx);
      i.set_placeholder(ph, window, cx);
      i.focus(window, cx);
    });
    if tab == Tab::Gifs && self.gif_cats.is_empty() {
      self.gif_search(cx);
    }
    self.rebuild(cx);
    cx.notify();
  }

  /// Trending categories when the box is empty, else results (debounced 300 ms like V1 Client).
  fn gif_search(&mut self, cx: &mut Context<Self>) {
    let q = self.search.read(cx).value().trim().to_string();
    self.gif_seq += 1;
    let seq = self.gif_seq;
    let api = self.store.read(cx).api.clone();
    cx.spawn(async move |this, cx| {
      if !q.is_empty() {
        cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
        if this.update(cx, |t, _| t.gif_seq != seq).unwrap_or(true) {
          return;
        }
      }
      let path = if q.is_empty() { "/gifs/trending?provider=klipy".to_string() } else { format!("/gifs/search?provider=klipy&q={}", crate::chat::pct(&q)) };
      let r = api.get::<serde_json::Value>(path).await;
      this.update(cx, |t, cx| {
        if t.gif_seq != seq {
          return;
        }
        match r {
          Ok(v) if q.is_empty() => {
            t.gif_list = None;
            t.gif_cats = v["categories"].as_array().map(|a| a.iter().filter_map(|c| Some((c["name"].as_str()?.to_string(), c["src"].as_str()?.to_string()))).collect()).unwrap_or_default();
          }
          Ok(v) => t.gif_list = Some(serde_json::from_value(v["gifs"].clone()).unwrap_or_default()),
          Err(_) => t.gif_list = Some(vec![]),
        }
        cx.notify();
      })
      .ok();
    })
    .detach();
  }

  fn send_payload(&mut self, body: serde_json::Value, cx: &mut Context<Self>) {
    self.store.update(cx, |s, cx| {
      if let Some(cid) = s.cid {
        s.call(reqwest::Method::POST, format!("/channels/{cid}/messages"), Some(body), "", cx);
      }
      s.close_picker(cx);
    });
  }

  /// GIFs: categories (or results) as two columns of tiles; the hovered one animates.
  fn gifs_el(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let http = self.store.read(cx).http.clone();
    let colw = (W - 24. - 8.) / 2.;
    let mut cols: [Vec<gpui::AnyElement>; 2] = [vec![], vec![]];
    let mut hgt = [0f32, 0f32];
    match self.gif_list.clone() {
      None => {
        for (i, (name, src)) in self.gif_cats.clone().into_iter().enumerate() {
          let pic = Images::get_ex(cx, &http, &src, colw, 110., scale, true, false, viewer);
          let k = if hgt[0] <= hgt[1] { 0 } else { 1 };
          hgt[k] += 118.;
          let q = name.clone();
          let tile = div()
            .id(("gcat", i))
            .relative()
            .h(px(110.))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(t::section())
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
              let q = q.clone();
              this.search.update(cx, |i, cx| i.set_value(q, window, cx));
              this.gif_search(cx);
            }))
            .children(pic.map(|p| img(p).w(px(colw)).h(px(110.))))
            .child(div().absolute().inset_0().bg(gpui::rgba(0x00000080)).flex().items_center().justify_center().text_size(px(16.)).font_weight(FontWeight::BOLD).text_color(t::white()).child(name));
          cols[k].push(tile.into_any_element());
        }
      }
      Some(list) if list.is_empty() => return div().p(px(32.)).text_color(t::muted()).child("No GIFs found").into_any_element(),
      Some(list) => {
        for (i, g) in list.into_iter().take(40).enumerate() {
          let h = if g.w > 0. && g.h > 0. { colw * g.h / g.w } else { colw };
          let anim = self.gif_hover == Some(i);
          let src = g.gif.clone().unwrap_or(g.src.clone());
          let pic = Images::get_ex(cx, &http, &src, colw, h, scale, true, anim, viewer);
          let k = if hgt[0] <= hgt[1] { 0 } else { 1 };
          hgt[k] += h + 8.;
          let url = g.url.clone();
          let tile = div()
            .id(("gif", i))
            .w(px(colw))
            .h(px(h))
            .rounded(px(8.))
            .overflow_hidden()
            .bg(t::section())
            .cursor_pointer()
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
              this.gif_hover = if *on { Some(i) } else if this.gif_hover == Some(i) { None } else { this.gif_hover };
              cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.send_payload(serde_json::json!({ "content": url }), cx)))
            .children(pic.map(|p| img(p).w(px(colw)).h(px(h))));
          cols[k].push(tile.into_any_element());
        }
      }
    }
    let [a, b] = cols;
    let (a, b) = (div().flex_1().flex().flex_col().gap(px(8.)).children(a), div().flex_1().flex().flex_col().gap(px(8.)).children(b));
    div().id("gifs").flex_1().min_h_0().overflow_y_scroll().p(px(12.)).flex().gap(px(8.)).items_start().child(a).child(b).into_any_element()
  }

  /// Stickers from every server V1 is in, current one first.
  fn stickers_el(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let s = self.store.read(cx);
    let http = s.http.clone();
    let q = self.search.read(cx).value().trim().to_lowercase();
    let mut gs: Vec<_> = s.guilds.iter().filter(|g| !g.stickers.is_empty()).map(|g| (g.id == s.gid, g.name.clone(), g.stickers.clone())).collect();
    gs.sort_by_key(|g| !g.0);
    let mut col = div().id("stickers").flex_1().min_h_0().overflow_y_scroll().p(px(12.)).flex().flex_col().gap(px(8.));
    let mut n = 0usize;
    for (_, gname, st) in gs {
      let items: Vec<_> = st.iter().filter(|x| q.is_empty() || x.1.to_lowercase().contains(&q)).cloned().collect();
      if items.is_empty() {
        continue;
      }
      col = col.child(div().pt(px(4.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(t::subtle()).child(gname.to_string()));
      let mut grid = div().flex().flex_wrap().gap(px(8.));
      for (id, name, url) in items {
        n += 1;
        let pic = Images::get_ex(cx, &http, &url, 96., 96., scale, false, false, viewer);
        grid = grid.child(
          div()
            .id(("st", n))
            .size(px(104.))
            .p(px(4.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(t::hover()))
            .tooltip(crate::ui::tip_owned(name.clone()))
            .on_click(cx.listener(move |this, _, _, cx| this.send_payload(serde_json::json!({ "stickers": [id.to_string()] }), cx)))
            .children(pic.map(|p| img(p).size(px(96.)))),
        );
      }
      col = col.child(grid);
    }
    if n == 0 {
      col = col.child(div().p(px(32.)).text_color(t::muted()).child("No stickers"));
    }
    col.into_any_element()
  }

  fn rebuild(&mut self, cx: &mut Context<Self>) {
    let q = self.search.read(cx).value().trim().to_lowercase().trim_matches(':').to_string();
    let s = self.store.read(cx);
    let custom_url = |id: u64, anim: bool| format!("https://cdn.discordapp.com/emojis/{id}.{}?size=96", if anim { "gif" } else { "webp" });
    // current server first, then the rest
    let mut guilds: Vec<_> = s.guilds.iter().filter(|g| !g.emojis.is_empty()).collect();
    guilds.sort_by_key(|g| g.id != s.gid);
    let mut rows = vec![];
    let mut sections = vec![];
    let push = |rows: &mut Vec<Row>, items: Vec<Item>| {
      for c in items.chunks(COLS) {
        rows.push(Row::Cells(c.to_vec()));
      }
    };
    if !q.is_empty() {
      let mut hits: Vec<(u8, Item)> = vec![];
      for g in &guilds {
        for (id, name, anim) in g.emojis.iter() {
          let n = name.to_lowercase();
          if n.contains(&q) {
            hits.push((if n == q { 0 } else if n.starts_with(&q) { 1 } else { 2 }, Item { key: format!("{name}:{id}"), label: format!(":{name}:").into(), url: Some(custom_url(*id, *anim)) }));
          }
        }
      }
      for e in emojis::iter().filter(|e| e.skin_tone().is_none_or(|t| t == emojis::SkinTone::Default)) {
        let codes: Vec<&str> = e.shortcodes().collect();
        let rank = if codes.iter().any(|c| *c == q) {
          0
        } else if codes.iter().any(|c| c.starts_with(&q)) {
          1
        } else if codes.iter().any(|c| c.contains(&q)) || e.name().to_lowercase().contains(&q) {
          2
        } else {
          continue;
        };
        hits.push((rank, uni(e)));
      }
      hits.sort_by_key(|h| h.0);
      push(&mut rows, hits.into_iter().map(|h| h.1).take(COLS * 30).collect());
      if rows.is_empty() {
        rows.push(Row::Head("No emoji match that search".into()));
      }
    } else {
      // Frequently Used, from what's been picked here
      let freq = crate::prefs::get_json("emoji_freq").and_then(|v| serde_json::from_value::<HashMap<String, u32>>(v).ok()).unwrap_or_default();
      let mut top: Vec<(String, u32)> = freq.into_iter().collect();
      top.sort_by(|a, b| b.1.cmp(&a.1));
      let top: Vec<Item> = top
        .into_iter()
        .filter_map(|(k, _)| match k.split_once(':') {
          Some((name, id)) => {
            let id: u64 = id.parse().ok()?;
            let anim = s.guilds.iter().flat_map(|g| g.emojis.iter()).find(|e| e.0 == id).map(|e| e.2)?;
            Some(Item { key: k.clone(), label: format!(":{name}:").into(), url: Some(custom_url(id, anim)) })
          }
          None => emojis::get(&k).map(uni),
        })
        .take(COLS * 2)
        .collect();
      if !top.is_empty() {
        sections.push((rows.len(), None, "Frequently Used".into(), None));
        rows.push(Row::Head("Frequently Used".into()));
        push(&mut rows, top);
      }
      for g in &guilds {
        sections.push((rows.len(), g.icon.clone(), g.name.clone(), None));
        rows.push(Row::Head(g.name.to_uppercase().into()));
        push(&mut rows, g.emojis.iter().map(|(id, name, anim)| Item { key: format!("{name}:{id}"), label: format!(":{name}:").into(), url: Some(custom_url(*id, *anim)) }).collect());
      }
      for (grp, title, ic) in GROUPS {
        sections.push((rows.len(), None, title.into(), Some(ic.to_string())));
        rows.push(Row::Head(title.to_uppercase().into()));
        push(&mut rows, grp.emojis().filter(|e| e.skin_tone().is_none_or(|t| t == emojis::SkinTone::Default)).map(uni).collect());
      }
    }
    self.rows = Arc::new(rows);
    self.sections = sections;
    self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
  }

  fn cell(&self, it: &Item, ix: usize, k: usize, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let http = self.store.read(cx).http.clone();
    let face = match &it.url {
      Some(u) => match Images::get_ex(cx, &http, u, 32., 32., scale, false, false, viewer) {
        Some(i) => img(i).size(px(32.)).into_any_element(),
        None => div().size(px(32.)).into_any_element(),
      },
      None => div().text_size(px(30.)).line_height(px(36.)).font_family("Apple Color Emoji").child(it.key.clone()).into_any_element(),
    };
    let (it2, it3) = (it.clone(), it.clone());
    div()
      .id(("em", ix * 16 + k))
      .size(px(CELL))
      .flex()
      .items_center()
      .justify_center()
      .rounded(px(8.))
      .cursor_pointer()
      .hover(|s| s.bg(t::hover()))
      .on_hover(cx.listener(move |this, h: &bool, _, cx| {
        if *h {
          this.hover = Some(it2.clone());
          cx.notify();
        }
      }))
      .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, _, cx| {
        let keep = ev.modifiers().shift;
        let key = it3.key.clone();
        this.store.update(cx, |s, cx| s.picked_emoji(key, keep, cx));
        if keep {
          this.rebuild(cx);
          cx.notify();
        }
      }))
      .child(face)
      .into_any_element()
  }
}

impl Render for Picker {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let http = self.store.read(cx).http.clone();
    let rows = self.rows.clone();
    let list = uniform_list("emoji-rows", rows.len(), cx.processor(move |this, range: Range<usize>, window, cx| {
      range
        .map(|ix| match &rows[ix] {
          Row::Head(h) => div()
            .h(px(CELL))
            .px(px(8.))
            .pt(px(16.))
            .flex()
            .items_center()
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t::subtle())
            .child(h.clone())
            .into_any_element(),
          Row::Cells(c) => {
            let mut r = div().h(px(CELL)).flex();
            for (k, it) in c.iter().enumerate() {
              r = r.child(this.cell(it, ix, k, window, cx));
            }
            r.into_any_element()
          }
        })
        .collect()
    }))
    .track_scroll(&self.scroll)
    .flex_1()
    .px(px(8.));

    // left rail: one button per section (server icons, then category emoji)
    let mut rail = div().id("erail").w(px(RAIL)).flex_none().flex().flex_col().items_center().gap(px(4.)).py(px(8.)).bg(t::card()).overflow_y_scroll();
    for (i, (row, gicon, title, ic)) in self.sections.clone().into_iter().enumerate() {
      let face = match (&gicon, &ic) {
        (Some(u), _) => Images::shaped(cx, &http, u, 24., scale, Shape::Round(6), viewer).map(|i| img(i).size(px(24.)).into_any_element()),
        (None, Some(e)) => Some(div().text_size(px(20.)).font_family("Apple Color Emoji").child(e.clone()).into_any_element()),
        (None, None) => Some(icon("clock", 20.).text_color(t::subtle()).into_any_element()),
      };
      let face = face.unwrap_or_else(|| div().size(px(24.)).rounded(px(6.)).bg(t::raise()).into_any_element());
      rail = rail.child(
        div()
          .id(("es", i))
          .size(px(32.))
          .flex_none()
          .rounded(px(8.))
          .flex()
          .items_center()
          .justify_center()
          .cursor_pointer()
          .hover(|s| s.bg(t::hover()))
          .tooltip(crate::ui::tip_owned(title))
          .on_click(cx.listener(move |this, _, _, cx| {
            this.scroll.scroll_to_item(row, gpui::ScrollStrategy::Top);
            cx.notify();
          }))
          .child(face),
      );
    }

    let preview = self.hover.clone().map(|it| {
      let face = match &it.url {
        Some(u) => Images::get_ex(cx, &http, u, 28., 28., scale, false, false, viewer).map(|i| img(i).size(px(28.)).into_any_element()).unwrap_or_else(|| div().size(px(28.)).into_any_element()),
        None => div().text_size(px(24.)).font_family("Apple Color Emoji").child(it.key.clone()).into_any_element(),
      };
      div().flex().items_center().gap(px(8.)).child(face).child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(it.label.clone()))
    });

    let react = matches!(self.store.read(cx).picker, Some((_, crate::store::PickFor::React(..))));
    let tab_btn = |id: &'static str, label: &'static str, on: bool| {
      div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(8.))
        .cursor_pointer()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if on { t::white() } else { t::subtle() })
        .when(on, |d| d.bg(t::sel()))
        .hover(|d| d.text_color(t::strong()))
        .child(label)
    };
    let tabs = (!react).then(|| {
      div()
        .flex()
        .gap(px(8.))
        .px(px(16.))
        .pt(px(12.))
        .child(tab_btn("tgif", "GIFs", self.tab == Tab::Gifs).on_click(cx.listener(|this, _, window, cx| this.set_tab(Tab::Gifs, window, cx))))
        .child(tab_btn("tst", "Stickers", self.tab == Tab::Stickers).on_click(cx.listener(|this, _, window, cx| this.set_tab(Tab::Stickers, window, cx))))
        .child(tab_btn("tem", "Emoji", self.tab == Tab::Emoji).on_click(cx.listener(|this, _, window, cx| this.set_tab(Tab::Emoji, window, cx))))
    });
    let body = match self.tab {
      Tab::Emoji => div().flex_1().min_h_0().flex().child(rail).child(div().flex_1().min_w_0().flex().flex_col().child(list)).into_any_element(),
      Tab::Gifs => self.gifs_el(window, cx),
      Tab::Stickers => self.stickers_el(window, cx),
    };
    // one grey throughout (card #0a0a0c): rail, header and footer match the body; the search field is a touch lighter, brand ring
    div()
      .w(px(W))
      .h(px(440.))
      .rounded(px(8.))
      .bg(t::card())
      .shadow_lg()
      .overflow_hidden()
      .font(crate::ui::ui_font())
      .flex()
      .flex_col()
      .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
        if ev.keystroke.key == "escape" {
          this.store.update(cx, |s, cx| s.close_picker(cx));
        }
      }))
      .children(tabs)
      .child(
        div().px(px(16.)).pt(px(12.)).pb(px(12.)).child(
          div()
            .h(px(40.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(t::composer())
            .border_2()
            .border_color(t::accent())
            .text_size(px(16.))
            .text_color(t::text())
            .child(icon("discord/MagnifyingGlassIcon", 18.).text_color(t::subtle()))
            .child(div().flex_1().child(Input::new(&self.search).appearance(false))),
        ),
      )
      .child(body)
      .when(self.tab == Tab::Emoji, |d| {
        d.child(
          div()
            .h(px(48.))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .bg(t::card())
            .when_some(preview, |d, p| d.child(p))
            .when(self.hover.is_none(), |d| d.child(div().text_size(px(14.)).text_color(t::muted()).child("Hover an emoji to see its name"))),
        )
      })
  }
}
