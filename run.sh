#!/bin/bash
#
# System Data Boomer — one-click launcher for macOS.
#
# Double-click "Start System Data Boomer.command" in Finder, or run ./run.sh here.
# Every path is quoted: this project lives in a directory with spaces in its name,
# which is where launchers usually break.

set -uo pipefail

# Resolve the real directory of this script, following symlinks, so the launcher
# works no matter where it is invoked from (Finder starts you in $HOME).
SOURCE="${BASH_SOURCE[0]}"
while [ -L "$SOURCE" ]; do
  DIR="$(cd -P "$(dirname "$SOURCE")" && pwd)"
  SOURCE="$(readlink "$SOURCE")"
  [[ "$SOURCE" != /* ]] && SOURCE="$DIR/$SOURCE"
done
APP_DIR="$(cd -P "$(dirname "$SOURCE")" && pwd)"
cd "$APP_DIR" || { echo "Could not enter $APP_DIR"; exit 1; }

bold=$'\033[1m'; dim=$'\033[2m'; red=$'\033[31m'; yel=$'\033[33m'; grn=$'\033[32m'; off=$'\033[0m'

printf '\n  %sSystem Data Boomer%s\n' "$bold" "$off"
printf '  %sread-only scan of macOS System Data%s\n\n' "$dim" "$off"

# --- macOS only -------------------------------------------------------------
if [ "$(uname -s)" != "Darwin" ]; then
  printf '  %sThis tool is macOS-only.%s Its entire value is knowing what macOS puts where.\n\n' "$red" "$off"
  exit 1
fi

# --- Node.js ----------------------------------------------------------------
if ! command -v node >/dev/null 2>&1; then
  printf '  %sNode.js is required and was not found.%s\n\n' "$red" "$off"
  if command -v brew >/dev/null 2>&1; then
    printf '  You have Homebrew, so the quickest fix is:\n\n      %sbrew install node%s\n\n' "$bold" "$off"
  else
    printf '  Install the LTS build from nodejs.org, then run this again.\n\n'
    if [ -t 0 ]; then
      printf '  Press Return to open the download page, or Ctrl-C to skip. '
      read -r _ && open "https://nodejs.org/en/download/"
    else
      printf '      %shttps://nodejs.org/en/download/%s\n\n' "$bold" "$off"
    fi
  fi
  exit 1
fi

NODE_MAJOR="$(node -p 'process.versions.node.split(".")[0]' 2>/dev/null || echo 0)"
if [ "$NODE_MAJOR" -lt 18 ]; then
  printf '  %sNode 18 or newer is required%s (found %s).\n' "$red" "$off" "$(node -v)"
  printf '  The server uses ES modules and top-level await.\n\n'
  exit 1
fi

# --- sanity: are we actually in the project? --------------------------------
if [ ! -f "src/server.js" ]; then
  printf '  %sCould not find src/server.js%s in:\n    %s\n\n' "$red" "$off" "$APP_DIR"
  printf '  Keep this script inside the project folder.\n\n'
  exit 1
fi

# --- already running? -------------------------------------------------------
if pgrep -f "node src/server.js" >/dev/null 2>&1; then
  printf '  %sAlready running.%s Another copy is live — a second one would just scan\n' "$yel" "$off"
  printf '  the same disk twice.\n\n'
  if [ -t 0 ]; then
    # Only offer to kill it when a human is actually here to answer. Piped or
    # scripted runs must never silently terminate someone else's server.
    printf '  Press Return to stop it and start fresh, or Ctrl-C to leave it alone. '
    read -r _
    pkill -f "node src/server.js" 2>/dev/null
    sleep 1
    printf '\n'
  else
    printf '  Not running interactively, so the existing server is left alone.\n'
    printf '  Stop it with:  %spkill -f "node src/server.js"%s\n\n' "$bold" "$off"
    exit 0
  fi
fi

printf '  %sNode %s%s   %s%s%s\n\n' "$dim" "$(node -v)" "$off" "$dim" "$APP_DIR" "$off"
printf '  %sStarting…%s the browser opens by itself. A full scan takes ~20 seconds.\n' "$grn" "$off"
printf '  %sPress Ctrl-C in this window to stop the server.%s\n' "$dim" "$off"

# Hand Ctrl-C straight to node and print a clean goodbye rather than a stack trace.
trap 'printf "\n  Stopped. You can close this window.\n\n"; exit 0' INT TERM

exec node src/server.js "$@"
