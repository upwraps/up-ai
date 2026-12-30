//! Where up's ai keeps its files, on every OS.
//!   Windows: %APPDATA%\up-ai\{config,data,cache}
//!   Linux/macOS: ~/.config/up-ai, ~/.local/share/up-ai, ~/.cache/up-ai
use std::path::PathBuf;

pub fn home() -> PathBuf {
  std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

#[cfg(windows)]
fn base() -> PathBuf {
  std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData").join("Roaming")).join("up-ai")
}

/// Settings you edit by hand: `api` (the bot helper's address) and `key`.
pub fn config() -> PathBuf {
  #[cfg(windows)]
  { base().join("config") }
  #[cfg(not(windows))]
  { home().join(".config").join("up-ai") }
}

/// Things the app saves for itself (preferences).
pub fn data() -> PathBuf {
  #[cfg(windows)]
  { base().join("data") }
  #[cfg(not(windows))]
  { home().join(".local").join("share").join("up-ai") }
}

/// Throwaway files (image cache, AI panel scratch, logs).
pub fn cache() -> PathBuf {
  #[cfg(windows)]
  { base().join("cache") }
  #[cfg(not(windows))]
  { home().join(".cache").join("up-ai") }
}

/// One line from a config file, trimmed; None if missing or empty.
pub fn config_value(name: &str) -> Option<String> {
  std::fs::read_to_string(config().join(name)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}
