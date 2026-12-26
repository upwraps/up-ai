//! Discord-flavoured markdown → blocks of plain text with styled runs.
//! Parsed once per message (off the UI thread) and cached; rendering only maps runs to highlights.

use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
  pub bold: bool,
  pub italic: bool,
  pub underline: bool,
  pub strike: bool,
  pub code: bool,
  pub spoiler: bool,
  pub link: bool,
  pub mention: bool,
  pub emoji: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
  pub text: String,
  pub runs: Vec<(Range<usize>, Style)>,
  /// `(range, url)` for clickable links.
  pub links: Vec<(Range<usize>, String)>,
  /// `(range, image url)` for custom emoji; the range holds `:name:` as a text fallback.
  pub emojis: Vec<(Range<usize>, String)>,
  /// `(range, kind, id)` for mention pills: kind '@' user, '&' role, '#' channel.
  pub mentions: Vec<(Range<usize>, char, String)>,
}

impl Line {
  /// Only emoji (custom or unicode) and spaces: Discord draws these jumbo.
  pub fn emoji_only(&self) -> bool {
    let mut rest = String::new();
    let mut last = 0;
    for (r, _) in &self.emojis {
      rest.push_str(&self.text[last..r.start]);
      last = r.end;
    }
    rest.push_str(&self.text[last..]);
    let count = self.emojis.len() + rest.chars().filter(|c| is_emoji_char(*c)).count();
    count > 0 && count <= 30 && rest.chars().all(|c| c.is_whitespace() || is_emoji_char(c) || matches!(c as u32, 0x200d | 0xfe0f | 0x20e3 | 0x1f3fb..=0x1f3ff | 0xe0020..=0xe007f))
  }
}

pub fn is_emoji_char(c: char) -> bool {
  matches!(c as u32, 0x1f000..=0x1faff | 0x2600..=0x27bf | 0x2b00..=0x2bff | 0x2300..=0x23ff | 0x1f1e6..=0x1f1ff | 0x3030 | 0x303d | 0x3297 | 0x3299 | 0x00a9 | 0x00ae | 0x2122 | 0x2190..=0x21ff)
}

#[derive(Clone, Debug)]
pub enum Block {
  Text(Line),
  Heading(u8, Line),
  Subtext(Line),
  Quote(Vec<Block>),
  Code(String),
  Bullet(Line),
}

/// Name lookups for `<@id>`, `<#id>`, `<@&id>`.
pub trait Names {
  fn user(&self, id: &str) -> Option<String>;
  fn channel(&self, id: &str) -> Option<String>;
  fn role(&self, id: &str) -> Option<String>;
}

pub fn parse(src: &str, names: &dyn Names) -> Vec<Block> {
  let mut out = Vec::new();
  if src.trim().is_empty() {
    return out;
  }
  let mut lines = src.split('\n').peekable();
  let mut para: Vec<&str> = Vec::new();
  let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
    if !para.is_empty() {
      out.push(Block::Text(inline(&para.join("\n"), names)));
      para.clear();
    }
  };
  while let Some(line) = lines.next() {
    let t = line.trim_start();
    if let Some(rest) = t.strip_prefix("```") {
      flush(&mut para, &mut out);
      // fenced code: language tag on the first line is dropped
      let mut code = String::new();
      let first = rest;
      if let Some(end) = first.find("```") {
        code.push_str(&first[..end]);
      } else {
        if first.contains(' ') || first.is_empty() {
          code.push_str(first);
        }
        for l in lines.by_ref() {
          if let Some(end) = l.find("```") {
            if !code.is_empty() {
              code.push('\n');
            }
            code.push_str(&l[..end]);
            break;
          }
          if !code.is_empty() {
            code.push('\n');
          }
          code.push_str(l);
        }
      }
      out.push(Block::Code(code.trim_matches('\n').to_string()));
      continue;
    }
    if t.starts_with("> ") || t == ">" {
      flush(&mut para, &mut out);
      let mut q = vec![t.strip_prefix('>').unwrap_or("").strip_prefix(' ').unwrap_or("").to_string()];
      while let Some(n) = lines.peek() {
        let nt = n.trim_start();
        if nt.starts_with("> ") || nt == ">" {
          q.push(nt[1..].strip_prefix(' ').unwrap_or(&nt[1..]).to_string());
          lines.next();
        } else {
          break;
        }
      }
      out.push(Block::Quote(parse(&q.join("\n"), names)));
      continue;
    }
    if let Some(h) = heading(t) {
      flush(&mut para, &mut out);
      out.push(Block::Heading(h.0, inline(h.1, names)));
      continue;
    }
    if let Some(s) = t.strip_prefix("-# ") {
      flush(&mut para, &mut out);
      out.push(Block::Subtext(inline(s, names)));
      continue;
    }
    if let Some(b) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
      flush(&mut para, &mut out);
      out.push(Block::Bullet(inline(b, names)));
      continue;
    }
    para.push(line);
  }
  flush(&mut para, &mut out);
  out
}

