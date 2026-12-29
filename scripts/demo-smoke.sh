#!/bin/bash
# Draws a few pages of the window with made-up accounts, without Roblox and without
# anybody's data, and looks whether there is something on the pictures:
#
#   scripts/demo-smoke.sh [folder for the pictures]
#
# The same on every system that has a folder in src/platform. Linux needs a screen with X11
# and a window manager for it, which can be one that nobody sees:
#
#   scripts/linux/on-a-screen.sh scripts/demo-smoke.sh
set -euo pipefail
cd "$(dirname "$0")/.."

OUT="${1:-target/demo-smoke}"
mkdir -p "$OUT"
rm -f "$OUT"/smoke-*.png
SHOTS=(
  "smoke-home:home=usual&t=dark"
  "smoke-games:tab=games&t=light"
  "smoke-friends:tab=friends"
  "smoke-automation:tab=automation&auto&ask"
  "smoke-performance:tab=performance&home=usual"
  "smoke-settings:tab=settings&t=light"
)
cargo run --locked --features demo --example demo -- "$OUT" "${SHOTS[@]}"
for SHOT in "${SHOTS[@]}"; do
  FILE="$OUT/${SHOT%%:*}.png"
  SIZE=$(wc -c < "$FILE")
  # One color alone needs only a few hundred bytes.
  if [ "$SIZE" -lt 8000 ]; then
    echo "$FILE is empty" >&2
    exit 1
  fi
  echo "$FILE: $SIZE bytes"
done
# Every page looks different, so pictures that are the same show nothing.
if [ "$(cksum "$OUT"/smoke-*.png | cut -d' ' -f1 | sort -u | wc -l)" -ne "${#SHOTS[@]}" ]; then
  echo "some of the pictures are the same" >&2
  exit 1
fi
