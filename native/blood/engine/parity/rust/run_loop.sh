#!/usr/bin/env bash
# Runs the real Rust engine crate and its Blood port on the same session events, contexts and inputs.
# Usage: run_loop.sh [WORK_DIR]. Needs cargo, python3 and blood on PATH. The first run builds the crate.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
blood_root=$(cd "$here/../../.." && pwd)
work=${1:-$(mktemp -d)}
mkdir -p "$work"
rsync -a --delete --exclude target "$blood_root/../opennow-streamer/" "$work/workspace/"
crates=$work/workspace/crates
cp "$here/loop.rs" "$crates/opennow-streamer-core/src/parity.rs"
echo 'pub mod parity;' >> "$crates/opennow-streamer-core/src/lib.rs"
echo 'pub use nvst::RtpParseError;' >> "$crates/opennow-streamer-transport/src/lib.rs"
mkdir -p "$crates/opennow-streamer-core/src/bin"
echo 'fn main() { opennow_streamer_core::parity::run() }' > "$crates/opennow-streamer-core/src/bin/parity-loop.rs"
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$work/target}
(cd "$work/workspace" && cargo build --release --quiet -p opennow-streamer-core --features opennow-streamer-platform/test-runtime --bin parity-loop)
python3 "$here/loop_corpus.py" > "$work/loop.jsonl"
(cd "$blood_root" && BLOOD_CPU=generic blood build engine.parity.main -o "$work/blood-loop")
"$CARGO_TARGET_DIR/release/parity-loop" < "$work/loop.jsonl" > "$work/loop.rust" 2> "$work/loop.rust.log"
"$work/blood-loop" loop < "$work/loop.jsonl" > "$work/loop.blood" 2> "$work/loop.blood.log"
python3 "$here/compare.py" "$work/loop.jsonl" "$work/loop.rust" "$work/loop.blood"
