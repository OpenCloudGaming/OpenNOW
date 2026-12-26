#!/usr/bin/env bash
# Compares webrtc/packet with str0m on generated input, or times frame assembly in both.
# Usage: run.sh WORK_DIR BLOOD_PROGRAM [SEED] [COUNT]
#        run.sh WORK_DIR BLOOD_PROGRAM bench [PASSES] [ROUNDS]
# BLOOD_PROGRAM is a build of webrtc.parity.main. Needs cargo and python3.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
streamer=$here/../../../../opennow-streamer
work=$1
blood=$2
mkdir -p "$work/src"
rm -rf "$work/str0m"
cp -r "$streamer/vendor/str0m" "$work/str0m"
cp "$here/Cargo.toml" "$streamer/Cargo.lock" "$work/"
cp "$here/main.rs" "$work/src/"
packet=$work/str0m/src/packet
cp "$here/parity.rs" "$packet/"
sed 's/crate::streams::{RtpWrite, StreamTx}/super::parity::{RtpWrite, StreamTx}/' "$packet/payload.rs" > "$packet/payload_parity.rs"
grep -q 'super::parity::' "$packet/payload_parity.rs"
printf 'mod payload_parity;\npub mod parity;\n' >> "$packet/mod.rs"
printf '#[doc(hidden)]\npub use packet::parity;\n' >> "$work/str0m/src/lib.rs"
sed -i 's/pub(crate) use buffer_rx::{DepacketizingBuffer, RtpMeta};/pub(crate) use buffer_rx::{Depacketized, DepacketizingBuffer, RtpMeta};/' "$packet/mod.rs"
(cd "$work" && cargo build --release --quiet)
rust=$work/target/release/packet-parity
if [ "${3:-}" = bench ]; then
    python3 "$here/corpus.py" bench > "$work/bench.txt"
    : > "$work/rust.bench"
    : > "$work/blood.bench"
    for _ in $(seq "${5:-10}"); do
        taskset -c 2 "$rust" bench "${4:-10}" < "$work/bench.txt" >> "$work/rust.bench"
        taskset -c 2 "$blood" packet bench "${4:-10}" < "$work/bench.txt" >> "$work/blood.bench"
    done
    python3 "$here/summary.py" "$work/rust.bench" "$work/blood.bench" "${4:-10}"
    exit
fi
python3 "$here/corpus.py" "${3:-1}" "${4:-30000}" > "$work/cases.txt"
"$rust" < "$work/cases.txt" > "$work/rust.txt"
"$blood" packet < "$work/cases.txt" > "$work/blood.txt"
cmp "$work/rust.txt" "$work/blood.txt"
echo "$(wc -l < "$work/rust.txt") cases equal, $(wc -c < "$work/rust.txt") bytes"
