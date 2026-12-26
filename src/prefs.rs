//! Tiny persisted settings in ~/.local/share/v1-native/prefs.json (written off the UI thread).

use std::{
  collections::HashMap,
  path::PathBuf,
  sync::{Mutex, OnceLock},
};

use serde_json::{Map, Value};

fn path() -> PathBuf {
  let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
  PathBuf::from(home).join(".local/share/v1-native/prefs.json")
}

fn data() -> &'static Mutex<Map<String, Value>> {
  static D: OnceLock<Mutex<Map<String, Value>>> = OnceLock::new();
  D.get_or_init(|| Mutex::new(std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()))
}

fn save() {
  let snapshot = Value::Object(data().lock().unwrap().clone());
  crate::api::rt().spawn_blocking(move || {
    let p = path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_vec(&snapshot).unwrap_or_default()).is_ok() {
      let _ = std::fs::rename(tmp, p);
    }
  });
}

pub fn get_u64(k: &str) -> Option<u64> {
  data().lock().unwrap().get(k).and_then(|v| v.as_str()).and_then(|s| s.parse().ok())
}

pub fn set_u64(k: &str, v: u64) {
  data().lock().unwrap().insert(k.into(), Value::String(v.to_string()));
  save();
}

pub fn get_map(k: &str) -> HashMap<u64, u64> {
  data()
    .lock()
    .unwrap()
    .get(k)
    .and_then(|v| v.as_object())
    .map(|o| o.iter().filter_map(|(a, b)| Some((a.parse().ok()?, b.as_str()?.parse().ok()?))).collect())
    .unwrap_or_default()
}

pub fn set_map(k: &str, m: &HashMap<u64, u64>) {
  let o: Map<String, Value> = m.iter().map(|(a, b)| (a.to_string(), Value::String(b.to_string()))).collect();
  data().lock().unwrap().insert(k.into(), Value::Object(o));
  save();
}

pub fn get_json(k: &str) -> Option<Value> {
  data().lock().unwrap().get(k).cloned()
}

pub fn set_json(k: &str, v: Value) {
  data().lock().unwrap().insert(k.into(), v);
  save();
}

pub fn get_bool(k: &str) -> Option<bool> {
  data().lock().unwrap().get(k).and_then(|v| v.as_bool())
}
