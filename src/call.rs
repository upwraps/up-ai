//! The voice channel view: participant tiles, call controls, Join Voice. Discord's look (Onyx):
//! tiles radius 8 tinted from the avatar, name in a rgba(0,0,0,.56) pill, green ring when speaking,
//! 44 px controls (radius 8, padding 10) on the control-secondary grey, red #d12e38 disconnect.

use std::collections::HashMap;

use gpui::{
  AnyElement, Context, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, RenderImage,
  StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, img, prelude::FluentBuilder as _, px, rgb, rgba,
};

use crate::{
  images::{Images, Shape},
  store::{Store, StoreEvent, VoiceRow},
  theme as t,
  ui::{icon, user_menu},
};

pub struct Call {
  store: Entity<Store>,
  tints: HashMap<String, Hsla>,
  _sub: Subscription,
}

/// Average colour of an avatar, darkened like Discord's tile backgrounds.
fn tint_of(img: &RenderImage) -> Option<Hsla> {
  let b = img.as_bytes(0)?;
  let (mut r, mut g, mut bl, mut n) = (0u64, 0u64, 0u64, 0u64);
  for px in b.chunks_exact(4).step_by(3) {
    if px[3] > 200 {
      bl += px[0] as u64;
      g += px[1] as u64;
      r += px[2] as u64;
      n += 1;
    }
  }
  if n == 0 {
    return None;
  }
  let c: Hsla = gpui::Rgba { r: r as f32 / n as f32 / 255., g: g as f32 / n as f32 / 255., b: bl as f32 / n as f32 / 255., a: 1. }.into();
  Some(Hsla { l: c.l.clamp(0.18, 0.42), s: c.s.min(0.6), ..c })
}

fn ctrl(id: &'static str) -> gpui::Stateful<gpui::Div> {
  div().id(id).size(px(44.)).p(px(10.)).rounded(px(8.)).flex().items_center().justify_center().cursor_pointer()
}

impl Call {
  pub fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
    let _sub = cx.subscribe(&store, |_, _, ev, cx| {
      if matches!(ev, StoreEvent::Voice | StoreEvent::Channels(_) | StoreEvent::Selected) {
        cx.notify();
      }
    });
    Call { store, tints: HashMap::new(), _sub }
  }

  fn tile(&mut self, m: &VoiceRow, w: f32, talking: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let (scale, viewer) = (window.scale_factor(), cx.entity_id());
    let http = self.store.read(cx).http.clone();
    let av = m.avatar.as_deref().and_then(|u| Images::shaped(cx, &http, u, 80., scale, Shape::Circle, viewer));
    let bg = match (&m.avatar, &av) {
      (Some(u), Some(a)) => *self.tints.entry(u.clone()).or_insert_with(|| tint_of(a).unwrap_or(t::section())),
      _ => t::section(),
    };
    let uid = m.id;
    let st2 = self.store.clone();
    let mut name = div()
      .absolute()
      .left(px(8.))
      .bottom(px(8.))
      .max_w(px(w - 16.))
      .flex()
      .items_center()
      .gap(px(4.))
      .px(px(12.))
      .py(px(6.))
      .rounded(px(8.))
      .bg(rgba(0x0000008f))
      .text_size(px(14.))
      .line_height(px(18.))
      .font_weight(FontWeight::MEDIUM)
      .text_color(t::white());
    if m.deaf {
      name = name.child(icon("headOff", 16.).text_color(t::white()));
    } else if m.mute {
      name = name.child(icon("micOff", 16.).text_color(t::white()));
    }
    name = name.child(div().truncate().child(m.name.clone()));
    if m.stream {
      name = name.child(div().px(px(6.)).rounded(px(8.)).bg(t::badge()).text_size(px(12.)).font_weight(FontWeight::BOLD).child("LIVE"));
    }
    let face = match av {
      Some(a) => img(a).size(px(80.)).into_any_element(),
      None => div().size(px(80.)).rounded_full().bg(t::raise()).into_any_element(),
    };
    div()
      .id(("tile", uid))
      .relative()
      .w(px(w))
      .h(px(w * 9. / 16.))
      .rounded(px(8.))
      .overflow_hidden()
      .bg(bg)
      .flex()
      .items_center()
      .justify_center()
      .cursor_pointer()
      .on_mouse_down(MouseButton::Right, move |ev, _, cx| {
        let items = user_menu(&st2, uid, ev.position, cx);
        let at = ev.position;
        st2.update(cx, |s, cx| s.open_menu(at, items, cx));
      })
      .child(face)
      .child(name)
      .when(talking, |d| d.child(div().absolute().inset_0().rounded(px(8.)).border_2().border_color(t::good())))
      .into_any_element()
  }
}

impl Render for Call {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    let s = self.store.read(cx);
    let Some(cid) = s.cid else { return div().into_any_element() };
    let Some(ch) = s.channel(cid).cloned() else { return div().into_any_element() };
    let gid = s.guild_of(cid);
    let people: Vec<VoiceRow> = s.guild(gid).and_then(|g| g.voice.get(&cid)).cloned().unwrap_or_default();
    let here = s.in_vc == Some(cid);
    let (me, me_talk) = (s.me, s.self_speaking);
    let speaking = s.speaking.clone();
    let (muted, deaf, chat_on, sharing) = (s.vsettings.muted, s.vsettings.deaf, s.call_chat, s.sharing.clone());

