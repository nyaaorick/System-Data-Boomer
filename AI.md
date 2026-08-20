# System Data Boomer — Build Harness

> Spec-of-record for the agent building this project. Read before touching code.
> If code and this file disagree, this file wins until deliberately amended.
> **Amended 2026-08-21** after measuring the target machine: scope narrowed to
> System Data only, and the goal restated as *restore-toward-baseline*.

---

## 1. The problem, stated precisely

macOS reports a single opaque grey bar — *About This Mac → Storage → **System
Data*** — that on the target machine exceeds **100 GB**. Apple gives you no
breakdown, no drill-down, and no safe way to act on it. You cannot click it. You
cannot sort it. You cannot tell which gigabyte is a throwaway build cache and
which is your iMessage history.

**The user's goal is not "free a few GB." It is to get the machine back to
something close to a fresh install's footprint**, without reinstalling macOS and
without losing real data.

So this tool has exactly one job: **make System Data legible, then make it
actionable.** Everything that is not System Data (Photos, Documents, Music, the
Applications folder) is explicitly out of scope — macOS already shows those
honestly.

### 1.1 What "System Data" actually is

It is not a folder. It is a **residual bucket**: every byte macOS fails to
classify as Applications / Documents / Photos / Music / Mail / Messages / iCloud
Drive / macOS gets swept into it. That is why it is opaque — it is defined by
what it *isn't*. In practice it is app containers, caches, developer toolchain
artifacts, VM disk images, emulator images, model weights, device backups, swap,
and logs.

### 1.2 Measured baseline — target machine, macOS 26.5.2, 2026-08-21

Data volume: **196.3 GB used / 228 GB, 25.7 GB free.** Home directory ≈ 110 GB.

| Rank | What | Size | Where |
|---|---|---|---|
| 1 | **Docker.raw disk image** | **30.1 GB** | `~/Library/Containers/com.docker.docker` |
| 2 | Android emulator AVDs | 13.4 GB | `~/.android` |
| 3 | Application caches | 7.3 GB | `~/Library/Caches` |
| 4 | Ollama model weights | 7.2 GB | `~/.ollama` |
| 5 | AdsPower profiles | 5.3 GB | `~/Library/Application Support/adspower_global` |
| 6 | iOS Simulator runtimes | 4.8 GB | `~/Library/Developer/CoreSimulator` |
| 7 | Maxon / Cinema 4D | 4.7 GB | `~/Library/Preferences/Maxon` |
| 8 | Other app containers | 4.1 GB | `~/Library/Containers` (Docker + WeChat excluded) |
| 9 | Electron app data | 4.0 GB | Cursor, VS Code, Discord, bilibili |
| 10 | Minecraft | 3.9 GB | `~/Library/Application Support/minecraft` |
| 11 | Firefox profile | 3.6 GB | `~/Library/Application Support/Firefox` |
| 12 | Steam | 3.0 GB | `~/Library/Application Support/Steam` |
| 13 | Gradle caches | 2.8 GB | `~/.gradle` |
| 14 | sleepimage (swap) | 2.1 GB | `/private/var/vm` — **NEVER** |
| 15 | Android SDK / WeChat | 1.8 GB each | `~/Library/Android`, WeChat container |

**Verified totals from a full scan (2026-08-21):**

| | |
|---|---|
| Measured System Data | **106.0 GB** |
| Safe to clean | **14.5 GB** |
| Clean with care | **88.3 GB** |
| Do not clean | 3.2 GB |
| Reclaimable (safe + caution) | **102.8 GB** |

Sizes are base-1000 (`du -skx`, KiB × 1024 → bytes, displayed as GB). They read
~7% larger than the GiB figures Finder shows for the same files. Ten targets
scanned partially because the terminal lacks Full Disk Access; the tool reports
those as "needs access" rather than guessing.

Rough split: **~13 GB is trivially SAFE**, **~75 GB is CAUTION** (recoverable but
with a real cost), **~2 GB is NEVER**.

