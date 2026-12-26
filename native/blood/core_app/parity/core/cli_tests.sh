#!/bin/sh
# Runs the Rust core's program tests against another opennow-core program: cli_tests.sh PROGRAM WORK_DIR [TEST..]
# A copy of the tests is changed to start PROGRAM; their assertions stay as they are.
set -eu
CORE_UNDER_TEST=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
export CORE_UNDER_TEST
out=$(mkdir -p "$2" && cd "$2" && pwd)
core=$(cd "$(dirname "$0")/../../../../opennow-core" && pwd)
shift 2
[ $# -gt 0 ] || set -- core_protocol_cli settings_event_order_cli graphics_preferences_cli region_proxy_cli media_env_cli
rm -rf "$out/core"
mkdir -p "$out/core"
cp "$core/Cargo.toml" "$core/Cargo.lock" "$out/core/"
cp -R "$core/tests" "$out/core/tests"
ln -s "$core/src" "$out/core/src"
for file in "$out"/core/tests/*_cli.rs; do
    sed 's|env!("CARGO_BIN_EXE_opennow-core")|env!("CORE_UNDER_TEST")|' "$file" > "$file.new"
    mv "$file.new" "$file"
done
set -- $(printf -- '--test %s ' "$@")
cargo test --locked --no-fail-fast --manifest-path "$out/core/Cargo.toml" --target-dir "$out/target" "$@"
