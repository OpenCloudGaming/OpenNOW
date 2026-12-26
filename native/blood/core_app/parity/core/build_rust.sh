#!/bin/sh
# Builds the Rust side of the core_app parity check into $1 without touching native/opennow-core.
set -eu
out=$(mkdir -p "$1" && cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
core=$(cd "$here/../../../../opennow-core" && pwd)
rm -rf "$out/crate"
mkdir -p "$out/crate/src"
for entry in "$core"/src/*; do
    case "${entry##*/}" in main.rs | bin | credential_vault.rs) ;; *) ln -s "$entry" "$out/crate/src/${entry##*/}" ;; esac
done
sed 's/^fn main() {/#[allow(dead_code)] fn core_main() {/' "$core/src/main.rs" > "$out/crate/src/main.rs"
# The check opens the vault as each system does, whichever system it runs on.
sed -e 's/^#\[cfg(any(windows, test))\]$//' -e '1,20s/^#\[cfg(windows)\]$//' \
    -e "/^    pub fn new(data_dir: PathBuf) -> Self {/r $here/driver_vault.rs" \
    "$core/src/credential_vault.rs" > "$out/crate/src/credential_vault.rs"
cat "$here/driver.rs" >> "$out/crate/src/main.rs"
cp "$core/Cargo.toml" "$core/Cargo.lock" "$out/crate/"
CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
    cargo build --release --locked --manifest-path "$out/crate/Cargo.toml" --bin opennow-core --target-dir "$out/target"
suffix=
case "$(uname -s)" in MINGW* | MSYS*) suffix=.exe ;; esac
cp "$out/target/release/opennow-core$suffix" "$out/rust-core-parity$suffix"
