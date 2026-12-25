#!/usr/bin/env bash
# Runs the tests of every package on an Intel Mac, built the way build.sh builds what ships.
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
export BLOOD_TEST_CC=clang
arch=x86_64
. platform_macos/os/env.sh
blood pkg fetch
failed=0
for package; do
    echo "== $package"
    blood test "$package" --slowest 3 || { echo "failed: $package"; failed=1; }
done
exit $failed
