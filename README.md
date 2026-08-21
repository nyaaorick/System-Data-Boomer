# System Data Boomer

macOS shows you one opaque grey bar called **System Data** and gives you no way to
look inside it. On this Mac it is **106 GB**. This tool breaks that number into
named, explained, risk-rated pieces, and shows you which of them you can actually
get back.

### Run it

**Double-click `Start System Data Boomer.command` in Finder.** That is the whole
setup. It opens a Terminal window, starts the server, and opens your browser.

From a terminal, either of these does the same thing:

```bash
./run.sh
npm start        # no install step — zero dependencies
```

A full scan takes about 20 seconds. Press Ctrl-C in the Terminal window to stop.

The launcher checks the things that actually go wrong: Node.js missing (it offers
`brew install node` if you have Homebrew, otherwise the download page), Node older
than 18, the script moved out of the project folder, and an instance already
running. It resolves its own location, so it works from any directory — including
Finder, which starts you in your home folder.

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
- **Two removal modes.** *Move to Trash* is the default and is recoverable, but
  frees no space until you empty the Trash. *Delete permanently* is `rm -rf` —
  space back immediately, no undo.
- **Confirmation matches the risk.** Safe-to-clean items delete on a single click
  with no name to type. Typing the target's name is required only for the one
  case that is both irreversible and costly: permanently deleting a
  *clean with care* target.
- **`Do not clean` is enforced server-side.** A hand-crafted request with a valid
  token still gets a `403`.
- **Elevation is scan-only.** `sudo` lets the tool *measure* root-owned paths.
  It is never used to delete anything — root-owned targets stay non-deletable
  whether or not you authorize.
- **No network.** No telemetry, no CDN, no analytics. Works with Wi-Fi off.
- **Prefer the app's own cleanup.** Where a supported command exists
  (`docker system prune`, `xcrun simctl delete unavailable`, `pnpm store prune`),
  the tool shows you that instead of deleting files behind the app's back.

There is deliberately **no "clean everything" button**. With a 30 GB Docker image
and a WeChat container holding chat history in range, that button is how people
lose data.

## Permissions

Both are handled in the **Access panel** at the top of the page.

**Full Disk Access** — without it macOS hides Messages, Mail, `~/.Trash` and parts
of `~/Library/Containers`, which show as *needs access* rather than a wrong
number. macOS does not allow any program to grant this to itself, so the panel
does the next best thing: it names the exact app that needs the permission (it
follows the process tree to the real owner — e.g. *Visual Studio Code*, not
"node"), opens the right Settings pane for you, and re-checks on demand. **The app
must be restarted after you add it**, because macOS evaluates this at launch.

**Administrator access** — root-owned paths (`/private/var/log`, diagnostic
archives, system caches) can't be measured without it. Enter your account password
in the panel and the tool exchanges it, once, for a short-lived `sudo` ticket.

The password is passed on stdin only — never as a command argument, where any
other process could read it out of `ps`. It is never stored, never written to
disk, never logged, and never sent anywhere. **Elevation is scan-only**: it widens
what can be measured and nothing else. Revoke it any time with the Revoke button.

## Notes

Sizes come from `du -skx` and are base-1000, so they read slightly larger than
Finder's binary figures. APFS clones and hard links are counted once, so totals
can under-report what Finder shows. Symlinks are never followed.

Every delete is appended to `boomer-actions.log` with its path and byte count.

See [AI.md](AI.md) for the full specification and the target catalog rationale.
