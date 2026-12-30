//! `UP_BENCH=1`: switch through channels by itself and print how long each switch takes to
//! reach the screen (click → the frame after the new channel is drawn), plus memory.

use std::time::{Duration, Instant};

use gpui::{Context, Entity, Window};

use crate::{store::{Kind, Store}, ui::Root};

fn rss_mb() -> f64 {
  std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find(|l| l.starts_with("VmRSS")).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())).unwrap_or(0.) / 1024.
}

pub fn run(store: Entity<Store>, window: &mut Window, cx: &mut Context<Root>) {
  let chans: Vec<u64> = store.read(cx).guilds.iter().take(4).flat_map(|g| g.channels.iter().filter(|c| matches!(c.kind, Kind::Text | Kind::News)).take(8).map(|c| c.id).collect::<Vec<_>>()).collect();
  #[cfg(feature = "prof")]
  gpui::set_trace_enabled(true);
  cx.spawn_in(window, async move |_, cx| {
    cx.background_executor().timer(Duration::from_secs(3)).await;
    let mut times = vec![];
    #[cfg(feature = "prof")]
    let mut draws: Vec<(f64, f64, f64, f64)> = vec![];
    for pass in 0..2 {
      for &c in &chans {
        let t0 = Instant::now();
        #[cfg(feature = "prof")]
        let mut col = gpui::FrameTimingCollector::new();
        let done = std::rc::Rc::new(std::cell::Cell::new(None::<Duration>));
        let d2 = done.clone();
        cx.update(|window, cx| {
          store.update(cx, |s, cx| s.open_channel(c, cx));
          window.on_next_frame(move |window, _| {
            window.on_next_frame(move |_, _| d2.set(Some(t0.elapsed())));
          });
        })
        .ok();
        // first pass loads history; second pass measures switching between loaded channels
        cx.background_executor().timer(Duration::from_millis(if pass == 0 { 900 } else { 350 })).await;
        if pass == 1 {
          if let Some(d) = done.get() {
            times.push(d.as_secs_f64() * 1000.);
          }
          #[cfg(feature = "prof")]
          if let Some(f) = col.collect_unseen().into_iter().find_map(|e| if let gpui::FrameEvent::Draw(f) = e { Some(f) } else { None }) {
            let ms = |d: Duration| d.as_secs_f64() * 1000.;
            draws.push((ms(f.draw_end - f.draw_start), ms(f.phases.request_layout), ms(f.phases.prepaint), ms(f.phases.paint)));
          }
        }
      }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let q = |p: f64| times.get(((times.len() as f64 - 1.) * p).round() as usize).copied().unwrap_or(0.);
    #[cfg(feature = "prof")]
    {
      let n = draws.len().max(1) as f64;
      let avg = |k: usize| draws.iter().map(|d| [d.0, d.1, d.2, d.3][k]).sum::<f64>() / n;
      let worst = draws.iter().map(|d| d.0).fold(0., f64::max);
      eprintln!("DRAW frames={} avg={:.2}ms (layout {:.2} / prepaint {:.2} / paint {:.2}) worst={:.2}ms", draws.len(), avg(0), avg(1), avg(2), avg(3), worst);
    }
    eprintln!("BENCH switches={} median={:.1}ms p90={:.1}ms max={:.1}ms rss={:.0}MB", times.len(), q(0.5), q(0.9), q(1.0), rss_mb());
    std::process::exit(0);
  })
  .detach();
}
