//! up's ai theme: dark surfaces (from V1 Client's Onyx theme) with up's pink accent.

/// Interface font: Segoe UI on Windows, the system sans elsewhere.
pub const FONT: &str = if cfg!(windows) { "Segoe UI" } else { "Noto Sans" };
/// Code font.
pub const MONO: &str = if cfg!(windows) { "Cascadia Mono" } else { "DejaVu Sans Mono" };
/// up's pink (the spark logo).
pub const PINK: u32 = 0xe8559b;

use gpui::{Hsla, rgb, rgba};

// backgrounds
pub fn bg() -> Hsla { rgb(0x000000).into() } // base-lowest / lower / low
pub fn composer() -> Hsla { rgb(0x101013).into() } // chat-background-default
pub fn card() -> Hsla { rgb(0x0a0a0c).into() } // surface-high: embeds, tooltips, popouts
pub fn menu() -> Hsla { rgb(0x0e0e10).into() } // menus, popouts (his pick: a touch darker than Discord's #121214)
pub fn section() -> Hsla { rgb(0x17181b).into() } // surface-highest: profile section cards
pub fn raise() -> Hsla { rgba(0x97979f1f).into() } // background-mod-subtle (.122)

// text
pub fn strong() -> Hsla { rgb(0xdcdcdf).into() }
pub fn text() -> Hsla { rgb(0xd4d5d8).into() }
pub fn subtle() -> Hsla { rgb(0x96979e).into() }
pub fn muted() -> Hsla { rgb(0x81828a).into() }
pub fn channel() -> Hsla { rgb(0x7a7b83).into() }
pub fn stamp() -> Hsla { rgb(0x73747d).into() }
pub fn white() -> Hsla { rgb(0xffffff).into() }

// interaction
pub fn hover() -> Hsla { rgba(0x97979f1f).into() } // .122
pub fn active() -> Hsla { rgba(0x97979f29).into() } // .161
pub fn sel() -> Hsla { rgba(0x97979f3d).into() } // .239
pub fn line() -> Hsla { rgba(0x97979f33).into() } // dividers: Discord draws #1e1e20 on black (.2)
pub fn line_strong() -> Hsla { rgba(0x97979f33).into() } // .2
pub fn line_faint() -> Hsla { rgba(0x97979f0a).into() } // .039

// accents
pub fn link() -> Hsla { rgb(0x5aa9ff).into() }
pub fn accent() -> Hsla { rgb(PINK).into() }
pub fn accent_soft() -> Hsla { rgba(0xe8559b3d).into() } // mention / my-reaction bg (.239)
pub fn code_bg() -> Hsla { rgba(0xe8559b14).into() } // inline / block code bg (.078)
pub fn mention_fg() -> Hsla { rgb(0xf49ac4).into() }
pub fn mention_bg() -> Hsla { rgba(0xf8a30014).into() } // message that mentions me (.078)
pub fn mention_bar() -> Hsla { rgb(0xea9800).into() }
pub fn quote_bar() -> Hsla { rgb(0x383940).into() } // spine-default
pub fn spine() -> Hsla { rgb(0x383940).into() }
pub fn badge() -> Hsla { rgb(0xd22d39).into() } // notification red
pub fn my_count() -> Hsla { rgb(0xffc2de).into() }
pub fn spoiler() -> Hsla { rgb(0x666770).into() }

// status (Discord sets these from JS)
pub fn good() -> Hsla { rgb(0x23a55a).into() }
pub fn idle() -> Hsla { rgb(0xf0b232).into() }
pub fn dnd() -> Hsla { rgb(0xf23f43).into() }
pub fn bad() -> Hsla { rgb(0xda3e44).into() }
pub fn off() -> Hsla { rgb(0x80848e).into() }

// Card / popover outlines: off by default (his call: cleaner); settable via prefs "outlines".
static OUTLINES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn outlines() -> bool {
  OUTLINES.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_outlines(on: bool) {
  OUTLINES.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// A 1 px outline in `c`, only when outlines are switched on.
pub trait Outline: gpui::Styled + Sized {
  fn outline(self, c: Hsla) -> Self {
    if outlines() { self.border_1().border_color(c) } else { self }
  }
}

impl<T: gpui::Styled> Outline for T {}
