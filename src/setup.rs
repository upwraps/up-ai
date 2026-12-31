//! What the window shows before there's a bot to talk to: asks for the address and key the first time,
//! and keeps trying on its own while the bot is off.

use std::time::Duration;

use gpui::{
  AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
  Styled as _, Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::{
  api::{Api, WRONG_KEY},
  settings::{Btn, button, field},
  store::Store,
  theme as t,
  ui::{self, icon},
};

const LOCAL: &str = "http://127.0.0.1:7380";

#[derive(PartialEq)]
enum Step {
  /// Typing the address and key.
  Ask,
  /// Waiting for the bot to answer the first time.
  Trying,
  /// The bot didn't answer; trying again every few seconds.
  Off,
}

/// The window's outermost view. Hands over to `ui::Root` once the bot answers.
pub struct Boot {
  root: Option<Entity<ui::Root>>,
  step: Step,
  why: Option<SharedString>,
  api: Option<Api>,
  address: Entity<InputState>,
  key: Entity<InputState>,
  job: Option<Task<()>>,
  _subs: Vec<Subscription>,
}

impl Boot {
  pub fn new(api: Option<Api>, window: &mut Window, cx: &mut Context<Self>) -> Self {
    let base = api.as_ref().map(|a| a.base.clone()).or_else(|| crate::paths::config_value("api")).unwrap_or_else(|| LOCAL.into());
    let address = cx.new(|cx| InputState::new(window, cx).placeholder(LOCAL).default_value(base));
    let key = cx.new(|cx| InputState::new(window, cx).placeholder("Paste it here").masked(true));
    let subs = [&address, &key]
      .into_iter()
      .map(|e| {
        cx.subscribe_in(e, window, |this, _, ev: &InputEvent, window, cx| {
          if matches!(ev, InputEvent::PressEnter { .. }) {
            this.connect(window, cx);
          }
        })
      })
      .collect();
    let mut b = Boot { root: None, step: Step::Ask, why: None, api, address, key, job: None, _subs: subs };
    if b.api.is_some() {
      b.go(false, window, cx);
    } else {
      b.key.update(cx, |k, cx| k.focus(window, cx));
    }
    b
  }

  /// The Connect button: use what was typed, and remember it if the bot accepts it.
  fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if self.step != Step::Ask {
      return;
    }
    let key = self.key.read(cx).value().trim().to_string();
    // the key box is empty when you only came back to change the address
    let key = if key.is_empty() { self.api.as_ref().map(|a| a.key()).unwrap_or_default() } else { key };
    if key.is_empty() {
      self.why = Some("Paste the key first.".into());
      return cx.notify();
    }
    match Api::new(&self.address.read(cx).value(), key) {
      Ok(api) => {
        self.api = Some(api);
        self.go(true, window, cx);
      }
      Err(e) => {
        self.why = Some(e.to_string().into());
        cx.notify();
      }
    }
  }

  /// Load everything from the bot. `typed`: the details were just typed, so save them once they work,
  /// and go back to the form if they don't.
  fn go(&mut self, typed: bool, window: &mut Window, cx: &mut Context<Self>) {
    let Some(api) = self.api.clone() else { return };
    self.step = Step::Trying;
    self.why = None;
    cx.notify();
    self.job = Some(cx.spawn_in(window, async move |this, cx| {
      let mut wait = 2;
      loop {
        let got = crate::api::rt().spawn(Store::load(api.clone())).await.map_err(anyhow::Error::from).and_then(|r| r);
        let e = match got {
          Ok((state, dms)) => {
            this
              .update_in(cx, |this, window, cx| {
                if typed {
                  api.save();
                }
                let store = cx.new(|cx| Store::new(api, state, dms, cx));
                this.root = Some(cx.new(|cx| ui::Root::new(store, window, cx)));
                cx.notify();
              })
              .ok();
            return;
          }
          Err(e) => e,
        };
        let bad_key = e.to_string() == WRONG_KEY;
        let gone = this
          .update_in(cx, |this, window, cx| {
            log::warn!("connecting: {e:#}");
            if bad_key || typed {
              this.step = Step::Ask;
              this.why = Some(if bad_key { WRONG_KEY.into() } else { format!("Nothing answered at {}. Is the bot running?", api.base).into() });
              this.key.update(cx, |k, cx| k.focus(window, cx));
            } else {
              this.step = Step::Off;
            }
            cx.notify();
          })
          .is_err();
        if gone || bad_key || typed {
          return;
        }
        cx.background_executor().timer(Duration::from_secs(wait)).await;
        wait = (wait + 1).min(10);
      }
    }));
  }

  fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.job = None; // stops the retries
    self.step = Step::Ask;
    self.why = None;
    self.address.update(cx, |a, cx| a.focus(window, cx));
    cx.notify();
  }
}

