#!/usr/bin/env bash
# Builds the comparison program of every package that runs on a Mac, and the update helper, for macOS 13.0.
# Usage: build_packages.sh arm64|x86_64 OUTPUT_DIR
set -euo pipefail

arch=$1
out=$(mkdir -p "$2" && cd "$2" && pwd)
cd "$(dirname "$0")/../.."
export ARCH=$arch MACOSX_DEPLOYMENT_TARGET=13.0
base/openssl/build.sh "darwin64-$arch-cc" >/dev/null
platform_macos/opus/build_opus.sh 2>/dev/null
export CPATH=$PWD/base/vendor/include
blood pkg fetch

failed=0
build() { platform_macos/build.sh "$1" exe "$arch" "$out/$2" || { echo "$1: not built"; failed=1; }; }
for package in base core_app core_services hid platform protocol webrtc; do
    entry=$package.parity.main
    if [ $package = core_app ]; then entry=core_app.parity.core.main; fi
    build $entry $package
done
build engine.parity.rtsp.main engine
build core_app.update_helper.main update_helper
ls -l "$out"
exit $failed
