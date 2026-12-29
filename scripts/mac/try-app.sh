#!/bin/bash
# Opens the packaged app on a Mac and looks whether it stays open, runs only once and
# ends. Only for one that was made with a TANDEM_IDENTIFIER, or on a Mac that nobody
# uses, like those of GitHub: it opens the app with its real data otherwise.
set -euo pipefail
cd "$(dirname "$0")/../.."

APP="target/mac-package/image/Tandem Launcher.app"
PROGRAM="$APP/Contents/MacOS/tandem-launcher"
ID="$(plutil -extract CFBundleIdentifier raw "$APP/Contents/Info.plist")"
if [ "$ID" = "com.tandemlauncher.app" ] && [ -z "${CI:-}" ]; then
  echo "make it with TANDEM_IDENTIFIER first" >&2
  exit 2
fi

"$PROGRAM" & FIRST=$!
trap 'kill "$FIRST" 2>/dev/null || true' EXIT
sleep 8
kill -0 "$FIRST" || { echo "it didn't stay open" >&2; exit 1; }
[ -S "$HOME/Library/Application Support/$ID/open" ] || { echo "it doesn't listen" >&2; exit 1; }

"$PROGRAM" & SECOND=$!
sleep 4
if kill -0 "$SECOND" 2>/dev/null; then
  kill "$SECOND"
  echo "it runs twice" >&2
  exit 1
fi
kill -0 "$FIRST" || { echo "a second start ended the first" >&2; exit 1; }
echo "the app opens and runs only once"
