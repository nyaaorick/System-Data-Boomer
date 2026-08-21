# System Data Boomer — Build Harness

> Spec-of-record for the agent building this project. Read before touching code.
> If code and this file disagree, this file wins until deliberately amended.
> Scope is System Data only, and the goal is *restore-toward-baseline*.

---

## 1. The problem, stated precisely

macOS reports a single opaque grey bar — *About This Mac → Storage → **System
Data*** — which on a working developer Mac routinely exceeds **100 GB**. Apple
gives you no breakdown, no drill-down, and no safe way to act on it. You cannot click it. You
cannot sort it. You cannot tell which gigabyte is a throwaway build cache and
which is your iMessage history.

**The goal is not "free a few GB." It is to get a machine back to something close
to a fresh install's footprint**, without reinstalling macOS and without losing
real data.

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

### 1.2 Reference profile — a representative developer Mac

The figures below are a **representative profile**, not a measurement of any
particular machine. They exist to give the design concrete proportions to reason
about: which targets dominate, and therefore which ones the UI must get right.

Data volume: ~196 GB used of 228 GB. Home directory ~110 GB.

| Rank | What | Size | Where |
|---|---|---|---|
| 1 | **Docker.raw disk image** | **~30 GB** | `~/Library/Containers/com.docker.docker` |
| 2 | Android emulator AVDs | ~13 GB | `~/.android` |
| 3 | Application caches | ~7 GB | `~/Library/Caches` |
| 4 | Local LLM weights | ~7 GB | `~/.ollama` |
| 5 | iOS Simulator runtimes | ~5 GB | `~/Library/Developer/CoreSimulator` |
| 6 | Other app containers | ~4 GB | `~/Library/Containers` |
| 7 | Electron app data | ~4 GB | editors and chat clients |
| 8 | Browser profile | ~4 GB | `~/Library/Application Support/<browser>` |
| 9 | Game library | ~3 GB | `~/Library/Application Support/Steam` |
| 10 | Gradle caches | ~3 GB | `~/.gradle` |
| 11 | sleepimage (swap) | ~2 GB | `/private/var/vm` — **NEVER** |
| 12 | Android SDK | ~2 GB | `~/Library/Android` |

**Proportions from a full scan of such a profile:**

| | |
|---|---|
| Measured System Data | **~105 GB** |
| Safe to clean | **~15 GB** |
| Clean with care | **~88 GB** |
| Do not clean | ~3 GB |
| Reclaimable (safe + caution) | **~103 GB** |

The shape matters more than the numbers: **the overwhelming majority of reclaimable
System Data is CAUTION, not SAFE.** A cleaner that only offers a big green button
therefore addresses about a seventh of the problem, and a cleaner that treats all
of it as disposable will destroy something irreplaceable. That is the entire
argument for a three-tier model with written explanations.

Sizes are base-1000 (`du -skx`, KiB × 1024 → bytes, displayed as GB). They read
~7% larger than the GiB figures Finder shows for the same files. Without Full Disk
Access roughly ten targets scan only partially; the tool reports those as "needs
access" rather than guessing.

Two findings the UI must call out because no Apple tool ever will:

- **Docker.raw is a sparse image that never shrinks.** Deleting containers and
  images inside Docker frees space *inside* the image; the host file stays at its
  historical high-water mark until you explicitly compact or reset it. This is the
  single biggest and least-known System Data trap on developer Macs.
- **Multi-gigabyte payloads hide in `~/Library/Preferences`.** That directory should
  hold small settings files measured in kilobytes. Some applications use it as a
  full data directory instead, and no cleaner thinks to look there. The catalog
  flags such entries as anomalies in the UI.

### 1.3 APFS snapshots — check, never assume

Snapshots are the *usual* explanation for a System Data figure that will not go
down, and they are invisible in Finder — so the tool must always check them with
`tmutil listlocalsnapshots`. But they are frequently **not** the culprit, which is
exactly why measuring beats guessing. When present they must be reported read-only
with the `tmutil` command shown, never auto-deleted: macOS thins them automatically
under disk pressure.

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
4. **Elevation is opt-in, scan-only, and never persisted.** *(Amended 2026-08-21;
   the original rule was "No `sudo`, ever." The user asked for both permissions to
   be handled inside the tool, because reporting ten targets as "needs access" and
   sending people to a Settings pane is a worse answer than measuring them.)*
   The amended envelope, all of which is enforced in code:
   - The password is used **once**, on stdin, to obtain a short-lived `sudo`
     ticket via `sudo -S -v`, then dropped. It is never stored, never written to
     disk, never logged, never placed in `argv` (where `ps` would expose it), and
     never included in a response body or an error string.
   - Elevation is used **only for `du` measurement**, and only for paths inside an
     allowlist of roots (`/private/var`, `/Library`, `/System/Volumes/Data`,
     `/Users`). It can never be aimed somewhere arbitrary.
   - **Elevation never enables deletion.** `isDeletable()` still returns false for
     every `requiresRoot` target, and the `NEVER` tier is still refused. There is
     no code path in which `sudo` removes a file.
   - The user can revoke at any time (`sudo -k`), and both grant and revoke are
     written to the action log.
