# System Data Boomer

Explore macOS System Data by size and risk. The native Tauri app measures 35 catalog targets, including app containers, logs, device backups and VM images. It also identifies rebuildable Xcode, Gradle, npm and pip artifacts and explains why each can be reclaimed.

## Run on macOS

From a source checkout, install Rust with Cargo and the Xcode Command Line Tools. Then run the launcher as your regular user.

```sh
./run.sh
```

Double-clicking **Start System Data Boomer.command** in Finder or running `npm start` launches the same app. Cargo builds the host and embeds the desktop UI on the first run.

macOS asks for administrator authorization at startup. If you cancel, choose **Retry authorization** or **Quit**. The cleaner keeps your account’s home and filesystem permissions throughout the session. macOS privacy controls can still limit scan results.

## Review a cleanup

1. Open **Junk map** to find large items or **All targets** to sort the results. Select an item to see its path, estimated size, risk and cleanup advice.
2. Add eligible items to the restore plan. Developer findings identify specific generated files or directories. Mixed-use tool homes and protected targets remain available for inspection.
3. Choose **Review selection**. **Move to Trash** is the default and allows recovery until you empty Trash. **Delete permanently** is irreversible. Permanent deletion of a caution item requires its displayed name.
4. Check the outcome for each target. A partial result reports skipped entries. Cleanup actions are logged under `~/Library/Logs/System Data Boomer/actions.log`.

## Build an unsigned DMG

```sh
./scripts/build-dmg.sh
```

On macOS the script builds for the host architecture and writes `build/System Data Boomer.app` and `dist/System-Data-Boomer-<version>.dmg`. Open the image and drag the app to Applications. The bundle includes the compiled host and UI and runs without Cargo or Node. Gatekeeper may require approval to open a local build without a Developer ID signature.

## Development

```sh
cargo test --locked --manifest-path crates/cleaner-core/Cargo.toml
cargo test --locked --manifest-path crates/cleaner-mcp/Cargo.toml --test stdio
cargo test --locked --manifest-path src-tauri/Cargo.toml
npm test
```

The filesystem and protocol tests use disposable roots. The desktop interaction tests use Node.js 18 or newer and Chrome. Set `CHROME_BIN` to select another Chromium executable. For local MCP clients, build the separate stdio executable and configure its absolute path. [MCP client configuration](docs/mcp.md)

See the [implementation guide](AI.md) for the authorization boundary and cleanup rules.

## License

[MIT](LICENSE)
