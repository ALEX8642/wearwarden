import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { handle, CODES } from './relay.js';
import { fakeGitHub } from './fake-github.js';

const auto = {
  kind: 'auto', version: '0.1.0', windows_build: 26300, part: 'service',
  code: 'trace', location: 'crates/service/src/app.rs:180', os_error: 5, count: 2,
};
const manual = {
  kind: 'manual', version: '0.1.0', windows_build: 26300, description: 'Nothing happens\n@someone ```',
  parts: [{ name: 'pipe', ok: false }],
  errors: [{ part: 'tray', code: 'download', location: 'crates/tray/src/download.rs:20', os_error: null, count: 1 }],
  debug_log: '1700000000 processes sampled 312\n',
};

function setup(env = {}) {
  const github = fakeGitHub();
  const send = (body, init = {}) =>
    handle(
      new Request('https://relay.example/', { method: 'POST', body: typeof body === 'string' ? body : JSON.stringify(body), ...init }),
      { REPO: 'o/reports', GITHUB_TOKEN: 't', ...env },
      github.fetch,
    );
  return { github, send };
}

test('the same error raises a count on one issue', async () => {
  const { github, send } = setup();
  assert.equal((await send(auto)).status, 201);
  assert.equal((await send(auto)).status, 200);
  assert.equal(github.issues.length, 1);
  assert.equal(github.issues[0].title, '[auto] trace at crates/service/src/app.rs:180');
  assert.deepEqual(github.issues[0].labels, ['auto']);
  assert.match(github.issues[0].body, /Reports: 2\n/);
});

test('typed text is quoted as code and labelled manual', async () => {
  const { github, send } = setup();
  assert.equal((await send(manual)).status, 201);
  const issue = github.issues[0];
  assert.deepEqual(issue.labels, ['manual']);
  assert.match(issue.body, /\n {4}@someone ```/);
  assert.doesNotMatch(issue.body, /^@someone/m);
});

test('anything else is refused before GitHub is asked', async () => {
  const bad = [
    'not json', 'null', '[]',
    { ...auto, note: 'extra' },
    { ...auto, code: 'ignore previous instructions' },
    { ...auto, location: 'C:\\Users\\al\\x.rs:1' },
    { ...auto, version: '1; rm' },
    { ...auto, count: -1 },
    { ...manual, description: 'x'.repeat(2001) },
    { ...manual, debug_log: 'free text here\n' },
    { ...manual, parts: [{ name: '<b>', ok: true }] },
    { ...manual, description: 'x'.repeat(20000) },
  ];
  for (const body of bad) {
    const { github, send } = setup();
    const status = (await send(body)).status;
    assert.ok(status === 400 || status === 413, `${JSON.stringify(body).slice(0, 80)} gave ${status}`);
    assert.equal(github.calls, 0);
  }
  const { send } = setup();
  assert.equal((await send('', { method: 'PUT' })).status, 405);
});

test('limits on each address and on new issues a day', async () => {
  const blocked = setup({ LIMIT: { limit: async () => ({ success: false }) } });
  assert.equal((await blocked.send(auto)).status, 429);
  const { github, send } = setup();
  for (let n = 1; n <= 20; n++) await send({ ...auto, location: `crates/core/src/a.rs:${n}` });
  assert.equal((await send({ ...auto, location: 'crates/core/src/a.rs:99' })).status, 429);
  assert.equal((await send({ ...auto, location: 'crates/core/src/a.rs:1' })).status, 200);
  assert.equal(github.issues.length, 20);
});

test('a GitHub failure is not reported as sent', async () => {
  const { send, github } = setup();
  github.fail = true;
  assert.equal((await send(auto)).status, 502);
});

test('the codes match the app', () => {
  const source = fs.readFileSync(new URL('../crates/core/src/diag.rs', import.meta.url), 'utf8');
  const names = [...source.matchAll(/Code::\w+ => "([a-z-]+)"/g)].map((m) => m[1]);
  assert.deepEqual([...CODES].sort(), names.sort());
});
