// Sizing layer. Read-only: nothing here mutates the filesystem.
// Elevation is scan-only — sudo is used for `du` and never for deletion. AI.md §3.4
import { execFile, spawn } from 'node:child_process';
import { promisify } from 'node:util';
import { homedir } from 'node:os';
import path from 'node:path';
import fs from 'node:fs/promises';
import { TARGETS, TARGETS_BY_ID } from './catalog.js';

const run = promisify(execFile);
const HOME = homedir();
const MAX_BUFFER = 32 * 1024 * 1024;
const CHILD_LIMIT = 20;

export function expand(p) {
  return p.startsWith('~') ? path.join(HOME, p.slice(1)) : p;
}
export function collapse(p) {
  return p.startsWith(HOME) ? '~' + p.slice(HOME.length) : p;
}

/* ------------------------------------------------------------ elevation --- */
// Cached for the duration of one scan so we don't spawn `sudo -n -v` 35 times.
let sudoCache = { ok: false, at: 0 };
const SUDO_TTL = 20_000;

/** Is a sudo ticket currently valid? Never prompts — `-n` fails instead of asking. */
export async function sudoStatus(force = false) {
  if (!force && Date.now() - sudoCache.at < SUDO_TTL) return sudoCache.ok;
  try {
    await run('sudo', ['-n', '-v'], { timeout: 5000 });
    sudoCache = { ok: true, at: Date.now() };
  } catch {
    sudoCache = { ok: false, at: Date.now() };
  }
  return sudoCache.ok;
}

/**
 * Validate the account password once to obtain a short-lived sudo ticket, then
 * discard it. The secret goes in on stdin only — never argv (which would be
 * visible in `ps`), never a file, never a log line, never a response body.
 */
export function sudoUnlock(secret) {
  return new Promise((resolve) => {
    let child;
    try {
      child = spawn('sudo', ['-S', '-p', '', '-v'], { stdio: ['pipe', 'ignore', 'pipe'] });
    } catch {
      return resolve({ ok: false, reason: 'could not start sudo' });
    }
    let stderr = '';
    const timer = setTimeout(() => {
      child.kill('SIGKILL');
      resolve({ ok: false, reason: 'timed out' });
    }, 15000);

    child.stderr.on('data', (d) => { stderr += d.toString(); });
    child.on('error', () => { clearTimeout(timer); resolve({ ok: false, reason: 'could not start sudo' }); });
    child.on('close', (code) => {
      clearTimeout(timer);
      sudoCache = { ok: code === 0, at: Date.now() };
      if (code === 0) return resolve({ ok: true });
      // Deliberately generic: never echo sudo's stderr, which can quote input.
      const wrong = /incorrect password|Sorry, try again/i.test(stderr);
      resolve({ ok: false, reason: wrong ? 'incorrect password' : 'sudo refused this account' });
    });

    child.stdin.on('error', () => {});
    child.stdin.end(secret + '\n');
  });
}

/** Explicitly expire the ticket. Always available to the user. */
export async function sudoDrop() {
  try { await run('sudo', ['-k'], { timeout: 5000 }); } catch { /* nothing to revoke */ }
  sudoCache = { ok: false, at: Date.now() };
  return { ok: true };
}

// Only these roots may ever be measured with elevation. A target path must sit
// inside one of them, so elevation can never be pointed somewhere arbitrary.
const ELEVATED_ROOTS = ['/private/var', '/Library', '/System/Volumes/Data', '/Users'];
const elevationAllowed = (abs) =>
  ELEVATED_ROOTS.some((r) => abs === r || abs.startsWith(r + '/'));

