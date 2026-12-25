#!/usr/bin/env bash
# Runs the Rust engine code and its Blood port on the same generated inputs.
# Usage: run.sh [WORK_DIR]. Needs cargo, python3 and blood on PATH.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
blood_root=$(cd "$here/../../.." && pwd)
crates=$blood_root/../opennow-streamer/crates
core=$crates/opennow-streamer-core/src
work=${1:-$(mktemp -d)}
mkdir -p "$work/src/opennow_streamer_transport"
cp "$here/Cargo.toml" "$work/"
cp "$here/main.rs" "$work/src/"
strip() { sed 's/opennow_streamer_/crate::opennow_streamer_/g; /^#\[cfg(test)\]/,$d' "$1"; }
strip "$core/nvst_rtsp_negotiation.rs" > "$work/src/negotiation.rs"
strip "$core/nvst_rtsp_color.rs" > "$work/src/color.rs"
strip "$crates/opennow-streamer-transport/src/nvst_recovery_policy.rs" > "$work/src/opennow_streamer_transport/policy.rs"
strip "$core/nvst_rtsp_transport_diagnostics.rs" > "$work/src/diagnostics.rs"
strip "$core/decode_progress.rs" > "$work/src/decode_progress.rs"
strip "$core/telemetry.rs" > "$work/src/telemetry.rs"
strip "$core/webrtc/sdp.rs" > "$work/src/sdp.rs"
cp "$core/webrtc/video_attributes.sdp" "$work/src/"
python3 "$here/extract.py" "$core/nvst_rtsp.rs" "$work/src/rtsp.rs" "$here/ops.rs" \
    "$core/webrtc/mod.rs" "$core/webrtc/signaling.rs" "$here/session.rs" "$work/src/session.rs"
(cd "$work" && cargo build --release --quiet)
rust=$work/target/release/parity-rtsp
corpus() { python3 "$here/corpus.py" "$core/nvst_rtsp.rs" "$core/nvst_rtsp_negotiation.rs" "$@"; }
corpus > "$work/first.jsonl"
{ grep '^\["announce"' "$work/first.jsonl" || true; } | "$rust" \
    | python3 -c 'import json, sys
for index, line in enumerate(sys.stdin):
    if index < 3000: print(json.dumps(json.loads(line)[0]))' > "$work/announces.jsonl"
corpus "$work/announces.jsonl" > "$work/cases.jsonl"
python3 "$here/session_corpus.py" >> "$work/cases.jsonl"
(cd "$blood_root" && BLOOD_CPU=generic blood build engine.parity.rtsp.main -o "$work/blood-rtsp")
"$rust" < "$work/cases.jsonl" > "$work/rust.out"
"$work/blood-rtsp" < "$work/cases.jsonl" > "$work/blood.out"
python3 "$here/compare.py" "$work/cases.jsonl" "$work/rust.out" "$work/blood.out"
