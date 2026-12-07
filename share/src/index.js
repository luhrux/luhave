// Luhave share server: stores clips that people share from Luhave and shows them on a page.
// Runs on Cloudflare Workers, with the videos in R2 and the list of clips in D1.
//
//   POST   /api/clips                  upload a clip (the MP4 file is the body); answers with the link
//   PUT    /api/clips/<id>/thumbnail   add the preview picture (JPEG), with the delete key
//   DELETE /api/clips/<id>             delete, with the delete key (or the admin token)
//   GET    /c/<id>                     the page with the video
//   POST   /c/<id>/report              report a clip (form on the page)
//   GET    /v/<id>.mp4                 the video itself
//   GET    /t/<id>.jpg                 the preview picture
//   GET    /api/admin/clips            reported and hidden clips (admin token)
//   POST   /api/admin/clips/<id>/restore  show a hidden clip again (admin token)

const MB = 1_000_000;
const DAY = 86_400;
const MAX_THUMB_BYTES = 500_000;
const ID_ALPHABET = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz';
const ID_LENGTH = 10; // 62^10, about 8 * 10^17 possible links

export default {
  async fetch(request, env) {
    try {
      return await route(request, env);
    } catch (e) {
      console.error(e && e.stack ? e.stack : String(e));
      return json({ error: 'Something went wrong on the share server. Please try again later.' }, 500);
    }
  },

  async scheduled(_event, env) {
    await deleteExpired(env);
  },
};

async function route(request, env) {
  const url = new URL(request.url);
  const path = url.pathname;
  const method = request.method;
  let m;

  if (path === '/api/clips' && method === 'POST') return upload(request, env, url);
  if ((m = path.match(/^\/api\/clips\/([0-9A-Za-z]{10})$/)) && method === 'DELETE') return remove(request, env, m[1]);
  if ((m = path.match(/^\/api\/clips\/([0-9A-Za-z]{10})\/thumbnail$/)) && method === 'PUT') return putThumb(request, env, m[1]);
  if ((m = path.match(/^\/c\/([0-9A-Za-z]{10})$/)) && (method === 'GET' || method === 'HEAD')) return page(env, url, m[1]);
  if ((m = path.match(/^\/c\/([0-9A-Za-z]{10})\/report$/)) && method === 'POST') return report(request, env, m[1]);
  if ((m = path.match(/^\/v\/([0-9A-Za-z]{10})\.mp4$/)) && (method === 'GET' || method === 'HEAD')) return video(request, env, m[1]);
  if ((m = path.match(/^\/t\/([0-9A-Za-z]{10})\.jpg$/)) && (method === 'GET' || method === 'HEAD')) return thumb(env, m[1]);
  if (path === '/api/admin/clips' && method === 'GET') return adminList(request, env);
  if ((m = path.match(/^\/api\/admin\/clips\/([0-9A-Za-z]{10})\/restore$/)) && method === 'POST') return adminRestore(request, env, m[1]);
  if (path === '/' && method === 'GET') return htmlPage('Luhave', '<p>Clips shared with <a href="https://github.com/luhrux/luhave">Luhave</a> are shown here.</p>', 200);
  if (path === '/robots.txt') return new Response('User-agent: *\nDisallow: /\n', { headers: { 'content-type': 'text/plain' } });
  return notFound();
}

// ---------- upload ----------

