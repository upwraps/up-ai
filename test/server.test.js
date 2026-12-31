// The bot's API must survive anything a stranger can send it, and only answer to the right key.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const net = require('node:net');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

const SERVER = path.join(__dirname, '..', 'server');

/** Runs client-api.js from a throwaway folder (it writes its key and caches next to itself) with a pretend Discord client. */
async function boot(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'up-ai-test-'));
  fs.copyFileSync(path.join(SERVER, 'client-api.js'), path.join(dir, 'client-api.js'));
  const port = await new Promise((ok) => { const s = net.createServer().listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => ok(p)); }); });
  fs.writeFileSync(path.join(dir, 'run.js'), `
    const { EventEmitter } = require('node:events');
    const { Collection } = require('discord.js');
    const client = Object.assign(new EventEmitter(), { user: { id: '1', username: 'beacon', displayAvatarURL: () => '', setPresence() {} }, guilds: { cache: new Collection() }, users: { cache: new Collection() }, channels: { cache: new Collection() } });
    const api = require('./client-api.js');
    api.setup(client.on.bind(client), client, { sessions: new Map(), ensureSession: () => null, followVoice: async () => {}, dropSession() {} });
    api.start();`);
  const child = spawn(process.execPath, ['run.js'], { cwd: dir, env: { ...process.env, NODE_PATH: path.join(SERVER, 'node_modules'), CLIENT_API_PORT: String(port), CLIENT_API_HOST: '', CLIENT_API_ALLOW: '' } });
  let log = ''; child.stdout.on('data', (d) => { log += d; }); child.stderr.on('data', (d) => { log += d; });
  t.after(async () => { if (child.exitCode === null) { child.kill(); await new Promise((ok) => child.once('exit', ok)); } fs.rmSync(dir, { recursive: true, force: true }); });
  for (let i = 0; i < 100 && !log.includes('api on'); i++) { assert.equal(child.exitCode, null, log); await new Promise((ok) => setTimeout(ok, 50)); }
  assert.match(log, /api on 127\.0\.0\.1/, log);
  const raw = (text) => new Promise((ok) => { const s = net.connect(port, '127.0.0.1', () => s.write(text)); let got = ''; s.on('data', (d) => { got += d; }); s.on('close', () => ok(got)); s.on('error', () => ok(got)); setTimeout(() => s.destroy(), 1500); });
  return { child, port, raw, log: () => log, key: fs.readFileSync(path.join(dir, '.secrets', 'client-key'), 'utf8').trim() };
}

test('a bad address does not take the bot down', async (t) => {
  const b = await boot(t);
  const lines = ['/%E0%A4%A', '/att/%', '//', '/gif?u=%', '/%00', '/../../client-api.js', '/..%2f.secrets%2fclient-key'];
  const got = await Promise.all(lines.map((u) => b.raw(`GET ${u} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n`)));
  const up = await b.raw('GET // HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\nSec-WebSocket-Version: 13\r\n\r\n');
  assert.equal(b.child.exitCode, null, 'the bot stopped:\n' + b.log());
  for (const g of [...got, up]) assert.doesNotMatch(g, / 200 /);
  for (const g of got) assert.ok(!g.includes(b.key), 'the key leaked');
  const r = await fetch(`http://127.0.0.1:${b.port}/api/state`, { headers: { Authorization: 'Bearer ' + b.key } });
  assert.equal(r.status, 200);
  assert.equal((await r.json()).me.username, 'beacon');
});

test('only the right key gets in', async (t) => {
  const b = await boot(t);
  const ask = (h) => fetch(`http://127.0.0.1:${b.port}/api/state`, { headers: h }).then((r) => r.status);
  assert.deepEqual(await Promise.all([ask({}), ask({ Authorization: 'Bearer nope' }), ask({ Authorization: 'Bearer ' + b.key.slice(1) }), ask({ Authorization: 'Bearer ' + b.key })]), [401, 401, 401, 200]);
  assert.equal(b.key.length, 64);
});

test('the demo has what the app asks for', async (t) => {
  const d = await require(path.join(SERVER, 'demo.js')).start(0);
  t.after(() => d.close());
  const call = async (m, p, body, key = d.key) => { const r = await fetch(d.url + '/api' + p, { method: m, headers: { Authorization: 'Bearer ' + key }, body: body && JSON.stringify(body) }); return { status: r.status, ...(await r.json()) }; };
  assert.equal((await call('GET', '/state', null, 'x')).status, 401);
  const s = await call('GET', '/state');
  const general = s.guilds[0].channels.find((c) => c.name === 'general');
  const before = (await call('GET', `/channels/${general.id}/messages?limit=50`)).messages;
  assert.ok(before.length > 5);
  assert.deepEqual(before.map((m) => m.ts), before.map((m) => m.ts).toSorted((a, b) => a - b));
  const live = new WebSocket(`${d.url.replace('http', 'ws')}/?k=${d.key}`);
  await new Promise((ok, bad) => { live.onopen = ok; live.onerror = bad; });
  const heard = new Promise((ok) => { live.onmessage = (e) => { const x = JSON.parse(e.data); if (x.t === 'msg') ok(x.m); }; });
  const { m } = await call('POST', `/channels/${general.id}/messages`, { content: 'hello', nonce: '5' });
  assert.equal((await heard).id, m.id);
  assert.equal(m.nonce, '5');
  await call('PUT', `/channels/${general.id}/messages/${m.id}/reactions/${encodeURIComponent('🏮')}`);
  assert.equal((await call('GET', `/channels/${general.id}/messages/${m.id}`)).m.reactions[0].count, 1);
  assert.equal((await call('DELETE', `/channels/${general.id}/messages/${m.id}`)).ok, true);
  assert.equal((await call('GET', `/channels/${general.id}/messages`)).messages.length, before.length);
  const pic = await fetch(s.me.avatar);
  assert.equal(pic.headers.get('content-type'), 'image/png');
  live.close();
});
