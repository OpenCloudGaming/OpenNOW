#!/usr/bin/env bash
# Installs QEMU and mtools on an Intel Mac runner, for macos_13.py. Homebrew has no Intel build of it any more, and
# compiling it takes over half an hour; MacPorts still has one.
set -euo pipefail
version=2.12.7
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL --retry 5 --retry-all-errors -o "$work/macports.pkg" "https://github.com/macports/macports-base/releases/download/v$version/MacPorts-$version-15-Sequoia.pkg"
pkgutil --check-signature "$work/macports.pkg" | grep 'Developer ID Installer'
sudo installer -pkg "$work/macports.pkg" -target / >/dev/null
sudo /opt/local/bin/port -N install qemu mtools | tail -n 3
/opt/local/bin/qemu-system-x86_64 --version | head -n 1
