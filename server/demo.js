// up's ai without a bot: the same API as client-api.js, filled with made-up people and messages.
// Nothing here talks to Discord. Used to try the app, take screenshots and test.
//   npm run demo          then open up's ai with UP_API=http://127.0.0.1:7399 and UP_KEY=demo
const http = require('node:http');
const zlib = require('node:zlib');
const { WebSocketServer } = require('ws');

const KEY = process.env.DEMO_KEY || 'demo';
const EPOCH = 1420070400000n;
let bump = 0n;
const snow = (ms) => String(((BigInt(ms) - EPOCH) << 22n) + (bump++ & 0xfffn));

// ---------------------------------------------------------------- pictures: flat colour with a simple shape, made on the fly
function png(w, h, at) {
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) raw.set(at(x / w, y / h), y * (w * 3 + 1) + 1 + x * 3);
  const crc = (b) => zlib.crc32(b);
  const chunk = (t, d) => { const o = Buffer.alloc(d.length + 12); o.writeUInt32BE(d.length, 0); o.write(t, 4, 'latin1'); d.copy(o, 8); o.writeUInt32BE(crc(o.subarray(4, d.length + 8)), d.length + 8); return o; };
  const head = Buffer.alloc(13); head.writeUInt32BE(w, 0); head.writeUInt32BE(h, 4); head.set([8, 2, 0, 0, 0], 8);
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', head), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}
const rgb = (s) => [1, 3, 5].map((i) => parseInt(s.slice(i, i + 2), 16));
const mix = (a, b, t) => a.map((v, i) => Math.round(v + (b[i] - v) * Math.max(0, Math.min(1, t))));
function face(n) {
  const [bg, fg] = FACES[n % FACES.length].map(rgb), kind = n % 5;
  const inside = (x, y) => [
    () => Math.hypot(x - 0.5, y - 0.5) < 0.27,
    () => Math.abs(x - 0.5) + Math.abs(y - 0.5) < 0.34,
    () => Math.hypot(x - 0.5, y - 0.72) < 0.34 && y < 0.72,
    () => Math.hypot(x - 0.42, y - 0.5) < 0.28 && Math.hypot(x - 0.56, y - 0.42) > 0.24,
    () => y > 0.3 && y < 0.72 && Math.abs(x - 0.5) < (y - 0.3) * 0.75,
  ][kind]();
  return png(96, 96, (x, y) => { let k = 0; for (const d of [0.25, 0.75]) for (const e of [0.25, 0.75]) k += inside(x + d / 96, y + e / 96); return mix(bg, fg, k / 4); });
}
const FACES = [['#2b2d42', '#e8559b'], ['#1d3557', '#f1faee'], ['#264653', '#e9c46a'], ['#3d1f33', '#ffb4a2'], ['#14342b', '#60d394'], ['#2a1a5e', '#f45905'], ['#1b263b', '#48cae4'], ['#432818', '#ffe6a7'], ['#212529', '#adb5bd']];
/** A lighthouse at dusk, for the art channel. */
const LIGHT = () => png(800, 450, (x, y) => {
  const sky = mix(rgb('#241b4b'), rgb('#f0896a'), y * 1.35), sun = Math.hypot((x - 0.28) * 1.78, y - 0.62);
  let c = mix(sky, rgb('#ffe3b0'), 0.9 - sun * 5);
  const tower = 0.72, half = 0.018 + (y - 0.25) * 0.035, lamp = Math.atan2(y - 0.24, (tower - x) * 1.78);
  if (x < tower && Math.abs(lamp + 0.12) < 0.07) c = mix(c, rgb('#fff3c9'), 0.55 - (tower - x) * 0.6);
  if (y > 0.7) { const ripple = Math.sin(y * 260 + Math.sin(x * 22) * 3) * 0.5 + 0.5; c = mix(rgb('#1a1740'), sky, 0.25 + ripple * 0.25); if (Math.abs(x - 0.28) < 0.05 + (y - 0.7) * 0.25) c = mix(c, rgb('#ffcf9a'), ripple * 0.7); }
  if (y > 0.25 && y < 0.78 && Math.abs(x - tower) < half) c = Math.floor((y - 0.25) * 11) % 2 ? rgb('#c8463f') : rgb('#efe6dc');
  if (y > 0.2 && y <= 0.25 && Math.abs(x - tower) < 0.014) c = rgb('#fff3c9');
  if (y > 0.165 && y <= 0.2 && Math.abs(x - tower) < (y - 0.165) * 0.55) c = rgb('#8f2f35');
  if (y > 0.76 + Math.pow(Math.abs(x - 0.78) * 2.1, 2)) c = rgb('#0d0b22');
  return c;
});

