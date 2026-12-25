#!/usr/bin/env bash
# Runs the tests of every package on an Intel Mac, built the way build.sh builds what ships.
# Usage: test_intel.sh PACKAGE..., with the compiler from intel_blood.sh on PATH.
set -uo pipefail

cd "$(dirname "$0")/../.."
export ARCH=x86_64 MACOSX_DEPLOYMENT_TARGET=13.0
base/openssl/build.sh darwin64-x86_64-cc >/dev/null || exit 1
platform_macos/opus/build_opus.sh 2>/dev/null || exit 1
export CPATH=$PWD/base/vendor/include BLOOD_TEST_CC=clang
arch=x86_64
. platform_macos/os/env.sh
blood pkg fetch
failed=0
for package; do
    echo "== $package"
    blood test "$package" --slowest 3 || { echo "failed: $package"; failed=1; }
done
exit $failed
