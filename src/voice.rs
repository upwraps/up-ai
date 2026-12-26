// Native voice for DiscordGPUIBotClient (ported from V1 Client's voice.rs, Tauri parts removed).
// Mic (cpal, 48 kHz mono) -> 20 ms frames -> gate / push-to-talk -> Opus -> WebSocket [2, opus..] -> V1 on the Pi.
// WebSocket [1, uid(8 BE), opus..] -> per-user Opus decoder -> per-user jitter buffer -> mixed in the cpal output callback.
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::mpsc as tmpsc;
use tokio_tungstenite::tungstenite::Message;

const RATE: u32 = 48_000;
const FRAME: usize = 960; // 20 ms
// per-speaker cushion (stereo samples): starts at 60 ms; each hiccup (ran dry, audio back within 400 ms) adds 20 ms up to 200 ms; eases back after 20 s clean
const PRE0: usize = 2880 * 2;
const PREMAX: usize = 9600 * 2;
const STEP: usize = 960 * 2;
const MAX: usize = 19200 * 2;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub mode: String, // "open" (voice activity) or "ptt"
    pub key: String,  // KeyboardEvent.code, or Mouse1/Mouse3/Mouse4
    pub muted: bool,
    pub deaf: bool,
    pub threshold: f32, // dBFS gate for open mic
    pub gains: HashMap<String, f32>,
    pub noise: bool, // RNNoise suppression on the mic
    pub input: Option<String>,  // device name, None = system default
    pub output: Option<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { mode: "open".into(), key: "Backquote".into(), muted: false, deaf: false, threshold: -50.0, gains: HashMap::new(), noise: true, input: None, output: None }
    }
}

struct UserBuf { q: VecDeque<f32>, on: bool, pre: usize, dry: Option<Instant>, ok: Instant }

pub struct Shared {
    settings: Mutex<Settings>,
    held: AtomicBool,
    sending: AtomicBool,
    level: AtomicU32, // f32 bits, dBFS
    active: AtomicBool,
    users: Mutex<HashMap<u64, UserBuf>>,
    events: Mutex<Vec<Value>>,
    share: Mutex<VecDeque<f32>>,   // one app's audio, mixed into what you send
    sb: Mutex<VecDeque<f32>>,      // soundboard: mono 48 kHz, mixed into what you send
    sb_me: Mutex<VecDeque<f32>>,   // soundboard: stereo copy for your own ears
    sharing: AtomicBool,
    ticks: AtomicU32, // output callbacks run (a stuck output stream shows as no change)
    dry: AtomicU32, // times a speaker's buffer ran out while the call played (logged by the net loop)
}
impl Shared {
    fn event(&self, v: Value) { self.events.lock().push(v); }
}

struct Session { tx: tmpsc::UnboundedSender<Message>, stop: Arc<AtomicBool> }

pub struct Voice { api: String, key: String, sh: Arc<Shared>, sess: Mutex<Option<Session>> }

impl Voice {
    pub fn new(api: String, key: String) -> Self {
        Voice {
            api, key, sess: Mutex::new(None),
            sh: Arc::new(Shared {
                settings: Mutex::new(Settings::default()), held: AtomicBool::new(false), sending: AtomicBool::new(false),
                level: AtomicU32::new((-100f32).to_bits()), active: AtomicBool::new(false),
                users: Mutex::new(HashMap::new()), events: Mutex::new(Vec::new()), share: Mutex::new(VecDeque::new()), sb: Mutex::new(VecDeque::new()), sb_me: Mutex::new(VecDeque::new()), sharing: AtomicBool::new(false), dry: AtomicU32::new(0), ticks: AtomicU32::new(0),
            }),
        }
    }
    pub fn shared(&self) -> Arc<Shared> { self.sh.clone() }
}

fn stop_session(sh: &Shared, s: Session) {
    s.stop.store(true, Ordering::SeqCst);
    let _ = s.tx.send(Message::Close(None));
    sh.active.store(false, Ordering::SeqCst);
    sh.sending.store(false, Ordering::SeqCst);
    sh.users.lock().clear();
}