async function upload(request, env, url) {
  if (!env.IP_SALT) return json({ error: 'The share server is not set up yet (IP_SALT is missing).' }, 503);
  const maxBytes = num(env.MAX_CLIP_MB, 50) * MB;
  const length = Number(request.headers.get('content-length'));
  if (!Number.isFinite(length) || length <= 0) return json({ error: 'The upload has no size.' }, 411);
  if (length > maxBytes) return json({ error: `The clip is larger than ${num(env.MAX_CLIP_MB, 50)} MB.` }, 413);

  const now = nowSecs();
  const uploader = await scramble(env, request);
  const recent = await env.DB.prepare('SELECT COUNT(*) AS n FROM clips WHERE uploader = ? AND created_at > ?')
    .bind(uploader, now - DAY).first('n');
  if (recent >= num(env.MAX_UPLOADS_PER_DAY, 20)) {
    return json({ error: `You shared ${recent} clips in the last 24 hours, which is the limit. Please try again later.` }, 429);
  }
  // Uploads of everyone together. Clips deleted since do not count back, so deleting cannot get around it.
  const today = await env.DB.prepare('SELECT COUNT(*) AS n FROM uploads WHERE at > ?').bind(now - DAY).first('n');
  if (today >= num(env.MAX_UPLOADS_ALL_PER_DAY, 1000)) {
    return json({ error: 'The share server has had as many uploads today as it allows. Please try again tomorrow.' }, 429);
  }
  const stored = await env.DB.prepare('SELECT COALESCE(SUM(size), 0) AS n FROM clips').first('n');
  if (stored + length > num(env.MAX_TOTAL_GB, 10) * 1000 * MB) {
    return json({ error: 'The share server is full right now. Old clips are deleted every day; please try again tomorrow.' }, 507);
  }

  const body = await request.arrayBuffer();
  if (body.byteLength !== length) return json({ error: 'The upload was cut off. Please try again.' }, 400);
  const head = new Uint8Array(body, 0, Math.min(12, body.byteLength));
  if (head.length < 12 || String.fromCharCode(...head.slice(4, 8)) !== 'ftyp') {
    return json({ error: 'Only MP4 videos can be shared.' }, 415);
  }

  const width = dimension(request.headers.get('x-luhave-width'));
  const height = dimension(request.headers.get('x-luhave-height'));
  const id = randomId();
  const deleteKey = base64url(crypto.getRandomValues(new Uint8Array(32)));
  const expires = now + num(env.KEEP_DAYS, 14) * DAY;

  await env.DB.prepare('INSERT INTO uploads (at) VALUES (?)').bind(now).run();
  await env.CLIPS.put(`clips/${id}.mp4`, body, { httpMetadata: { contentType: 'video/mp4' } });
  try {
    await env.DB.prepare(
      'INSERT INTO clips (id, created_at, expires_at, size, width, height, delete_hash, uploader) VALUES (?, ?, ?, ?, ?, ?, ?, ?)',
    ).bind(id, now, expires, length, width, height, await sha256(deleteKey), uploader).run();
  } catch (e) {
    await env.CLIPS.delete(`clips/${id}.mp4`);
    throw e;
  }
  return json({ id, url: `${url.origin}/c/${id}`, deleteKey, expiresAt: expires }, 201);
}

async function putThumb(request, env, id) {
  const clip = await live(env, id);
  if (!clip) return json({ error: 'This clip is not online anymore.' }, 404);
  if (!(await ownerOrAdmin(request, env, clip))) return json({ error: 'Wrong delete key.' }, 403);
  const length = Number(request.headers.get('content-length'));
  if (!Number.isFinite(length) || length <= 0 || length > MAX_THUMB_BYTES) return json({ error: 'The picture is too large.' }, 413);
  const body = await request.arrayBuffer();
  const b = new Uint8Array(body);
  if (b.length !== length || b[0] !== 0xff || b[1] !== 0xd8) return json({ error: 'The picture must be a JPEG.' }, 415);
  await env.CLIPS.put(`clips/${id}.jpg`, body, { httpMetadata: { contentType: 'image/jpeg' } });
  await env.DB.prepare('UPDATE clips SET has_thumb = 1 WHERE id = ?').bind(id).run();
  return json({ ok: true });
}

async function remove(request, env, id) {
  const clip = await env.DB.prepare('SELECT * FROM clips WHERE id = ?').bind(id).first();
  if (!clip) return json({ ok: true, gone: true }); // already deleted, or expired
  if (!(await ownerOrAdmin(request, env, clip))) return json({ error: 'Wrong delete key.' }, 403);
  await deleteClips(env, [clip.id]);
  return json({ ok: true });
}

// ---------- watching ----------

async function page(env, url, id) {
  const clip = await live(env, id);
  if (!clip) return htmlPage('Clip not found', '<p>This clip is not online anymore. Shared clips are deleted after a while.</p>', 404);
  if (clip.hidden) return htmlPage('Clip hidden', '<p>This clip was reported and is hidden until it is checked.</p>', 410);

  const videoUrl = `${url.origin}/v/${id}.mp4`;
  const thumbUrl = clip.has_thumb ? `${url.origin}/t/${id}.jpg` : null;
  const reported = url.searchParams.get('reported') === '1';
  const until = new Date(clip.expires_at * 1000).toISOString().slice(0, 10);
  const w = clip.width || 1280;
  const h = clip.height || 720;
  const meta = [
    ['og:type', 'video.other'],
    ['og:title', 'Luhave clip'],
    ['og:site_name', 'Luhave'],
    ['og:url', `${url.origin}/c/${id}`],
    ['og:video', videoUrl],
    ['og:video:url', videoUrl],
    ['og:video:secure_url', videoUrl],
    ['og:video:type', 'video/mp4'],
    ['og:video:width', String(w)],
    ['og:video:height', String(h)],
    ...(thumbUrl ? [['og:image', thumbUrl], ['og:image:width', String(w)], ['og:image:height', String(h)]] : []),
  ].map(([p, c]) => `<meta property="${p}" content="${esc(c)}">`).join('\n');
  const body = `
<video controls playsinline preload="metadata" width="${w}" height="${h}" src="/v/${id}.mp4"${thumbUrl ? ` poster="/t/${id}.jpg"` : ''}></video>
<div class="row">
  <span>Shared with <a href="https://github.com/luhrux/luhave">Luhave</a>. Online until ${until}.</span>
  ${reported
    ? '<span>Thanks, the report was sent.</span>'
    : `<form method="post" action="/c/${id}/report"><button type="submit">Report</button></form>`}
</div>`;
  return htmlPage('Luhave clip', body, 200, meta);
}

