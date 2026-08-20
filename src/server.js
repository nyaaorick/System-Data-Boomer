// Local HTTP server. Binds 127.0.0.1 only, token-guarded, no network egress.
// The only mutating route is POST /api/trash. AI.md §3, §7.
import http from 'node:http';
import { randomBytes, timingSafeEqual } from 'node:crypto';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { homedir } from 'node:os';
import path from 'node:path';
import fs from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { TARGETS, TIERS, GROUPS, BASELINE, TARGETS_BY_ID, isDeletable } from './catalog.js';
import { scanAll, scanTarget, diskUsage, probeFullDiskAccess, expand, collapse } from './scan.js';

const run = promisify(execFile);
const HOME = homedir();
const ROOT = path.dirname(fileURLToPath(import.meta.url));
const PUBLIC = path.join(ROOT, 'public');
const ACTION_LOG = path.join(ROOT, '..', 'boomer-actions.log');
const TOKEN = randomBytes(16).toString('hex');
const HOST = '127.0.0.1';

const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.css': 'text/css; charset=utf-8' };

function tokenOk(given) {
  if (typeof given !== 'string' || given.length !== TOKEN.length) return false;
  return timingSafeEqual(Buffer.from(given), Buffer.from(TOKEN));
}

// Reject any Host that is not loopback, so a rebound DNS name cannot drive us.
function hostOk(req) {
  const h = (req.headers.host || '').split(':')[0];
  return h === '127.0.0.1' || h === 'localhost' || h === '[::1]';
}

function json(res, code, body) {
  const payload = JSON.stringify(body);
  res.writeHead(code, {
    'content-type': 'application/json; charset=utf-8',
    'cache-control': 'no-store',
    'content-security-policy': "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'",
  });
  res.end(payload);
}

async function readBody(req, limit = 1 << 16) {
  const chunks = [];
  let size = 0;
  for await (const c of req) {
    size += c.length;
    if (size > limit) throw new Error('body too large');
    chunks.push(c);
  }
  if (!chunks.length) return {};
  try {
    return JSON.parse(Buffer.concat(chunks).toString('utf8'));
  } catch {
    throw new Error('invalid JSON body');
  }
}

/**
 * Validate a trash request server-side. The client is never trusted: tier,
 * path membership, and exclusions are all re-derived from the catalog here.
 */
async function resolveTrashTarget(id, rawPath) {
  const t = TARGETS_BY_ID.get(id);
  if (!t) return { error: 'unknown target', code: 404 };
  if (!isDeletable(id)) return { error: `"${t.label}" is tier ${t.tier} and cannot be removed by this tool`, code: 403 };

  const abs = path.resolve(expand(rawPath));
  const owned = t.paths.map((p) => path.resolve(expand(p)));

  // Either the target path itself, or one level inside it (drill-down cleanup).
  const isSelf = owned.includes(abs);
  const parent = path.dirname(abs);
  const isDirectChild = owned.includes(parent);
  if (!isSelf && !isDirectChild) return { error: 'path is not covered by that target', code: 403 };
  if (t.excludes?.includes(path.basename(abs))) return { error: 'path is broken out as its own target', code: 403 };
  if (abs === HOME || abs === '/' || abs.split(path.sep).length < 3) return { error: 'refusing an unsafely broad path', code: 403 };

  try {
    const st = await fs.lstat(abs);
    if (st.isSymbolicLink()) return { error: 'refusing to act on a symlink', code: 403 };
  } catch {
    return { error: 'path does not exist', code: 404 };
  }
  return { target: t, abs };
}

