#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/256x256/apps"
AUTOSTART_DIR="${HOME}/.config/autostart"

mkdir -p "$BIN_DIR" "$APP_DIR" "$ICON_DIR"

install -m 755 "$SCRIPT_DIR/my_ribbon" "$BIN_DIR/my_ribbon"
install -m 644 "$SCRIPT_DIR/myRibbon.png" "$ICON_DIR/myRibbon.png"

sed "s|^Exec=.*|Exec=${BIN_DIR}/my_ribbon|" "$SCRIPT_DIR/myRibbon.desktop" > "$APP_DIR/myRibbon.desktop"
chmod 644 "$APP_DIR/myRibbon.desktop"

if [[ "${1:-}" == "--autostart" ]]; then
  mkdir -p "$AUTOSTART_DIR"
  cp "$APP_DIR/myRibbon.desktop" "$AUTOSTART_DIR/myRibbon.desktop"
  echo "Autostart enabled at $AUTOSTART_DIR/myRibbon.desktop"
fi

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APP_DIR" 2>/dev/null || true
fi

echo "myRibbon installed successfully!"
echo "Run with: $BIN_DIR/my_ribbon (or launch 'myRibbon' from your application menu)"
echo "Tip: Pass --autostart to start automatically on login."
