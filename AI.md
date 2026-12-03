# Cleaner implementation guide

## Entry points

The source launcher and Finder command run the Tauri host in `src-tauri/`. The desktop assets in `desktop-ui/` ship inside the executable. The disk image contains the native app bundle and an Applications shortcut. Build and test commands are in the [README](README.md).

The desktop host and local MCP stdio process each own a Rust cleaner session. Changes to catalog, scan, eligibility or execution belong in `crates/cleaner-core/` so both clients enforce the same rules. Protocol details and a client configuration example are in the [MCP guide](docs/mcp.md).

## Authorization and identity

The desktop host resolves the home directory from the real user ID before requesting the administrator right through macOS Authorization Services. It rejects root and mismatched effective identities. macOS handles credentials. The host destroys the authorization rights after the decision and runs cleaner operations as the launching user.

Gate scan, preview, execute and home access on a granted session. A cancelled or failed prompt leaves retry and quit available. Keep the webview capability list limited to the desktop session commands. MCP runs separately with its caller’s filesystem permissions.

## Catalog and selection

The catalog assigns risk, paths, exclusions and advice to each target. The parity fixture under `crates/cleaner-core/tests/data/` records all 35 original targets. Preserve independent review of risk and eligibility when changing catalog data.

Keep protected locations inspectable. Identify developer artifacts by their tool-specific location and structure. Leave source trees, SDKs, environments and uncertain entries out of cleanup. Preserve ownership of overlapping findings so the plan cannot count or remove the same files twice.

Mouse and keyboard navigation should expose a single detail selection and visible focus. Keep paths selectable for copying. Plan membership is independent of the current detail selection.

## Cleanup

Treat scanning as read-only. Only accept candidate IDs from the current scan. Bind the exact selection, mode and required confirmations to a single-use preview. Validate eligibility and filesystem identity again before mutation. Rescanning invalidates existing handles.

Default to recoverable Trash. Require the target name for permanent deletion of caution items. Preserve designated catalog roots while processing their contents. Never follow symlinks into another tree. Report completed, partial, failed or refused results per target and surface action-log errors separately.

Use disposable fixtures for every destructive test. Run the full cleaner-core suite to cover both internal replacement/restore regressions and public cleanup behavior. Exercise desktop selection and the MCP scan–preview–execute sequence through their respective adapters.
