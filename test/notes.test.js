// The note tools, talked to the way Claude Code does: one JSON message per line.
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawn } = require('node:child_process');

function open(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'up-ai-notes-')), notes = path.join(dir, 'notes');
  const child = spawn(process.execPath, [path.join(__dirname, '..', 'app', 'up-mcp.mjs')], { env: { ...process.env, UP_NOTES: notes, UP_API: 'http://127.0.0.1:9', UP_KEY: 'x' } });
  t.after(async () => { if (child.exitCode === null) { child.kill(); await new Promise((ok) => child.once('exit', ok)); } fs.rmSync(dir, { recursive: true, force: true }); });
  const waiting = new Map(); let buf = '', n = 0;
  child.stdout.on('data', (d) => { buf += d; for (let i; (i = buf.indexOf('\n')) >= 0; buf = buf.slice(i + 1)) { const m = JSON.parse(buf.slice(0, i)); waiting.get(m.id)?.(m.result); } });
  child.on('exit', () => { for (const f of waiting.values()) f({ content: [{ text: 'the tool server stopped' }] }); });
  const ask = (method, params) => new Promise((ok) => { const id = ++n; waiting.set(id, ok); child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n'); });
  const use = async (name, args) => (await ask('tools/call', { name, arguments: args })).content[0].text;
  return { child, notes, ask, use, read: (f) => fs.readFileSync(path.join(notes, f), 'utf8') };
}

test('notes are filed, closed, opened again, changed and found', async (t) => {
  const s = open(t);
  assert.match(await s.use('notes_add', { kind: 'bug', text: 'save file lost\nwhile the boat moves' }), /filed B1/);
  assert.match(await s.use('notes_add', { kind: 'todo', text: 'see T40 in the old list' }), /filed T1/);
  assert.match(await s.use('notes_add', { kind: 'todo', text: 'bigger clock' }), /filed T2/, 'an id mentioned in the text must not move the numbering');
  assert.match(await s.use('notes_add', { kind: 'fix', text: 'save on every tick', closes: 'b1' }), /filed F1/);
  assert.match(s.read('bugs.md'), /^- \[x\] B1 · .* · save file lost while the boat moves$/m);
  assert.equal(await s.use('notes_reopen', { id: 'b1' }), 'B1 opened again');
  assert.equal(await s.use('notes_reopen', { id: 'B1' }), 'B1 is already open');
  assert.equal(await s.use('notes_edit', { id: 'T2', text: 'much bigger clock' }), 'T2 changed');
  assert.match(s.read('todo.md'), /^- \[ \] T2 · \d{4}-\d\d-\d\d · much bigger clock$/m);
  assert.equal(await s.use('notes_done', { id: 'T2' }), 'T2 marked done');
  assert.deepEqual(JSON.parse(await s.use('notes_list', { kind: 'todo', open_only: true })).todo.length, 1);
  assert.equal(JSON.parse(await s.use('notes_search', { query: 'BIGGER clock' })).length, 1);
  assert.equal(await s.use('notes_search', { query: 'nothing like this' }), 'nothing found');
  for (const id of ['T99', 'Z1', 'T(', '']) assert.match(await s.use('notes_edit', { id, text: 'x' }), /no T99|isn't a note id/);
});

test('a broken line is skipped', async (t) => {
  const s = open(t);
  s.child.stdin.write('{not json\n\nnull\n42\n');
  const { tools } = await s.ask('tools/list', {});
  assert.equal(s.child.exitCode, null);
  assert.ok(tools.length > 15);
  assert.equal(new Set(tools.map((x) => x.name)).size, tools.length);
});
