#!/bin/bash
# Builds the Rust side of the comparison from copies of the Rust sources, with one-picture-late.patch applied
# where they still lack that fix: without it every picture comes out one access unit later than in the port.
#
# usage: build.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../../.." && pwd)
streamer=native/opennow-streamer
decoder=$streamer/crates/opennow-streamer-platform-linux/src/video/vaapi.rs
copy=$here/out/rust
rm -rf "$copy"
mkdir -p "$copy/$streamer/vendor" "$copy/$(dirname "$decoder")"
cp -r "$root/$streamer/vendor/cros-codecs-extended" "$copy/$streamer/vendor/"
cp "$root/$decoder" "$copy/$decoder"
if ! grep -q "fn end_access_unit" "$copy/$streamer/vendor/cros-codecs-extended/src/decoder/stateless/h264.rs"; then
    patch -s -p1 -d "$copy" < "$here/one-picture-late.patch"
fi
cargo build --release --manifest-path "$here/Cargo.toml"
