#!/bin/bash
# Double-clickable Finder launcher. Finder runs .command files in Terminal;
# this just hands off to run.sh next to it.
DIR="$(cd -P "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exec "$DIR/run.sh" "$@"
