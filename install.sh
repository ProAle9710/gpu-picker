#!/bin/sh
# Build and install GPU Picker from source for the current user (~/.local) or, as root,
# system-wide (/usr/local). Needs Rust (cargo) and the GTK 4 / libadwaita development files.
#   ./install.sh              build + install
#   ./install.sh --uninstall  remove (the per-app settings you made are kept)
set -eu
cd "$(dirname "$0")"
if [ "$(id -u)" -eq 0 ]; then PREFIX=${PREFIX:-/usr/local}; DATA=$PREFIX/share
else PREFIX=${PREFIX:-$HOME/.local}; DATA=${XDG_DATA_HOME:-$HOME/.local/share}; fi

if [ "${1:-}" = "--uninstall" ]; then
  make -s uninstall PREFIX="$PREFIX" DATADIR="$DATA"
else
  [ -x target/release/gpu-picker ] || cargo build --release --locked
  make -s install PREFIX="$PREFIX" DATADIR="$DATA"
fi
update-desktop-database "$DATA/applications" 2>/dev/null || true
gtk-update-icon-cache -qtf "$DATA/icons/hicolor" 2>/dev/null || true
[ "${1:-}" = "--uninstall" ] && echo "GPU Picker removed (per-app settings were kept)." \
  || echo "GPU Picker installed in $PREFIX/bin (look for 'GPU Picker' in your app menu)."