fn heading(t: &str) -> Option<(u8, &str)> {
  for (p, l) in [("### ", 3), ("## ", 2), ("# ", 1)] {
    if let Some(r) = t.strip_prefix(p) {
      return Some((l, r));
    }
  }
  None
}

pub fn inline(src: &str, names: &dyn Names) -> Line {
  let mut line = Line::default();
  walk(src, Style::default(), names, &mut line);
  line
}

fn push(line: &mut Line, s: &str, st: Style) {
  if s.is_empty() {
    return;
  }
  let a = line.text.len();
  line.text.push_str(s);
  let b = line.text.len();
  if let Some((r, last)) = line.runs.last_mut() {
    if *last == st && r.end == a {
      r.end = b;
      return;
    }
  }
  line.runs.push((a..b, st));
}

/// Delimiters in priority order (longest first so `**` wins over `*`).
const DELIMS: &[&str] = &["***", "**", "__", "~~", "||", "*", "_"];

fn walk(s: &str, st: Style, names: &dyn Names, line: &mut Line) {
  let b = s.as_bytes();
  let mut i = 0;
  let mut plain = 0;
  while i < b.len() {
    let c = b[i];
    // escapes
    if c == b'\\' && i + 1 < b.len() && b[i + 1].is_ascii_punctuation() {
      push(line, &s[plain..i], st);
      push(line, &s[i + 1..i + 2], st);
      i += 2;
      plain = i;
      continue;
    }
    if c == b'`' {
      let ticks = if s[i..].starts_with("``") { 2 } else { 1 };
      let delim = &s[i..i + ticks];
      if let Some(end) = s[i + ticks..].find(delim) {
        push(line, &s[plain..i], st);
        let inner = &s[i + ticks..i + ticks + end];
        push(line, inner.trim(), Style { code: true, ..st });
        i += ticks * 2 + end;
        plain = i;
        continue;
      }
    }
    if c == b'<' {
      if let Some((len, kind)) = angle(&s[i..], names) {
        push(line, &s[plain..i], st);
        match kind {
          Angle::Mention(t, target) => {
            let a = line.text.len();
            push(line, &t, Style { mention: true, ..st });
            if let Some((k, id)) = target {
              line.mentions.push((a..line.text.len(), k, id));
            }
          }
          Angle::Emoji(t, url) => {
            let a = line.text.len();
            push(line, &t, Style { emoji: true, ..st });
            line.emojis.push((a..line.text.len(), url));
          }
          Angle::Time(t) => push(line, &t, Style { code: true, ..st }),
          Angle::Url(u) => {
            let a = line.text.len();
            push(line, &u, Style { link: true, ..st });
            line.links.push((a..line.text.len(), u));
          }
        }
        i += len;
        plain = i;
        continue;
      }
    }
    if c == b':' {
      if let Some(end) = s[i + 1..].find(':') {
        let code = &s[i + 1..i + 1 + end];
        if !code.is_empty() && code.len() <= 40 && code.bytes().all(|x| x.is_ascii_alphanumeric() || b"_+-".contains(&x)) {
          if let Some(e) = emojis::get_by_shortcode(code) {
            push(line, &s[plain..i], st);
            push(line, e.as_str(), st);
            i += end + 2;
            plain = i;
            continue;
          }
        }
      }
    }
    if c == b'[' {
      if let Some((len, label, url)) = masked_link(&s[i..]) {
        push(line, &s[plain..i], st);
        let a = line.text.len();
        walk(label, Style { link: true, ..st }, names, line);
        line.links.push((a..line.text.len(), url.to_string()));
        i += len;
        plain = i;
        continue;
      }
    }
    if (c == b'h') && (s[i..].starts_with("https://") || s[i..].starts_with("http://")) {
      let end = s[i..].find(|ch: char| ch.is_whitespace() || ch == '<').map(|e| i + e).unwrap_or(s.len());
      let mut url = &s[i..end];
      while url.ends_with(['.', ',', ')', '!', '?', ':', ';', '"', '\'']) {
        url = &url[..url.len() - 1];
      }
      push(line, &s[plain..i], st);
      let a = line.text.len();
      push(line, url, Style { link: true, ..st });
      line.links.push((a..line.text.len(), url.to_string()));
      i += url.len();
      plain = i;
      continue;
    }
    if b"*_~|".contains(&c) {
      let mut hit = false;
      for d in DELIMS {
        if !s[i..].starts_with(d) {
          continue;
        }
        let after = &s[i + d.len()..];
        // `_` italics only at word boundaries; single `*` needs a non-space next
        if *d == "_" && i > 0 && b[i - 1].is_ascii_alphanumeric() {
          break;
        }
        if (*d == "*" || *d == "**" || *d == "***") && after.starts_with(' ') {
          break;
        }
        if let Some(end) = find_close(after, d) {
          if end == 0 {
            break;
          }
          if *d == "_" && after.as_bytes().get(end + 1).is_some_and(|x| x.is_ascii_alphanumeric()) {
            break;
          }
          push(line, &s[plain..i], st);
          let inner = &after[..end];
          let st2 = match *d {
            "***" => Style { bold: true, italic: true, ..st },
            "**" => Style { bold: true, ..st },
            "__" => Style { underline: true, ..st },
            "~~" => Style { strike: true, ..st },
            "||" => Style { spoiler: true, ..st },
            _ => Style { italic: true, ..st },
          };
          walk(inner, st2, names, line);
          i += d.len() * 2 + end;
          plain = i;
          hit = true;
          break;
        }
      }
      if hit {
        continue;
      }
    }
    i += utf8_len(c);
  }
  push(line, &s[plain..], st);
}

