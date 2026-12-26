//! The profile popout opened by clicking a name or avatar, like Discord's.

use chrono::{Local, TimeZone};
use gpui::{Context, Entity, FontWeight, IntoElement, ParentElement as _, Render, Styled as _, Subscription, Window, div, img, px};

use crate::{
  images::{Images, Shape},
  store::{Store, StoreEvent, activity_line, color},
  theme::{self as t, Outline as _},
  ui::{icon, status_mark},
};

const W: f32 = 300.;

pub struct ProfileCard {
  store: Entity<Store>,
  _sub: Subscription,
}

impl ProfileCard {
  pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
    let _sub = cx.subscribe(&store, |_, _, ev, cx| {
      if matches!(ev, StoreEvent::Profile) {
        cx.notify();
      }
    });
    ProfileCard { store, _sub }
  }
}

fn date(ms: i64) -> String {
  Local.timestamp_millis_opt(ms).single().map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_default()
}

fn section(title: &str) -> gpui::Div {
  div().flex().flex_col().gap(px(6.)).p(px(12.)).rounded(px(8.)).bg(t::section()).child(div().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(title.to_string()))
}

impl Render for ProfileCard {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let s = self.store.read(cx);
    let http = s.http.clone();
    let Some((_, _, data)) = s.profile.clone() else { return div() };
    let card = div().w(px(W)).rounded(px(8.)).bg(t::card()).outline(t::line()).overflow_hidden().shadow_lg().text_color(t::text()).font(crate::ui::ui_font()).text_size(px(14.)).line_height(px(18.));
    let Some(p) = data else {
      return card.h(px(220.));
    };
    let has_banner = p.banner.is_some();
    let banner_h = if has_banner { 105. } else { 60. };
    let banner = match p.banner.as_deref().and_then(|u| Images::get_ex(cx, &http, u, W, banner_h, scale, true, false, viewer)) {
      Some(b) => img(b).w(px(W)).h(px(banner_h)).into_any_element(),
      None => div().w(px(W)).h(px(banner_h)).bg(color(p.accent.as_deref()).unwrap_or(t::raise())).into_any_element(),
    };
    let av = p.user.avatar.as_deref().and_then(|u| Images::shaped(cx, &http, u, 80., scale, Shape::Circle, viewer));
    let deco = p.user.deco.as_deref().and_then(|u| Images::get_ex(cx, &http, u, 96., 96., scale, false, false, viewer));
    let st = crate::store::status_of(&p.status);
    let mut avatar = div()
      .absolute()
      .left(px(16.))
      .top(px(if has_banner { 55. } else { banner_h - 46. }))
      .size(px(92.))
      .rounded_full()
      .bg(t::card())
      .flex()
      .items_center()
      .justify_center()
      .child(match av {
        Some(a) => img(a).size(px(80.)).into_any_element(),
        None => div().size(px(80.)).rounded_full().bg(t::raise()).into_any_element(),
      })
      .child(status_mark(st, 16., t::card()).absolute().right(px(2.)).bottom(px(2.)));
    if let Some(d) = deco {
      avatar = avatar.child(img(d).absolute().left(px(-2.)).top(px(-2.)).size(px(96.)));
    }

    let mut body = div().flex().flex_col().gap(px(12.)).px(px(16.)).pt(px(if has_banner { 46. } else { 52. })).pb(px(16.));
    let mut names = div()
      .flex()
      .flex_col()
      .child(div().text_size(px(20.)).line_height(px(24.)).font_weight(FontWeight::BOLD).text_color(color(p.user.color.as_deref()).unwrap_or(t::text())).child(p.user.name.clone()))
      .child(div().flex().items_center().gap(px(6.)).text_size(px(14.)).line_height(px(18.)).child(p.user.username.clone()).children(p.user.clan.as_ref().filter(|c| !c.tag.is_empty()).map(|c| {
        div().px(px(4.)).h(px(18.)).flex().items_center().rounded(px(4.)).bg(t::raise()).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).child(c.tag.clone())
      })));
    let line = p.custom.clone().or_else(|| p.activity.as_ref().map(activity_line));
    if let Some(l) = line.filter(|l| !l.is_empty()) {
      names = names.child(div().mt(px(8.)).px(px(10.)).py(px(6.)).rounded(px(8.)).bg(t::raise()).text_size(px(14.)).child(l));
    }
    body = body.child(names);

    let mut since = div().flex().items_center().gap(px(8.)).text_size(px(14.));
    if let Some(c) = p.created {
      since = since.child(icon("dm", 16.)).child(date(c));
    }
    if let Some(j) = p.joined {
      since = since.child(div().size(px(4.)).rounded_full().bg(t::text())).child(icon("people1", 16.)).child(date(j));
    }
    body = body.child(section("Member Since").child(since));

    if !p.roles.is_empty() {
      let mut chips = div().flex().flex_wrap().gap(px(4.));
      for r in p.roles.iter().take(30) {
        chips = chips.child(
          div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(24.))
            .px(px(8.))
            .rounded(px(4.))
            .bg(t::raise())
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .child(div().size(px(12.)).rounded_full().bg(color(r.color.as_deref()).unwrap_or(gpui::rgb(0x99aab5).into())))
            .child(r.name.clone()),
        );
      }
      body = body.child(section("Roles").child(chips));
    }
    if !p.mutual.is_empty() {
      body = body.child(section(&format!("Mutual Servers — {}", p.mutual.len())));
    }

    card.child(div().relative().child(banner).child(avatar)).child(body)
  }
}
