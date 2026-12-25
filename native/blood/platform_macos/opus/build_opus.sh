#!/usr/bin/env bash
# Builds the Opus source the Rust streamer vendors into lib/libopus.a, where package.blood links it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
source=$here/../../../opennow-streamer/vendor/audiopus-sys/opus
build=$(mktemp -d)
trap 'rm -rf "$build"' EXIT
cmake -S "$source" -B "$build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 -DBUILD_SHARED_LIBS=OFF "$@" >/dev/null
cmake --build "$build" --parallel --target opus >/dev/null
mkdir -p "$here/lib"
cp "$build/libopus.a" "$here/lib/libopus.a"
