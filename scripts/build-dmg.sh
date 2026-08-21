#!/bin/bash
#
# Build System Data Boomer.app and wrap it in a distributable .dmg.
#
#   ./scripts/build-dmg.sh [version]
#
# The app bundle is a launcher around the Node server — Node is NOT embedded, so
# the bundle stays tiny and the user's own Node is used. If Node is missing the
# app says so in a dialog instead of failing silently.
#
# The result is UNSIGNED and UNNOTARIZED. Gatekeeper will refuse it on first
# open; the README documents the right-click -> Open path. Signing needs a paid
# Apple Developer ID, which this project does not assume.

set -euo pipefail

APP_NAME="System Data Boomer"
BUNDLE_ID="dev.nyaaorick.systemdataboomer"
VERSION="${1:-$(node -p "require('./package.json').version" 2>/dev/null || echo 1.0.0)}"

ROOT="$(cd -P "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BUILD="$ROOT/build"
DIST="$ROOT/dist"
APP="$BUILD/$APP_NAME.app"
STAGE="$BUILD/stage"
DMG="$DIST/System-Data-Boomer-$VERSION.dmg"

echo "==> Cleaning"
rm -rf "$BUILD" "$DMG"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$STAGE" "$DIST"

echo "==> Copying application payload"
cp -R src "$APP/Contents/Resources/src"
cp package.json README.md LICENSE "$APP/Contents/Resources/"
[ -f assets/AppIcon.icns ] && cp assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

echo "==> Writing Info.plist"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>              <string>$APP_NAME</string>
  <key>CFBundleDisplayName</key>       <string>$APP_NAME</string>
  <key>CFBundleIdentifier</key>        <string>$BUNDLE_ID</string>
  <key>CFBundleVersion</key>           <string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundlePackageType</key>       <string>APPL</string>
  <key>CFBundleExecutable</key>        <string>launcher</string>
  <key>CFBundleIconFile</key>          <string>AppIcon</string>
  <key>LSMinimumSystemVersion</key>    <string>11.0</string>
  <key>NSHumanReadableCopyright</key>  <string>MIT licensed</string>
  <key>LSApplicationCategoryType</key> <string>public.app-category.utilities</string>
</dict>
</plist>
PLIST

echo "==> Writing launcher"
cat > "$APP/Contents/MacOS/launcher" <<'LAUNCHER'
#!/bin/bash
# Runs inside the .app bundle. No Terminal window exists here, so anything the
# user must read has to go through osascript, not stdout.
set -uo pipefail

RES="$(cd -P "$(dirname "${BASH_SOURCE[0]}")/../Resources" && pwd)"
cd "$RES" || exit 1

say() { osascript -e "display dialog \"$1\" buttons {\"OK\"} default button 1 with title \"System Data Boomer\"" >/dev/null 2>&1; }

# Login shells set up nvm/homebrew paths that a Finder-launched app never sees,
# so widen PATH before deciding Node is missing.
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
if [ -s "$HOME/.nvm/nvm.sh" ]; then . "$HOME/.nvm/nvm.sh" >/dev/null 2>&1 || true; fi

if ! command -v node >/dev/null 2>&1; then
  if osascript -e 'display dialog "System Data Boomer needs Node.js (18 or newer), which was not found.\n\nInstall the LTS build, then open this app again." buttons {"Open nodejs.org", "Cancel"} default button 1 with title "System Data Boomer"' 2>/dev/null | grep -q "Open nodejs.org"; then
    open "https://nodejs.org/en/download/"
  fi
  exit 1
fi

MAJOR="$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0)"
if [ "$MAJOR" -lt 18 ]; then
  say "System Data Boomer needs Node 18 or newer. Found $(node -v)."
  exit 1
fi

if pgrep -f "node src/server.js" >/dev/null 2>&1; then
  say "System Data Boomer is already running. Check your browser, or quit the running copy first."
  exit 0
fi

# Keeps the app alive in the Dock; quitting it stops the server.
exec node src/server.js
LAUNCHER
chmod +x "$APP/Contents/MacOS/launcher"

echo "==> Staging disk image contents"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
cat > "$STAGE/READ ME FIRST.txt" <<'NOTE'
System Data Boomer
==================

1. Drag "System Data Boomer" onto the Applications folder shown here.

2. The first time you open it, macOS will say it "cannot be opened because it is
   from an unidentified developer". This app is not signed with a paid Apple
   Developer ID, so that warning is expected.

   To open it: RIGHT-CLICK the app in Applications -> Open -> Open.
   You only need to do this once.

3. Node.js 18 or newer must be installed (https://nodejs.org). The app tells you
   if it is missing. Node is not bundled, which is why this download is tiny.

The app starts a server on 127.0.0.1 and opens your browser. It sends nothing
over the network. Quit the app to stop the server.
NOTE

echo "==> Creating $DMG"
hdiutil create \
  -volname "$APP_NAME" \
  -srcfolder "$STAGE" \
  -ov -format UDZO \
  "$DMG" >/dev/null

SIZE="$(du -h "$DMG" | cut -f1 | tr -d ' ')"
SHA="$(shasum -a 256 "$DMG" | cut -d' ' -f1)"

echo
echo "    $DMG"
echo "    size   $SIZE"
echo "    sha256 $SHA"
echo
echo "    Unsigned: users must right-click -> Open on first launch."
