#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-0.1.0}"
ARCH="amd64"
PKG_NAME="myribbon"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
DIST_DIR="${ROOT_DIR}/dist"
STAGE_DIR="${DIST_DIR}/deb_${PKG_NAME}_${VERSION}_${ARCH}"

rm -rf "$STAGE_DIR"
mkdir -p \
  "$STAGE_DIR/DEBIAN" \
  "$STAGE_DIR/usr/bin" \
  "$STAGE_DIR/usr/share/applications" \
  "$STAGE_DIR/usr/share/icons/hicolor/256x256/apps"

install -m 755 "${ROOT_DIR}/target/release/my_ribbon" "$STAGE_DIR/usr/bin/my_ribbon"
install -m 644 "${ROOT_DIR}/installer/linux/myRibbon.desktop" "$STAGE_DIR/usr/share/applications/myRibbon.desktop"
install -m 644 "${ROOT_DIR}/assets/myRibbon.png" "$STAGE_DIR/usr/share/icons/hicolor/256x256/apps/myRibbon.png"

cat > "$STAGE_DIR/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Maintainer: Prokopis <37191269+pliroforikos@users.noreply.github.com>
Depends: libc6, libgl1 | libgl1-mesa-glx, libgtk-3-0, libxkbcommon0, libxkbcommon-x11-0, xdg-utils
Recommends: xdotool, x11-utils
Description: macOS/iMac-style customizable application launcher dock
 A lightweight, borderless, semi-transparent application launcher dock
 built in Rust with hover magnification, launch bounce animation,
 customizable themes, and screen-edge docking.
EOF

DEB_OUT="${DIST_DIR}/myRibbon_${VERSION}_${ARCH}.deb"
dpkg-deb --build --root-owner-group "$STAGE_DIR" "$DEB_OUT"
rm -rf "$STAGE_DIR"

echo "Built Debian package: $DEB_OUT"