Two findings the UI must call out because no Apple tool ever will:

- **Docker.raw is a sparse image that never shrinks.** Deleting containers and
  images inside Docker frees space *inside* the image; the host file stays 28 GB
  forever until you explicitly compact or reset it. This is the single biggest
  and least-known System Data trap on developer Macs.
- **4.4 GB is sitting in `~/Library/Preferences/Maxon`.** Preferences should be
  kilobytes. An app is misusing the directory, and no cleaner looks there.

### 1.3 APFS snapshots — checked, and clean here

`tmutil listlocalsnapshots /` and `/System/Volumes/Data` both return empty on
this machine. Snapshots are the *usual* explanation for opaque System Data, so
the tool must check them, but here they are not the culprit. When present, they
must be reported read-only with the `tmutil` command shown, never auto-deleted —
macOS purges them automatically under disk pressure.

---

## 2. Core concept: baseline vs. accumulated

The headline number is not "how much junk do I have." It is:

```
current System Data  −  fresh-install baseline  =  accumulated (reclaimable)
```

A clean macOS 26 install carries roughly **12–15 GB** of legitimate System Data
(OS caches, dyld cache, fonts, dictionaries, live per-boot state). Everything
above that is accumulation. The UI leads with this delta, because it is the
honest answer to "how close to factory can I get?"

The baseline is a documented constant, shown as a range, labeled as an estimate.
We never present it as measured.

---

## 3. Hard rules (non-negotiable)

1. **Read-only by default.** A fresh run never deletes, moves, or writes outside
   its own directory. Scanning is the entire first-class feature.
2. **Localhost only.** Bind `127.0.0.1`, never `0.0.0.0`. A random per-session
   token is required on every API call so no other local process can drive it.
3. **No network egress.** No telemetry, no CDN. Works fully with Wi-Fi off.
4. **No `sudo`, ever.** Root-only paths are reported as unreadable, with the
   reason. We never escalate.
5. **Deletion is Trash-only.** `mv` into `~/.Trash`. Never `rm -rf`. Always undoable.
6. **`NEVER` tier is undeletable through the UI** — enforced server-side, not by
   hiding a button.