/* ------------------------------------------------------------------ du ---- */
async function du(target, depth, elevated = false) {
  // -s and -d are mutually exclusive on macOS du: -d 1 already prints the root
  // total as its last row, so we ask for depth when we want a child breakdown.
  const duArgs = depth ? ['-kx', '-d', '1', target] : ['-skx', target];
  const cmd = elevated ? 'sudo' : 'du';
  const args = elevated ? ['-n', 'du', ...duArgs] : duArgs;
  try {
    const { stdout, stderr } = await run(cmd, args, { maxBuffer: MAX_BUFFER });
    return { stdout, denied: isDenied(stderr) };
  } catch (err) {
    // du exits non-zero on any unreadable subdirectory but still reports what it
    // could read, so partial stdout is a normal result, not a failure.
    if (typeof err.stdout === 'string' && err.stdout.length) {
      return { stdout: err.stdout, denied: isDenied(err.stderr) };
    }
    if (isDenied(err.stderr)) return { stdout: '', denied: true };
    throw err;
  }
}

function isDenied(stderr) {
  return /Permission denied|Operation not permitted|not permitted/i.test(stderr || '');
}

/** Measure normally; if blocked and a sudo ticket exists, retry elevated. */
async function duSmart(abs, depth, canElevate) {
  let res;
  try {
    res = await du(abs, depth, false);
  } catch (err) {
    res = { stdout: '', denied: true, hardError: err };
  }
  const emptyish = !res.stdout.trim();
  if ((res.denied || emptyish) && canElevate && elevationAllowed(abs)) {
    try {
      const up = await du(abs, depth, true);
      if (up.stdout.trim()) return { ...up, elevated: true };
    } catch { /* fall through to the unprivileged result */ }
  }
  if (res.hardError && emptyish) throw res.hardError;
  return res;
}

function parseDu(stdout, rootPath) {
  const rows = [];
  let total = 0;
  for (const line of stdout.split('\n')) {
    if (!line.trim()) continue;
    const tab = line.indexOf('\t');
    if (tab < 0) continue;
    const kb = Number(line.slice(0, tab));
    const p = line.slice(tab + 1);
    if (!Number.isFinite(kb)) continue;
    if (p === rootPath || p === rootPath.replace(/\/$/, '')) total = kb * 1024;
    else rows.push({ path: p, name: path.basename(p), bytes: kb * 1024 });
  }
  return { total, rows };
}

async function statPath(p) {
  try {
    await fs.lstat(p);
    return 'ok';
  } catch (err) {
    return err.code === 'EPERM' || err.code === 'EACCES' ? 'denied' : 'missing';
  }
}

async function scanSnapshots() {
  const out = [];
  for (const vol of ['/', '/System/Volumes/Data']) {
    try {
      const { stdout } = await run('tmutil', ['listlocalsnapshots', vol], { maxBuffer: 1 << 20 });
      for (const line of stdout.split('\n')) {
        const t = line.trim();
        if (t.startsWith('com.apple.TimeMachine')) out.push({ name: t, volume: vol });
      }
    } catch { /* tmutil unavailable or volume not snapshotted */ }
  }
  return out;
}

