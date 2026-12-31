//! Talking to the bot helper: REST for loads and actions, one WebSocket for live events.
//! All network work runs on a tokio runtime; GPUI tasks just await the JoinHandles.

use std::{sync::OnceLock, time::Duration};

use anyhow::{Context as _, Result, anyhow};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::{runtime::Runtime, sync::mpsc};

static RT: OnceLock<Runtime> = OnceLock::new();

pub fn rt() -> &'static Runtime {
  RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().thread_name("up-net").build().expect("tokio"))
}

#[derive(Clone)]
pub struct Api {
  pub base: String,
  key: String,
  http: reqwest::Client,
}

/// What the bot says to the wrong key.
pub const WRONG_KEY: &str = "That key isn't the one this bot uses.";

fn cfg(name: &str) -> Option<String> {
  crate::paths::config_value(name)
}

impl Api {
  /// The bot helper's address and key: <config dir>/{api,key}, or UP_API / UP_KEY. The address defaults to this PC.
  pub fn from_config() -> Result<Self> {
    let base = std::env::var("UP_API").ok().or_else(|| cfg("api")).unwrap_or_else(|| "http://127.0.0.1:7380".into());
    let key = std::env::var("UP_KEY").ok().or_else(|| cfg("key")).context("No key for your bot helper yet.")?;
    Self::new(&base, key)
  }

  /// `base` can be typed loosely: "192.168.1.5:7380" works too.
  pub fn new(base: &str, key: String) -> Result<Self> {
    let base = tidy_address(base)?;
    let http = reqwest::Client::builder().pool_idle_timeout(Duration::from_secs(90)).tcp_nodelay(true).timeout(Duration::from_secs(30)).build()?;
    Ok(Api { base, key, http })
  }

  /// Remember the address and key for next time.
  pub fn save(&self) {
    let dir = crate::paths::config();
    let write = || -> std::io::Result<()> {
      std::fs::create_dir_all(&dir)?;
      std::fs::write(dir.join("api"), format!("{}\n", self.base))?;
      std::fs::write(dir.join("key"), format!("{}\n", self.key))?;
      #[cfg(unix)]
      {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir.join("key"), std::fs::Permissions::from_mode(0o600))?;
      }
      Ok(())
    };
    if let Err(e) = write() {
      log::warn!("couldn't save the address and key: {e}");
    }
  }

  pub fn key(&self) -> String {
    self.key.clone()
  }

  pub fn http(&self) -> reqwest::Client {
    self.http.clone()
  }

  async fn call<T: DeserializeOwned>(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<T> {
    let mut req = self.http.request(method, format!("{}/api{}", self.base, path)).bearer_auth(&self.key);
    if let Some(b) = body {
      req = req.json(&b);
    }
    let res = req.send().await?;
    let status = res.status();
    let bytes = res.bytes().await?;
    if status == reqwest::StatusCode::UNAUTHORIZED {
      return Err(anyhow!(WRONG_KEY));
    }
    if !status.is_success() {
      let msg = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v.get("error").and_then(|e| e.as_str()).map(String::from)).unwrap_or_else(|| status.to_string());
      return Err(anyhow!(msg));
    }
    Ok(serde_json::from_slice(&bytes)?)
  }

  /// Run on the network runtime; the returned future can be awaited from any executor.
  pub fn get<T: DeserializeOwned + Send + 'static>(&self, path: impl Into<String>) -> impl std::future::Future<Output = Result<T>> + Send + 'static {
    let (api, path) = (self.clone(), path.into());
    let h = rt().spawn(async move { api.call::<T>(reqwest::Method::GET, &path, None).await });
    async move { h.await.map_err(|e| anyhow!(e))? }
  }

  pub fn send(&self, method: reqwest::Method, path: impl Into<String>, body: Option<Value>) -> impl std::future::Future<Output = Result<Value>> + Send + 'static {
    let (api, path) = (self.clone(), path.into());
    let h = rt().spawn(async move { api.call::<Value>(method, &path, body).await });
    async move { h.await.map_err(|e| anyhow!(e))? }
  }

  /// Fire-and-forget action; failures are reported through `errors`.
  pub fn act(&self, method: reqwest::Method, path: impl Into<String>, body: Option<Value>, errors: mpsc::UnboundedSender<Value>) {
    let f = self.send(method, path, body);
    rt().spawn(async move {
      if let Err(e) = f.await {
        let _ = errors.send(serde_json::json!({ "t": "error", "error": e.to_string() }));
      }
    });
  }

  /// Keep a WebSocket to V1 open forever; every event goes into `tx`. Reconnects with backoff.
  pub fn live(&self, tx: mpsc::UnboundedSender<Value>) {
    let url = format!("{}/?k={}", self.base.replacen("http", "ws", 1), self.key);
    rt().spawn(async move {
      let mut delay = 500u64;
      loop {
        match tokio_tungstenite::connect_async(url.as_str()).await {
          Ok((mut ws, _)) => {
            delay = 500;
            let _ = tx.send(serde_json::json!({ "t": "_up" }));
            while let Some(Ok(msg)) = ws.next().await {
              if let tokio_tungstenite::tungstenite::Message::Text(t) = msg {
                if let Ok(v) = serde_json::from_str::<Value>(&t) {
                  if tx.send(v).is_err() {
                    return;
                  }
                }
              }
            }
            let _ = tx.send(serde_json::json!({ "t": "_down" }));
          }
          Err(e) => log::warn!("v1 socket: {e}"),
        }
        tokio::time::sleep(Duration::from_millis(delay)).await;
        delay = (delay * 2).min(8000);
      }
    });
  }
}

/// "192.168.1.5:7380/" → "http://192.168.1.5:7380"
fn tidy_address(typed: &str) -> Result<String> {
  let s = typed.trim();
  let s = if s.contains("://") { s.to_string() } else { format!("http://{s}") };
  let s = s.trim_end_matches('/').to_string();
  match reqwest::Url::parse(&s) {
    Ok(u) if matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()) && !s.contains(char::is_whitespace) => Ok(s),
    _ => Err(anyhow!("That address doesn't look right. It should be like http://127.0.0.1:7380")),
  }
}

#[cfg(test)]
mod tests {
  use super::tidy_address;

  #[test]
  fn addresses_are_tidied() {
    for (typed, want) in [(" 192.168.1.5:7380/ ", "http://192.168.1.5:7380"), ("http://127.0.0.1:7380", "http://127.0.0.1:7380"), ("https://bot.example/x/", "https://bot.example/x"), ("localhost:7380", "http://localhost:7380")] {
      assert_eq!(tidy_address(typed).unwrap(), want);
    }
    for bad in ["", "   ", "ftp://x", "http://", "not an address"] {
      assert!(tidy_address(bad).is_err(), "{bad:?} should be refused");
    }
  }
}

/// Standard base64 (for uploads; V1 takes files as base64 in JSON).
pub fn b64(data: &[u8]) -> String {
  const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
  for c in data.chunks(3) {
    let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
    out.push(T[(n >> 18) as usize & 63] as char);
    out.push(T[(n >> 12) as usize & 63] as char);
    out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
    out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
  }
  out
}
