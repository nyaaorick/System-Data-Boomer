#!/bin/bash
#
# Create the GitHub repo (if needed) and publish a release with the .dmg attached.
#
#   ./scripts/publish-release.sh --private   [version]
#   ./scripts/publish-release.sh --public    [version]
#
# Requires the GitHub CLI, authenticated:
#   brew install gh && gh auth login
#
# This PUBLISHES to the internet. Nothing here runs without an explicit flag.

set -euo pipefail

ROOT="$(cd -P "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VIS=""
VERSION=""
for arg in "$@"; do
  case "$arg" in
    --public)  VIS="--public" ;;
    --private) VIS="--private" ;;
    *)         VERSION="$arg" ;;
  esac
done
VERSION="${VERSION:-$(node -p "require('./package.json').version")}"
TAG="v$VERSION"
REPO_NAME="system-data-boomer"
DMG="dist/System-Data-Boomer-$VERSION.dmg"

if [ -z "$VIS" ]; then
  echo "Refusing to guess visibility. Pass --public or --private." >&2
  exit 1
fi

command -v gh >/dev/null 2>&1 || { echo "gh not installed:  brew install gh" >&2; exit 1; }
gh auth status >/dev/null 2>&1 || { echo "gh not authenticated:  gh auth login" >&2; exit 1; }

[ -f "$DMG" ] || { echo "Missing $DMG — run ./scripts/build-dmg.sh first." >&2; exit 1; }

echo "==> Repo"
if git remote get-url origin >/dev/null 2>&1; then
  echo "    origin already set: $(git remote get-url origin)"
else
  gh repo create "$REPO_NAME" $VIS --source=. --remote=origin --disable-wiki
fi

echo "==> Pushing main"
git push -u origin main

echo "==> Release $TAG"
if gh release view "$TAG" >/dev/null 2>&1; then
  echo "    $TAG exists — uploading asset with --clobber"
  gh release upload "$TAG" "$DMG" --clobber
else
  SHA="$(shasum -a 256 "$DMG" | cut -d' ' -f1)"
  gh release create "$TAG" "$DMG" \
    --title "System Data Boomer $VERSION" \
    --notes "$(printf '%s\n' \
      "See [CHANGELOG.md](CHANGELOG.md) for what is in this release." \
      "" \
      "### Install" \
      "" \
      "Open the \`.dmg\` and drag the app to Applications." \
      "" \
      "The app is **not signed with an Apple Developer ID**, so macOS will call it" \
      "unidentified on first launch. Right-click the app → Open → Open. Once only." \
      "" \
      "Requires macOS 11+ and Node.js 18+. Node is not bundled, which is why the" \
      "download is tiny." \
      "" \
      "\`\`\`" \
      "sha256  $SHA" \
      "\`\`\`")"
fi

echo
echo "==> Done: $(gh repo view --json url -q .url)/releases/tag/$TAG"
