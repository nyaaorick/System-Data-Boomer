// Sizing layer. Read-only: nothing here mutates the filesystem. AI.md §3.1
import { execFile } from 'node:child_process';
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

/**
 * `du -skx -d 1` gives us the total and one level of children in a single call.
 * du exits non-zero when it hits an unreadable subdirectory but still reports
 * everything it *could* read, so partial output on error is expected and kept.
 */
async function du(target, depth) {
  // -s and -d are mutually exclusive on macOS du: -d 1 already prints the root
  // total as its last row, so we ask for depth instead of summary when we want
  // a per-child breakdown.
  const args = depth ? ['-kx', '-d', '1', target] : ['-skx', target];
  try {
    const { stdout, stderr } = await run('du', args, { maxBuffer: MAX_BUFFER });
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
  return /Permission denied|Operation not permitted/i.test(stderr || '');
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

/** Time Machine local snapshots — the usual suspect for opaque System Data. */
async function scanSnapshots() {
  const out = [];
  for (const vol of ['/', '/System/Volumes/Data']) {
    try {
      const { stdout } = await run('tmutil', ['listlocalsnapshots', vol], { maxBuffer: 1 << 20 });
      for (const line of stdout.split('\n')) {
        const t = line.trim();
        if (t.startsWith('com.apple.TimeMachine')) out.push({ name: t, volume: vol });
      }
    } catch {
      /* tmutil unavailable or volume not snapshotted — not an error for us */
    }
  }
  return out;
}

export async function scanTarget(id) {
  const t = TARGETS_BY_ID.get(id);
  if (!t) throw new Error(`unknown target: ${id}`);

  const base = { id, scannedAt: Date.now(), bytes: 0, readable: true, children: [], resolved: [], error: null };

  if (t.virtual === 'snapshots') {
    const snaps = await scanSnapshots();
    return {
      ...base,
      bytes: 0,
      snapshots: snaps,
      note: snaps.length
        ? `${snaps.length} local snapshot(s) present. macOS thins these automatically; size is not directly measurable.`
        : 'No local snapshots present — snapshots are not consuming space on this Mac.',
    };
  }

  let total = 0;
  let anyReadable = false;
  let denied = false;
  let children = [];
  const resolved = [];

  for (const raw of t.paths) {
    const abs = expand(raw);
    const state = await statPath(abs);
    if (state === 'missing') {
      resolved.push({ path: raw, abs, state: 'missing', bytes: 0 });
      continue;
    }
    if (state === 'denied') {
      resolved.push({ path: raw, abs, state: 'denied', bytes: 0 });
      denied = true;
      continue;
    }

    try {
      const { stdout, denied: partial } = await du(abs, Boolean(t.breakdown));
      const { total: sub, rows } = parseDu(stdout, abs);
      if (partial) denied = true;
      anyReadable = true;
      total += sub;
      resolved.push({ path: raw, abs, state: 'ok', bytes: sub });
      if (t.breakdown) children.push(...rows);
      else if (t.paths.length > 1) children.push({ path: abs, name: path.basename(abs), bytes: sub });
    } catch (err) {
      resolved.push({ path: raw, abs, state: 'error', bytes: 0, error: err.code || String(err) });
      denied = denied || err.code === 'EPERM' || err.code === 'EACCES';
    }
  }

  // Subtract sub-targets that are broken out as their own catalog rows, so the
  // treemap never double-counts (e.g. Docker inside ~/Library/Containers).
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
    resolved,
    children: children.slice(0, CHILD_LIMIT).map((c) => ({ ...c, path: collapse(c.path) })),
    childCount: children.length,
  };
}

export async function* scanAll() {
  for (const t of TARGETS) {
    try {
      yield await scanTarget(t.id);
    } catch (err) {
      yield { id: t.id, scannedAt: Date.now(), bytes: 0, readable: false, children: [], error: String(err.message || err) };
    }
  }
}

/** Does this process have Full Disk Access? Probing Messages is the standard test. */
export async function probeFullDiskAccess() {
  const probe = path.join(HOME, 'Library', 'Messages');
  try {
    await fs.readdir(probe);
    return { granted: true };
  } catch (err) {
    if (err.code === 'EPERM' || err.code === 'EACCES') return { granted: false, reason: 'EPERM' };
    return { granted: true, reason: 'probe-missing' };
  }
}

export async function diskUsage() {
  const { stdout } = await run('df', ['-k', '/System/Volumes/Data'], { maxBuffer: 1 << 20 });
  const line = stdout.trim().split('\n').pop().split(/\s+/);
  const totalBytes = Number(line[1]) * 1024;
  const usedBytes = Number(line[2]) * 1024;
  const freeBytes = Number(line[3]) * 1024;
  return { totalBytes, usedBytes, freeBytes, pct: totalBytes ? usedBytes / totalBytes : 0 };
}
