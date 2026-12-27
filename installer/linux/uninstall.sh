#!/usr/bin/env bash
set -euo pipefail

rm -f "${HOME}/.local/bin/my_ribbon"
rm -f "${HOME}/.local/share/applications/myRibbon.desktop"
rm -f "${HOME}/.local/share/icons/hicolor/256x256/apps/myRibbon.png"
rm -f "${HOME}/.config/autostart/myRibbon.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${HOME}/.local/share/applications" 2>/dev/null || true
fi

echo "myRibbon uninstalled."