    // size tiles to the space: one big, two side by side, then as many 220+ px columns as fit
    let vw = f32::from(window.viewport_size().width) - 72. - crate::ui::SIDE_W() - if chat_on { crate::ui::CALL_CHAT_W } else { 0. } - 32.;
    let vh = f32::from(window.viewport_size().height) - 32. - 49. - 100.;
    let n = people.len().max(1);
    let mut cols = match n {
      1 => 1,
      2 => 2,
      _ => ((n as f32).sqrt().ceil() as usize).max(2),
    };
    while cols > 1 && (vw - 8. * (cols - 1) as f32) / (cols as f32) < 220. {
      cols -= 1;
    }
    let rows = n.div_ceil(cols);
    let by_w = (vw - 8. * (cols - 1) as f32) / cols as f32;
    let by_h = (vh - 8. * (rows - 1) as f32) / rows as f32 * 16. / 9.;
    let tw = by_w.min(by_h).min(if n == 1 { 640. } else { 480. }).max(160.);

    let mut grid = div().flex_1().min_h_0().flex().flex_wrap().content_center().justify_center().gap(px(8.)).p(px(16.));
    if people.is_empty() {
      grid = grid.child(
        div()
          .flex()
          .flex_col()
          .items_center()
          .gap(px(8.))
          .child(div().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::BOLD).text_color(t::strong()).child(ch.name.clone()))
          .child(div().text_size(px(16.)).line_height(px(20.)).text_color(t::muted()).child("No one is currently in voice")),
      );
    }
    for m in &people {
      let talking = if m.id == me { here && me_talk } else { speaking.contains(&m.id) };
      grid = grid.child(self.tile(m, tw, talking, window, cx));
    }

    let st = self.store.clone();
    let mut bar = div().flex_none().h(px(76.)).flex().items_center().justify_center().gap(px(8.)).pb(px(16.));
    if here {
      let (a, b, c, d) = (st.clone(), st.clone(), st.clone(), st.clone());
      let red = |on: bool, e: gpui::Stateful<gpui::Div>| if on { e.bg(rgba(0xd2393a1f)).hover(|s| s.bg(rgba(0xd2393a29))) } else { e.bg(t::raise()).hover(|s| s.bg(t::active())) };
      bar = bar
        .child(red(muted, ctrl("cmic")).on_click(move |_, _, cx| a.update(cx, |s, cx| s.toggle_mute(cx))).child(icon(if muted { "micOff" } else { "mic" }, 24.).text_color(if muted { t::bad() } else { t::strong() })))
        .child(red(deaf, ctrl("chead")).on_click(move |_, _, cx| b.update(cx, |s, cx| s.toggle_deaf(cx))).child(icon(if deaf { "headOff" } else { "head" }, 24.).text_color(if deaf { t::bad() } else { t::strong() })))
        .child(
          ctrl("cshare")
            .bg(if sharing.is_some() { t::accent() } else { t::raise() })
            .hover(|s| s.bg(t::active()))
            .tooltip(crate::ui::tip(if sharing.is_some() { "Stop sharing audio" } else { "Share an app's audio" }))
            .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
              let at = ev.position;
              c.update(cx, |s, cx| s.share_menu(at, cx));
              cx.stop_propagation();
            })
            .child(icon("discord/SoundboardIcon", 24.).text_color(t::strong())),
        )
        .child(
          div()
            .id("cleave")
            .w(px(56.))
            .h(px(44.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(rgb(0xd12e38))
            .hover(|s| s.bg(rgb(0xa8242e)))
            .on_click(move |_, _, cx| d.update(cx, |s, cx| s.leave_voice(cx)))
            .child(icon("leave", 24.).text_color(t::white())),
        );
    } else {
      let a = st.clone();
      bar = bar.child(
        div()
          .id("cjoin")
          .h(px(44.))
          .px(px(24.))
          .rounded(px(8.))
          .flex()
          .items_center()
          .cursor_pointer()
          .bg(rgb(0x3d9e60))
          .hover(|s| s.bg(rgb(0x348a53)))
          .text_size(px(16.))
          .font_weight(FontWeight::SEMIBOLD)
          .text_color(t::white())
          .on_click(move |_, _, cx| a.update(cx, |s, cx| s.join_voice(cid, cx)))
          .child("Join Voice"),
      );
    }

    let toggle = st.clone();
    let header = div()
      .h(px(49.))
      .flex_none()
      .flex()
      .items_center()
      .px(px(16.))
      .gap(px(8.))
      .child(icon("speaker", 20.).text_color(t::channel()))
      .child(div().flex_1().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t::strong()).child(ch.name.clone()))
      .child(
        ctrl("cchat")
          .size(px(32.))
          .p(px(4.))
          .when(chat_on, |d| d.bg(t::active()))
          .hover(|s| s.bg(t::hover()))
          .tooltip(crate::ui::tip(if chat_on { "Hide Chat" } else { "Show Chat" }))
          .on_click(move |_, _, cx| toggle.update(cx, |s, cx| s.toggle_call_chat(cx)))
          .child(icon("discord/ChatIcon", 24.).text_color(if chat_on { t::white() } else { t::subtle() })),
      );
    div().flex_1().min_w_0().h_full().flex().flex_col().bg(t::bg()).child(header).child(grid).child(bar).into_any_element()
  }
}