fn utf8_len(c: u8) -> usize {
  match c {
    0x00..=0x7f => 1,
    0xc0..=0xdf => 2,
    0xe0..=0xef => 3,
    _ => 4,
  }
}

fn find_close(s: &str, d: &str) -> Option<usize> {
  let mut from = 0;
  while let Some(p) = s[from..].find(d) {
    let at = from + p;
    // for single-char delimiters skip doubled runs that belong to a longer delimiter
    if d.len() == 1 && s[at + 1..].starts_with(d) {
      from = at + 2;
      continue;
    }
    if (d == "*" || d == "**") && at > 0 && s.as_bytes()[at - 1] == b' ' {
      from = at + d.len();
      continue;
    }
    return Some(at);
  }
  None
}

enum Angle {
  Mention(String, Option<(char, String)>),
  Emoji(String, String),
  Time(String),
  Url(String),
}

fn angle(s: &str, names: &dyn Names) -> Option<(usize, Angle)> {
  let end = s.find('>')?;
  let inner = &s[1..end];
  let len = end + 1;
  let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
  if let Some(id) = inner.strip_prefix("@&") {
    if digits(id) {
      return Some((len, Angle::Mention(format!("@{}", names.role(id).unwrap_or_else(|| "unknown-role".into())), Some(('&', id.to_string())))));
    }
  }
  if let Some(id) = inner.strip_prefix("@!").or_else(|| inner.strip_prefix('@')) {
    if digits(id) {
      return Some((len, Angle::Mention(format!("@{}", names.user(id).unwrap_or_else(|| "unknown-user".into())), Some(('@', id.to_string())))));
    }
  }
  if let Some(id) = inner.strip_prefix('#') {
    if digits(id) {
      return Some((len, Angle::Mention(format!("#{}", names.channel(id).unwrap_or_else(|| "unknown".into())), Some(('#', id.to_string())))));
    }
  }
  let animated = inner.starts_with("a:");
  if let Some(rest) = inner.strip_prefix("a:").or_else(|| inner.strip_prefix(':')) {
    let mut p = rest.splitn(2, ':');
    if let (Some(name), Some(id)) = (p.next(), p.next()) {
      if digits(id) {
        let url = format!("https://cdn.discordapp.com/emojis/{id}.{}?size=96", if animated { "gif" } else { "webp" });
        return Some((len, Angle::Emoji(format!(":{name}:"), url)));
      }
    }
  }
  if let Some(rest) = inner.strip_prefix("t:") {
    let unix: i64 = rest.split(':').next()?.parse().ok()?;
    let style = rest.split(':').nth(1).unwrap_or("f");
    return Some((len, Angle::Time(timestamp(unix, style))));
  }
  if let Some(rest) = inner.strip_prefix('/') {
    if let Some((name, _)) = rest.split_once(':') {
      return Some((len, Angle::Mention(format!("/{name}"), None)));
    }
  }
  if inner.starts_with("http://") || inner.starts_with("https://") {
    return Some((len, Angle::Url(inner.to_string())));
  }
  None
}

