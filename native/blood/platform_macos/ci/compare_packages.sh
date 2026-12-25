#!/usr/bin/env bash
# Compares the programs build_packages.sh built with the Rust code, on this Mac.
# Usage: compare_packages.sh DIR. Leaves this Mac's proxy settings alone.
set -uo pipefail

blood=$(cd "$1" && pwd)
work=$(mktemp -d)
cd "$(dirname "$0")/../.."
chmod +x "$blood"/*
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
echo "== core_app"
check core_app/parity/core/build_rust.sh "$work/core"
check python3 core_app/parity/core/settings_fuzz.py "$work/core/rust-core-parity" "$blood/core_app" "$work/settings" 1000
exit $failed
