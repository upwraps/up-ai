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

## Try it without a bot

```sh
cd server && npm install && npm run demo
```

Then open up's ai and connect to `http://127.0.0.1:7399` with the key `demo`. The demo is a made-up server with people, messages, a poll and a picture. Nothing in it talks to Discord.

## Setup

1. **Make a bot** at discord.com/developers. Under Bot, turn on Presence, Server Members and Message Content, copy the token and invite the bot to your server.
2. **Start the bot side.** Pick one:
   - *New bot:* copy `server/.env.example` to `server/.env`, put the token after `DISCORD_TOKEN=`, then `cd server && npm install && npm start`. On the same PC the app gets the key by itself.
   - *Your own discord.js bot:* copy `server/client-api.js` next to it (as `client-api.cjs` if your bot is an ES module) and wire it in before login:
     ```js
     const clientApi = require('./client-api.cjs');
     clientApi.setup(client.on.bind(client), client, {
       sessions: new Map(), ensureSession: () => null, followVoice: async () => {}, dropSession: () => {},
       db,                    // optional: a SQLite handle (node:sqlite, better-sqlite3, bun:sqlite) for message search
       onPresence: (p) => {}, // optional: take over the bot's status line yourself
     });
     client.on('interactionCreate', (i) => clientApi.handle(i));
     clientApi.start();
     ```
     It needs `ws`. A key is made at `.secrets/client-key` on first start. Set `GUILD_ID` for the server to open first.
3. **Open the app.** Get it from Releases, or build it with `cargo build --release`. The first time, it asks for the bot's address and key, and remembers them in `%APPDATA%\up-ai\config` (Linux: `~/.config/up-ai`). If the bot isn't running yet, the app waits and connects as soon as it is.
4. **Another machine / VPN.** The bot side listens on this PC only. Set `CLIENT_API_HOST=0.0.0.0` in the bot's environment to open it to your LAN, and `CLIENT_API_ALLOW` (a regex checked against both ends) for a VPN such as Tailscale.
5. **AI panel.** Install Node.js and Claude Code, and log in to Claude Code once. Notes live in `~/discord-ai/notes` (or set `UP_NOTES`, or `config\notes`). Say "todo: …", "bug: …", "fixed B3", "B3 is back", or ask "what's on my todo?".

## Tests

`npm test --prefix server` runs the bot-side and note tests; `cargo test` runs the app's. Every push builds both on GitHub, and a `v*` tag publishes a Windows zip to Releases.

## What's changed from V1 Client

- **Windows:** builds and runs on Windows; files live under `%APPDATA%\up-ai`; no console window; the .exe has its own icon.
- **Voice is optional** (`--features voice`), so the default build needs no CMake/Opus and the bot side doesn't need `@discordjs/voice`.
- **The API listens on 127.0.0.1** by default (V1 Client opened it to the LAN) and accepts this PC.
- **up's ai panel:** Haiku by default, note tools (todos, bugs, fixes, ideas, notes) shared with the Discord note-taker, MCP server compiled in.
- **Own look:** pink accent, system fonts (Segoe UI on Windows). It no longer loads Discord's own font or icons from disk.
- **Easier setup:** the app asks for the address and key itself and waits for a sleeping bot; a ready-to-run bot and a demo come with it.
- **Lighter:** half the decoded-image cache (48 MB), fewer GIF frames and cached chats, fewer network threads.

## Licence

AGPL-3.0-or-later, like V1 Client (see LICENSE). If you share this app or run it for others, you must share its source too. `vendor/gpui-fast-wgpu` is a patched copy under its own licence (see its LICENSE).
