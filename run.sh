#!/bin/bash
set -euo pipefail

source_path="${BASH_SOURCE[0]}"
while [[ -L "$source_path" ]]; do
  directory="$(cd -P "$(dirname "$source_path")" && pwd)"
  source_path="$(readlink "$source_path")"
  [[ "$source_path" = /* ]] || source_path="$directory/$source_path"
done
cd -P "$(dirname "$source_path")"

if [[ "$(uname -s)" != Darwin ]]; then
  echo "System Data Boomer requires macOS." >&2
  exit 1
fi

if ! command -v cargo >/dev/null; then
  echo "Install Rust and Cargo to run from source, or open the built app." >&2
  exit 1
fi

exec cargo run --locked --manifest-path src-tauri/Cargo.toml -- "$@"
