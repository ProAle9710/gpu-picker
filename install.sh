#!/bin/sh
# Install GPU Picker for the current user (~/.local) or, as root, system-wide (/usr/local).
#   ./install.sh              install
#   ./install.sh --uninstall  remove (the per-app settings you made are kept)
set -eu
cd "$(dirname "$0")"
APP=io.github.proale9710.GpuPicker
if [ "$(id -u)" -eq 0 ]; then PREFIX=${PREFIX:-/usr/local}; DATA=$PREFIX/share
else PREFIX=${PREFIX:-$HOME/.local}; DATA=${XDG_DATA_HOME:-$HOME/.local/share}; fi
BINDIR=$PREFIX/bin

if [ "${1:-}" = "--uninstall" ]; then
  rm -f "$BINDIR/gpu-picker" "$DATA/applications/$APP.desktop" \
        "$DATA/icons/hicolor/scalable/apps/$APP.svg" "$DATA/metainfo/$APP.metainfo.xml"
  echo "GPU Picker removed. Per-app settings were left in place; set apps back to"
  echo "'Automatic' before uninstalling if you want them gone."
  exit 0
fi

python3 - <<'PY' || { echo "Missing dependencies: python3-gobject (PyGObject), GTK 4, libadwaita >= 1.4" >&2; exit 1; }
import gi
gi.require_version("Gtk", "4.0"); gi.require_version("Adw", "1")
from gi.repository import Adw
assert (Adw.MAJOR_VERSION, Adw.MINOR_VERSION) >= (1, 4), "libadwaita >= 1.4 required"
PY

install -Dm755 gpu_picker.py "$BINDIR/gpu-picker"
install -Dm644 data/$APP.svg "$DATA/icons/hicolor/scalable/apps/$APP.svg"
install -Dm644 data/$APP.metainfo.xml "$DATA/metainfo/$APP.metainfo.xml"
mkdir -p "$DATA/applications"
sed "s|@BINDIR@|$BINDIR|" data/$APP.desktop > "$DATA/applications/$APP.desktop"
chmod 644 "$DATA/applications/$APP.desktop"
update-desktop-database "$DATA/applications" 2>/dev/null || true
gtk-update-icon-cache -qtf "$DATA/icons/hicolor" 2>/dev/null || true
echo "GPU Picker installed: $BINDIR/gpu-picker (look for 'GPU Picker' in your app menu)."