// ---------------------------------------------------------------- people, roles, channels
const now = Date.now(), min = 60e3, hour = 60 * min, day = 24 * hour;
let BASE = '';
const mk = (n, name, username, color, role, status, extra = {}) => ({ n, id: String(9000000000000000 + n * 137), name, username, color, role, status, ...extra });
const PEOPLE = [
  mk(0, 'Beacon', 'beacon', '#e8559b', 'bots', 'online', { bot: true, custom: 'Keeping the lights on' }),
  mk(1, 'Juniper', 'juniper.dev', '#f1c40f', 'keepers', 'online', { activity: 'Blender', actType: 0 }),
  mk(2, 'Okapi', 'okapi_', '#48cae4', 'crew', 'online', { activity: 'Lo-fi mix', actType: 2 }),
  mk(3, 'Bram', 'bramble', '#48cae4', 'crew', 'idle', { custom: 'drawing rocks' }),
  mk(4, 'Saffi', 'saffi', '#60d394', 'testers', 'dnd', { custom: 'testing, ping me later' }),
  mk(5, 'Tomasz', 'tomasz.w', '#60d394', 'testers', 'online'),
  mk(6, 'Wren', 'wrenwren', null, null, 'online', { activity: 'Lantern Bay', actType: 0 }),
  mk(7, 'Petra', 'petra_k', null, null, 'offline'),
  mk(8, 'Odd', 'oddmund', null, null, 'offline'),
];
const ME = PEOPLE[0];
const by = (name) => PEOPLE.find((p) => p.name === name);
const who = (p) => ({ id: p.id, name: p.name, username: p.username, tag: p.username, avatar: `${BASE}/face/${p.n}.png`, color: p.color, bot: !!p.bot, platforms: p.status === 'offline' ? [] : ['desktop'], clan: null, deco: null });
const ROLES = [{ id: '700', key: 'keepers', name: 'Keepers', color: '#f1c40f' }, { id: '701', key: 'crew', name: 'Crew', color: '#48cae4' }, { id: '702', key: 'testers', name: 'Testers', color: '#60d394' }, { id: '703', key: 'bots', name: 'Bots', color: '#e8559b' }];
const roleId = (k) => ROLES.find((r) => r.key === k)?.id ?? null;
let cid = 500000;
const chan = (name, type, parent, more = {}) => ({ id: String(cid++), name, type, parent, pos: cid, last: null, topic: null, send: true, thread: false, private: false, rules: false, locked: false, since: null, manage: true, threadManage: true, ...more });
const catA = chan('Harbour', 4, null), catB = chan('Workshop', 4, null), catC = chan('Voice', 4, null);
const C = {
  welcome: chan('welcome', 0, catA.id, { rules: true, locked: true, topic: 'Start here' }), news: chan('news', 5, catA.id, { locked: true, topic: 'Builds and dates' }), general: chan('general', 0, catA.id, { topic: 'Everything Lantern Bay' }),
  art: chan('art', 0, catB.id, { topic: 'Show what you made' }), code: chan('code', 0, catB.id, { topic: 'Bring your stack traces' }), testing: chan('playtests', 0, catB.id, { topic: 'What broke this time' }), team: chan('keepers-only', 0, catB.id, { private: true }),
  lounge: chan('Lounge', 2, catC.id, { since: now - 47 * min }), quiet: chan('Quiet work', 2, catC.id),
};
const G1 = { id: '4100000000000001', name: 'Lantern Bay', n: 5, channels: [catA, catB, catC, ...Object.values(C)] };
const D1 = chan('tavern', 0, null, { topic: 'One-shots on Fridays' }), D2 = chan('dice', 0, null);
const G2 = { id: '4100000000000002', name: 'Friday Dice', n: 7, channels: [D1, D2] };
const voiceNow = { [C.lounge.id]: [{ ...by('Okapi'), mute: false }, { ...by('Wren'), mute: true }, { ...by('Tomasz'), mute: false, stream: true }] };
const guild = (g) => ({ id: g.id, name: g.name, icon: `${BASE}/face/${g.n}.png`, total: PEOPLE.length, online: PEOPLE.filter((p) => p.status !== 'offline').length, channels: g.channels, stickers: [], webhooks: true, emojis: [],
  roles: Object.fromEntries(ROLES.map((r) => [r.id, { name: r.name, color: r.color }])), me: who(ME),
  voice: Object.fromEntries(g.channels.filter((c) => c.type === 2).map((c) => [c.id, (voiceNow[c.id] || []).map((p) => ({ ...who(p), mute: !!p.mute, deaf: false, stream: !!p.stream, video: false }))])) });

