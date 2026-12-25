#!/usr/bin/env bash
# Builds the Blood compiler for Intel Macs, which has no release for them, so Intel tests can run.
# Usage: intel_blood.sh VERSION OUTPUT_DIR, on an Apple silicon Mac with that Blood version on PATH.
# OUTPUT_DIR gets `blood` and Blood's source. A standard library store only fits the compiler that sealed
# it, so test_intel.sh seals one on the Intel Mac.
# Only CI uses the result. Its traps do not name their function: clang refuses those records for Intel,
# and merging all units at link time, as os/env.sh asks for, needs too much memory for the compiler itself.
set -euo pipefail

if [ "${INTEL_BLOOD_CLANG:-}" ]; then
    args=()
    for arg in "$@"; do
        case $arg in
            *.ll)
                sed -E 's/i32 trunc \(i64 sub \(i64 ptrtoint \(ptr @[^ ]+ to i64\), i64 ptrtoint \(ptr @\.l?site_[^ ]+ to i64\)\) to i32\)/i32 0/' "$arg" > "$arg.intel.ll"
                arg=$arg.intel.ll ;;
        esac
        args+=("$arg")
    done
    exec "$INTEL_BLOOD_CLANG" "${args[@]}"
fi

version=$1
output=$(mkdir -p "$2" && cd "$2" && pwd)
self=$(cd "$(dirname "$0")" && pwd)/$(basename "$0")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git clone --quiet --depth 1 --branch "v$version" https://github.com/anomalyco/blood "$work/blood"
cd "$work/blood"
INTEL_BLOOD_CLANG=$(xcrun --find clang) SDKROOT=$(xcrun --sdk macosx --show-sdk-path) BLOOD_CC=$self \
    BLOOD_CACHE_DIR=$work/cache BLOOD_CPU=generic BLOOD_NO_LTO=1 BLOOD_DIRECT_LD=0 \
    blood build blood.drive.main --target macos-x64 -o "$work/intel"
git archive --prefix source/ HEAD | tar -x -C "$output"
cp "$work/intel" "$output/blood"
strip -x "$output/blood"
codesign --force --sign - "$output/blood"
lipo -archs "$output/blood"
