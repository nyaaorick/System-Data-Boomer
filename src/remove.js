// The only module in this project that removes data. Kept separate from the scan
// layer so the destructive surface is small and auditable in one place.
//
// Two modes, both best-effort:
//   trashBestEffort()  — recoverable. Moves into ~/.Trash. The default.
//   removeBestEffort() — permanent. `rm -rf` semantics, no undo.
//
// Two macOS facts shape both of them:
//   1. `~/Library/Caches` carries an ACL of `group:everyone deny delete`, so the
//      directory itself can never be removed or moved — only emptied. That is
//      what `keepRoot` is for.
//   2. One protected entry must not abandon the job. A plain recursive remove
//      throws on the first unremovable path and gives up, stranding gigabytes and
//      looking to the user like a flat refusal.
//
// Neither function ever hands a path to a shell, so no quoting or word-splitting
// bug can widen what gets hit. Symlinks are unlinked or moved, never followed.
import fs from 'node:fs/promises';
import path from 'node:path';

/** Run `op` over the target: either its contents (keepRoot) or the target itself. */
async function overTarget(root, keepRoot, display, op) {
  const skipped = [];
  if (keepRoot) {
    let entries;
    try {
      entries = await fs.readdir(root);
    } catch (err) {
      return { skipped: [{ path: display(root), code: err.code }] };
    }
    for (const name of entries) await op(path.join(root, name), skipped);
  } else {
    await op(root, skipped);
  }
  return { skipped };
}

/**
 * Move into the Trash. Recoverable until the user empties it — this is the
 * default, and the only mode that can be undone.
 *
 * Note it frees no disk space until the Trash is emptied; that trade is the
 * user's to make, which is why permanent deletion is offered alongside it.
 */
export async function trashBestEffort(root, { keepRoot = false, display = (p) => p, trashDir } = {}) {
  return overTarget(root, keepRoot, display, async (p, skipped) => {
    const base = path.basename(p);
    let dest = path.join(trashDir, base);
    try {
      await fs.lstat(dest); // name taken — keep both rather than clobbering
      dest = path.join(trashDir, `${base} ${new Date().toISOString().replace(/[:.]/g, '-')}`);
    } catch { /* name is free */ }

    try {
      await fs.rename(p, dest);
      return true;
    } catch (err) {
      skipped.push({
        path: display(p),
        code: err.code,
        // A cross-volume move cannot be a rename; say so rather than "failed".
        hint: err.code === 'EXDEV' ? 'on another volume — the Trash cannot hold it' : undefined,
      });
      return false;
    }
  });
}

/** Permanent recursive delete. No undo. */
export async function removeBestEffort(root, { keepRoot = false, display = (p) => p } = {}) {
  const skipped = [];

  async function nuke(p) {
    try {
      await fs.rm(p, { recursive: true, force: true }); // fast native path
      return true;
    } catch {
      return await walk(p); // slow path: salvage whatever is reachable
    }
  }

  async function walk(p) {
    let st;
    try {
      st = await fs.lstat(p);
    } catch (err) {
      if (err.code === 'ENOENT') return true; // already gone: success, not a skip
      skipped.push({ path: display(p), code: err.code });
      return false;
    }

    // Symlinks are unlinked, never followed — we must not delete through a link
    // that points outside the validated target.
    if (st.isDirectory() && !st.isSymbolicLink()) {
      let entries;
      try {
        entries = await fs.readdir(p);
      } catch (err) {
        skipped.push({ path: display(p), code: err.code });
        return false;
      }
      let clean = true;
      for (const name of entries) {
        if (!(await nuke(path.join(p, name)))) clean = false;
      }
      if (!clean) return false; // a non-empty directory cannot be removed
      try {
        await fs.rmdir(p);
        return true;
      } catch (err) {
        skipped.push({ path: display(p), code: err.code });
        return false;
      }
    }

    try {
      await fs.unlink(p);
      return true;
    } catch (err) {
      skipped.push({ path: display(p), code: err.code });
      return false;
    }
  }

  const res = await overTarget(root, keepRoot, display, async (p, sk) => {
    await nuke(p);
    sk.push(...skipped.splice(0));
  });
  return res;
}
