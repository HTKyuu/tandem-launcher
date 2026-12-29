#!/bin/bash
# Opens the packaged app on Linux and looks whether it stays open, runs only once and
# ends in order when it is told to:
#
#   scripts/linux/on-a-screen.sh scripts/linux/try-app.sh PROGRAM
#
# PROGRAM is an AppImage or the program of the .deb. It gets an empty folder as home, so
# it never sees anything of the person who runs this.
set -euo pipefail

PROGRAM="$(realpath "$(command -v "$1")")"
ID="${TANDEM_IDENTIFIER:-com.tandemlauncher.app}"
PLACE="$(mktemp -d)"
export HOME="$PLACE" XDG_RUNTIME_DIR="$PLACE/run"
unset XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME WAYLAND_DISPLAY
mkdir -m 700 "$XDG_RUNTIME_DIR"
# Not every computer that tests can mount one.
export APPIMAGE_EXTRACT_AND_RUN=1
RUNS=""
trap 'kill $RUNS 2>/dev/null || true; sleep 1; rm -rf "$PLACE"' EXIT
fails() { echo "$1" >&2; exit 1; }
DOOR="$HOME/.local/share/$ID/open"

"$PROGRAM" & FIRST=$!
RUNS="$FIRST"
for _ in $(seq 100); do [ -S "$DOOR" ] && break; sleep 0.2; done
[ -S "$DOOR" ] || fails "it doesn't listen"
sleep 4
kill -0 "$FIRST" || fails "it didn't stay open"

timeout 20 "$PROGRAM" || fails "it runs twice"
kill -0 "$FIRST" || fails "a second start ended the first"

# What is started first in an AppImage only waits for the app itself.
APP="$FIRST"
if [[ "$(readlink "/proc/$FIRST/exe")" != */tandem-launcher ]]; then
  APP="$(pgrep -P "$FIRST" | head -1)" || fails "the app itself isn't there"
fi
kill -TERM "$APP"
for _ in $(seq 50); do kill -0 "$APP" 2>/dev/null || break; sleep 0.2; done
kill -0 "$APP" 2>/dev/null && fails "it doesn't end"
wait "$FIRST" || fails "it didn't end in order"
echo "the app opens, runs only once and ends in order"
