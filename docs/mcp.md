# Local cleaner over MCP stdio

Build the standalone server from the repository root on your Mac.

```sh
cargo build --release --locked --manifest-path crates/cleaner-mcp/Cargo.toml
```

For Claude Desktop, add the following server to `mcpServers` in
`~/Library/Application Support/Claude/claude_desktop_config.json`.
Replace the example command with the absolute path to your built binary,
then restart the client.

```json
{
  "mcpServers": {
    "system-data-boomer": {
      "command": "/Users/alex/System-Data-Boomer/crates/cleaner-mcp/target/release/cleaner-mcp"
    }
  }
}
```

Each client process gets its own cleaner session. Launch the binary directly
under your usual account. It uses the caller's permissions and `HOME`. Protocol
messages use stdin and stdout, one JSON-RPC message per line. Process errors go
to stderr. The server negotiates MCP version `2025-06-18` and advertises tools.

## Review and execute

1. Call `scan` with `{}`. The `candidates` array contains the entire shared
   session index, including ineligible entries. Each entry has a string ID,
   kind, catalog ID, parent ID (when applicable), display path, risk,
   eligibility, explanation, byte estimate and access status. Developer findings
   use the same fields as other candidates. A new scan expires prior IDs and
   previews.
2. Call `preview` with IDs from that scan, for example
   `{"ids":["42"],"mode":"trash"}`. Trash is the default. Display the returned
   targets, risks, reasons and mode to the user. Obtain their approval before
   calling `execute`. For each entry in `requiredConfirmations`, collect an
   acknowledgment for `true` or ask the user to type the displayed name for a
   string.
3. Call `execute` with the returned string `previewId`, `confirmed: true` and
   the user's responses keyed by candidate ID. For example, a safe Trash
   preview with no per-target prompt takes
   `{"previewId":"123","confirmed":true,"confirmations":{}}`. The core consumes
   each submitted preview, including when per-target responses mismatch.
   Selection and mode are fixed by the preview.
4. Inspect every entry in `structuredContent.outcomes`. Each has an ID and a
   status of `completed`, `partial`, `failed` or `refused`. A partial outcome
   includes `processedBytes`, `skipped` and `reason`. A separate `logError`
   reports an action log failure. An incomplete cleanup sets `isError` even
   when some items succeeded. The text content also contains the result JSON.

## Verify with a disposable fixture

```sh
cargo test --locked --manifest-path crates/cleaner-mcp/Cargo.toml --test stdio
```

The test launches the binary, completes `initialize` and
`notifications/initialized`, discovers the tools with `tools/list`, then uses
`tools/call` from scan through cleanup. It checks a Trash move, refusal of
unconfirmed execution, replay rejection and a partial permanent cleanup.

For a disposable client session, set the **server process environment** variable
`CLEANER_FIXTURE_ROOT` to a temporary directory containing `home/.Trash` and
`system`. Create sample files under `home/Library/Caches` before scanning. The
server resolves home, Trash, logs and machine-wide catalog paths within that
fixture.