// ---------------------------------------------------------------- messages
const MSGS = new Map(); // channel id -> messages, oldest first
function post(ch, from, ago, content, more = {}) {
  const ts = Date.now() - ago, g = [G1, G2].find((x) => x.channels.includes(ch)), names = [...content.matchAll(/<@(\d+)>/g)].map((m) => PEOPLE.find((p) => p.id === m[1])).filter(Boolean);
  const m = { id: snow(ts), channelId: ch.id, guildId: g?.id ?? null, type: more.reply ? 19 : 0, system: false, author: who(from), ts, edited: null, content, webhook: false, pinned: false, nonce: null, reply: null, attachments: [], voiceMsg: false, embeds: [], stickers: [], reactions: [], components: [], forwarded: null, thread: null, poll: null,
    mentions: { users: Object.fromEntries(names.map((p) => [p.id, { name: p.name, color: p.color }])), roles: {}, channels: Object.fromEntries([...content.matchAll(/<#(\d+)>/g)].map((x) => [x[1], { name: G1.channels.find((c) => c.id === x[1])?.name ?? '?' }])) },
    mentionsMe: names.includes(ME), mentionsRole: false, everyone: false, replyToMe: false, ...more };
  if (more.reply) { const r = more.reply; m.reply = { id: r.id, author: r.author, content: r.content || 'attachment' }; }
  if (!MSGS.has(ch.id)) MSGS.set(ch.id, []);
  MSGS.get(ch.id).push(m); ch.last = m.id;
  return m;
}
const re = (...list) => list.map(([name, count, me]) => ({ key: name, name, id: null, animated: false, count, me: !!me }));
const DMS = [];
function fill() {
  const [J, O, B, S, T, W] = ['Juniper', 'Okapi', 'Bram', 'Saffi', 'Tomasz', 'Wren'].map(by);
  post(C.welcome, ME, 9 * day, '# Welcome to Lantern Bay\nWe are making a small game about looking after a lighthouse.\n\n**1.** Be kind.\n**2.** Spoilers go in ||these||.\n**3.** Found a bug? Say it in <#' + C.testing.id + '> and I will write it down.', { reactions: re(['👋', 14], ['🏮', 9, true]) });
  post(C.news, J, 3 * day, '', { embeds: [{ title: 'Build 14 is up', description: 'Fog now rolls in from the sea, the boat has a horn, and saving works on every island.', color: 0xe8559b, fields: [{ name: 'New', value: 'Fog, horn, tide clock', inline: true }, { name: 'Fixed', value: '11 bugs', inline: true }], footer: { text: 'Thanks to everyone who tested' } }], reactions: re(['🎉', 12, true], ['⛵', 6]) });
  post(C.art, B, 5 * hour, 'evening light over the north island, still working on the water', { attachments: [{ id: '81', url: `${BASE}/art.png`, proxy: `${BASE}/art.png`, name: 'north-island.png', size: 184320, type: 'image/png', w: 800, h: 450, spoiler: false }], reactions: re(['😍', 8], ['🌅', 5, true]) });
  post(C.art, J, 4.8 * hour, 'the stripes on the tower. yes. keep those.');
  post(C.art, O, 4.7 * hour, 'can the beam sweep? even slowly?');
  post(C.art, B, 4.6 * hour, 'it can now, one turn every twelve seconds');
  post(C.code, O, 7 * hour, 'the fog was drawing twice. this fixes it and it is faster:\n```js\nfor (const layer of fog) {\n  if (layer.alpha < 0.02) continue; // too thin to see\n  draw(layer);\n}\n```');
  post(C.code, J, 6.9 * hour, 'went from 9 ms to 4 ms here, nice', { reactions: re(['🔥', 3]) });
  post(C.testing, S, 2 * hour, 'save file is gone if you close the game while the boat is moving');
  const b = post(C.testing, S, 1.95 * hour, 'happens every time, build 14, Windows');
  post(C.testing, ME, 1.9 * hour, 'Written down as **B7**. Thanks, that one hurts.', { reply: b, reactions: re(['🙏', 2]) });
  post(C.testing, T, 1.2 * hour, 'the horn is very loud on headphones');
  post(C.team, J, day, 'budget sheet is updated, have a look before Monday');
  post(C.general, W, 26 * hour, 'just finished the second island, the music when the lamp comes on got me');
  post(C.general, O, 25.8 * hour, 'that was one take, I was not allowed to touch it again', { reactions: re(['😂', 5], ['🎹', 4]) });
  post(C.general, T, 3 * hour, 'is there a playtest this week?');
  const q = post(C.general, J, 2.9 * hour, 'Yes! Saturday at 18:00, one hour, voice in Lounge. New people welcome.');
  post(C.general, W, 2.8 * hour, "I'm in", { reply: q, reactions: re(['✅', 4, true]) });
  post(C.general, S, 2.7 * hour, '', { poll: { question: 'Which island should we test?', multi: false, expires: now + day, final: false, answers: [{ id: 1, text: 'North island, with the new fog', emoji: null, count: 7 }, { id: 2, text: 'The harbour', emoji: null, count: 3 }, { id: 3, text: 'Surprise us', emoji: null, count: 2 }] } });
  post(C.general, O, 32 * min, `<@${ME.id}> what is still open before Saturday?`);
  post(C.general, ME, 31 * min, 'Three things:\n- **T4** record the harbour ambience\n- **T6** bigger text on the tide clock\n- **B7** save file lost while the boat is moving');
  post(C.general, B, 30 * min, 'I can take the tide clock', { reactions: re(['🙌', 3, true]) });
  post(C.general, J, 4 * min, 'perfect. I am on the save bug now');
  post(D1, W, 5 * hour, 'same time Friday? I have a map with *stairs* this time');
  post(D1, T, 4.5 * hour, 'bringing the dwarf');
  for (const [p, t, a] of [[J, 'could you post the playtest time in general?', 3.1 * hour], [S, 'sent you the save file that breaks', 1.8 * hour]]) {
    const ch = chan(p.name, 1, null); DMS.push({ ch, p }); post(ch, p, a, t);
  }
  post(DMS[0].ch, ME, 3 * hour, 'Done.');
}

// ---------------------------------------------------------------- the server
function start(port = Number(process.env.DEMO_PORT || 7399), host = '127.0.0.1') {
  const sockets = new Set(), timers = new Set(), approvals = new Map();
  const tell = (o) => { const s = JSON.stringify(o); for (const w of sockets) w.send(s); };
  const later = (ms, f) => { const t = setTimeout(() => { timers.delete(t); f(); }, ms); timers.add(t); };
  const profile = (p) => ({ ...who(p), status: p.status, joined: now - (40 + p.n * 17) * day, created: now - (900 + p.n * 60) * day, custom: p.custom ?? null, activity: p.activity ? { type: p.actType, name: p.activity, details: null, state: null } : null, banner: null, accent: FACES[p.n % FACES.length][0], roles: ROLES.filter((r) => r.key === p.role), mutual: [{ id: G1.id, name: G1.name, icon: `${BASE}/face/${G1.n}.png` }], guildName: G1.name, names: [], flags: [] });
  const body = (req) => new Promise((ok, bad) => { let s = ''; req.on('data', (d) => { s += d; if (s.length > 2e7) req.destroy(); }); req.on('end', () => { try { ok(s ? JSON.parse(s) : {}); } catch (e) { bad(e); } }); });
  let presence = { status: 'online', activity: { type: 4, name: ME.custom } };

  async function route(req, res, url) {
    const p = url.pathname.split('/').filter(Boolean).map(decodeURIComponent), M = req.method;
    const send = (o, code = 200) => { res.writeHead(code, { 'Content-Type': 'application/json' }); res.end(JSON.stringify(o)); };
    if (p[0] === 'face' || p[0] === 'art.png') { res.writeHead(200, { 'Content-Type': 'image/png', 'Cache-Control': 'max-age=3600' }); return res.end(p[0] === 'face' ? face(parseInt(p[1], 10) || 0) : LIGHT()); }
    if ((req.headers.authorization || '') !== `Bearer ${KEY}`) return send({ error: 'Wrong key.' }, 401);
    const [, a, id, b, mid, act] = p;
    if (a === 'state') return send({ me: who(ME), home: G1.id, guilds: [guild(G1), guild(G2)], voice: null });
    if (a === 'dms' && M === 'GET') return send({ dms: DMS.map((d) => ({ id: d.ch.id, user: who(d.p), last: d.ch.last })) });
    if (a === 'dms') { const q = await body(req), u = PEOPLE.find((x) => x.id === q.userId); if (!u || u.bot) return send({ error: 'cannot DM a bot' }, 400); let d = DMS.find((x) => x.p === u); if (!d) { d = { p: u, ch: chan(u.name, 1, null) }; DMS.push(d); } return send({ dm: { id: d.ch.id, user: who(u), last: d.ch.last ?? '0' } }); }
    if (a === 'me') return send({ username: ME.username, avatar: `${BASE}/face/0.png`, banner: null, accent: null, about: 'Keeper of the lamp at Lantern Bay.', id: ME.id, created: now - 400 * day });
    if (a === 'presence') { if (M === 'POST') presence = await body(req); return send(presence); }
    if (a === 'users') { const u = PEOPLE.find((x) => x.id === id); return u ? send(profile(u)) : send({ error: 'no such user' }, 404); }
    if (a === 'guilds' && b === 'members' && !mid) return send({ roles: ROLES.map(({ id: i, name, color }) => ({ id: i, name, color })), members: PEOPLE.map((x) => ({ ...who(x), status: x.status, hoist: roleId(x.role), activity: x.activity ?? null, actType: x.actType ?? 0, custom: x.custom ?? null })) });
    if (a === 'search') { const q = (url.searchParams.get('q') || '').toLowerCase(); return send({ results: [G1, G2].filter((g) => g.id === url.searchParams.get('guild')).flatMap((g) => g.channels).flatMap((c) => (MSGS.get(c.id) || []).filter((m) => m.content.toLowerCase().includes(q)).map((m) => ({ id: m.id, channelId: c.id, channel: c.name, content: m.content, ts: m.ts, author: m.author }))) }); }
    if (a === 'approve' && M === 'POST') {
      if (id) { const f = approvals.get(id), q = await body(req); f?.(!!q.ok); return send({ ok: !!f }); }
      const q = await body(req), key = Math.random().toString(16).slice(2, 10);
      const ok = await new Promise((done) => { approvals.set(key, (v) => { approvals.delete(key); tell({ t: 'approveGone', id: key }); done(v); }); tell({ t: 'approve', id: key, text: q.text, tool: q.tool }); if (!sockets.size) approvals.get(key)(false); });
      return send({ ok });
    }
    if (a === 'gifs') return send({ gifs: [], categories: [] });
    if (a === 'channels') {
      const ch = [...G1.channels, ...G2.channels, ...DMS.map((d) => d.ch)].find((c) => c.id === id), list = MSGS.get(id) || [];
      if (!ch) return send({ error: 'no such channel' }, 404);
      if (b === 'viewers') return send({ all: !ch.private, ids: PEOPLE.filter((x) => !ch.private || ['keepers', 'bots'].includes(x.role)).map((x) => x.id) });
      if (b === 'pins') return send({ messages: list.filter((m) => m.pinned) });
      if (b === 'typing') return send({ ok: true });
      if (b === 'messages' && !mid) {
        if (M === 'GET') { const before = url.searchParams.get('before'), n = Math.min(100, Number(url.searchParams.get('limit')) || 50); return send({ messages: list.filter((m) => !before || BigInt(m.id) < BigInt(before)).slice(-n) }); }
        const q = await body(req);
        const m = post(ch, ME, 0, String(q.content || ''), { nonce: q.nonce ?? null, ...(q.replyTo ? { reply: list.find((x) => x.id === q.replyTo) } : {}) });
        tell({ t: 'msg', m }); return send({ m });
      }
      const m = list.find((x) => x.id === mid);
      if (b === 'messages' && !m) return send({ error: 'That message is gone.' }, 404);
      if (b === 'messages') {
        if (!act && M === 'GET') return send({ m });
        if (!act && M === 'PATCH') { m.content = String((await body(req)).content); m.edited = Date.now(); tell({ t: 'msgUpdate', m }); return send({ m }); }
        if (!act && M === 'DELETE') { list.splice(list.indexOf(m), 1); tell({ t: 'msgDelete', channelId: id, id: mid }); return send({ ok: true }); }
        if (act === 'pin') { m.pinned = M === 'PUT'; tell({ t: 'msgUpdate', m }); return send({ ok: true }); }
        if (act === 'reactions' && M !== 'GET') {
          const key = p[6]; let r = m.reactions.find((x) => x.key === key);
          if (M === 'PUT' && !r) m.reactions.push(r = { key, name: key, id: null, animated: false, count: 0, me: false });
          if (r && r.me !== (M === 'PUT')) { r.me = M === 'PUT'; r.count += r.me ? 1 : -1; }
          m.reactions = m.reactions.filter((x) => x.count > 0); tell({ t: 'msgUpdate', m }); return send({ reactions: m.reactions });
        }
        if (act === 'reactions') return send({ users: PEOPLE.slice(1, 4).map((x) => x.name), more: 0 });
      }
    }
    return send({ error: "The demo can't do that. It works with a real bot." }, 400);
  }

  const server = http.createServer((req, res) => {
    (async () => route(req, res, new URL(req.url, 'http://x')))().catch(() => { if (!res.headersSent) res.writeHead(400); res.end(); });
  });
  const wss = new WebSocketServer({ noServer: true });
  server.on('upgrade', (req, sock, head) => {
    let k = null; try { k = new URL(req.url, 'http://x').searchParams.get('k'); } catch { /* bad address */ }
    if (k !== KEY) return sock.destroy();
    wss.handleUpgrade(req, sock, head, (ws) => {
      sockets.add(ws); ws.on('close', () => sockets.delete(ws)); ws.on('error', () => {});
      ws.send(JSON.stringify({ t: 'hello', voice: null }));
      if (process.env.DEMO_STILL) return;
      later(6000, () => tell({ t: 'typing', channelId: C.general.id, user: who(by('Okapi')) }));
      later(9000, () => tell({ t: 'msg', m: post(C.general, by('Okapi'), 0, 'ambience is recorded, uploading tonight') }));
    });
  });
  return new Promise((ok, bad) => {
    server.on('error', bad);
    server.listen(port, host, () => {
      BASE = `http://${host}:${server.address().port}`;
      if (!MSGS.size) fill();
      ok({ url: BASE, key: KEY, close: () => new Promise((done) => { for (const t of timers) clearTimeout(t); for (const w of sockets) w.terminate(); server.close(done); server.closeAllConnections(); }) });
    });
  });
}

module.exports = { start };
if (require.main === module) start().then((s) => console.log(`Demo running at ${s.url}, key "${s.key}". Nothing here talks to Discord.\nIn the app's setup screen use that address and key. Ctrl+C stops it.`), (e) => { console.error(e.message); process.exit(1); });