fn label(text: &'static str) -> gpui::Div {
  div().mt(px(20.)).mb(px(8.)).text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(t::strong()).child(text)
}

fn para(text: impl Into<SharedString>) -> gpui::Div {
  div().mt(px(8.)).text_size(px(15.)).line_height(px(22.)).text_color(t::subtle()).child(text.into())
}

impl Render for Boot {
  fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    if let Some(r) = &self.root {
      return div().size_full().child(r.clone());
    }
    let title = |text: &'static str| div().mt(px(20.)).text_size(px(26.)).line_height(px(32.)).font_weight(FontWeight::BOLD).text_color(t::white()).child(text);
    let card = div().w(px(440.)).flex().flex_col().child(icon("spark", 36.).text_color(t::accent()));
    let card = match self.step {
      Step::Trying => card.child(title("Connecting to your bot")),
      Step::Off => card
        .child(title("Your bot isn't answering"))
        .child(para(format!("Start the bot and this opens by itself. Trying {} every few seconds.", self.api.as_ref().map(|a| a.base.as_str()).unwrap_or(LOCAL))))
        .child(
          div()
            .mt(px(24.))
            .flex()
            .gap(px(8.))
            .child(button("boot-again", "Try now", Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.go(false, window, cx))))
            .child(button("boot-edit", "Change address or key", Btn::Grey).on_click(cx.listener(|this, _, window, cx| this.edit(window, cx)))),
        ),
      Step::Ask => card
        .child(title("Connect your bot"))
        .child(para("up's ai talks to Discord through your own bot. Start the bot, then paste its key here."))
        .child(label("Address"))
        .child(field().child(div().flex_1().min_w_0().child(Input::new(&self.address).appearance(false).text_size(px(15.)).px(px(0.)))))
        .child(label("Key"))
        .child(field().child(div().flex_1().min_w_0().child(Input::new(&self.key).mask_toggle().appearance(false).text_size(px(15.)).px(px(0.)))))
        .child(para("The bot writes its key to .secrets/client-key, next to client-api.js.").text_size(px(13.)).line_height(px(18.)))
        .when_some(self.why.clone(), |d, e| d.child(div().mt(px(16.)).text_size(px(14.)).line_height(px(20.)).text_color(t::bad()).child(e)))
        .child(div().mt(px(24.)).flex().child(button("boot-connect", "Connect", Btn::Brand).on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))))),
    };
    div()
      .size_full()
      .flex()
      .flex_col()
      .bg(t::bg())
      .text_color(t::text())
      .font_family(t::FONT)
      .child(
        div()
          .id("boot-bar")
          .h(px(32.))
          .flex_none()
          .flex()
          .justify_end()
          .on_mouse_down(MouseButton::Left, |ev, window, _| if ev.click_count >= 2 { window.zoom_window() } else { window.start_window_move() })
          .child(ui::window_btn("bmin", "min", false).on_click(|_, window, _| window.minimize_window()))
          .child(ui::window_btn("bmax", "max", false).on_click(|_, window, _| window.zoom_window()))
          .child(ui::window_btn("bclose", "close", true).on_click(|_, window, _| window.remove_window())),
      )
      .child(div().flex_1().flex().items_center().justify_center().pb(px(64.)).child(card))
  }
}
