#!/usr/bin/env bash
# Builds what OpenNOW ships, through build.py as CMake does, and every package's comparison program, for
# macOS 13.0. Usage: build_packages.sh arm64|x86_64 OUTPUT_DIR
set -euo pipefail

arch=$1
out=$(mkdir -p "$2" && cd "$2" && pwd)
cd "$(dirname "$0")/../.."
failed=0
# The version Rust's core reports, so that the two compare equal.
version=$(sed -n 's/^version = "\(.*\)"/\1/p' ../opennow-core/Cargo.toml | head -n 1)
python3 build.py opennow-core opennow-update-helper opennow-awdl-helper opennow-streamer opennow_streamer_ffi --arch "$arch" --version "$version" \
    --out "$out" --work "$(mktemp -d)" 2>&1 | grep -v 'warning:' || { echo "build.py failed"; failed=1; }

clang -target "$arch-apple-macosx13.0" -std=gnu11 -O2 -I../opennow-streamer/crates/opennow-streamer-ffi/include streamer_ffi/host/host.c \
    "$out/libopennow_streamer_ffi.dylib" -Wl,-rpath,@executable_path -o "$out/streamer-host" || { echo "streamer-host: not built"; failed=1; }

export ARCH=$arch MACOSX_DEPLOYMENT_TARGET=13.0
base/openssl/build.sh "darwin64-$arch-cc" >/dev/null
platform_macos/opus/build_opus.sh 2>/dev/null
blood pkg fetch
for package in base core_app core_services engine hid platform protocol webrtc; do
    entry=$package.parity.main
    case $package in core_app) entry=core_app.parity.core.main ;; engine) entry=engine.parity.rtsp.main ;; esac
    platform_macos/build.sh $entry exe "$arch" "$out/$package" || { echo "$entry: not built"; failed=1; }
done
ls -l "$out"
exit $failed
