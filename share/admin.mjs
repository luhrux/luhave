// Look after the share server (with the admin token that setup.mjs saved on this computer):
//
//   node admin.mjs list                 reported and hidden clips, and how much is stored
//   node admin.mjs delete <link or id>  take any clip offline now
//   node admin.mjs restore <link or id> show a hidden clip again (after checking it)
import { readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

const ADMIN_FILE = join(homedir(), '.luhave', 'share-admin.json');
let admin;
try {
  admin = JSON.parse(readFileSync(ADMIN_FILE, 'utf8'));
} catch {
  console.error(`No admin token on this computer (${ADMIN_FILE}). Run "node setup.mjs" first.`);
  process.exit(1);
}
if (!admin.url || !admin.token) {
  console.error(`${ADMIN_FILE} has no address or token. Run "node setup.mjs" again.`);
  process.exit(1);
}

const [command, target] = process.argv.slice(2);
const id = target?.match(/([0-9A-Za-z]{10})\/?$/)?.[1];
const call = async (method, path) => {
  const r = await fetch(admin.url + path, { method, headers: { authorization: `Bearer ${admin.token}` } });
  const body = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(body.error ?? `the server answered ${r.status}`);
  return body;
};

try {
  if (command === 'list') {
    const { total, reported } = await call('GET', '/api/admin/clips');
    console.log(`${total.clips} clips online, ${(total.bytes / 1e9).toFixed(2)} GB.`);
    if (reported.length === 0) console.log('No reported clips.');
    for (const c of reported) {
      const day = new Date(c.created_at * 1000).toISOString().slice(0, 10);
      console.log(`${admin.url}/c/${c.id}  shared ${day}  reports: ${c.reports}${c.hidden ? '  HIDDEN' : ''}`);
    }
  } else if (command === 'delete' && id) {
    await call('DELETE', `/api/clips/${id}`);
    console.log(`Deleted ${id}.`);
  } else if (command === 'restore' && id) {
    await call('POST', `/api/admin/clips/${id}/restore`);
    console.log(`${id} is shown again.`);
  } else {
    console.log('Use: node admin.mjs list | delete <link> | restore <link>');
    process.exit(1);
  }
} catch (e) {
  console.error(`Did not work: ${e.message}`);
  process.exit(1);
}
