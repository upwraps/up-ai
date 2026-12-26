//! JSON shapes served by V1's client API (`client-api.js` inside the bot on the Pi).
//! Everything optional is defaulted so a new field on the server never breaks the client.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct User {
  pub id: String,
  pub name: String,
  pub username: String,
  pub tag: String,
  pub avatar: Option<String>,
  pub color: Option<String>,
  pub bot: bool,
  pub clan: Option<Clan>,
  pub platforms: Vec<String>,
  pub deco: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Activity {
  #[serde(rename = "type")]
  pub kind: i64,
  pub name: String,
  pub details: Option<String>,
  pub state: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Presence {
  pub status: String,
  pub activity: Option<Activity>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RoleChip {
  pub id: String,
  pub name: String,
  pub color: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Mutual {
  pub id: String,
  pub name: String,
  pub icon: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Profile {
  #[serde(flatten)]
  pub user: User,
  pub status: String,
  pub joined: Option<i64>,
  pub created: Option<i64>,
  pub custom: Option<String>,
  pub activity: Option<Activity>,
  pub banner: Option<String>,
  pub accent: Option<String>,
  pub roles: Vec<RoleChip>,
  pub mutual: Vec<Mutual>,
  #[serde(rename = "guildName")]
  pub guild_name: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Clan {
  pub tag: String,
  pub badge: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Channel {
  pub id: String,
  pub name: String,
  #[serde(rename = "type")]
  pub kind: i64,
  pub parent: Option<String>,
  pub pos: i64,
  pub last: Option<String>,
  pub topic: Option<String>,
  pub send: bool,
  pub thread: bool,
  pub private: bool,
  pub rules: bool,
  pub locked: bool,
  pub since: Option<i64>,
  pub manage: bool,
  #[serde(rename = "threadManage")]
  pub thread_manage: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Guild {
  pub id: String,
  pub name: String,
  pub icon: Option<String>,
  pub total: Option<u64>,
  pub online: Option<u64>,
  pub channels: Vec<Channel>,
  pub roles: HashMap<String, Value>,
  pub voice: HashMap<String, Vec<VoiceUser>>,
  pub emojis: Vec<GuildEmoji>,
  pub stickers: Vec<GuildSticker>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GuildEmoji {
  pub id: String,
  pub name: String,
  pub animated: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct GuildSticker {
  pub id: String,
  pub name: String,
  pub url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct VoiceUser {
  #[serde(flatten)]
  pub user: User,
  pub mute: bool,
  pub deaf: bool,
  pub stream: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct State {
  pub me: User,
  pub home: Option<String>,
  pub guilds: Vec<Guild>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Dm {
  pub id: String,
  pub user: User,
  pub last: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Dms {
  pub dms: Vec<Dm>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Role {
  pub id: String,
  pub name: String,
  pub color: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Member {
  #[serde(flatten)]
  pub user: User,
  pub status: String,
  pub hoist: Option<String>,
  pub activity: Option<String>,
  #[serde(rename = "actType")]
  pub act_type: Option<i64>,
  pub custom: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Members {
  pub roles: Vec<Role>,
  pub members: Vec<Member>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ReplyWire {
  pub id: String,
  pub author: Option<User>,
  pub content: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Attachment {
  pub id: String,
  pub url: String,
  pub proxy: Option<String>,
  pub name: String,
  pub size: u64,
  #[serde(rename = "type")]
  pub content_type: Option<String>,
  pub w: Option<u32>,
  pub h: Option<u32>,
  pub spoiler: bool,
  pub waveform: Option<String>,
  pub duration: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ReactionWire {
  pub key: String,
  pub name: Option<String>,
  pub id: Option<String>,
  pub animated: bool,
  pub count: u64,
  pub me: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Sticker {
  pub name: String,
  pub url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PollAnswer {
  pub id: u64,
  pub text: String,
  pub emoji: Option<EmojiWire>,
  pub count: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct EmojiWire {
  pub id: Option<String>,
  pub name: Option<String>,
  pub animated: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Poll {
  pub question: String,
  pub multi: bool,
  pub expires: Option<i64>,
  #[serde(rename = "final")]
  pub finalized: bool,
  pub answers: Vec<PollAnswer>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Mentions {
  pub users: HashMap<String, Value>,
  pub roles: HashMap<String, Value>,
  pub channels: HashMap<String, Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Message {
  pub id: String,
  #[serde(rename = "channelId")]
  pub channel_id: String,
  #[serde(rename = "guildId")]
  pub guild_id: Option<String>,
  #[serde(rename = "type")]
  pub kind: i64,
  pub system: bool,
  pub author: User,
  pub ts: i64,
  pub edited: Option<i64>,
  pub content: String,
  pub pinned: bool,
  pub nonce: Option<Value>,
  pub reply: Option<ReplyWire>,
  pub attachments: Vec<Attachment>,
  #[serde(rename = "voiceMsg")]
  pub voice_msg: bool,
  pub embeds: Vec<Value>,
  pub stickers: Vec<Sticker>,
  pub reactions: Vec<ReactionWire>,
  pub components: Vec<Value>,
  pub poll: Option<Poll>,
  pub mentions: Mentions,
  pub forwarded: Option<Vec<Forward>>,
  pub thread: Option<ThreadChip>,
  #[serde(rename = "mentionsMe")]
  pub mentions_me: bool,
  pub everyone: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Forward {
  pub content: String,
  pub embeds: Vec<Value>,
  pub attachments: Vec<Attachment>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ThreadChip {
  pub id: String,
  pub name: String,
  pub count: u64,
}

impl Message {
  pub fn nonce_str(&self) -> Option<String> {
    match &self.nonce {
      Some(Value::String(s)) => Some(s.clone()),
      Some(Value::Number(n)) => Some(n.to_string()),
      _ => None,
    }
  }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct MessagePage {
  pub messages: Vec<Message>,
}

/// Snowflake string → u64 (0 when unparsable).
pub fn sf(s: &str) -> u64 {
  s.parse().unwrap_or(0)
}

/// `#rrggbb` → `0xRRGGBB`.
pub fn hex(s: Option<&str>) -> Option<u32> {
  s.and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok())
}