pub fn voice_join(voice: &Voice, channel_id: String) -> Result<(), String> {
    let join = Message::Text(json!({ "t": "join", "channelId": channel_id }).to_string());
    let mut sess = voice.sess.lock();
    if let Some(s) = sess.as_ref() {
        if !s.stop.load(Ordering::SeqCst) { let _ = s.tx.send(join); return Ok(()); }
    }
    let (tx, rx) = tmpsc::unbounded_channel::<Message>();
    let stop = Arc::new(AtomicBool::new(false));
    let sh = voice.sh.clone();
    sh.active.store(true, Ordering::SeqCst);
    let url = format!("{}/?k={}", voice.api.replacen("http", "ws", 1), voice.key);
    crate::api::rt().spawn(net(url, rx, sh.clone(), stop.clone()));
    let txa = tx.clone();
    let st = stop.clone();
    std::thread::Builder::new().name("v1-audio".into()).spawn(move || {
        if let Err(e) = audio(sh.clone(), txa, st.clone()) {
            sh.event(json!({ "t": "error", "error": format!("audio: {e}") }));
            st.store(true, Ordering::SeqCst);
        }
    }).map_err(|e| e.to_string())?;
    let _ = tx.send(join);
    *sess = Some(Session { tx, stop });
    Ok(())
}

pub fn voice_leave(voice: &Voice) {
    if let Some(s) = voice.sess.lock().take() {
        let _ = s.tx.send(Message::Text(json!({ "t": "leave" }).to_string()));
        stop_session(&voice.sh, s);
    }
}

pub fn voice_set(voice: &Voice, settings: Settings) {
    *voice.sh.settings.lock() = settings;
}

