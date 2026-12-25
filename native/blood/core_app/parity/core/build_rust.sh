#!/bin/sh
# Builds the Rust side of the core_app parity check into $1 without touching native/opennow-core.
set -eu
out=$(mkdir -p "$1" && cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
core=$(cd "$here/../../../../opennow-core" && pwd)
rm -rf "$out/crate"
mkdir -p "$out/crate/src"
for entry in "$core"/src/*; do
    case "${entry##*/}" in main.rs | bin) ;; *) ln -s "$entry" "$out/crate/src/${entry##*/}" ;; esac
done
sed 's/^fn main() {/#[allow(dead_code)]\nfn core_main() {/' "$core/src/main.rs" > "$out/crate/src/main.rs"
cat "$here/driver.rs" >> "$out/crate/src/main.rs"
cp "$core/Cargo.toml" "$core/Cargo.lock" "$out/crate/"
CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
    cargo build --release --locked --manifest-path "$out/crate/Cargo.toml" --bin opennow-core --target-dir "$out/target"
cp "$out/target/release/opennow-core" "$out/rust-core-parity"
