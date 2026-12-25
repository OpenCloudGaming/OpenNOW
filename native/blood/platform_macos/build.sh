#!/usr/bin/env bash
# Builds one Blood program or C library for macOS 13.0 and newer, Intel included. Run it on an Apple
# silicon Mac from the workspace root, once base/openssl and platform_macos/opus are built for ARCH.
# Usage: platform_macos/build.sh ENTRY exe|cdylib arm64|x86_64 OUTPUT
#
# Blood 0.0.23 alone stops at macOS 14.4 and cannot link for Intel. os/cc.sh, which Blood runs in
# place of clang, fixes both.
set -euo pipefail
exec 1>&2

fail() { echo "platform_macos/build.sh: $*"; exit 1; }
[ $# = 4 ] || fail "expected ENTRY exe|cdylib arm64|x86_64 OUTPUT"
entry=$1 kind=$2 arch=$3 output=$4
case $kind in exe | cdylib) ;; *) fail "unknown kind $kind" ;; esac
case $arch in arm64) target=macos-arm64 ;; x86_64) target=macos-x64 ;; *) fail "unknown architecture $arch" ;; esac
here=$(cd "$(dirname "$0")" && pwd)
root=$(pwd)

export OPENNOW_CLANG=${OPENNOW_CLANG:-$(xcrun --find clang)}
export SDKROOT=${SDKROOT:-$(xcrun --sdk macosx --show-sdk-path)}
export OPENNOW_MACOS_TARGET=$arch-apple-macosx${MACOSX_DEPLOYMENT_TARGET:-13.0}
export OPENNOW_LINK_FLAGS="-L$root/base/vendor/lib -L$here/opus/lib"
if [ "$kind" = cdylib ]; then OPENNOW_LINK_FLAGS+=" -Wl,-install_name,@rpath/$(basename "$output")"; fi
export BLOOD_CC=$here/os/cc.sh
export BLOOD_CPU=${BLOOD_CPU:-generic}
# Objects from cc.sh must never mix with the ones a plain `blood build` caches.
export BLOOD_CACHE_DIR=${BLOOD_CACHE_DIR:-$HOME/.cache/opennow-blood}/$OPENNOW_MACOS_TARGET${OPENNOW_OS_SYNC_PRIVATE:+-private}
wanted=${MACOSX_DEPLOYMENT_TARGET:-13.0}
unset MACOSX_DEPLOYMENT_TARGET

mkdir -p "$(dirname "$output")" "$BLOOD_CACHE_DIR"
rm -f "$output"
blood build "$entry" --emit "$kind" --target "$target" -o "$output"

[ "$(lipo -archs "$output")" = "$arch" ] || fail "$output is not $arch"
floor=$(otool -l "$output" | awk '$1 == "minos" {print $2}')
[ "$floor" = "$wanted" ] || fail "$output needs macOS $floor, not $wanted"
if nm -u "$output" | grep -q os_sync_; then fail "$output needs the macOS 14.4 os_sync calls"; fi
foreign=$(otool -L "$output" | tail -n +2 | awk '{print $1}' | grep -vE '^(/usr/lib/|/System/Library/)' | grep -vxF "@rpath/$(basename "$output")" || true)
[ -z "$foreign" ] || fail "$output loads libraries macOS does not have: $foreign"
