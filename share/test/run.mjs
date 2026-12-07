// Tests the share server on a local copy of Cloudflare (no account needed): `npm test` in this folder.
// Starts `wrangler dev` with throwaway data, sends real requests, and checks the answers.
import { spawn, spawnSync } from 'node:child_process';
import { rmSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import assert from 'node:assert/strict';

const PORT = 8799;
const BASE = `http://127.0.0.1:${PORT}`;
const ADMIN = 'test-admin-token-0123456789abcdef0123456789';
const state = mkdtempSync(join(tmpdir(), 'luhave-share-test-'));
const wrangler = process.platform === 'win32' ? 'node_modules\\.bin\\wrangler.cmd' : 'node_modules/.bin/wrangler';

function run(args) {
  const r = spawnSync(wrangler, args, { stdio: 'pipe', shell: process.platform === 'win32', encoding: 'utf8' });
  if (r.status !== 0) throw new Error(`wrangler ${args.join(' ')} failed:\n${r.stdout}\n${r.stderr}`);
}

async function startServer(vars) {
  const args = ['dev', '--local', '--ip', '127.0.0.1', '--port', String(PORT), '--persist-to', state, '--test-scheduled',
    '--show-interactive-dev-session=false', '--var', `ADMIN_TOKEN:${ADMIN}`, '--var', 'IP_SALT:test-salt',
    ...vars.flatMap((v) => ['--var', v])];
  const child = spawn(wrangler, args, { stdio: 'pipe', shell: process.platform === 'win32' });
  let log = '';
  child.stdout.on('data', (d) => (log += d));
  child.stderr.on('data', (d) => (log += d));
  for (let i = 0; i < 120; i++) {
    try {
      if ((await fetch(`${BASE}/robots.txt`)).ok) return { child, log: () => log };
    } catch {}
    await new Promise((r) => setTimeout(r, 500));
  }
  child.kill();
  throw new Error(`wrangler dev did not start:\n${log}`);
}

function stop(server) {
  if (process.platform === 'win32') spawnSync('taskkill', ['/pid', String(server.child.pid), '/t', '/f'], { stdio: 'ignore' });
  else server.child.kill('SIGTERM');
}

/** A tiny file that starts like an MP4. The server only checks the start; Luhave sends real ones. */
function fakeMp4(size) {
  const b = new Uint8Array(size);
  b.set([0, 0, 0, 0x18, ...new TextEncoder().encode('ftypisom')]);
  for (let i = 12; i < size; i++) b[i] = i % 251;
  return b;
}

const upload = (body, ip = '1.1.1.1', extra = {}) =>
  fetch(`${BASE}/api/clips`, { method: 'POST', body, headers: { 'content-type': 'video/mp4', 'cf-connecting-ip': ip, ...extra } });

let failures = 0;
async function test(name, fn) {
  try {
    await fn();
    console.log(`ok    ${name}`);
  } catch (e) {
    failures++;
    console.log(`FAIL  ${name}\n${e.stack}`);
  }
}

run(['d1', 'execute', 'luhave-share', '--local', '--persist-to', state, '--file', 'schema.sql']);

let server = await startServer(['MAX_CLIP_MB:1', 'MAX_UPLOADS_PER_DAY:3', 'MAX_UPLOADS_ALL_PER_DAY:8', 'MAX_TOTAL_GB:0.003', 'REPORTS_TO_HIDE:2']);
try {
  let clip;
  const data = fakeMp4(300_000);

  await test('upload gives a link and a delete key', async () => {
    const r = await upload(data, '1.1.1.1', { 'x-luhave-width': '1280', 'x-luhave-height': '720' });
    assert.equal(r.status, 201);
    clip = await r.json();
    assert.match(clip.id, /^[0-9A-Za-z]{10}$/);
    assert.equal(clip.url, `${BASE}/c/${clip.id}`);
    assert.ok(clip.deleteKey.length >= 40);
    const days = (clip.expiresAt - Date.now() / 1000) / 86400;
    assert.ok(days > 13.99 && days <= 14, `expires in ${days} days`);
  });

  await test('the page shows the video and link preview tags', async () => {
    const r = await fetch(clip.url);
    assert.equal(r.status, 200);
    const html = await r.text();
    assert.ok(html.includes(`src="/v/${clip.id}.mp4"`));
    assert.ok(html.includes(`<meta property="og:video" content="${BASE}/v/${clip.id}.mp4">`));
    assert.ok(html.includes('<meta property="og:video:width" content="1280">'));
    assert.ok(!html.includes('og:image'), 'no picture yet');
    assert.ok(html.includes('Report'));
    assert.match(r.headers.get('content-security-policy'), /default-src 'none'/);
  });

  await test('the video comes back unchanged, also in parts', async () => {
    let r = await fetch(`${BASE}/v/${clip.id}.mp4`);
    assert.equal(r.status, 200);
    assert.equal(r.headers.get('content-type'), 'video/mp4');
    assert.deepEqual(new Uint8Array(await r.arrayBuffer()), data);
    r = await fetch(`${BASE}/v/${clip.id}.mp4`, { headers: { range: 'bytes=100-199' } });
    assert.equal(r.status, 206);
    assert.equal(r.headers.get('content-range'), `bytes 100-199/${data.length}`);
    assert.deepEqual(new Uint8Array(await r.arrayBuffer()), data.slice(100, 200));
    r = await fetch(`${BASE}/v/${clip.id}.mp4`, { headers: { range: 'bytes=299000-' } });
    assert.equal(r.status, 206);
    assert.equal(r.headers.get('content-range'), `bytes 299000-299999/${data.length}`);
    assert.equal((await r.arrayBuffer()).byteLength, 1000);
    r = await fetch(`${BASE}/v/${clip.id}.mp4`, { method: 'HEAD' });
    assert.equal(r.headers.get('content-length'), String(data.length));
  });

  await test('a preview picture needs the delete key and must be a JPEG', async () => {
    const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 1, 2, 3, 0xff, 0xd9]);
    const put = (key, body) => fetch(`${BASE}/api/clips/${clip.id}/thumbnail`, { method: 'PUT', body, headers: { authorization: `Bearer ${key}` } });
    assert.equal((await put('wrong', jpeg)).status, 403);
    assert.equal((await put(clip.deleteKey, new Uint8Array([1, 2, 3]))).status, 415);
    assert.equal((await put(clip.deleteKey, jpeg)).status, 200);
    const r = await fetch(`${BASE}/t/${clip.id}.jpg`);
    assert.equal(r.headers.get('content-type'), 'image/jpeg');
    assert.deepEqual(new Uint8Array(await r.arrayBuffer()), jpeg);
    assert.ok((await (await fetch(clip.url)).text()).includes(`<meta property="og:image" content="${BASE}/t/${clip.id}.jpg">`));
  });

  await test('files that are not MP4 are refused', async () => {
    const r = await upload(new TextEncoder().encode('<html>hello this is not a video</html>'), '9.9.9.1');
    assert.equal(r.status, 415);
    assert.match((await r.json()).error, /MP4/);
  });

  await test('clips over the size limit are refused', async () => {
    const r = await upload(fakeMp4(1_000_001), '9.9.9.2');
    assert.equal(r.status, 413);
    assert.match((await r.json()).error, /larger than 1 MB/);
  });

  await test('unknown and malformed links show nothing', async () => {
    assert.equal((await fetch(`${BASE}/c/AAAAAAAAAA`)).status, 404);
    assert.equal((await fetch(`${BASE}/v/AAAAAAAAAA.mp4`)).status, 404);
    assert.equal((await fetch(`${BASE}/c/../../etc`)).status, 404);
    assert.equal((await fetch(`${BASE}/c/${clip.id}x`)).status, 404);
  });

  await test('the upload limit per person works, other people can still upload', async () => {
    assert.equal((await upload(fakeMp4(1000), '1.1.1.1')).status, 201);
    assert.equal((await upload(fakeMp4(1000), '1.1.1.1')).status, 201);
    const r = await upload(fakeMp4(1000), '1.1.1.1');
    assert.equal(r.status, 429);
    assert.match((await r.json()).error, /limit/);
    assert.equal((await upload(fakeMp4(1000), '2.2.2.2')).status, 201);
  });

  await test('the server refuses uploads when all clips together reach the limit', async () => {
    // Limit 3 MB; 0.3 MB + 3 small ones are stored. 3 more of 0.9 MB do not fit.
    assert.equal((await upload(fakeMp4(900_000), '3.3.3.1')).status, 201);
    assert.equal((await upload(fakeMp4(900_000), '3.3.3.2')).status, 201);
    const r = await upload(fakeMp4(900_000), '3.3.3.3');
    assert.equal(r.status, 507);
    assert.match((await r.json()).error, /full/);
  });

  await test('reports: one per person, hidden after two, admin can restore', async () => {
    const rep = (ip) => fetch(`${clip.url}/report`, { method: 'POST', redirect: 'manual', headers: { 'cf-connecting-ip': ip } });
    let r = await rep('5.5.5.5');
    assert.equal(r.status, 303);
    assert.equal(r.headers.get('location'), `/c/${clip.id}?reported=1`);
    assert.ok((await (await fetch(`${clip.url}?reported=1`)).text()).includes('the report was sent'));
    await rep('5.5.5.5'); // the same person again does not count
    assert.equal((await fetch(clip.url)).status, 200);
    const list = await (await fetch(`${BASE}/api/admin/clips`, { headers: { authorization: `Bearer ${ADMIN}` } })).json();
    assert.equal(list.reported.find((c) => c.id === clip.id).reports, 1);
    await rep('6.6.6.6');
    assert.equal((await fetch(clip.url)).status, 410);
    assert.equal((await fetch(`${BASE}/v/${clip.id}.mp4`)).status, 404);
    assert.equal((await fetch(`${BASE}/api/admin/clips`)).status, 403);
    assert.equal((await fetch(`${BASE}/api/admin/clips/${clip.id}/restore`, { method: 'POST', headers: { authorization: 'Bearer nope' } })).status, 403);
    r = await fetch(`${BASE}/api/admin/clips/${clip.id}/restore`, { method: 'POST', headers: { authorization: `Bearer ${ADMIN}` } });
    assert.equal(r.status, 200);
    assert.equal((await fetch(clip.url)).status, 200);
  });

  await test('deleting needs the delete key, then the clip is gone', async () => {
    const del = (key) => fetch(`${BASE}/api/clips/${clip.id}`, { method: 'DELETE', headers: { authorization: `Bearer ${key}` } });
    assert.equal((await del('wrong')).status, 403);
    assert.equal((await fetch(clip.url)).status, 200);
    assert.equal((await del(clip.deleteKey)).status, 200);
    assert.equal((await fetch(clip.url)).status, 404);
    assert.equal((await fetch(`${BASE}/v/${clip.id}.mp4`)).status, 404);
    assert.equal((await fetch(`${BASE}/t/${clip.id}.jpg`)).status, 404);
    const again = await del(clip.deleteKey);
    assert.equal(again.status, 200);
    assert.equal((await again.json()).gone, true);
  });

  await test('the admin token can delete any clip', async () => {
    const c = await (await upload(fakeMp4(1000), '7.7.7.7')).json();
    const r = await fetch(`${BASE}/api/clips/${c.id}`, { method: 'DELETE', headers: { authorization: `Bearer ${ADMIN}` } });
    assert.equal(r.status, 200);
    assert.equal((await fetch(c.url)).status, 404);
  });
  await test('uploads of everyone together stop at the daily limit, also after deleting', async () => {
    // 7 uploads so far (refused ones do not count), some of them deleted since. The limit is 8.
    assert.equal((await upload(fakeMp4(1000), '9.1.1.1')).status, 201);
    const r = await upload(fakeMp4(1000), '9.1.1.2');
    assert.equal(r.status, 429);
    assert.match((await r.json()).error, /uploads today/);
  });
} finally {
  stop(server);
}