async fn net(url: String, mut rx: tmpsc::UnboundedReceiver<Message>, sh: Arc<Shared>, stop: Arc<AtomicBool>) {
    let ws = match tokio_tungstenite::connect_async(url.as_str()).await {
        Ok((ws, _)) => ws,
        Err(e) => { sh.event(json!({ "t": "error", "error": format!("voice socket: {e}") })); stop.store(true, Ordering::SeqCst); sh.event(json!({ "t": "ended" })); return; }
    };
    let (mut wr, mut rd) = ws.split();
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            let close = matches!(m, Message::Close(_));
            if wr.send(m).await.is_err() || close { break; }
        }
    });
    let mut decoders: HashMap<u64, opus::Decoder> = HashMap::new();
    let mut pcm = vec![0f32; 5760 * 2];
    let mut joined = false;
    // diagnostics (stderr → ~/.cache/v1-native/client.log): gaps in a speaker's packets, buffer underruns
    let mut last_pkt: HashMap<u64, Instant> = HashMap::new();
    let mut last_log = Instant::now();
    let mut pkts = 0u32;
    while let Some(Ok(m)) = rd.next().await {
        if last_log.elapsed() > Duration::from_secs(10) {
            let dry = sh.dry.swap(0, Ordering::Relaxed);
            if sh.ticks.swap(0, Ordering::Relaxed) == 0 { eprintln!("{} voice: output stream stalled (no callbacks for 10 s)", chrono::Local::now().format("%H:%M:%S")); }
            if dry > 0 { eprintln!("{} voice: {pkts} packets in 10 s, {dry} underruns", chrono::Local::now().format("%H:%M:%S")); }
            pkts = 0; last_log = Instant::now();
        }
        if stop.load(Ordering::SeqCst) { break; }
        match m {
            Message::Binary(b) if b.len() > 9 && b[0] == 1 => {
                if sh.settings.lock().deaf { continue; }
                let uid = u64::from_be_bytes(b[1..9].try_into().unwrap());
                pkts += 1;
                if let Some(t) = last_pkt.insert(uid, Instant::now()) {
                    let gap = t.elapsed();
                    if gap > Duration::from_millis(100) && gap < Duration::from_millis(600) { eprintln!("{} voice: {uid} gap {} ms mid-speech", chrono::Local::now().format("%H:%M:%S"), gap.as_millis()); }
                }
                let dec = decoders.entry(uid).or_insert_with(|| opus::Decoder::new(RATE, opus::Channels::Stereo).expect("opus decoder"));
                let n = match dec.decode_float(&b[9..], &mut pcm, false) { Ok(n) => n, Err(_) => continue };
                let mut users = sh.users.lock();
                let u = users.entry(uid).or_insert_with(|| UserBuf { q: VecDeque::with_capacity(MAX), on: false, pre: PRE0, dry: None, ok: Instant::now() });
                if let Some(t) = u.dry.take() { if t.elapsed() < Duration::from_millis(400) { u.pre = (u.pre + STEP).min(PREMAX); u.ok = Instant::now(); } }
                else if u.pre > PRE0 && u.ok.elapsed() > Duration::from_secs(20) { u.pre -= STEP; u.ok = Instant::now(); }
                u.q.extend(&pcm[..n * 2]);
                if u.q.len() > u.pre + 7200 * 2 { let cut = u.q.len() - (u.pre + 960 * 2); u.q.drain(..cut); }
            }
            Message::Text(t) => {
                let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                match v["t"].as_str() {
                    Some("voice") => {
                        if v["v"].is_null() { if joined { break; } } else { joined = true; }
                    }
                    Some("error") => sh.event(json!({ "t": "error", "error": v["error"] })),
                    _ => {}
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    stop.store(true, Ordering::SeqCst);
    sh.active.store(false, Ordering::SeqCst);
    sh.sending.store(false, Ordering::SeqCst);
    sh.users.lock().clear();
    writer.abort();
    sh.event(json!({ "t": "ended" }));
}

fn audio(sh: Arc<Shared>, tx: tmpsc::UnboundedSender<Message>, stop: Arc<AtomicBool>) -> Result<(), String> {
    let host = cpal::default_host();
    let (want_in, want_out) = { let s = sh.settings.lock(); (s.input.clone(), s.output.clone()) };
    let pick_in = want_in.clone().and_then(|n| host.input_devices().ok()?.find(|d| d.name().ok().as_deref() == Some(n.as_str())));
    let pick_out = want_out.and_then(|n| host.output_devices().ok()?.find(|d| d.name().ok().as_deref() == Some(n.as_str())));
    // a raw hw: device only takes its own sample format; its plughw: twin converts, and the system default always works
    let plug_in = want_in.as_deref().and_then(|n| n.strip_prefix("hw:")).and_then(|r| host.input_devices().ok()?.find(|d| d.name().ok().as_deref() == Some(format!("plughw:{r}").as_str())));
    let mut inputs: Vec<cpal::Device> = pick_in.into_iter().chain(plug_in).chain(host.default_input_device()).collect();
    if inputs.is_empty() { return Err("no microphone".into()); }
    let output = pick_out.or_else(|| host.default_output_device()).ok_or("no output device")?;

    // ---- output: mix every speaker's buffer
    let osh = sh.clone();
    let ocfg = cpal::StreamConfig { channels: 2, sample_rate: cpal::SampleRate(RATE), buffer_size: cpal::BufferSize::Fixed(1024) }; // 480 made PipeWire run 64-sample cycles: crackle on a busy CPU / Bluetooth
    let mix = move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
        data.fill(0.0);
        osh.ticks.fetch_add(1, Ordering::Relaxed);
        let (deaf, gains) = { let s = osh.settings.lock(); (s.deaf, s.gains.clone()) };
        if deaf { return; }
        let mut users = osh.users.lock();
        for (uid, u) in users.iter_mut() {
            if !u.on { if u.q.len() >= u.pre { u.on = true; } else { continue; } }
            let g = gains.get(&uid.to_string()).copied().unwrap_or(1.0);
            let n = data.len().min(u.q.len());
            for (d, s) in data[..n].iter_mut().zip(u.q.drain(..n)) { *d += s * g; }
            if n < data.len() { u.on = false; u.dry = Some(Instant::now()); osh.dry.fetch_add(1, Ordering::Relaxed); } // ran dry: build a cushion again
        }
        // soft knee above 0.9 instead of a hard clamp: loud or overlapping speakers round off, no crackle
        { // your own copy of soundboard sounds (quieter)
            let mut q = osh.sb_me.lock();
            for d in data.iter_mut() { match q.pop_front() { Some(x) => *d += x * 0.5, None => break } }
        }
        for d in data.iter_mut() { let a = d.abs(); if a > 0.9 { *d = d.signum() * (0.9 + 0.1 * ((a - 0.9) / 0.1).tanh()); } }
    };
    let err = |e| eprintln!("v1 audio: {e}");
    let build_out = || output.build_output_stream(&ocfg, mix.clone(), err, None)
        .or_else(|_| output.build_output_stream(&cpal::StreamConfig { buffer_size: cpal::BufferSize::Default, ..ocfg.clone() }, mix.clone(), err, None))
        .map_err(|e| format!("output: {e}"));
    let mut ostream = build_out()?;

    // ---- input: hand mono samples to the encoder loop below
    let (mtx, mrx) = mpsc::channel::<Vec<f32>>();
    let try_cfg = |ch: u16, buf: cpal::BufferSize| cpal::StreamConfig { channels: ch, sample_rate: cpal::SampleRate(RATE), buffer_size: buf };
    let mut istream = None;
    let picked = inputs.first().and_then(|d| d.name().ok());
    'devs: for input in inputs.drain(..) {
        let def_ch = input.default_input_config().map(|c| c.channels()).unwrap_or(2);
        for (ch, buf) in [(1, cpal::BufferSize::Fixed(1024)), (1, cpal::BufferSize::Default), (def_ch, cpal::BufferSize::Default)] {
            let m = mtx.clone();
            let cb = move |data: &[f32], _: &cpal::InputCallbackInfo| {
                let mono: Vec<f32> = if ch == 1 { data.to_vec() } else { data.chunks(ch as usize).map(|c| c.iter().sum::<f32>() / ch as f32).collect() };
                let _ = m.send(mono);
            };
            if let Ok(s) = input.build_input_stream(&try_cfg(ch, buf), cb, err, None) {
                let got = input.name().ok();
                if got != picked { sh.event(json!({ "t": "error", "error": format!("Couldn't open {}, using {} instead", picked.clone().unwrap_or_default(), got.unwrap_or_default()) })); }
                istream = Some(s); break 'devs;
            }
        }
    }
    let istream = istream.ok_or("could not open the microphone at 48 kHz")?;
    ostream.play().map_err(|e| e.to_string())?;
    istream.play().map_err(|e| e.to_string())?;

    let mut enc = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).map_err(|e| e.to_string())?;
    let _ = enc.set_bitrate(opus::Bitrate::Bits(64_000));
    let _ = enc.set_inband_fec(true);
    let mut acc: Vec<f32> = Vec::with_capacity(FRAME * 4);
    let mut out = vec![0u8; 4000];
    let mut gate_until = std::time::Instant::now();
    let mut dn = nnnoiseless::DenoiseState::new();
    let mut dn_out = [0f32; 480];
    let mut was_sending = false;
    // the output stream can die quietly (ALSA/PipeWire error): no callbacks = you hear nothing. Rebuild it.
    let (mut seen_ticks, mut tick_at) = (0u32, Instant::now());
    while !stop.load(Ordering::SeqCst) {
        let tk = sh.ticks.load(Ordering::Relaxed);
        if tk != seen_ticks { seen_ticks = tk; tick_at = Instant::now(); }
        else if tick_at.elapsed() > Duration::from_secs(2) {
            eprintln!("{} voice: output stopped, rebuilding it", chrono::Local::now().format("%H:%M:%S"));
            tick_at = Instant::now();
            if let Ok(o) = build_out() { if o.play().is_ok() { ostream = o; } }
        }
        let chunk = match mrx.recv_timeout(Duration::from_millis(100)) { Ok(c) => c, Err(mpsc::RecvTimeoutError::Timeout) => continue, Err(_) => break };
        acc.extend_from_slice(&chunk);
        while acc.len() >= FRAME {
            let mut frame: Vec<f32> = acc.drain(..FRAME).collect();
            if sh.settings.lock().noise { // RNNoise wants 480-sample frames in i16 range
                for half in frame.chunks_mut(480) {
                    let scaled: Vec<f32> = half.iter().map(|v| v * 32767.0).collect();
                    dn.process_frame(&mut dn_out, &scaled);
                    for (d, s) in half.iter_mut().zip(dn_out.iter()) { *d = s / 32767.0; }
                }
            }
            let rms = (frame.iter().map(|v| v * v).sum::<f32>() / FRAME as f32).sqrt();
            let db = 20.0 * (rms + 1e-9).log10();
            sh.level.store(db.to_bits(), Ordering::Relaxed);
            let (mode, muted, deaf, thr) = { let s = sh.settings.lock(); (s.mode.clone(), s.muted, s.deaf, s.threshold) };
            let now = std::time::Instant::now();
            if db > thr { gate_until = now + Duration::from_millis(350); }
            let mic_on = !muted && !deaf && if mode == "ptt" { sh.held.load(Ordering::Relaxed) } else { now < gate_until };
            let sharing = sh.sharing.load(Ordering::Relaxed);
            if !mic_on && sharing { for v in frame.iter_mut() { *v = 0.0; } } // only the app's audio
            if sharing { // mix the shared app's audio in
                let mut q = sh.share.lock();
                for v in frame.iter_mut() { if let Some(x) = q.pop_front() { *v = (*v + x).clamp(-1.0, 1.0); } }
                if q.len() > 48000 { let cut = q.len() - 9600; q.drain(..cut); }
            }
            let sb_on = { // soundboard sound playing: mix it in, send even when the mic is gated
                let mut q = sh.sb.lock();
                if q.is_empty() { false } else {
                    if !mic_on && !sharing { for v in frame.iter_mut() { *v = 0.0; } }
                    for v in frame.iter_mut() { if let Some(x) = q.pop_front() { *v = (*v + x).clamp(-1.0, 1.0); } }
                    true
                }
            };
            let tx_on = mic_on || sharing || sb_on;
            if tx_on != was_sending {
                was_sending = tx_on;
                sh.sending.store(tx_on, Ordering::Relaxed);
                if !tx_on { let _ = tx.send(Message::Text(json!({ "t": "talkEnd" }).to_string())); }
            }
            if !tx_on { continue; }
            if let Ok(n) = enc.encode_float(&frame, &mut out) {
                let mut b = Vec::with_capacity(n + 1);
                b.push(2u8);
                b.extend_from_slice(&out[..n]);
                let _ = tx.send(Message::Binary(b));
            }
        }
    }
    drop(istream);
    drop(ostream);
    sh.sending.store(false, Ordering::Relaxed);
    Ok(())
}

