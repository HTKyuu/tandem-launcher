#!/bin/bash
# Runs a command on a screen that nobody sees, with a desktop of its own around it:
#
#   scripts/linux/on-a-screen.sh COMMAND...
#
# Needs xvfb, openbox and dbus-x11.
set -euo pipefail

if [ "${1:-}" != --inside ]; then
  exec xvfb-run -a -s "-screen 0 1400x900x24" dbus-run-session -- bash "$(realpath "$0")" --inside "$@"
fi
shift
openbox & DESK=$!
trap 'kill "$DESK" 2>/dev/null || true' EXIT
sleep 1
unset WAYLAND_DISPLAY
"$@"