async function handleApi(req, res, url) {
  const route = url.pathname;

  if (route === '/api/catalog') {
    const fda = await probeFullDiskAccess();
    return json(res, 200, {
      targets: TARGETS.map((t) => ({ ...t, paths: t.paths })),
      tiers: TIERS,
      groups: GROUPS,
      baseline: BASELINE,
      fullDiskAccess: fda,
      home: HOME,
    });
  }

  if (route === '/api/disk') {
    return json(res, 200, await diskUsage());
  }

  if (route === '/api/scan') {
    const one = url.searchParams.get('id');
    if (one) {
      try {
        return json(res, 200, await scanTarget(one));
      } catch (err) {
        return json(res, 404, { error: String(err.message || err) });
      }
    }
    // NDJSON so the UI fills in progressively instead of waiting for the slowest du.
    res.writeHead(200, { 'content-type': 'application/x-ndjson; charset=utf-8', 'cache-control': 'no-store' });
    for await (const result of scanAll()) {
      if (res.writableEnded) break;
      res.write(JSON.stringify(result) + '\n');
    }
    return res.end();
  }

  if (route === '/api/reveal' && req.method === 'POST') {
    const body = await readBody(req);
    const abs = path.resolve(expand(String(body.path || '')));
    try {
      await fs.lstat(abs);
    } catch {
      return json(res, 404, { error: 'path does not exist' });
    }
    await run('open', ['-R', abs]);
    return json(res, 200, { ok: true });
  }

  if (route === '/api/trash' && req.method === 'POST') {
    const body = await readBody(req);
    const check = await resolveTrashTarget(String(body.id || ''), String(body.path || ''));
    if (check.error) return json(res, check.code, { error: check.error });

    const { target, abs } = check;
    if (body.confirm !== target.label) {
      return json(res, 400, { error: `confirmation text must exactly match "${target.label}"` });
    }

    const before = await scanTarget(target.id).catch(() => ({ bytes: 0 }));
    const trashDir = path.join(HOME, '.Trash');
    let dest = path.join(trashDir, path.basename(abs));
    try {
      await fs.lstat(dest);
      dest = path.join(trashDir, `${path.basename(abs)} ${Date.now()}`);
    } catch { /* name is free */ }

    try {
      await fs.rename(abs, dest); // move, never unlink — always undoable from the Trash
    } catch (err) {
      if (err.code === 'EXDEV') return json(res, 500, { error: 'path is on another volume; move it to the Trash from Finder instead' });
      return json(res, 500, { error: `move failed: ${err.code || err.message}` });
    }

    const after = await scanTarget(target.id).catch(() => ({ bytes: 0 }));
    const line = `${new Date().toISOString()}\tTRASH\t${target.id}\t${collapse(abs)}\t${before.bytes - after.bytes}\n`;
    await fs.appendFile(ACTION_LOG, line, 'utf8');
    return json(res, 200, { ok: true, movedTo: collapse(dest), freedBytes: Math.max(0, before.bytes - after.bytes), target: after });
  }

  return json(res, 404, { error: 'no such route' });
}

async function serveStatic(res, pathname) {
  const rel = pathname === '/' ? 'index.html' : pathname.slice(1);
  const file = path.join(PUBLIC, rel);
  if (!file.startsWith(PUBLIC)) return json(res, 403, { error: 'forbidden' });
  try {
    const buf = await fs.readFile(file);
    res.writeHead(200, {
      'content-type': MIME[path.extname(file)] || 'application/octet-stream',
      'cache-control': 'no-store',
      'content-security-policy': "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'",
    });
    res.end(buf);
  } catch {
    json(res, 404, { error: 'not found' });
  }
}

const server = http.createServer(async (req, res) => {
  try {
    if (!hostOk(req)) return json(res, 403, { error: 'loopback only' });
    const url = new URL(req.url, `http://${HOST}`);

    if (url.pathname.startsWith('/api/')) {
      if (!tokenOk(url.searchParams.get('t'))) return json(res, 403, { error: 'bad or missing session token' });
      return await handleApi(req, res, url);
    }
    return await serveStatic(res, url.pathname);
  } catch (err) {
    json(res, 500, { error: String(err.message || err) });
  }
});

function listen(port, attemptsLeft = 12) {
  return new Promise((resolve, reject) => {
    server.once('error', (err) => {
      if (err.code === 'EADDRINUSE' && attemptsLeft > 0) resolve(listen(port + 1, attemptsLeft - 1));
      else reject(err);
    });
    server.listen(port, HOST, () => resolve(server.address().port));
  });
}

const port = await listen(Number(process.env.PORT) || 7777);
const link = `http://${HOST}:${port}/?t=${TOKEN}`;
const fda = await probeFullDiskAccess();

console.log(`\n  System Data Boomer  ·  read-only scan of macOS System Data\n`);
console.log(`  ${link}\n`);
if (!fda.granted) {
  console.log(`  Note: this terminal does not have Full Disk Access, so parts of`);
  console.log(`  ~/Library cannot be measured and will show as "needs permission".`);
  console.log(`  Granting it is optional: System Settings > Privacy & Security >`);
  console.log(`  Full Disk Access. This tool never asks for sudo.\n`);
}
console.log(`  Ctrl-C to stop.\n`);

if (!process.argv.includes('--no-open')) {
  run('open', [link]).catch(() => console.log('  (could not auto-open a browser; use the link above)'));
}
