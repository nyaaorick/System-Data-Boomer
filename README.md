<div align="center">

<img src="assets/icon-1024.png" width="120" alt="System Data Boomer">

# System Data Boomer

**macOS shows you one opaque grey bar called “System Data” and no way to look inside it.
This opens it up — named, explained, and rated for risk.**

[![CI](https://github.com/nyaaorick/system-data-boomer/actions/workflows/ci.yml/badge.svg)](https://github.com/nyaaorick/system-data-boomer/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-C15F3C.svg)](LICENSE)
[![macOS](https://img.shields.io/badge/macOS-11%2B-black.svg)](#requirements)
[![Dependencies](https://img.shields.io/badge/dependencies-none-5C8A4A.svg)](package.json)

</div>

<img src="assets/screenshot.png" alt="The junk map: a treemap of System Data, coloured by risk, with an explanation panel">

---

## The problem

*About This Mac → Storage → System Data* is a lying grey bar. It is not one thing —
it is a **residual bucket**: every byte macOS fails to classify as Applications,
Documents, Photos, Music, Mail, Messages, or iCloud Drive gets swept into it. That
is why it is opaque. It is defined by what it *isn't*.

In practice it is app containers, caches, developer toolchains, VM disk images,
emulator images, model weights, device backups, swap and logs — about fifteen
different things with wildly different delete-risk, and Apple shows you none of it.

You cannot click it. You cannot sort it. You cannot tell which gigabyte is a
throwaway build cache and which is your iMessage history.

## What this does

- **Junk map** — a treemap where area is size and colour is risk. The largest
  rectangle is usually a surprise. On developer Macs it is often a Docker disk
  image that has never shrunk.
- **All targets** — the same data as a sortable table.
- **Restore plan** — an ordered checklist, zero-risk items first, with a running
  total of what you would reclaim.
- **A written explanation for every one of 35 targets**: what it is, why it exists,
  what breaks if you delete it, and a recommendation — including when *not* to
  follow it.

## Install

### From the DMG

Download the latest `.dmg` from [Releases](../../releases), open it, and drag the
app to Applications.

> [!IMPORTANT]
> The app is **not signed with an Apple Developer ID**, so on first launch macOS
> will say it is from an unidentified developer. To open it:
> **right-click the app → Open → Open.** Once only.

### From source

```bash
git clone https://github.com/nyaaorick/system-data-boomer.git
cd system-data-boomer
./run.sh            # or: npm start — there is no install step
```

You can also double-click **`Start System Data Boomer.command`** in Finder.

### Requirements

macOS 11 or newer, and **Node.js 18+**. Node is not bundled, which is why the
download is ~120 KB. The app tells you if it is missing. There are **zero npm
dependencies** — nothing to install, nothing to audit.

## Safety model

Every target is assigned a tier by hand. Tier is never derived from size: a 30 GB
*clean with care* stays *clean with care*, and a 4 GB *do not clean* stays refused.

| Tier | Meaning |
|:--|:--|
| 🟢 **Safe to clean** | Regenerable. Worst case is one slow rebuild or re-download. |
| 🟡 **Clean with care** | Recoverable, but it costs you: re-sign-ins, lost local state, a multi-gigabyte re-download. |
| 🔴 **Do not clean** | Live user data or OS-managed state. The server refuses these outright. |

Two removal modes:

| Mode | Frees space | Undo |
|:--|:--|:--|
| **Move to Trash** *(default)* | not until you empty it | yes |
| **Delete permanently** | immediately | no |

Confirmation scales with risk rather than being uniform — safe items remove on one
click, while typing the target's name is required only for the case that is both
irreversible and costly: permanently deleting a *clean with care* target.

There is deliberately **no “clean everything” button**. That is the failure mode of
every commercial Mac cleaner, and with a chat-history container in range it is how
people lose data that has no server-side copy.

### Rules this holds itself to

- **Read-only until you explicitly remove something.** Scanning never modifies anything.
- **Loopback only.** The server binds `127.0.0.1`, requires a per-session token on
  every API call, and rejects non-loopback `Host` headers against DNS rebinding.
- **Enforced server-side.** A hand-crafted request with a valid token still gets a
  `403` for a protected target.
- **Elevation is scan-only.** `sudo` widens what can be *measured*. There is no code
  path in which it deletes anything.
- **No network egress.** No telemetry, no CDN, no analytics. The page renders fully
  with Wi-Fi off.
- **Prefer the app's own cleanup.** Where a supported command exists
  (`docker system prune`, `xcrun simctl delete unavailable`, `pnpm store prune`),
  the tool shows you that instead of deleting files behind the app's back.

## Permissions

Both are handled in the **Access panel** at the top of the page.

**Full Disk Access** — without it, macOS hides Messages, Mail, `~/.Trash` and parts
of `~/Library/Containers`, which show as *needs access* rather than a wrong number.
No program can grant itself this, so the panel does the next best thing: it names
the exact app that needs the permission (following the process tree to the real
owner — e.g. *Terminal* or *Visual Studio Code*, not “node”), deep-links to the
right Settings pane, and re-checks on demand. **The app must be restarted after you
add it**, because macOS evaluates this at launch.

**Administrator access** — root-owned paths can't be measured without it. Your
password is exchanged once for a short-lived `sudo` ticket. It is passed on **stdin
only — never as a command argument**, where any other process could read it out of
`ps`. It is never stored, never written to disk, never logged, and never sent
anywhere. Revoke any time.

## How it works

```
src/
├── server.js    loopback HTTP, token guard, NDJSON streaming scan
├── scan.js      du-based sizing, permission handling, elevation
├── catalog.js   the knowledge base: 35 targets, tiers, and prose
├── remove.js    the only module that removes data
└── public/      one page, vanilla JS, hand-rolled SVG treemap
```

`catalog.js` is the actual product; the rest is plumbing.

`remove.js` is deliberately isolated so the destructive surface is small and
auditable. Two macOS behaviours shape it, both learned the hard way:

1. **`~/Library/Caches` carries an ACL of `group:everyone deny delete`** — the
   directory itself can never be removed or moved, only emptied. Check it yourself
   with `ls -lde ~/Library/Caches`.
2. **One protected entry must not abandon the job.** A plain recursive remove throws
   on the first unremovable path and gives up, stranding gigabytes and looking like
   a flat refusal. Removal is best-effort and reports partial results honestly.

Sizes come from `du -skx` and are base-1000, so they read slightly larger than
Finder's binary figures. APFS clones and hard links are counted once, so totals can
under-report. Symlinks are never followed.

## Development

```bash
npm test                  # filesystem semantics of remove.js
./scripts/build-dmg.sh    # build the .app and .dmg into dist/
```

Removal actions are appended to `~/Library/Logs/System Data Boomer/actions.log`.

See [AI.md](AI.md) for the full specification — the safety envelope, the API
contract, and why each rule exists.

## License

[MIT](LICENSE)