impl Shared {
    /// One-off events (errors, "ended") since the last call.
    pub fn take_events(&self) -> Vec<Value> { std::mem::take(&mut *self.events.lock()) }
    pub fn sending(&self) -> bool { self.sending.load(Ordering::Relaxed) }
    pub fn level(&self) -> f32 { f32::from_bits(self.level.load(Ordering::Relaxed)) }
    pub fn active(&self) -> bool { self.active.load(Ordering::Relaxed) }
    pub fn settings(&self) -> Settings { self.settings.lock().clone() }
}

// ---- global push-to-talk (X11 via XRecord: sees keys and mouse buttons without grabbing them)
#[derive(PartialEq, Clone, Copy)]
enum Bind { Key(rdev::Key), Button(rdev::Button) }

fn bind_of(code: &str) -> Option<Bind> {
    use rdev::Key::*;
    let k = match code {
        "Mouse1" => return Some(Bind::Button(rdev::Button::Middle)),
        "Mouse3" => return Some(Bind::Button(rdev::Button::Unknown(8))),
        "Mouse4" => return Some(Bind::Button(rdev::Button::Unknown(9))),
        "Backquote" => BackQuote, "Minus" => Minus, "Equal" => Equal, "BracketLeft" => LeftBracket, "BracketRight" => RightBracket,
        "Semicolon" => SemiColon, "Quote" => Quote, "Backslash" => BackSlash, "IntlBackslash" => IntlBackslash, "Comma" => Comma,
        "Period" => Dot, "Slash" => Slash, "Space" => Space, "Tab" => Tab, "CapsLock" => CapsLock,
        "ShiftLeft" => ShiftLeft, "ShiftRight" => ShiftRight, "ControlLeft" => ControlLeft, "ControlRight" => ControlRight,
        "AltLeft" => Alt, "AltRight" => AltGr, "MetaLeft" => MetaLeft, "MetaRight" => MetaRight,
        "Insert" => Insert, "Home" => Home, "End" => End, "PageUp" => PageUp, "PageDown" => PageDown, "Delete" => Delete,
        "ScrollLock" => ScrollLock, "Pause" => Pause, "PrintScreen" => PrintScreen, "NumLock" => NumLock,
        "F1" => F1, "F2" => F2, "F3" => F3, "F4" => F4, "F5" => F5, "F6" => F6, "F7" => F7, "F8" => F8, "F9" => F9, "F10" => F10, "F11" => F11, "F12" => F12,
        "Digit0" => Num0, "Digit1" => Num1, "Digit2" => Num2, "Digit3" => Num3, "Digit4" => Num4, "Digit5" => Num5, "Digit6" => Num6, "Digit7" => Num7, "Digit8" => Num8, "Digit9" => Num9,
        "Numpad0" => Kp0, "Numpad1" => Kp1, "Numpad2" => Kp2, "Numpad3" => Kp3, "Numpad4" => Kp4, "Numpad5" => Kp5, "Numpad6" => Kp6, "Numpad7" => Kp7, "Numpad8" => Kp8, "Numpad9" => Kp9,
        "KeyA" => KeyA, "KeyB" => KeyB, "KeyC" => KeyC, "KeyD" => KeyD, "KeyE" => KeyE, "KeyF" => KeyF, "KeyG" => KeyG, "KeyH" => KeyH, "KeyI" => KeyI,
        "KeyJ" => KeyJ, "KeyK" => KeyK, "KeyL" => KeyL, "KeyM" => KeyM, "KeyN" => KeyN, "KeyO" => KeyO, "KeyP" => KeyP, "KeyQ" => KeyQ, "KeyR" => KeyR,
        "KeyS" => KeyS, "KeyT" => KeyT, "KeyU" => KeyU, "KeyV" => KeyV, "KeyW" => KeyW, "KeyX" => KeyX, "KeyY" => KeyY, "KeyZ" => KeyZ,
        _ => return None,
    };
    Some(Bind::Key(k))
}

