# up's ai

A desktop app that lets a bot's owner use Discord **as the bot**, with an AI note-taker built in. Runs on **Windows** (and Linux), drawn on the GPU with GPUI: no browser engine. It uses the bot's normal token through the bot's own process, so there's no self-botting and no user token anywhere.

Based on [V1 Client](https://github.com/PointOfPressure/v1-client) by PointOfPressure (AGPL-3.0). See [What's changed](#whats-changed-from-v1-client).

## What's in it

- **Chat:** servers, channels, threads, forums and DMs, replies, markdown, embeds, reactions, mention and `:emoji:` autocomplete, image viewer, GIF / sticker / emoji picker, message logger, translate.
- **Settings:** user settings and server settings (roles, channels, invites, bans…), done as the bot.
- **up's ai panel:** Claude Code (on Haiku by default) with the bot's tools plus your notes: say "todo: …", "bug: …", "fixed B3", "what's on my todo?". It shares the same notes as the Discord note-taker, and bugs get a post in the #bugs forum automatically.
- **Voice:** optional, off by default (build with `--features voice`; needs CMake).

## How it fits together

```
your discord.js bot process ──► server/client-api.js   (one bot login; HTTP + WebSocket on 127.0.0.1:7380, long random key)
        ▲
        │  up-ai.exe (this repo)
        └─ up's ai panel ──► Claude Code ──► app/up-mcp.mjs ──► the same API + the notes folder
```

## Setup

1. **Bot side.** Copy `server/client-api.js` next to your discord.js bot (as `client-api.cjs` if your bot is an ES module) and wire it in before login:
   ```js
   const clientApi = require('./client-api.cjs');
   clientApi.setup(client.on.bind(client), client, {
     sessions: new Map(), ensureSession: () => null, followVoice: async () => {}, dropSession: () => {},
     db,                    // optional: a SQLite handle (better-sqlite3 / bun:sqlite) for message search
     onPresence: (p) => {}, // optional: take over the bot's status line yourself
   });
   client.on('interactionCreate', (i) => clientApi.handle(i));
   clientApi.start();
   ```
   Needs `ws`. Intents used: Guilds, GuildMessages, MessageContent, GuildMembers, GuildPresences, GuildVoiceStates, GuildMessageReactions, GuildMessageTyping, GuildMessagePolls, DirectMessages (+ Reactions, Typing, Polls). A key is created at `.secrets/client-key` on first start. Set `GUILD_ID` for the home server.
2. **App.** Put the key in `%APPDATA%\up-ai\config\key` (Linux: `~/.config/up-ai/key`). The bot's address defaults to this PC (`http://127.0.0.1:7380`); for another machine put it in `config\api`, or set `UP_KEY` / `UP_API`. Then:
   ```sh
   cargo build --release
   target/release/up-ai
   ```
3. **Another machine / VPN.** The API listens on this PC only. Set `CLIENT_API_HOST=0.0.0.0` in the bot's environment to open it to your LAN, and `CLIENT_API_ALLOW` (a regex checked against both ends) for a VPN such as Tailscale.
4. **AI panel.** Install and log in to Claude Code and Node.js. The MCP server is built into the app. Notes live in `~/discord-ai/notes` (or set `UP_NOTES`, or `config\notes`).

## What's changed from V1 Client

- **Windows:** builds and runs on Windows; files live under `%APPDATA%\up-ai`; no console window; the .exe has its own icon.
- **Voice is optional** (`--features voice`), so the default build needs no CMake/Opus and the bot side doesn't need `@discordjs/voice`.
- **The API listens on 127.0.0.1** by default (V1 Client opened it to the LAN) and accepts this PC.
- **up's ai panel:** Haiku by default, note tools (todos, bugs, fixes, ideas, notes) shared with the Discord note-taker, MCP server compiled in.
- **Own look:** pink accent, system fonts (Segoe UI on Windows). It no longer loads Discord's own font or icons from disk.
- **Lighter:** half the decoded-image cache (48 MB), fewer GIF frames and cached chats, fewer network threads.

## Licence

AGPL-3.0-or-later, like V1 Client (see LICENSE). If you share this app or run it for others, you must share its source too. `vendor/gpui-fast-wgpu` is a patched copy under its own licence (see its LICENSE).
