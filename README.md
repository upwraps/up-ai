# V1 Client

**Experimental, designed to be adopted with an AI agent.** Expect to read the code and adapt it to your bot; an agent like Claude Code is the intended way to do that.

A native Discord client that lets a bot's owner use Discord *as the bot*. Written in Rust and drawn on the GPU with GPUI (gpui-fast): no browser engine. It uses the bot's normal token, so there's no self-botting and no user token anywhere.

The earlier WebKit (Tauri) version is in this repo's history, up to commit `87c6309`.

## What's in it

- **Chat:** servers, channels, threads and DMs, replies, inline markdown, embeds, reactions, mention and `:emoji:` autocomplete, text selection, image viewer, GIF / sticker / emoji picker, message logger, translate.
- **Looks like Discord:** the Onyx theme, Discord's sizes, profile popouts, and gg sans and Discord's icons if you supply them.
- **Voice:** native Opus with RNNoise, push-to-talk, a call view, and a soundboard that plays files from `~/Soundboard`.
- **Settings:** user settings and server settings.
- **AI panel:** Claude Code with only the bot's tools (plus web search and fetch).

## How it fits together

```
your discord.js bot process ──► server/client-api.js  (required inside the bot: one login)
        │                         HTTP + WebSocket on :7380, private network only, long random key
        ▼
   DiscordGPUIBotClient (this repo's root crate, Linux)
        └─ AI panel ──► Claude Code ──► app/v1-mcp.mjs ──► the same API
```

## Setup (outline: adapt it to your bot)

1. **Bot side.** Copy `server/client-api.js` next to your bot and wire it in:
   ```js
   const clientApi = require('./client-api.js');
   clientApi.setup(client.on.bind(client), client, { sessions, ensureSession, followVoice, dropSession, db });
   clientApi.start(); // before client.login()
   ```
   The hooks are for bots that already do voice (`sessions` = your per-guild voice sessions, `followVoice`, etc.) and for message search (`db` = a SQLite handle with a `seen` table). Without them, pass simple stubs. Guard your own voice code with `clientApi.owns(guildId)` so the client can take the voice connection.
   Intents used: Guilds, GuildMessages, MessageContent, GuildMembers, GuildPresences, GuildVoiceStates, GuildMessageReactions, GuildMessageTyping, GuildMessagePolls, DirectMessages (+ Reactions, Typing, Polls). Needs `@discordjs/voice`, `ws`, and `ffmpeg` on the PATH.
   A key is created at `.secrets/client-key` on first start. Set `GUILD_ID` for the home server.
2. **Client.** On the machine you use, put the key in `~/.config/v1-client/key` and the bot's address in `~/.config/v1-client/api` (e.g. `http://192.168.1.50:7380`), or set `V1_KEY` and `V1_API`. Then:
   ```sh
   cargo build --release
   ./target/release/DiscordGPUIBotClient
   ```
3. **Over a VPN such as Tailscale.** Only private LAN addresses may connect by default. Set `CLIENT_API_ALLOW` (a regex) in the bot's environment. It is checked against both ends of the connection, so it must match the client's address *and* the bot machine's own.
4. **Optional.**
   - AI panel: install and log in to Claude Code, and set `V1_MCP` to the full path of `app/v1-mcp.mjs` (default: `~/dev/v1-client/app/v1-mcp.mjs`).
   - Font: put gg sans as .ttf or .otf files in `~/.local/share/v1-native/fonts`.
   - Icons: `python3 tools/discord-icons.py <a Discord web client .js file> ~/.local/share/v1-native/icons/discord`. Some buttons have no icon without these.

## Licence

AGPL-3.0. `vendor/gpui-fast-wgpu` is a patched copy under its own licence (see its LICENSE). Discord's font is not included.