pub fn start_ptt(sh: Arc<Shared>) {
    std::thread::Builder::new().name("v1-ptt".into()).spawn(move || {
        let res = rdev::listen(move |ev| {
            let (b, down) = match ev.event_type {
                rdev::EventType::KeyPress(k) => (Bind::Key(k), true),
                rdev::EventType::KeyRelease(k) => (Bind::Key(k), false),
                rdev::EventType::ButtonPress(b) => (Bind::Button(b), true),
                rdev::EventType::ButtonRelease(b) => (Bind::Button(b), false),
                _ => return,
            };
            let want = bind_of(&sh.settings.lock().key);
            if want == Some(b) { sh.held.store(down, Ordering::Relaxed); }
        });
        if let Err(e) = res { eprintln!("v1 push-to-talk unavailable: {e:?}"); }
    }).expect("ptt thread");
}

pub fn audio_devices() -> Value {
    let host = cpal::default_host();
    let names = |it: Option<Vec<cpal::Device>>| -> Vec<String> { it.unwrap_or_default().iter().filter_map(|d| d.name().ok()).collect() };
    json!({
        "inputs": names(host.input_devices().ok().map(|i| i.collect())),
        "outputs": names(host.output_devices().ok().map(|i| i.collect())),
    })
}

// ---- share one app's audio into the call (PipeWire: capture that app's output stream only, so the call isn't echoed back)
pub fn audio_apps() -> Value {
    let out = std::process::Command::new("pw-dump").output().ok();
    let mut apps = vec![];
    if let Some(o) = out {
        if let Ok(v) = serde_json::from_slice::<Value>(&o.stdout) {
            for n in v.as_array().into_iter().flatten() {
                let p = &n["info"]["props"];
                if p["media.class"].as_str() != Some("Stream/Output/Audio") { continue; }
                let app = p["application.name"].as_str().unwrap_or("").to_string();
                if app.eq_ignore_ascii_case("v1-client") || app.eq_ignore_ascii_case("DiscordGPUIBotClient") || app.is_empty() && p["node.name"].as_str().unwrap_or("").contains("v1") { continue; }
                apps.push(json!({ "id": n["id"], "app": app, "media": p["media.name"].as_str().unwrap_or("") }));
            }
        }
    }
    json!(apps)
}

