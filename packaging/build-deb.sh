#!/bin/bash
# Build a Debian package: packaging/build-deb.sh [--no-build]
# Result: target/lhm_<version>_<arch>.deb (or $OUTPUT if set)
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
APP=io.github.coinman_dev.LHM
cd "$ROOT"
[ "${1:-}" = "--no-build" ] || cargo build --release --locked -p lhm
VERSION=$(cargo metadata --no-deps --format-version 1 | python3 -I -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="lhm"))')
# Debian orders "0.1.0~beta" before "0.1.0", matching semver "0.1.0-beta".
DEB_VERSION="${VERSION/-/\~}"
ARCH=$(dpkg --print-architecture)
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
chmod 0755 "$STAGE"

install -Dm0755 target/release/lhm "$STAGE/usr/bin/lhm"
install -Dm0644 "packaging/$APP.desktop" "$STAGE/usr/share/applications/$APP.desktop"
install -Dm0644 "packaging/$APP.svg" "$STAGE/usr/share/icons/hicolor/scalable/apps/$APP.svg"
install -Dm0644 README.md "$STAGE/usr/share/doc/lhm/README.md"
install -Dm0644 LICENSE "$STAGE/usr/share/doc/lhm/copyright"
install -Dm0644 THIRD-PARTY-NOTICES.txt "$STAGE/usr/share/doc/lhm/THIRD-PARTY-NOTICES.txt"

# Newest glibc symbol version the binary uses.
GLIBC=$(objdump -T target/release/lhm | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -1)
mkdir -p "$STAGE/DEBIAN"
SIZE=$(du -sk "$STAGE/usr" | cut -f1)
# The graphics libraries are loaded at run time, so list them by hand.
cat > "$STAGE/DEBIAN/control" <<CONTROL
Package: lhm
Version: $DEB_VERSION
Section: utils
Priority: optional
Architecture: $ARCH
Installed-Size: $SIZE
Depends: libc6 (>= $GLIBC), libgcc-s1, libegl1, libxkbcommon0, libwayland-client0, libwayland-cursor0, libwayland-egl1, fontconfig, fonts-noto-core | fonts-dejavu-core | fonts-liberation
Recommends: xdg-utils, pci.ids
Maintainer: coinman-dev <https://github.com/coinman-dev>
Description: hardware sensors in a window, a desktop gadget and the tray
 LinuxHardwareMonitor shows temperatures, clocks, load, fans, memory, drive
 and network sensors read from the Linux kernel and NVML, without root.
 They are available in a window with minimum, maximum and a plot, in a
 gadget on the desktop (Wayland compositors with wlr-layer-shell) and as
 system tray icons. Values can be logged and served on a web page.
CONTROL
OUT="${OUTPUT:-$ROOT/target/lhm_${VERSION}_${ARCH}.deb}"
mkdir -p "$(dirname "$OUT")"
dpkg-deb --root-owner-group --build "$STAGE" "$OUT"
echo "$OUT"
