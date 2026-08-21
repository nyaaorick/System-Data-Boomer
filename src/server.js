// Local HTTP server. Binds 127.0.0.1 only, token-guarded, no network egress.
// The only mutating route is POST /api/delete, which is permanent. AI.md §3, §7.
import http from 'node:http';
import { randomBytes, timingSafeEqual } from 'node:crypto';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { homedir } from 'node:os';
import path from 'node:path';
import fs from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { TARGETS, TIERS, GROUPS, BASELINE, TARGETS_BY_ID, isDeletable } from './catalog.js';
import {
  scanAll, scanTarget, diskUsage, probeFullDiskAccess, expand, collapse,
  sudoStatus, sudoUnlock, sudoDrop, openFdaSettings, FDA_SETTINGS_URL,
} from './scan.js';
import { removeBestEffort, trashBestEffort } from './remove.js';

const run = promisify(execFile);
const HOME = homedir();
const ROOT = path.dirname(fileURLToPath(import.meta.url));
const PUBLIC = path.join(ROOT, 'public');
// ~/Library/Logs is the correct macOS home for this. The previous project-relative
// path resolved inside the .app bundle once packaged, which is read-only for a
// non-admin user in /Applications and would break signing.
const LOG_DIR = path.join(HOME, 'Library', 'Logs', 'System Data Boomer');
const ACTION_LOG = path.join(LOG_DIR, 'actions.log');

async function appendAction(line) {
  try {
    await fs.mkdir(LOG_DIR, { recursive: true });
    await fs.appendFile(ACTION_LOG, line, 'utf8');
  } catch {
    // Logging must never block or fail the operation the user asked for.
  }
}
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
  if (!isDeletable(id)) {
    // Two distinct reasons, and conflating them makes the refusal look arbitrary.
    const why = t.tier === 'NEVER'
      ? `is tier NEVER — live user data or OS-managed state`
      : t.requiresRoot
        ? `is root-owned, and elevation in this tool is scan-only: sudo is never used to delete`
        : `is managed by macOS and has no fixed path to act on`;
    return { error: `"${t.label}" ${why}. Refused.`, code: 403 };
  }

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
  return { target: t, abs, isSelf };
}


/** Combined permission state for the UI's access panel. */
async function accessState() {
  const [fda, sudo] = await Promise.all([probeFullDiskAccess(), sudoStatus(true)]);
  return {
    fullDiskAccess: fda,
    sudo: { active: sudo, scanOnly: true },
    settingsUrl: FDA_SETTINGS_URL,
  };
}