5. **Two removal modes, and confirmation proportionate to the risk.**
   *(Amended twice. The original rule was Trash-only. It was then wrongly
   rewritten to permanent-only — the user asked to **add** `rm -rf` as an option,
   not to remove the recoverable path. Both now exist, with Trash as the
   default.)*

   | Mode | Behaviour | Frees space | Undo |
   |---|---|---|---|
   | **Move to Trash** (default) | `rename()` into `~/.Trash` | not until emptied | yes |
   | **Delete permanently** | `rm -rf` semantics | immediately | no |

   Both are best-effort and never hand a path to a shell. Confirmation scales to
   what is actually at stake, rather than being uniform:

   | Tier | Move to Trash | Delete permanently |
   |---|---|---|
   | `SAFE` | one click, no dialog | one OK/Cancel |
   | `CAUTION` | OK/Cancel showing the cost | must type the target name |
   | `NEVER` | refused server-side | refused server-side |

   Requiring someone to type a target's name to reclaim a regenerable cache is
   friction with no safety value, so `SAFE` never asks for it. The typed name is
   reserved for the one case that is both irreversible and costly: permanently
   deleting a `CAUTION` target. This is enforced server-side, not in the client.

   **Two macOS facts that make a naive removal fail, both learned the hard way:**

   1. **`~/Library/Caches` carries an ACL of `group:everyone deny delete`.** macOS
      forbids removing *or moving* that directory itself, even by its owner, so a
      removal aimed at the directory fails outright. Hence `keepRoot`: for a
      target's *own* path we operate on its contents and leave the directory in
      place; only drill-down children are removed whole. Verify with
      `ls -lde ~/Library/Caches`.
   2. **One protected entry must not abandon the job.** A plain recursive remove
      throws on the first unremovable path and gives up, stranding gigabytes and
      looking like a flat refusal. Removal is therefore best-effort: act on
      everything reachable, collect what was not, and report the partial result
      honestly — `freed X, N items skipped` — rather than as a failure.

   Both behaviours live in `src/remove.js`, the only module that removes data,
   kept separate so the destructive surface is small and auditable. Its
   regression suite (`npm test`, 14 cases) covers both modes, `keepRoot`, partial
   failure, Trash name collisions, and the guarantee that symlinks are unlinked
   rather than followed — so a link inside a target can never reach outside it.

   **Why the recoverable default earns its place:** during development an
   erroneous API call moved a multi-gigabyte messaging-app container — local chat
   history with no server-side copy — out of its home. It was restored intact
   precisely because the default was a Trash move rather than `rm -rf`. That is the
   entire argument for keeping it as the default.

6. **`NEVER` tier is undeletable through the UI** — enforced server-side, not by
   hiding a button.
