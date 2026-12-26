#!/usr/bin/env bash
# Runs the Rust frame producer and the Blood port on the same frames and compares every answer.
# Usage: run.sh [WORK_DIR]. Needs cargo, python3, blood, glslangValidator and a Vulkan driver such as Mesa's lavapipe.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
blood_root=$(cd "$here/../../.." && pwd)
streamer=$blood_root/../opennow-streamer
work=${1:-$(mktemp -d)}
crate=$work/crates/linux
mkdir -p "$crate"
cp -r "$streamer/crates/opennow-streamer-platform-linux/." "$crate/"
cp "$streamer/Cargo.lock" "$work/"
# Rust's own shaders blend rows below the picture into its last row, so both versions draw with the port's.
for shader in "$blood_root"/platform_linux/shaders/*.{frag,vert}; do
    glslangValidator -V -o "$crate/shaders/$(basename "$shader").spv" "$shader" > /dev/null
done
ln -sfn "$(realpath "$streamer/vendor")" "$work/vendor"
sed 's/^members = \[/members = ["crates\/linux"]\nunused = [/; /^default-members/d; /^exclude/d' "$streamer/Cargo.toml" \
    | python3 -c 'import re, sys; print(re.sub(r"\nunused = \[.*?\n\]", "", sys.stdin.read(), flags=re.S))' > "$work/Cargo.toml"
cp "$here/rust/parity.rs" "$crate/src/frame_producer/"
mkdir -p "$crate/src/bin"
echo 'fn main() { opennow_streamer_platform_linux::frame_producer_parity(); }' > "$crate/src/bin/parity.rs"
echo 'pub fn frame_producer_parity() { frame_producer::parity(); }' >> "$crate/src/lib.rs"
echo 'pub(crate) fn parity() { sand::parity::run(); }' >> "$crate/src/frame_producer.rs"
printf '#[path = "parity.rs"]\npub(super) mod parity;\n' >> "$crate/src/frame_producer/sand.rs"
(cd "$work" && CARGO_TARGET_DIR="$work/target" cargo build --release --quiet --bin parity)
(cd "$blood_root" && BLOOD_CPU=generic blood build platform_linux.parity.main -o "$work/blood-parity")
python3 "$here/cases.py" "$work/target/release/parity" "$work/blood-parity"
