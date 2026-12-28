#!/usr/bin/env bash
# Builds one Blood program or C library for macOS 13.0 and newer, Intel included. Run it on an Apple
# silicon Mac from the workspace root, once base/openssl and platform_macos/opus are built for ARCH.
# Usage: platform_macos/build.sh ENTRY exe|cdylib arm64|x86_64 OUTPUT [BLOOD_BUILD_OPTION...]
#
# Blood 0.0.23 alone stops at macOS 14.4 and cannot link for Intel. os/clang, which Blood runs in
# place of clang, fixes both.
set -euo pipefail
exec 1>&2

fail() { echo "platform_macos/build.sh: $*"; exit 1; }
[ $# -ge 4 ] || fail "expected ENTRY exe|cdylib arm64|x86_64 OUTPUT"
entry=$1 kind=$2 arch=$3 output=$4
shift 4
case $kind in exe | cdylib) ;; *) fail "unknown kind $kind" ;; esac
case $arch in arm64) target=macos-arm64 ;; x86_64) target=macos-x64 ;; *) fail "unknown architecture $arch" ;; esac
. "$(dirname "$0")/os/env.sh"

mkdir -p "$(dirname "$output")"
rm -f "$output"
blood build "$entry" --emit "$kind" --target "$target" "$@" -o "$output"

[ "$(lipo -archs "$output")" = "$arch" ] || fail "$output is not $arch"
floor=$(otool -l "$output" | awk '$1 == "minos" {print $2}')
[ "$floor" = "$macos" ] || fail "$output needs macOS $floor, not $macos"
if nm -u "$output" | grep -q os_sync_; then fail "$output needs the macOS 14.4 os_sync calls"; fi
foreign=$(otool -L "$output" | tail -n +2 | awk '{print $1}' | grep -vE '^(/usr/lib/|/System/Library/)' | grep -vxF "@rpath/$(basename "$output")" || true)
[ -z "$foreign" ] || fail "$output loads libraries macOS does not have: $foreign"
if [ "$kind" = cdylib ]; then
    [ "$(otool -D "$output" | tail -n 1)" = "@rpath/$(basename "$output")" ] || fail "$output has the wrong install name"
fi
