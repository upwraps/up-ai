//! Talking to V1: REST for loads and actions, one WebSocket for live events.
//! All network work runs on a tokio runtime; GPUI tasks just await the JoinHandles.

use std::{path::PathBuf, sync::OnceLock, time::Duration};

use anyhow::{Context as _, Result, anyhow};
use futures_util::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::{runtime::Runtime, sync::mpsc};

static RT: OnceLock<Runtime> = OnceLock::new();

pub fn rt() -> &'static Runtime {
  RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().thread_name("v1-net").build().expect("tokio"))
}

#[derive(Clone)]
pub struct Api {
  pub base: String,
  key: String,
  http: reqwest::Client,
}

fn cfg(name: &str) -> Option<String> {
  let home = std::env::var("HOME").ok()?;
  std::fs::read_to_string(PathBuf::from(home).join(".config/v1-client").join(name)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl Api {
  /// Same config the WebKit client uses: ~/.config/v1-client/{api,key}, or V1_API / V1_KEY.
  pub fn from_config() -> Result<Self> {
    let base = std::env::var("V1_API").ok().or_else(|| cfg("api")).context("no V1 address (~/.config/v1-client/api)")?;
    let key = std::env::var("V1_KEY").ok().or_else(|| cfg("key")).context("no V1 key (~/.config/v1-client/key)")?;
    let http = reqwest::Client::builder().pool_idle_timeout(Duration::from_secs(90)).tcp_nodelay(true).timeout(Duration::from_secs(30)).build()?;
    Ok(Api { base: base.trim_end_matches('/').to_string(), key, http })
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