/* ---------------------------------------------------------------- scan ---- */
export async function scanTarget(id, opts = {}) {
  const t = TARGETS_BY_ID.get(id);
  if (!t) throw new Error(`unknown target: ${id}`);
  const canElevate = opts.canElevate ?? (await sudoStatus());

  const base = { id, scannedAt: Date.now(), bytes: 0, readable: true, children: [], resolved: [], error: null };

  if (t.virtual === 'snapshots') {
    const snaps = await scanSnapshots();
    return {
      ...base,
      snapshots: snaps,
      note: snaps.length
        ? `${snaps.length} local snapshot(s) present. macOS thins these automatically; size is not directly measurable.`
        : 'No local snapshots present — snapshots are not consuming space on this Mac.',
    };
  }

  let total = 0;
  let anyReadable = false;
  let denied = false;
  let usedSudo = false;
  let children = [];
  const resolved = [];

  for (const raw of t.paths) {
    const abs = expand(raw);
    const state = await statPath(abs);
    // A denied lstat is not fatal when we can elevate — du under sudo still works.
    if (state === 'missing') {
      resolved.push({ path: raw, abs, state: 'missing', bytes: 0 });
      continue;
    }
    if (state === 'denied' && !canElevate) {
      resolved.push({ path: raw, abs, state: 'denied', bytes: 0 });
      denied = true;
      continue;
    }

    try {
      const r = await duSmart(abs, Boolean(t.breakdown), canElevate);
      const { total: sub, rows } = parseDu(r.stdout, abs);
      if (r.denied && !r.elevated) denied = true;
      if (r.elevated) usedSudo = true;
      if (r.stdout.trim()) anyReadable = true;
      total += sub;
      resolved.push({ path: raw, abs, state: 'ok', bytes: sub, elevated: Boolean(r.elevated) });
      if (t.breakdown) children.push(...rows);
      else if (t.paths.length > 1) children.push({ path: abs, name: path.basename(abs), bytes: sub });
    } catch (err) {
      resolved.push({ path: raw, abs, state: 'error', bytes: 0, error: err.code || String(err) });
      denied = denied || err.code === 'EPERM' || err.code === 'EACCES';
    }
  }

  // Subtract sub-targets broken out as their own catalog rows, so the treemap
  // never double-counts (e.g. Docker inside ~/Library/Containers).
  if (t.excludes?.length) {
    for (const ex of t.excludes) {
      const hit = children.find((c) => c.name === ex);
      if (hit) total -= hit.bytes;
    }
    children = children.filter((c) => !t.excludes.includes(c.name));
  }

  children.sort((a, b) => b.bytes - a.bytes);

  return {
    ...base,
    bytes: Math.max(0, total),
    readable: anyReadable || !denied,
    denied,
    elevated: usedSudo,
    resolved,
    children: children.slice(0, CHILD_LIMIT).map((c) => ({ ...c, path: collapse(c.path) })),
    childCount: children.length,
  };
}

export async function* scanAll() {
  const canElevate = await sudoStatus(true); // resolve once per scan
  for (const t of TARGETS) {
    try {
      yield await scanTarget(t.id, { canElevate });
    } catch (err) {
      yield { id: t.id, scannedAt: Date.now(), bytes: 0, readable: false, children: [], error: String(err.message || err) };
    }
  }
}

/* --------------------------------------------------- full disk access ----- */
/**
 * TCC grants Full Disk Access to the *app* responsible for this process, not to
 * node. Walk up the process tree to name it, so we can tell the user precisely
 * which entry to add instead of leaving them guessing.
 */
export async function responsibleApp() {
  let pid = process.pid;
  for (let i = 0; i < 12 && pid > 1; i++) {
    let out;
    try {
      ({ stdout: out } = await run('ps', ['-o', 'ppid=,comm=', '-p', String(pid)], { timeout: 4000 }));
    } catch { break; }
    const line = out.trim();
    if (!line) break;
    const m = line.match(/^\s*(\d+)\s+(.*)$/);
    if (!m) break;
    const [, ppid, comm] = m;
    const app = comm.match(/\/([^/]+)\.app\//);
    if (app) return { name: app[1], path: comm.slice(0, comm.indexOf('.app') + 4) };
    pid = Number(ppid);
  }
  return { name: null, path: null };
}

export async function probeFullDiskAccess() {
  const probe = path.join(HOME, 'Library', 'Messages');
  let granted = true;
  let reason = null;
  try {
    await fs.readdir(probe);
  } catch (err) {
    if (err.code === 'EPERM' || err.code === 'EACCES') { granted = false; reason = 'EPERM'; }
    else reason = 'probe-missing';
  }
  return { granted, reason, app: await responsibleApp() };
}

export const FDA_SETTINGS_URL =
  'x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles';

export async function openFdaSettings() {
  await run('open', [FDA_SETTINGS_URL], { timeout: 8000 });
  return { ok: true };
}

export async function diskUsage() {
  const { stdout } = await run('df', ['-k', '/System/Volumes/Data'], { maxBuffer: 1 << 20 });
  const line = stdout.trim().split('\n').pop().split(/\s+/);
  const totalBytes = Number(line[1]) * 1024;
  const usedBytes = Number(line[2]) * 1024;
  const freeBytes = Number(line[3]) * 1024;
  return { totalBytes, usedBytes, freeBytes, pct: totalBytes ? usedBytes / totalBytes : 0 };
}