async function handleApi(req, res, url) {
  const route = url.pathname;

  if (route === '/api/catalog') {
    return json(res, 200, {
      targets: TARGETS.map((t) => ({ ...t, paths: t.paths })),
      tiers: TIERS,
      groups: GROUPS,
      baseline: BASELINE,
      access: await accessState(),
      home: HOME,
    });
  }

  if (route === '/api/disk') {
    return json(res, 200, await diskUsage());
  }

  // --- access: Full Disk Access + administrator elevation -------------------
  if (route === '/api/access') {
    return json(res, 200, await accessState());
  }

  if (route === '/api/access/fda-settings' && req.method === 'POST') {
    await openFdaSettings();
    return json(res, 200, { ok: true, url: FDA_SETTINGS_URL });
  }

  if (route === '/api/access/unlock' && req.method === 'POST') {
    const body = await readBody(req);
    const secret = typeof body.secret === 'string' ? body.secret : '';
    if (!secret) return json(res, 400, { error: 'no password supplied' });

    const result = await sudoUnlock(secret);
    // The secret is never stored, logged, or echoed. Drop the only reference now.
    body.secret = null;

    if (!result.ok) return json(res, 401, { error: result.reason || 'could not authorize' });
    await appendAction(`${new Date().toISOString()}\tELEVATE\tsudo ticket obtained (scan-only)\n`);
    return json(res, 200, { ok: true, access: await accessState() });
  }

  if (route === '/api/access/lock' && req.method === 'POST') {
    await sudoDrop();
    await appendAction(`${new Date().toISOString()}\tELEVATE\tsudo ticket dropped\n`);
    return json(res, 200, { ok: true, access: await accessState() });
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

  // Two modes. `trash` (default) is recoverable and frees no space until the
  // Trash is emptied; `permanent` is rm -rf and frees space immediately.
  //
  // Confirmation is proportionate to what is actually at stake, not uniform:
  // typing the target name is required only for a permanent delete of a CAUTION
  // target. SAFE material is regenerable, so making the user type a name to
  // reclaim a cache is friction with no safety value.
  if (route === '/api/delete' && req.method === 'POST') {
    const body = await readBody(req);
    const check = await resolveTrashTarget(String(body.id || ''), String(body.path || ''));
    if (check.error) return json(res, check.code, { error: check.error });

    const { target, abs } = check;
    const permanent = body.mode === 'permanent';
    const needsTypedName = permanent && target.tier === 'CAUTION';

    if (needsTypedName && body.confirm !== target.label) {
      return json(res, 400, { error: `permanently deleting a "clean with care" target requires typing "${target.label}" exactly` });
    }

    const before = await scanTarget(target.id).catch(() => ({ bytes: 0 }));

    const { skipped } = permanent
      ? await removeBestEffort(abs, { keepRoot: check.isSelf, display: collapse })
      : await trashBestEffort(abs, { keepRoot: check.isSelf, display: collapse, trashDir: path.join(HOME, '.Trash') });

    const after = await scanTarget(target.id).catch(() => ({ bytes: 0 }));
    const moved = Math.max(0, before.bytes - after.bytes);

    // Everything blocked and nothing moved is a genuine failure; anything else is
    // a real (if partial) result and must be reported as one.
    if (moved === 0 && skipped.length) {
      const tcc = skipped.some((k) => k.code === 'EPERM' || k.code === 'EACCES');
      return json(res, 403, {
        error: tcc
          ? 'Nothing could be removed: macOS is protecting these paths. Grant Full Disk Access in the Access panel above, restart the app, and try again.'
          : `Nothing could be removed (${skipped[0].code}${skipped[0].hint ? ' — ' + skipped[0].hint : ''}).`,
        skipped: skipped.slice(0, 10),
        skippedCount: skipped.length,
      });
    }

    const verb = permanent ? 'DELETE' : 'TRASH';
    const line = `${new Date().toISOString()}\t${verb}\t${target.id}\t${collapse(abs)}\t${moved}` +
      (skipped.length ? `\tskipped=${skipped.length}` : '') + '\n';
    await appendAction(line);

    return json(res, 200, {
      ok: true,
      mode: permanent ? 'permanent' : 'trash',
      recoverable: !permanent,
      path: collapse(abs),
      freedBytes: permanent ? moved : 0,   // a Trash move frees nothing yet
      movedBytes: moved,
      keptRoot: check.isSelf,
      skippedCount: skipped.length,
      skipped: skipped.slice(0, 10),
      target: after,
    });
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
  const who = fda.app?.name ? `"${fda.app.name}"` : 'your terminal';
  console.log(`  Note: ${who} does not have Full Disk Access yet, so parts of`);
  console.log(`  ~/Library cannot be measured and will show as "needs access".`);
  console.log(`  Fix both permissions from the Access panel in the page — it can`);
  console.log(`  open the right Settings pane and take an admin password for`);
  console.log(`  measuring root-owned paths. Elevation is scan-only: sudo is`);
  console.log(`  never used to delete anything.\n`);
}
console.log(`  Ctrl-C to stop.\n`);

if (!process.argv.includes('--no-open')) {
  run('open', [link]).catch(() => console.log('  (could not auto-open a browser; use the link above)'));
}
