#!/bin/bash
# Makes the .deb and the AppImage on Linux:
#
#   scripts/linux/package.sh
#
# Best on Ubuntu 22.04: what is made there also runs on everything newer. Needs
# dpkg-deb, mksquashfs (squashfs-tools), desktop-file-validate (desktop-file-utils) and
# curl. TANDEM_IDENTIFIER makes one that never meets the data of the real app.
set -euo pipefail
cd "$(dirname "$0")/../.."

PROGRAM="tandem-launcher"
ID="com.tandemlauncher.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
ARCH="$(uname -m)"
[ "$ARCH" = x86_64 ] || { echo "Roblox on Linux only runs on x86_64" >&2; exit 2; }
OUT="target/linux-package"
TARGET="${CARGO_TARGET_DIR:-target}"

# The same files give the same packages, whenever they are made.
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}"
DATE="$(date -u -d "@$SOURCE_DATE_EPOCH" +%F)"
umask 022

# The part of every AppImage that unpacks it, from
# https://github.com/AppImage/type2-runtime/releases/tag/20251108
RUNTIME="https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64"
RUNTIME_SHA256="2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"

# Nobody has to know the folders of who made it.
CARGO_FOLDER="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$CARGO_FOLDER=cargo --remap-path-prefix=$PWD=."
cargo build --release --locked --bin "$PROGRAM"
BUILT="$TARGET/release/$PROGRAM"

# Everything that would only be noticed on somebody else's computer.
if grep -aqF -e "$HOME/" -e "$PWD/" "$BUILT"; then
  echo "the folders of this computer are in it" >&2
  exit 1
fi
USES="$(objdump -p "$BUILT" | sed -n 's/.*NEEDED *//p')"
EXPECTED='^(ld-linux-x86-64\.so\.2|lib(c|m|gcc_s|ssl|crypto|xcb|xkbcommon|xkbcommon-x11)\.so\.[0-9]+)$'
if grep -vE "$EXPECTED" <<< "$USES"; then
  echo "it needs something that neither the .deb nor the README names" >&2
  exit 1
fi
NEWEST="$(objdump -T "$BUILT" | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -1)"
if [ "$(printf '%s\nGLIBC_2.35\n' "$NEWEST" | sort -V | tail -1)" != GLIBC_2.35 ]; then
  echo "it needs $NEWEST, but the .deb only asks for 2.35: make it on Ubuntu 22.04" >&2
  exit 1
fi

rm -rf "$OUT"
TREE="$OUT/tree"
SHARE="$TREE/usr/share"
install -Dm755 "$BUILT" "$TREE/usr/bin/$PROGRAM"
install -Dm644 "installer/linux/$ID.desktop" "$SHARE/applications/$ID.desktop"
install -Dm644 assets/logo/tandem-icon.svg "$SHARE/icons/hicolor/scalable/apps/$ID.svg"
install -Dm644 assets/logo/tandem-icon-512.png "$SHARE/icons/hicolor/512x512/apps/$ID.png"
mkdir -p "$SHARE/metainfo"
sed -e "s/@VERSION@/$VERSION/" -e "s/@DATE@/$DATE/" \
  "installer/linux/$ID.metainfo.xml" > "$SHARE/metainfo/$ID.metainfo.xml"
install -Dm644 LICENSE.md "$SHARE/doc/$PROGRAM/copyright"
install -Dm644 THIRD-PARTY.md "$SHARE/doc/$PROGRAM/THIRD-PARTY.md"
desktop-file-validate "$SHARE/applications/$ID.desktop"
find "$TREE" -exec touch -hd "@$SOURCE_DATE_EPOCH" {} +

DEB="$OUT/tandem-launcher_${VERSION}_amd64.deb"
cp -a "$TREE" "$OUT/deb"
mkdir "$OUT/deb/DEBIAN"
sed -e "s/@VERSION@/$VERSION/" -e "s/@ARCH@/amd64/" \
  -e "s/@SIZE@/$(du -sk --apparent-size "$TREE" | cut -f1)/" \
  installer/linux/control > "$OUT/deb/DEBIAN/control"
(cd "$OUT/deb" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
dpkg-deb --root-owner-group -Zxz --build "$OUT/deb" "$DEB"

IMAGE="$OUT/Tandem-Launcher_${VERSION}_x86_64.AppImage"
cp -a "$TREE" "$OUT/image"
ln -s "usr/bin/$PROGRAM" "$OUT/image/AppRun"
cp -a "$SHARE/applications/$ID.desktop" "$OUT/image/$ID.desktop"
cp -a "$SHARE/icons/hicolor/512x512/apps/$ID.png" "$OUT/image/$ID.png"
ln -s "$ID.png" "$OUT/image/.DirIcon"
find "$OUT/image" -exec touch -hd "@$SOURCE_DATE_EPOCH" {} +
KEPT="$TARGET/appimage-runtime-${RUNTIME_SHA256:0:12}"
[ -f "$KEPT" ] || curl --fail --silent --show-error --location --output "$KEPT" "$RUNTIME"
sha256sum --check --quiet <<< "$RUNTIME_SHA256  $KEPT"
mksquashfs "$OUT/image" "$OUT/image.squashfs" -root-owned -noappend -no-progress -quiet \
  -comp zstd -Xcompression-level 19
cat "$KEPT" "$OUT/image.squashfs" > "$IMAGE"
chmod 755 "$IMAGE"

rm -r "$TREE" "$OUT/deb" "$OUT/image" "$OUT/image.squashfs"
dpkg-deb --info "$DEB" | sed -n '/Package:/,$p'
(cd "$OUT" && sha256sum -- *.deb *.AppImage | tee SHA256SUMS)
