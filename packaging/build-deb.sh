#!/bin/sh
# Build an architecture-independent .deb without needing debhelper.
#   VERSION=1.0.0 packaging/build-deb.sh [outdir]
set -eu
cd "$(dirname "$0")/.."
OUT=${1:-dist}
: "${VERSION:?set VERSION}"
ROOT=$(mktemp -d)
trap 'rm -rf "$ROOT"' EXIT
make -s install DESTDIR="$ROOT" PREFIX=/usr
install -Dm644 README.md "$ROOT/usr/share/doc/gpu-picker/README.md"
cat > "$ROOT/usr/share/doc/gpu-picker/copyright" <<COPY
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: gpu-picker
Source: https://github.com/ProAle9710/gpu-picker

Files: *
Copyright: 2026 Alejandro Infante
License: GPL-3.0+
 On Debian systems, the full text of the GNU General Public License
 version 3 can be found in /usr/share/common-licenses/GPL-3.
COPY
mkdir -p "$ROOT/DEBIAN"
SIZE=$(du -sk "$ROOT/usr" | cut -f1)
cat > "$ROOT/DEBIAN/control" <<CTRL
Package: gpu-picker
Version: $VERSION
Architecture: all
Maintainer: Alejandro Infante <157030248+ProAle9710@users.noreply.github.com>
Installed-Size: $SIZE
Depends: python3, python3-gi, gir1.2-gtk-4.0, gir1.2-adw-1 (>= 1.4), hicolor-icon-theme
Section: utils
Priority: optional
Homepage: https://github.com/ProAle9710/gpu-picker
Description: Choose the integrated or dedicated GPU for each app
 Per-application GPU selection for hybrid-graphics Linux laptops, like the
 Graphics settings page in Windows. Supports Intel/AMD integrated graphics with
 NVIDIA (proprietary or nouveau) or AMD dedicated graphics; native, D-Bus,
 Flatpak apps and Faugus Launcher games. Settings live in the user's home.
CTRL
find "$ROOT" -type d -exec chmod 755 {} +
mkdir -p "$OUT"
dpkg-deb --root-owner-group -Zxz --build "$ROOT" "$OUT/gpu-picker_${VERSION}_all.deb"