fn masked_link(s: &str) -> Option<(usize, &str, &str)> {
  let close = s.find("](")?;
  let label = &s[1..close];
  if label.contains('\n') || label.is_empty() {
    return None;
  }
  let rest = &s[close + 2..];
  let end = rest.find(')')?;
  let url = rest[..end].trim_matches(['<', '>']);
  if !(url.starts_with("http://") || url.starts_with("https://")) {
    return None;
  }
  Some((close + 2 + end + 1, label, url))
}

fn timestamp(unix: i64, style: &str) -> String {
  use chrono::{Local, TimeZone};
  let Some(t) = Local.timestamp_opt(unix, 0).single() else { return unix.to_string() };
  match style {
    "t" => t.format("%H:%M").to_string(),
    "T" => t.format("%H:%M:%S").to_string(),
    "d" => t.format("%d/%m/%Y").to_string(),
    "D" => t.format("%-d %B %Y").to_string(),
    "F" => t.format("%A, %-d %B %Y %H:%M").to_string(),
    "R" => {
      let secs = unix - chrono::Utc::now().timestamp();
      let (n, unit) = match secs.abs() {
        s if s < 60 => (s, "second"),
        s if s < 3600 => (s / 60, "minute"),
        s if s < 86400 => (s / 3600, "hour"),
        s if s < 86400 * 30 => (s / 86400, "day"),
        s if s < 86400 * 365 => (s / (86400 * 30), "month"),
        s => (s / (86400 * 365), "year"),
      };
      let pl = if n == 1 { "" } else { "s" };
      if secs >= 0 { format!("in {n} {unit}{pl}") } else { format!("{n} {unit}{pl} ago") }
    }
    _ => t.format("%-d %B %Y %H:%M").to_string(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  struct N;
  impl Names for N {
    fn user(&self, _: &str) -> Option<String> {
      Some("bob".into())
    }
    fn channel(&self, _: &str) -> Option<String> {
      Some("general".into())
    }
    fn role(&self, _: &str) -> Option<String> {
      None
    }
  }

  #[test]
  fn styles() {
    let l = inline("a **b** *c* __u__ ~~s~~ `x` <@1> <#2> https://x.y/z.", &N);
    assert_eq!(l.text, "a b c u s x @bob #general https://x.y/z.");
    assert!(l.runs.iter().any(|(r, s)| s.bold && &l.text[r.clone()] == "b"));
    assert!(l.runs.iter().any(|(r, s)| s.italic && &l.text[r.clone()] == "c"));
    assert_eq!(l.links[0].1, "https://x.y/z");
  }

  #[test]
  fn snake_case_is_not_italic() {
    assert_eq!(inline("some_snake_case", &N).runs.len(), 1);
  }

  #[test]
  fn blocks() {
    let b = parse("hi\n> quote\n```rs\nfn x(){}\n```\n# Head", &N);
    assert!(matches!(b[0], Block::Text(_)));
    assert!(matches!(b[1], Block::Quote(_)));
    assert!(matches!(&b[2], Block::Code(c) if c == "fn x(){}"));
    assert!(matches!(b[3], Block::Heading(1, _)));
  }
}
