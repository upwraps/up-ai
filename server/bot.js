// A ready-to-run bot for up's ai: put your token in .env, then `npm start`.
// Already have a discord.js bot? You don't need this file: wire client-api.js into it (see README).
const fs = require('node:fs');
const path = require('node:path');
const os = require('node:os');

// .env next to this file; real environment variables win
try { process.loadEnvFile(path.join(__dirname, '.env')); } catch { /* no .env */ }
if (!process.env.DISCORD_TOKEN) {
  console.error('No bot token yet.\nCopy server/.env.example to server/.env and put your token after DISCORD_TOKEN=');
  process.exit(1);
}

const { Client, Events, GatewayIntentBits: I, Partials: P } = require('discord.js');
const clientApi = require('./client-api.js');

const client = new Client({
  intents: [I.Guilds, I.GuildMessages, I.MessageContent, I.GuildMembers, I.GuildPresences, I.GuildVoiceStates, I.GuildMessageReactions, I.GuildMessageTyping,
    I.GuildMessagePolls, I.DirectMessages, I.DirectMessageReactions, I.DirectMessageTyping, I.DirectMessagePolls],
  partials: [P.Channel, P.Message, P.Reaction, P.User],
});

// message search keeps its index in history.db (Node's own SQLite; without it search is just off)
let db;
try { const { DatabaseSync } = require('node:sqlite'); db = new DatabaseSync(path.join(__dirname, 'history.db')); } catch (e) { console.warn('Message search is off:', e.message); }

clientApi.setup(client.on.bind(client), client, { sessions: new Map(), ensureSession: () => null, followVoice: async () => {}, dropSession: () => {}, db });
client.on(Events.InteractionCreate, (i) => clientApi.handle(i));
client.on(Events.Error, (e) => console.error('Discord:', e.message));

client.once(Events.ClientReady, async (c) => {
  console.log(`Logged in as ${c.user.username}, in ${c.guilds.cache.size} server${c.guilds.cache.size === 1 ? '' : 's'}.`);
  await Promise.all(c.guilds.cache.map((g) => g.members.fetch().catch(() => {}))); // so the member list is complete
  clientApi.start();
  shareKey();
});

/** On the same PC the app can pick the key up by itself. A key that's already there is left alone. */
function shareKey() {
  const from = path.join(__dirname, '.secrets', 'client-key');
  const dir = process.platform === 'win32' ? path.join(process.env.APPDATA || path.join(os.homedir(), 'AppData', 'Roaming'), 'up-ai', 'config') : path.join(os.homedir(), '.config', 'up-ai');
  const to = path.join(dir, 'key');
  try {
    const key = fs.readFileSync(from, 'utf8').trim();
    const had = fs.existsSync(to) ? fs.readFileSync(to, 'utf8').trim() : '';
    if (had === key) return console.log("The app on this PC already has the key. Open up's ai.");
    if (had) return console.log(`The app on this PC uses a different key. To switch it to this bot, paste the key from ${from} into the app.`);
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(to, key + '\n', { mode: 0o600 });
    console.log("The app on this PC now has the key. Open up's ai.");
  } catch (e) { console.log(`Paste the key from ${from} into the app. (${e.message})`); }
}

client.login(process.env.DISCORD_TOKEN).catch((e) => {
  if (/disallowed intents/i.test(e.message)) console.error('Turn on Presence, Server Members and Message Content for your bot: discord.com/developers, your app, Bot, Privileged Gateway Intents.');
  else console.error("Couldn't log in:", e.message);
  process.exit(1);
});