7. **No dependencies.** Node 20 standard library only. No install step.
8. **Never follow symlinks** when sizing or moving. Stay on one filesystem.
9. **Prefer the app's own reclaim path over deletion.** Where a tool ships a
   supported cleanup (`docker system prune`, Xcode's simulator delete, `npm cache
   clean`), we *show that command* rather than deleting its files behind its back.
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
| `SAFE` | Regenerable. Worst case: one slow rebuild or re-download. | green | yes |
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

**SAFE** — `~/Library/Caches`, `/Library/Caches`, `~/Library/Logs`, `~/.gradle`,
`~/.cache`, `~/.npm/_cacache`, `~/Library/pnpm`,
`~/Library/Developer/Xcode/DerivedData`, Xcode Archives + iOS DeviceSupport,
`~/.Trash`.

**CAUTION — typically the bulk of reclaimable space** — Docker.raw (*prefer
prune + compact over deletion*), Android AVDs, local LLM weights (re-pullable but
slow), multi-profile browser tools (contain saved logins), CoreSimulator (*prefer
`xcrun simctl delete unavailable`*), apps that misfile large data under
`~/Library/Preferences`, games whose save folders are irreplaceable user data
(per-subfolder only), browser profiles (cache subdir safe / profile is not), Steam
(re-downloadable at bandwidth cost), Android SDK, messaging-app containers (hold
local chat history and received files), Electron app caches, iOS device backups.

**NEVER** — `~/Library/Messages`, `~/Library/Mail`, `~/Library/Keychains`,
`/private/var/vm` (2 GB sleepimage), `/private/var/folders`, Spotlight index,
APFS local snapshots.

Container and Application Support entries are **per-app rows, never a single
wholesale row.** `~/Library/Containers` as one 34 GB "delete this" button is
exactly how people lose chat history that exists nowhere else. The catalog
enumerates apps individually; only the drill-down offers actions.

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
| `POST` | `/api/delete` | Permanent recursive delete (`fs.rm -rf`). Rejects `NEVER` and root-owned. Requires `confirm: <exact label>`. |
| `GET` | `/api/access` | Combined permission state: FDA (with the responsible app's name) + whether a sudo ticket is live. |
| `POST` | `/api/access/fda-settings` | Opens the Full Disk Access pane directly via `x-apple.systempreferences:`. |
| `POST` | `/api/access/unlock` | Takes `{secret}`, obtains a sudo ticket, discards the secret. Never echoes it. `401` on a bad password with a generic reason. |
| `POST` | `/api/access/lock` | `sudo -k`. Revokes the ticket. |

`/api/delete` must re-validate tier server-side from the catalog, refuse `excludes`,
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

### 8.0 Visual language

Modelled on Anthropic/Claude: warm ivory ground, clay accent, editorial serif for
display type, generous radii, near-flat surfaces.

| Role | Light | Dark |
|---|---|---|
| Ground | `#F0EEE6` | `#1F1E1D` |
| Panel | `#FAF9F5` | `#262624` |
| Ink | `#141413` | `#F5F4EF` |
| Accent (clay) | `#C15F3C` | `#D97757` |
| Safe / Caution / Never | `#5C8A4A` / `#B5813A` / `#A83E30` | `#6E9E5C` / `#C99551` / `#C25A4B` |

The semantic trio is tuned warm so it sits inside the palette rather than fighting
it — clay-adjacent ochre for caution, brick for never, sage for safe — while
staying far enough apart to stay legible as treemap fills with white labels.

**Typography.** Styrene and Tiempos are licensed typefaces we cannot ship, and
rule 3 forbids fetching webfonts (the page must render with Wi-Fi off), so the
stacks name the real families first and fall back to macOS-native equivalents:
Charter for Tiempos, the system grotesque for Styrene. Serif is used for display
type only — page title, stat figures, panel headings — with sans for all UI
chrome, which is how Claude's own surfaces are set.

**No Anthropic branding.** Palette and typography only: no marks, logo, wordmark,
or any suggestion of affiliation. This is a local personal tool that borrows a
visual language, not a product imitating one.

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
`Reveal in Finder`, `Copy path`, and — only when tier ≠ `NEVER` — Delete permanently.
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

## 9. Permissions — handled in the tool

Two different permissions block measurement, for two different reasons, and the
page owns both through a persistent **Access panel** (not a dismissible banner).
Each row shows a status LED, a plain-language explanation of what is currently
unmeasurable, and the action that fixes it.

### 9.1 Full Disk Access (TCC)

Blocks `~/Library/Messages`, `~/Library/Mail`, `~/.Trash`, and parts of
`~/Library/Containers`. Detected with an EPERM probe on `~/Library/Messages`.

FDA **cannot be granted programmatically** — that is the entire point of TCC, and
any tool claiming otherwise is lying. What we can do, and do:

- **Name the app that actually needs it.** TCC attributes access to the
  *responsible process*, not to `node`. We walk the process tree to the owning
  `.app` bundle, so the panel says "Not granted for **Visual Studio Code**"
  instead of a vague "your terminal". On this machine that detection resolves
  correctly to Visual Studio Code.
- **Deep-link straight to the pane** with
  `x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles`.
- **Re-check on demand** and rescan automatically when the state changes.
- Say plainly that the app must be **restarted** after being added, because TCC
  is evaluated at process start.

### 9.2 Administrator elevation (sudo)

Blocks `/private/var/log`, `/private/var/db/diagnostics`, `/private/var/folders`,
the Spotlight index, and root-owned parts of `/Library/Caches`.

The panel takes the password inline and exchanges it for a short-lived ticket
under the envelope in §3.4. The UI must state, at the point of entry, that the
password is used once and discarded, that it never leaves the Mac, and that
elevation is **scan-only**. A "Revoke" control is always present once active.

Under-reporting is acceptable; *silent* under-reporting is not — the status line
carries a live count of how many targets are still blocked.

---

## 10. Non-goals

- **No "clean everything" button.** That is how commercial Mac cleaners destroy
  people's data, and with a 30 GB Docker image and a messaging-app container in
  range, it is the one feature most likely to cause real harm.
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
5. **M5 — Plan & actions.** Restore Plan tab, reveal, copy, permanent delete with
   server-side revalidation and the action log.

M1–M4 are read-only and ship first. M5 is additive and independently revertible.

---

## 12. Acceptance criteria

- `npm start` on a clean checkout, **no install step**, opens the browser, renders
  a populated treemap.
- Docker.raw appears as its own row with the prune-don't-delete advice — on a
  developer Mac this is typically the single most valuable output of the tool.
- Scanning never blocks the UI; results stream in.
- Every target shows all four prose fields.
- `/api/delete` on a `NEVER` target — or on any root-owned target — returns `403`
  even from a hand-crafted client with a valid token.
- Wi-Fi off: page renders identically.
- Reported totals are within a sane margin of `du -sh ~/Library`; APFS clones may
  cause under-reporting, and that is expected and documented in the UI.
- No file outside the project directory is created or modified during a scan.
