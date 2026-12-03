# Changelog

All notable changes to this project are documented here.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/);
this project uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.1.0] — 2026-12-03

- Replaced the browser launcher with a native Tauri app that requests administrator authorization on startup. The desktop views share keyboard focus and selection, with selectable paths and shorter copy.
- Added developer cleanup for rebuildable Xcode, npm, Gradle and pip artifacts.
- Added a local MCP server for scanning, previewing and executing a confirmed cleanup through the same Rust core as the desktop app.

## [1.0.0] — 2026-08-21

First release.

### Added
- Scanner covering 35 catalogued macOS System Data locations, each with a written
  explanation of what it is, why it exists, what breaks if you remove it, and a
  recommendation.
- Three-tier risk model — Safe to clean / Clean with care / Do not clean —
  enforced server-side, not just in the UI.
- Treemap, sortable table, and a Restore Plan checklist ordered by risk then size.
- Two removal modes: recoverable Move to Trash (default) and permanent delete.
  Confirmation scales with risk; safe items need no typed confirmation.
- Access panel handling both Full Disk Access (identifies the responsible app and
  deep-links to the right Settings pane) and administrator elevation.
  Elevation is scan-only and never used to delete.
- One-click macOS launcher (`run.sh` and a double-clickable `.command`).
- Zero runtime dependencies; the page works with networking switched off.

### Security
- Server binds `127.0.0.1` only, with a per-session token on every API call and a
  loopback `Host` check against DNS rebinding.
- The administrator password is passed on stdin only — never `argv`, never
  written to disk, never logged, never echoed in a response.
- Removal refuses paths outside the selected target, symlinks, and overly broad
  paths; recursion never follows a symlink out of the target.
