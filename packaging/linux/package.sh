#!/usr/bin/env bash
# Packages a built Hermit binary for Linux: a .deb, an .rpm, an Arch package and
# a tarball with the same file layout.
#
#   packaging/linux/package.sh <binary> <x86_64|aarch64> <version> <out-dir>
#
# Run from the repository root. Needs nfpm on PATH (or set NFPM to its path).
set -euo pipefail

binary=$1 arch=$2 version=$3 out=$4

case $arch in
  x86_64) nfpm_arch=amd64 ;;
  aarch64) nfpm_arch=arm64 ;;
  *) echo "unsupported architecture: $arch" >&2; exit 1 ;;
esac

mkdir -p "$out"
install -Dm755 "$binary" target/package/hermit
export HERMIT_VERSION=$version NFPM_ARCH=$nfpm_arch
for packager in deb rpm archlinux; do
  "${NFPM:-nfpm}" package --config packaging/linux/nfpm.yaml --packager "$packager" --target "$out"
done

# The tarball mirrors the packages, for distributions without one of the above.
name=hermit-$version-linux-$arch
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
root=$staging/$name
install -Dm755 target/package/hermit "$root/usr/bin/hermit"
install -Dm644 packaging/linux/dev.hermit.Hermit.desktop "$root/usr/share/applications/dev.hermit.Hermit.desktop"
install -Dm644 packaging/linux/dev.hermit.Hermit.desktop "$root/etc/xdg/autostart/dev.hermit.Hermit.desktop"
install -Dm644 assets/icon.svg "$root/usr/share/icons/hicolor/scalable/apps/dev.hermit.Hermit.svg"
tar --owner=0 --group=0 --numeric-owner -C "$staging" -czf "$out/$name.tar.gz" "$name"
