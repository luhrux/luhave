// Puts the share server online in your own Cloudflare account. Run it once, in this folder:
//
//   cd E:\Luhave\share
//   node setup.mjs
//
// It opens Cloudflare in the browser to sign in (the first time), creates the storage for the clips
// and the list of clips, puts the server online and prints its address. Running it again is safe:
// what exists already is kept, and the server is updated.
//
// The admin token (to delete any clip with admin.mjs) is made here and saved only on this computer,
// in .luhave/share-admin.json in your user folder. Nobody else sees it.
import { spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
process.chdir(here);
const BUCKET = 'luhave-clips';
const DATABASE = 'luhave-share';
const ADMIN_FILE = join(homedir(), '.luhave', 'share-admin.json');
const wrangler = join(here, 'node_modules', '.bin', process.platform === 'win32' ? 'wrangler.cmd' : 'wrangler');

if (!existsSync(wrangler)) {
  console.error('Wrangler is missing. Run "npm install" in this folder first.');
  process.exit(1);
}

/** Run wrangler; `quiet` keeps its output for us instead of showing it. */
function run(args, { quiet = false, input } = {}) {
  const r = spawnSync(wrangler, args, {
    stdio: [input === undefined ? 'inherit' : 'pipe', quiet ? 'pipe' : 'inherit', quiet ? 'pipe' : 'inherit'],
    input,
    encoding: 'utf8',
    shell: process.platform === 'win32',
  });
  return { ok: r.status === 0, out: `${r.stdout ?? ''}${r.stderr ?? ''}` };
}

function step(text) {
  console.log(`\n==> ${text}`);
}

function fail(text) {
  console.error(`\nStopped: ${text}`);
  process.exit(1);
}

step('Cloudflare account');
if (!run(['whoami', '--json'], { quiet: true }).ok) {
  console.log('Your browser opens. Sign in to Cloudflare and allow Wrangler.');
  if (!run(['login']).ok) fail('signing in did not work.');
}
console.log('Signed in.');

step(`Storage for the clips (R2 bucket "${BUCKET}")`);
let r = run(['r2', 'bucket', 'create', BUCKET], { quiet: true });
if (!r.ok && !/already exists|already own/i.test(r.out)) {
  console.log(r.out);
  fail('Cloudflare did not create the storage. If it asks for R2 to be turned on (and a card), do that on dash.cloudflare.com → R2, then run this again.');
}
// A second safety net: Cloudflare itself deletes files after 15 days, even if the server's own
// daily cleanup did not run.
r = run(['r2', 'bucket', 'lifecycle', 'add', BUCKET, 'delete-after-15-days', '--expire-days', '15', '--force'], { quiet: true });
if (!r.ok && !/already exists/i.test(r.out)) console.log(`(Could not add the 15-day rule; the daily cleanup still runs.)\n${r.out}`);
console.log('Ready.');

step(`List of clips (D1 database "${DATABASE}")`);
r = run(['d1', 'create', DATABASE], { quiet: true });
if (!r.ok && !/already exists/i.test(r.out)) {
  console.log(r.out);
  fail('Cloudflare did not create the database.');
}
const list = run(['d1', 'list', '--json'], { quiet: true });
let id;
try {
  id = JSON.parse(list.out.slice(list.out.indexOf('['))).find((d) => d.name === DATABASE)?.uuid;
} catch {}
if (!id) fail(`could not find the database "${DATABASE}".\n${list.out}`);
const conf = readFileSync('wrangler.jsonc', 'utf8');
writeFileSync('wrangler.jsonc', conf.replace(/"database_id": "[0-9a-f-]{36}"/, `"database_id": "${id}"`));
if (!run(['d1', 'execute', DATABASE, '--remote', '--file', 'schema.sql', '--yes']).ok) fail('could not set up the database.');

step('Putting the server online');
r = run(['deploy']);
if (!r.ok) fail('Cloudflare did not take the server. Read the message above.');

step('Secrets of the server');
let admin = existsSync(ADMIN_FILE) ? JSON.parse(readFileSync(ADMIN_FILE, 'utf8')) : null;
if (!admin?.token) {
  admin = { token: randomBytes(32).toString('base64url') };
  if (!run(['secret', 'put', 'ADMIN_TOKEN'], { quiet: true, input: admin.token }).ok) fail('could not save the admin token.');
  // Scrambles IP addresses before they are stored. Nobody needs to know it, not even you.
  if (!run(['secret', 'put', 'IP_SALT'], { quiet: true, input: randomBytes(32).toString('base64url') }).ok) fail('could not save IP_SALT.');
}

step('Address of the server');
// A second time without questions (the first may ask for a workers.dev name), to read the address.
const again = run(['deploy'], { quiet: true }).out;
const found = again.match(/https:\/\/luhave-share\.[a-z0-9-]+\.workers\.dev/);
const url = found ? found[0] : admin.url;
if (url) admin.url = url;
else console.log('Open dash.cloudflare.com, Workers & Pages, luhave-share. Its address ends with .workers.dev.');
mkdirSync(dirname(ADMIN_FILE), { recursive: true });
writeFileSync(ADMIN_FILE, JSON.stringify(admin, null, 2), { mode: 0o600 });

const ok = url && (await fetch(`${url}/robots.txt`).then((x) => x.ok).catch(() => false));
console.log(`\nDone. The share server is online${url ? ` at:\n\n  ${url}\n` : '.'}`);
if (url && !ok) console.log('(It did not answer yet. New addresses can take a few minutes.)');
console.log('The admin token is saved in', ADMIN_FILE);
console.log('Tell Claude the address above (it is not secret), so Luhave can use it.');