// Clips that expire after 3 seconds: the page goes away at once, the daily cleanup removes the files.
server = await startServer(['KEEP_DAYS:0.0000347']);
try {
  await test('expired clips disappear and the cleanup deletes them', async () => {
    const c = await (await upload(fakeMp4(5000), '8.8.8.8')).json();
    assert.equal((await fetch(c.url)).status, 200);
    await new Promise((r) => setTimeout(r, 4000));
    assert.equal((await fetch(c.url)).status, 404);
    assert.equal((await fetch(`${BASE}/v/${c.id}.mp4`)).status, 404);
    const before = await (await fetch(`${BASE}/api/admin/clips`, { headers: { authorization: `Bearer ${ADMIN}` } })).json();
    assert.ok(before.total.clips >= 1);
    assert.equal((await fetch(`${BASE}/__scheduled?cron=17+3+*+*+*`)).status, 200);
    await new Promise((r) => setTimeout(r, 1000));
    const after = await (await fetch(`${BASE}/api/admin/clips`, { headers: { authorization: `Bearer ${ADMIN}` } })).json();
    // Clips of the first run stay: they are online for 14 days.
    assert.equal(after.total.clips, before.total.clips - 1);
  });
} finally {
  stop(server);
}

rmSync(state, { recursive: true, force: true });
console.log(failures ? `\n${failures} test(s) failed` : '\nall tests passed');
process.exit(failures ? 1 : 0);
