// Stand-in for voice.rs when up's ai is built without the `voice` feature (the default).
// Same public surface, so the rest of the app compiles unchanged; joining voice just says it's off.
use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const OFF: &str = "Voice isn't in this build of up's ai (build with --features voice).";

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub mode: String,
    pub key: String,
    pub muted: bool,
    pub deaf: bool,
    pub threshold: f32,
    pub gains: HashMap<String, f32>,
    pub noise: bool,
    pub input: Option<String>,
    pub output: Option<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { mode: "open".into(), key: "Backquote".into(), muted: false, deaf: false, threshold: -50.0, gains: HashMap::new(), noise: true, input: None, output: None }
    }
}

#[derive(Default)]
pub struct Shared { settings: parking_lot::Mutex<Settings> }
impl Shared {
    pub fn take_events(&self) -> Vec<Value> { Vec::new() }
    pub fn sending(&self) -> bool { false }
    pub fn level(&self) -> f32 { -100.0 }
    pub fn active(&self) -> bool { false }
    pub fn settings(&self) -> Settings { self.settings.lock().clone() }
}

pub struct Voice { sh: Arc<Shared> }
impl Voice {
    pub fn new(_api: String, _key: String) -> Self { Voice { sh: Arc::new(Shared::default()) } }
    pub fn shared(&self) -> Arc<Shared> { self.sh.clone() }
}

pub fn voice_join(_voice: &Voice, _channel_id: String) -> Result<(), String> { Err(OFF.into()) }
pub fn voice_leave(_voice: &Voice) {}
pub fn voice_set(voice: &Voice, settings: Settings) { *voice.sh.settings.lock() = settings; }
pub fn start_ptt(_sh: Arc<Shared>) {}
pub fn audio_devices() -> Value { json!({ "inputs": [], "outputs": [] }) }
pub fn audio_apps() -> Value { json!([]) }
pub fn play_sound(_voice: &Voice, _path: std::path::PathBuf) {}
pub fn stop_sounds(_voice: &Voice) {}
pub fn share_audio(_voice: &Voice, _id: Option<u64>) -> Result<bool, String> { Err(OFF.into()) }
