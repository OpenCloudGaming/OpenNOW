#!/usr/bin/env bash
# Runs the tests of every package on an Intel Mac. Unlike in what ships, traps do not name their function.
# Usage: test_intel.sh BLOOD_DIR PACKAGE..., where intel_blood.sh filled BLOOD_DIR.
set -uo pipefail

toolchain=$(cd "$1" && pwd)
shift
export PATH=$toolchain:$PATH
if [ ! -e "$toolchain/std-store" ]; then (cd "$toolchain/source" && blood build --std-store "$toolchain/std-store") || exit 1; fi

cd "$(dirname "$0")/../.."
export ARCH=x86_64 MACOSX_DEPLOYMENT_TARGET=13.0
base/openssl/build.sh darwin64-x86_64-cc >/dev/null || exit 1
platform_macos/opus/build_opus.sh 2>/dev/null || exit 1
libraries=$(mktemp -d)
(cmake -S platform/libraries -B "$libraries" -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 && cmake --build "$libraries" --parallel) >/dev/null 2>&1 \
    || echo "SDL and Opus did not build, so the sound tests of platform skip"
export BLOOD_TEST_CC=clang DYLD_LIBRARY_PATH=$libraries/lib SDL_AUDIODRIVER=dummy
# Test builds compile each unit alone, whatever BLOOD_LTO says, so intel_blood.sh has to change them for clang.
export INTEL_BLOOD_CLANG=$(xcrun --find clang) OPENNOW_CLANG=$PWD/platform_macos/ci/intel_blood.sh
arch=x86_64
. platform_macos/os/env.sh
blood pkg fetch
failed=0
for package; do
    echo "== $package"
    # The hosted Intel Macs have no video decoder.
    blood test "$package" --skip-tag video-decoder --slowest 3 || { echo "failed: $package"; failed=1; }
done
exit $failed
