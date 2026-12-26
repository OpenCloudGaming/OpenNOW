#!/usr/bin/env bash
# Compares the programs build_packages.sh built with the Rust code, on this Mac.
# Usage: compare_packages.sh DIR. Leaves this Mac's proxy settings alone.
set -uo pipefail

blood=$(cd "$1" && pwd)
work=$(mktemp -d)
cd "$(dirname "$0")/../.."
chmod +x "$blood"/*
# The Opus that Cargo downloads for platform's comparison predates today's CMake.
export CMAKE_POLICY_VERSION_MINIMUM=3.5
failed=0
check() { "$@" || { echo "failed: $*"; failed=1; }; }

for package in base:reqprobe core_services:core-services-parity hid:hid-parity platform:platform-parity protocol:protocol-parity; do
    name=${package%%:*}
    echo "== $name"
    if check cargo build --quiet --release --manifest-path "$name/parity/Cargo.toml" --target-dir "$work/$name"; then
        # core_services hashes PINs slowly on purpose; all of its cases take most of an hour on Intel.
        few=()
        if [ $name = core_services ]; then few=(--cases 5000); fi
        check python3 "$name/parity/compare.py" "$work/$name/release/${package#*:}" "$blood/$name" ${few[@]+"${few[@]}"}
    fi
done
echo "== opennow-core"
check cargo build --quiet --release --manifest-path ../opennow-core/Cargo.toml --target-dir "$work/rust-core" --bin opennow-core
check python3 platform_macos/ci/compare_core.py "$work/rust-core/release/opennow-core" "$blood/opennow-core"
echo "== opennow-streamer"
streamer=../opennow-streamer
if check cargo build --quiet --release --manifest-path $streamer/Cargo.toml --target-dir "$work/streamer" -p opennow-streamer -p opennow-streamer-ffi; then
    rust=$work/streamer/release
    answers() { "$1" < platform_macos/ci/streamer_commands.jsonl | python3 -m json.tool --json-lines --sort-keys --no-indent | sed 's/"processId": [0-9]*/"processId": 0/' | sort; } # Events come from a thread of their own.
    # The first program that asks a hosted Mac for its sound devices can wait longer than the streamer allows.
    answers "$rust/opennow-streamer" > /dev/null
    answers "$rust/opennow-streamer" > "$work/rust-answers"
    answers "$blood/opennow-streamer" > "$work/blood-answers"
    wc -l "$work"/*-answers
    check diff "$work/rust-answers" "$work/blood-answers"
    echo "== opennow_streamer_ffi"
    check clang -std=gnu11 -O2 -I$streamer/crates/opennow-streamer-ffi/include streamer_ffi/host/host.c "$rust/libopennow_streamer_ffi.dylib" -Wl,-rpath,"$rust" -o "$work/rust-host"
    check "$work/rust-host" run > "$work/rust-host-output"
    check "$blood/streamer-host" run > "$work/blood-host-output"
    wc -l "$work"/*-host-output
    check diff "$work/rust-host-output" "$work/blood-host-output"
fi
echo "== core_app"
check core_app/parity/core/build_rust.sh "$work/core"
check python3 core_app/parity/core/settings_fuzz.py "$work/core/rust-core-parity" "$blood/core_app" "$work/settings" 1000
exit $failed
