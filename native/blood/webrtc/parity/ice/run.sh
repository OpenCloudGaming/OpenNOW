#!/usr/bin/env bash
# Compares webrtc/ice with the Rust crate `is` 0.11.0. Needs cargo, and blood on PATH.
# Usage: run.sh [WORK_DIR]. SEED, CASES and SCENARIOS change what is generated.
# ICE_PROGRAM names a built parity program, instead of building webrtc.parity.main.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
blood_root=$(cd "$here/../../.." && pwd)
work=${1:-$(mktemp -d)}
seed=${SEED:-1}
mkdir -p "$work/src"
cp "$here/rust/Cargo.toml" "$work/"
cp "$here"/rust/src/{main,answer,corpus,link}.rs "$work/src/"

# `is` stays as published. Its random numbers come from here, so that both agents draw the same ones.
if [ ! -d "$work/str0m-proto" ]; then
    version=0.7.0
    cargo fetch --quiet --manifest-path "$blood_root/../opennow-streamer/Cargo.toml"
    cp -r "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/str0m-proto-$version "$work/str0m-proto"
fi
cp "$here/rust/src/rng.rs" "$work/str0m-proto/src/rng.rs"
(cd "$work" && cargo build --release --quiet)
rust=$work/target/release/parity-ice

if [ -n "${ICE_PROGRAM:-}" ]; then
    blood=("$ICE_PROGRAM")
else
    (cd "$blood_root" && BLOOD_CPU=generic blood build webrtc.parity.main -o "$work/blood-parity")
    blood=("$work/blood-parity" ice)
fi

"$rust" escapes | cmp - "$blood_root/webrtc/ice/escape_table.blood"
"$rust" corpus "$seed" "${CASES:-20000}" > "$work/cases"
"$rust" answer < "$work/cases" > "$work/rust.out"
"${blood[@]}" < "$work/cases" > "$work/blood.out"
cmp "$work/rust.out" "$work/blood.out"
echo "$(wc -l < "$work/cases") calls answered alike"
"$rust" link "$seed" "${SCENARIOS:-2000}" "${blood[@]}"
