#!/bin/bash
# Double-clickable Finder launcher. Finder runs .command files in Terminal;
# run.sh builds and starts the native desktop app.
DIR="$(cd -P "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec "$DIR/run.sh" "$@"
