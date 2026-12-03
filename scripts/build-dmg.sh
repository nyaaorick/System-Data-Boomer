#!/bin/bash
set -euo pipefail

cd -P "$(dirname "${BASH_SOURCE[0]}")/.."
if [[ "$(uname -s)" != Darwin ]]; then
  echo "Building the disk image requires macOS." >&2
  exit 1
fi

config=src-tauri/tauri.conf.json
version="${1:-$(/usr/bin/plutil -extract version raw -o - "$config")}"
if [[ ! "$version" =~ ^[0-9]+([.][0-9]+){0,2}$ ]]; then
  echo "Expected a numeric macOS bundle version, such as 1.0.0." >&2
  exit 1
fi
name="System Data Boomer"
binary="system-data-boomer-desktop"
mkdir -p build dist
work="$(mktemp -d "$PWD/build/dmg.XXXXXX")"
trap 'rm -rf "$work"' EXIT
stage="$work/stage"
app="$stage/$name.app"
image="dist/System-Data-Boomer-$version.dmg"

cargo build --locked --release --manifest-path src-tauri/Cargo.toml \
  --target-dir "$PWD/build/desktop-target" --bin "$binary"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "build/desktop-target/release/$binary" "$app/Contents/MacOS/"
cp assets/AppIcon.icns LICENSE "$app/Contents/Resources/"
identifier="$(/usr/bin/plutil -extract identifier raw -o - "$config")"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>$name</string>
  <key>CFBundleDisplayName</key><string>$name</string>
  <key>CFBundleIdentifier</key><string>$identifier</string>
  <key>CFBundleExecutable</key><string>$binary</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleIconFile</key><string>AppIcon.icns</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST

plutil -lint "$app/Contents/Info.plist"
ln -s /Applications "$stage/Applications"
hdiutil create -volname "$name" -srcfolder "$stage" -format UDZO "$work/output.dmg"
mv -f "$work/output.dmg" "$image"
# Preserve the standalone bundle produced by the source packaging entry point.
if [[ -e "build/$name.app" ]]; then mv "build/$name.app" "$work/previous.app"; fi
mv "$app" "build/$name.app"
shasum -a 256 "$image"