static SHARE_PID: std::sync::Mutex<Option<u32>> = std::sync::Mutex::new(None);
/// Custom soundboard: decode a file with ffmpeg (48 kHz mono f32) and queue it into the call.
pub fn play_sound(voice: &Voice, path: std::path::PathBuf) {
    let sh = voice.sh.clone();
    std::thread::Builder::new().name("v1-sb".into()).spawn(move || {
        let Ok(out) = std::process::Command::new("ffmpeg").args(["-v", "quiet", "-i"]).arg(&path).args(["-f", "f32le", "-ac", "1", "-ar", "48000", "-"]).output() else {
            sh.event(json!({ "t": "error", "error": "Soundboard needs ffmpeg" }));
            return;
        };
        let pcm: Vec<f32> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        if pcm.is_empty() { return; }
        let gain = 0.7; // soundboard sounds are mastered loud
        sh.sb.lock().extend(pcm.iter().map(|x| x * gain));
        let mut me = sh.sb_me.lock();
        for x in &pcm { me.push_back(x * gain); me.push_back(x * gain); }
    }).ok();
}

pub fn stop_sounds(voice: &Voice) {
    voice.sh.sb.lock().clear();
    voice.sh.sb_me.lock().clear();
}

pub fn share_audio(voice: &Voice, id: Option<u64>) -> Result<bool, String> {
    if let Some(pid) = SHARE_PID.lock().unwrap().take() { let _ = std::process::Command::new("kill").arg(pid.to_string()).status(); }
    voice.sh.sharing.store(false, Ordering::SeqCst);
    voice.sh.share.lock().clear();
    let Some(id) = id else { return Ok(false) };
    let mut child = std::process::Command::new("pw-record")
        .args(["--target", &id.to_string(), "--rate", "48000", "--channels", "1", "--format", "f32", "-"])
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|e| format!("couldn't capture that app: {e}"))?;
    *SHARE_PID.lock().unwrap() = Some(child.id());
    let mut out = child.stdout.take().unwrap();
    let sh = voice.sh.clone();
    sh.sharing.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = [0u8; 3840];
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 { break; }
            let mut q = sh.share.lock();
            for c in buf[..n - n % 4].chunks_exact(4) { q.push_back(f32::from_le_bytes([c[0], c[1], c[2], c[3]]) * 0.8); }
        }
        sh.sharing.store(false, Ordering::SeqCst);
        let _ = child.wait();
    });
    Ok(true)
}