async function video(request, env, id) {
  const clip = await live(env, id);
  if (!clip || clip.hidden) return notFound();
  const key = `clips/${id}.mp4`;
  const headers = new Headers({
    'accept-ranges': 'bytes',
    'cache-control': 'public, max-age=300',
    'content-type': 'video/mp4',
    'x-content-type-options': 'nosniff',
  });
  if (request.method === 'HEAD') {
    const obj = await env.CLIPS.head(key);
    if (!obj) return notFound();
    headers.set('content-length', String(obj.size));
    headers.set('etag', obj.httpEtag);
    return new Response(null, { headers });
  }
  const range = request.headers.get('range');
  let obj;
  try {
    obj = await env.CLIPS.get(key, range ? { range: request.headers } : undefined);
  } catch {
    headers.set('content-range', `bytes */${clip.size}`);
    return new Response('Range Not Satisfiable', { status: 416, headers });
  }
  if (!obj) return notFound();
  headers.set('etag', obj.httpEtag);
  if (range && obj.range) {
    const offset = obj.range.offset ?? (obj.range.suffix !== undefined ? obj.size - obj.range.suffix : 0);
    const length = obj.range.length ?? (obj.size - offset);
    headers.set('content-range', `bytes ${offset}-${offset + length - 1}/${obj.size}`);
    headers.set('content-length', String(length));
    return new Response(obj.body, { status: 206, headers });
  }
  headers.set('content-length', String(obj.size));
  return new Response(obj.body, { headers });
}

async function thumb(env, id) {
  const clip = await live(env, id);
  if (!clip || clip.hidden || !clip.has_thumb) return notFound();
  const obj = await env.CLIPS.get(`clips/${id}.jpg`);
  if (!obj) return notFound();
  return new Response(obj.body, {
    headers: { 'content-type': 'image/jpeg', 'cache-control': 'public, max-age=300', 'x-content-type-options': 'nosniff' },
  });
}

async function report(request, env, id) {
  const clip = await live(env, id);
  if (!clip) return notFound();
  if (env.IP_SALT) {
    const reporter = await scramble(env, request);
    const added = await env.DB.prepare('INSERT OR IGNORE INTO reports (clip_id, reporter, created_at) VALUES (?, ?, ?)')
      .bind(id, reporter, nowSecs()).run();
    if (added.meta.changes > 0) {
      await env.DB.prepare('UPDATE clips SET reports = reports + 1, hidden = CASE WHEN reports + 1 >= ? THEN 1 ELSE hidden END WHERE id = ?')
        .bind(num(env.REPORTS_TO_HIDE, 3), id).run();
    }
  }
  return new Response(null, { status: 303, headers: { location: `/c/${id}?reported=1` } });
}

// ---------- admin ----------

async function adminList(request, env) {
  if (!isAdmin(request, env)) return json({ error: 'Wrong admin token.' }, 403);
  const { results } = await env.DB.prepare(
    'SELECT id, created_at, expires_at, size, reports, hidden FROM clips WHERE reports > 0 OR hidden = 1 ORDER BY reports DESC, created_at DESC LIMIT 200',
  ).all();
  const total = await env.DB.prepare('SELECT COUNT(*) AS clips, COALESCE(SUM(size), 0) AS bytes FROM clips').first();
  return json({ total, reported: results });
}

async function adminRestore(request, env, id) {
  if (!isAdmin(request, env)) return json({ error: 'Wrong admin token.' }, 403);
  await env.DB.batch([
    env.DB.prepare('UPDATE clips SET hidden = 0, reports = 0 WHERE id = ?').bind(id),
    env.DB.prepare('DELETE FROM reports WHERE clip_id = ?').bind(id),
  ]);
  return json({ ok: true });
}

// ---------- cleanup ----------

