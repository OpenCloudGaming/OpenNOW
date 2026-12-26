#!/usr/bin/env bash
# Builds the Rust and Blood parity programs and compares them.
# Usage: run.sh WORK_DIR [compare.py options]. Needs cargo, python3 and blood on PATH.
# A Blood package has one program entry and core_app's is opennow-core, so the Blood program is built
# from a copy of the workspace whose core_app entry is the parity program.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
work=$1
shift
copy=$work/blood
rm -rf "$copy"
mkdir -p "$copy"
tar -C "$root" --exclude=.blood --exclude=target -cf - . | tar -C "$copy" -xf -
sed -i -e '/^    entry:/d' -e 's/^    name: "core_app"/&\n    entry: "core_app.parity.network.main"/' "$copy/core_app/package.blood"
cat > "$copy/core_app/parity/network/main.blood" <<'BLOOD'
namespace core_app.parity.network

pub fn main() -> u8 { provide { std.sys.Host, base.crypto.Native } { run() } }
BLOOD
(cd "$copy" && blood pkg fetch >/dev/null && BLOOD_CPU=generic blood build core_app.parity.network.main -o "$work/blood-parity")
CARGO_TARGET_DIR=$work/target cargo build --release --quiet --manifest-path "$here/Cargo.toml"
exec python3 "$here/compare.py" "$work/target/release/core-app-network-parity" "$work/blood-parity" "$@"
