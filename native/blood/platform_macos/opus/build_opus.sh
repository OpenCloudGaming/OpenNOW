#!/usr/bin/env bash
# Builds the Opus source the Rust streamer vendors into lib/libopus.a, where package.blood links it.
# ARCH (arm64 or x86_64) and MACOSX_DEPLOYMENT_TARGET choose the Mac it is for, and
# OPUS_SOURCE names the source when this tree was copied away from it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source=${OPUS_SOURCE:-$here/../../../opennow-streamer/vendor/audiopus-sys/opus}
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT
cmake -S "$source" -B "$build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}" ${ARCH:+-DCMAKE_OSX_ARCHITECTURES="$ARCH" -DCMAKE_SYSTEM_PROCESSOR="$ARCH" -DCMAKE_SYSTEM_NAME=Darwin} -DBUILD_SHARED_LIBS=OFF "$@" >/dev/null
cmake --build "$build" --parallel --target opus >/dev/null
mkdir -p "$here/lib"
cp "$build/libopus.a" "$here/lib/libopus.a"
