#!/bin/bash
# Makes "Tandem Launcher.app" and its DMG on a Mac:
#
#   scripts/mac/package.sh                 for Apple chips and Intel in one app
#   scripts/mac/package.sh arm64           only for one of them, or x86_64
#
# Without SIGN_IDENTITY it is only signed for this Mac, see installer/mac/SIGNING.md.
# TANDEM_IDENTIFIER makes one that never meets the data of the real app.
set -euo pipefail
cd "$(dirname "$0")/../.."

NAME="Tandem Launcher"
PROGRAM="tandem-launcher"
IDENTIFIER="${TANDEM_IDENTIFIER:-com.tandemlauncher.app}"
IDENTITY="${SIGN_IDENTITY:--}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
export MACOSX_DEPLOYMENT_TARGET=14.2

case "${1:-universal}" in
  universal) ARCHS=(arm64 x86_64) ;;
  arm64 | x86_64) ARCHS=("$1") ;;
  *) echo "either arm64, x86_64 or nothing" >&2; exit 2 ;;
esac

BUILT=()
for ARCH in "${ARCHS[@]}"; do
  TARGET="${ARCH/arm64/aarch64}-apple-darwin"
  cargo build --release --locked --target "$TARGET"
  BUILT+=("target/$TARGET/release/$PROGRAM")
done

OUT="target/mac-package"
APP="$OUT/image/$NAME.app"
rm -rf "$OUT"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create "${BUILT[@]}" -output "$APP/Contents/MacOS/$PROGRAM"
sed -e "s/@NAME@/$NAME/g" -e "s/@VERSION@/$VERSION/g" -e "s/@IDENTIFIER@/$IDENTIFIER/g" \
  installer/mac/Info.plist > "$APP/Contents/Info.plist"
cp assets/mac/tandem.icns LICENSE.md THIRD-PARTY.md "$APP/Contents/Resources/"

SIGN=(--force --sign "$IDENTITY" --entitlements installer/mac/entitlements.plist)
if [ "$IDENTITY" != "-" ]; then
  SIGN+=(--options runtime --timestamp)
fi
codesign "${SIGN[@]}" "$APP"

# Everything that would only be noticed on somebody else's Mac.
plutil -lint "$APP/Contents/Info.plist"
codesign --verify --strict --verbose=2 "$APP"
lipo "$APP/Contents/MacOS/$PROGRAM" -verify_arch "${ARCHS[@]}"
if otool -L "$APP/Contents/MacOS/$PROGRAM" | grep -E '^\s' | grep -vE '^\s+(/usr/lib/|/System/)'; then
  echo "it needs something that other Macs don't have" >&2
  exit 1
fi

ln -s /Applications "$OUT/image/Applications"
DMG="$OUT/Tandem-Launcher_${VERSION}_macOS-$(IFS=-; echo "${ARCHS[*]}").dmg"
hdiutil create -volname "$NAME" -srcfolder "$OUT/image" -format UDZO -ov "$DMG"
hdiutil verify "$DMG"
if [ "$IDENTITY" != "-" ]; then
  codesign --force --sign "$IDENTITY" --timestamp "$DMG"
fi
shasum -a 256 "$DMG"
