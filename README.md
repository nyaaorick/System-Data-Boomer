# System Data Boomer

macOS shows you one opaque grey bar called **System Data** and gives you no way to
look inside it. On this Mac it is **106 GB**. This tool breaks that number into
named, explained, risk-rated pieces, and shows you which of them you can actually
get back.

```bash
npm start        # no install step — zero dependencies
```

It starts a server on `127.0.0.1`, opens your browser, and scans. A full scan takes
about 20 seconds.

## What you get

- **Junk map** — a treemap where area is size and colour is risk. The biggest
  rectangle is usually a surprise.
- **All targets** — the same data as a sortable table.
- **Restore plan** — an ordered checklist, zero-risk items first, with a running
  total of what you would reclaim.
- **Detail panel** — for anything you select: what it is, why it exists, what
  breaks if you delete it, and what we actually recommend.

## Safety

| Tier | Meaning |
|---|---|
| 🟢 **Safe to clean** | Regenerable. Worst case is one slow rebuild. |
| 🟡 **Clean with care** | Recoverable, but it costs you: re-sign-ins, lost local state, a big re-download. |
| 🔴 **Do not clean** | Live user data or OS state. The server refuses to touch these. |

The rules this tool holds itself to:

- **Read-only by default.** Scanning never modifies anything.
- **Deletion is move-to-Trash only** — never `rm -rf`, always undoable, and it
  requires typing the target's name to confirm.
- **`Do not clean` is enforced server-side.** A hand-crafted request with a valid
  token still gets a `403`.
- **Never `sudo`.** Root-only paths are reported as unreadable, not escalated to.
- **No network.** No telemetry, no CDN, no analytics. Works with Wi-Fi off.
- **Prefer the app's own cleanup.** Where a supported command exists
  (`docker system prune`, `xcrun simctl delete unavailable`, `pnpm store prune`),
  the tool shows you that instead of deleting files behind the app's back.

There is deliberately **no "clean everything" button**. With a 30 GB Docker image
and a WeChat container holding chat history in range, that button is how people
lose data.

## Full Disk Access

Without it, macOS blocks parts of `~/Library` (Messages, Mail, some containers)
and those show as *needs access* rather than a wrong number. Granting it is
optional: System Settings → Privacy & Security → Full Disk Access, add your
terminal, restart it.

## Notes

Sizes come from `du -skx` and are base-1000, so they read slightly larger than
Finder's binary figures. APFS clones and hard links are counted once, so totals
can under-report what Finder shows. Symlinks are never followed.

Every move-to-Trash is appended to `boomer-actions.log`.

See [AI.md](AI.md) for the full specification and the target catalog rationale.