async function deleteExpired(env) {
  let total = 0;
  for (;;) {
    const { results } = await env.DB.prepare('SELECT id FROM clips WHERE expires_at <= ? LIMIT 400').bind(nowSecs()).all();
    if (results.length === 0) break;
    await deleteClips(env, results.map((r) => r.id));
    total += results.length;
  }
  await env.DB.prepare('DELETE FROM uploads WHERE at <= ?').bind(nowSecs() - 2 * DAY).run();
  if (total) console.log(`deleted ${total} expired clips`);
  return total;
}

async function deleteClips(env, ids) {
  await env.CLIPS.delete(ids.flatMap((id) => [`clips/${id}.mp4`, `clips/${id}.jpg`]));
  const marks = ids.map(() => '?').join(',');
  await env.DB.batch([
    env.DB.prepare(`DELETE FROM reports WHERE clip_id IN (${marks})`).bind(...ids),
    env.DB.prepare(`DELETE FROM clips WHERE id IN (${marks})`).bind(...ids),
  ]);
}

// ---------- helpers ----------

/** The clip if it exists and has not expired (the daily cleanup may not have run yet). */
async function live(env, id) {
  const clip = await env.DB.prepare('SELECT * FROM clips WHERE id = ?').bind(id).first();
  return clip && clip.expires_at > nowSecs() ? clip : null;
}

async function ownerOrAdmin(request, env, clip) {
  if (isAdmin(request, env)) return true;
  const key = bearer(request);
  return Boolean(key) && (await sha256(key)) === clip.delete_hash;
}

function isAdmin(request, env) {
  const token = bearer(request);
  return Boolean(env.ADMIN_TOKEN) && env.ADMIN_TOKEN.length >= 32 && token === env.ADMIN_TOKEN;
}

function bearer(request) {
  const h = request.headers.get('authorization') || '';
  return h.startsWith('Bearer ') ? h.slice(7).trim() : '';
}

/** IP addresses are only stored scrambled, with a secret that only the server has. */
async function scramble(env, request) {
  const ip = request.headers.get('cf-connecting-ip') || 'unknown';
  const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(env.IP_SALT), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  const sig = await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(ip));
  return hex(new Uint8Array(sig)).slice(0, 32);
}

async function sha256(text) {
  return hex(new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text))));
}

function randomId() {
  // Rejection sampling keeps every letter equally likely.
  let id = '';
  while (id.length < ID_LENGTH) {
    for (const b of crypto.getRandomValues(new Uint8Array(16))) {
      if (b < 248 && id.length < ID_LENGTH) id += ID_ALPHABET[b % 62];
    }
  }
  return id;
}

function dimension(v) {
  const n = Number(v);
  return Number.isInteger(n) && n > 0 && n <= 8192 ? n : null;
}

function num(v, fallback) {
  const n = Number(v);
  return Number.isFinite(n) && n > 0 ? n : fallback;
}

const nowSecs = () => Math.floor(Date.now() / 1000);
const hex = (b) => [...b].map((x) => x.toString(16).padStart(2, '0')).join('');
const base64url = (b) => btoa(String.fromCharCode(...b)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

function json(data, status = 200) {
  return new Response(JSON.stringify(data), {
    status,
    headers: { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' },
  });
}

function notFound() {
  return new Response('Not found', { status: 404, headers: { 'content-type': 'text/plain' } });
}

function htmlPage(title, body, status, meta = '') {
  const html = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex">
<title>${esc(title)}</title>
${meta}
<style>
  :root { color-scheme: dark; }
  body { margin: 0; min-height: 100vh; display: flex; flex-direction: column; align-items: center; justify-content: center;
         gap: 12px; padding: 16px; box-sizing: border-box; background: #0f1115; color: #c9ced8;
         font: 14px/1.5 system-ui, -apple-system, "Segoe UI", sans-serif; }
  video { max-width: min(100%, 1280px); max-height: 80vh; width: auto; height: auto; background: #000; border-radius: 8px; }
  .row { display: flex; gap: 16px; align-items: center; justify-content: space-between; width: min(100%, 1280px); flex-wrap: wrap; }
  a { color: #8fb4ff; }
  button { background: none; color: #8a92a3; border: 1px solid #2a2f3a; border-radius: 6px; padding: 4px 10px; font: inherit; cursor: pointer; }
  button:hover { color: #c9ced8; border-color: #444b5a; }
  form { margin: 0; }
</style>
</head>
<body>
${body}
</body>
</html>`;
  return new Response(html, {
    status,
    headers: {
      'content-type': 'text/html; charset=utf-8',
      'cache-control': 'no-store',
      'content-security-policy': "default-src 'none'; media-src 'self'; img-src 'self'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
      'referrer-policy': 'no-referrer',
      'x-content-type-options': 'nosniff',
    },
  });
}