7. **No dependencies.** Node 20 standard library only. No install step.
8. **Never follow symlinks** when sizing or moving. Stay on one filesystem.
9. **Prefer the app's own reclaim path over deletion.** Where a tool ships a
   supported cleanup (`docker system prune`, Xcode's simulator delete, `npm cache
   clean`), we *show that command* rather than moving its files to the Trash.
   Deletion is the fallback, not the default.

---

## 4. Stack

Node ≥ 18 (machine has v20.20.1), zero npm dependencies. `node:http` server,
`du -sk` for sizing, one hand-rolled HTML page with an SVG treemap. No bundler,
no framework, no build step.

```
.
├── AI.md                  # this file
├── README.md
├── package.json           # scripts only, no deps
└── src/
    ├── server.js          # http + token guard + API + browser launch
    ├── scan.js            # du execution, permissions, child breakdown
    ├── catalog.js         # THE knowledge base — every target, tier, prose
    └── public/{index.html,app.js,style.css}
```

`catalog.js` is the product. The server is plumbing. Prose quality there is a
feature, not a comment.

---

## 5. Data model

### 5.1 Safety tiers

| Tier | Meaning | Color | Deletable |
|---|---|---|---|
| `SAFE` | Regenerable. Worst case: one slow rebuild or re-download. | green | yes (Trash) |
| `CAUTION` | Real cost — re-sign-in, lost local state, multi-GB re-download, broken dev env. | amber | yes, typed confirm |
| `NEVER` | Live user data or OS-managed state. Permanent loss or instability. | red | **no** |

Tier is authored per target. It is **never** derived from size — a 28 GB
`CAUTION` stays `CAUTION`; a 2 GB `NEVER` stays `NEVER`.

### 5.2 Target record

```js
{
  id: 'docker-raw',
  label: 'Docker Desktop disk image',
  paths: ['~/Library/Containers/com.docker.docker'],
  group: 'virtualization',   // caches | containers | developer | virtualization
                             // | models | games | backups | system | logs | trash
  tier: 'CAUTION',
  what:      'what this actually holds',
  why:       'why it exists / why it got this big',
  ifDeleted: 'concrete consequence',
  advice:    'our recommendation, including when NOT to follow it',
  reclaimCmd: 'docker system prune -a --volumes',  // preferred non-destructive path
  regenerates: true,
  requiresRoot: false,
  excludes: [],
}
```

Scan adds `bytes`, `readable`, `error`, `scannedAt`, and `children[]` (top 20
subpaths by size, one level deep, for group `caches` / `containers` /
`appsupport`).

---

## 6. Target catalog

Grounded in §1.2. Every entry ships with all four prose fields filled — no
placeholders, no `TODO`.

**SAFE (~13 GB here)** — `~/Library/Caches` (6.8 G), `/Library/Caches`,
`~/Library/Logs`, `~/.gradle` (2.6 G), `~/.cache` (1.65 G), `~/.npm/_cacache`
(1.43 G), `~/Library/pnpm` (0.83 G), `~/Library/Developer/Xcode/DerivedData`,
Xcode Archives + iOS DeviceSupport, `~/.Trash`.

**CAUTION (~75 GB here)** — Docker.raw (28 G, *prefer prune+compact over
deletion*), `~/.android` AVDs (12.5 G), `~/.ollama` weights (6.7 G, re-pullable
but slow), AdsPower profiles (4.9 G, contains browser logins), CoreSimulator
(4.5 G, *prefer `xcrun simctl delete unavailable`*), Maxon (4.4 G, misfiled in
Preferences), Minecraft (3.6 G, worlds are user data — per-subfolder only),
Firefox profile (3.4 G, cache subdir safe / profile is not), Steam (2.8 G,
re-downloadable at bandwidth cost), Android SDK (1.7 G), WeChat container (1.7 G,
holds chat history + received files), Electron app caches (Cursor, Code, discord,
bilibili), iOS device backups.

**NEVER** — `~/Library/Messages`, `~/Library/Mail`, `~/Library/Keychains`,
`/private/var/vm` (2 GB sleepimage), `/private/var/folders`, Spotlight index,
APFS local snapshots.

Container and Application Support entries are **per-app rows, never a single
wholesale row.** `~/Library/Containers` as one 34 GB "delete this" button is
exactly how people lose their WeChat history. The catalog enumerates apps
individually; only the drill-down offers actions.

---

## 7. API contract

Every route requires `?t=<sessionToken>`; mismatch → `403`.

| Method | Route | Behavior |
|---|---|---|
| `GET` | `/api/catalog` | Static catalog, no scan. Instant. |
| `GET` | `/api/scan` | All targets, NDJSON stream so the UI fills progressively. |
| `GET` | `/api/scan?id=` | Rescan one target. |
| `GET` | `/api/disk` | `df` + baseline delta for the header gauge. |
| `POST` | `/api/reveal` | `open -R <path>`. Read-only. |
| `POST` | `/api/trash` | Move to `~/.Trash`. Rejects `NEVER`. Requires `confirm: <exact label>`. |

`/api/trash` must re-validate tier server-side from the catalog, refuse `excludes`,
refuse symlinks and unsafely broad paths (`/`, `$HOME`), and append every move to
`./boomer-actions.log` with timestamp, path, and bytes.

**Amended:** the original rule was "refuse any path not literally listed on that
target." That made the tool useless for its most common safe operation — removing
one orphaned container while leaving the rest of `~/Library/Containers` alone. The
rule is now: accept a target's own path, **or a direct child of it** (exactly one
level, `path.dirname(abs)` must equal a listed path). Everything else is refused.
This keeps arbitrary paths out while allowing per-app cleanup, which is what the
catalog's advice tells people to do.

---

## 8. UI spec

**Header — the restore gauge.** Current System Data, the 12–15 GB baseline marked
as a line, and the accumulated delta as the headline number. Plus SAFE /
CAUTION / NEVER subtotals, so "you can get ~13 GB back with zero risk, ~75 GB
more if you accept these costs" is readable in one glance.

**Main — the junk map.** SVG treemap, one rect per target, area ∝ bytes, fill ∝
tier. The user should see instantly that one enormous amber rect is Docker and
the small red one is Messages. Clicking a container/appsupport rect drills into
per-app children; breadcrumb returns. A sortable table is the accessible
equivalent and toggles with the map — same data, same colors.

**Right rail — detail.** Label, resolved paths, size, tier badge, then the four
prose blocks under headings: *What this is* / *Why it exists* / *If you delete
it* / *Our advice*. Then `reclaimCmd` in a copy button when present, then
`Reveal in Finder`, `Copy path`, and — only when tier ≠ `NEVER` — Trash.
`NEVER` renders a disabled control with the reason inline.

**Restore Plan tab.** The "back to factory" view: every non-`NEVER` target as an
ordered checklist, sorted by GB-per-unit-of-risk (all SAFE first, then CAUTION
descending by size), with a running "if you do all checked: **X GB** freed"
total. This is the screen that answers the user's actual question. It never
executes as a batch — it is a plan you read and work through item by item.

Rules: base-1000 sizes, one decimal past 1 GB. Unreadable targets hatched with
"needs Full Disk Access". Zero/missing targets dimmed, not hidden — absence is
information. `prefers-color-scheme` respected.

---

## 9. Permissions

Without **Full Disk Access**, Terminal cannot stat much of `~/Library`. Detect
via an EPERM probe on `~/Library/Messages`, then show a one-time banner: how to
grant it (System Settings → Privacy & Security → Full Disk Access), that it is
**optional**, that scanning still partially works without it, and that we never
ask for `sudo`. Under-reporting is acceptable; *silent* under-reporting is not.

---

## 10. Non-goals

- **No "clean everything" button.** That is how commercial Mac cleaners destroy
  people's data, and with a 28 GB Docker image and a WeChat container in range,
  it is the one feature most likely to cause real harm here.
- No daemon, launch agent, login item, or scheduling.
- No privileged helper, no kernel extension.
- No app uninstalling, "optimization", memory freeing, or other snake oil.
- No non-macOS support. macOS path knowledge *is* the product.
- No touching anything macOS already reports honestly (Photos, Documents, Music).

---

## 11. Milestones

1. **M1 — Catalog.** `catalog.js` complete, prose written, tiers assigned.
2. **M2 — Scan.** Sizing, permission handling, per-app child breakdown.
3. **M3 — Server.** Token-guarded HTTP, NDJSON streaming, browser auto-open.
4. **M4 — GUI.** Treemap, table toggle, detail rail, restore gauge, legend.
5. **M5 — Plan & actions.** Restore Plan tab, reveal, copy, Trash-move with
   server-side revalidation and the action log.

M1–M4 are read-only and ship first. M5 is additive and independently revertible.

---

## 12. Acceptance criteria

- `npm start` on a clean checkout, **no install step**, opens the browser, renders
  a populated treemap.
- Docker.raw appears as its own row at ~28 GB with the prune-don't-delete advice
  — the single most important output of this tool on this machine.
- Scanning never blocks the UI; results stream in.
- Every target shows all four prose fields.
- `/api/trash` on a `NEVER` target returns `403` even from a hand-crafted client
  with a valid token.
- Wi-Fi off: page renders identically.
- Reported totals are within a sane margin of `du -sh ~/Library`; APFS clones may
  cause under-reporting, and that is expected and documented in the UI.
- No file outside the project directory is created or modified during a scan.
