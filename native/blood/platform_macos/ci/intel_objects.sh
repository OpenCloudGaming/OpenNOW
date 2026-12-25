#!/usr/bin/env bash
# Builds one Intel Mac object per program, on Linux. Usage: intel_objects.sh OUTPUT_DIR
# Clang refuses each unit alone because its trap records subtract symbols from other units.
# Merged into one unit the symbols are all defined.
set -euo pipefail

out=$(mkdir -p "$1" && cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
llvm=${LLVM_BIN:-/usr/lib/llvm-18/bin}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

object() {
    local entry=$1 name=$2
    BLOOD_CPU=generic blood build "$entry" --target macos-x64 --emit ir -o "$work/$name"
    "$llvm/llvm-link" "$work/$name"/*.ll -o "$work/$name.bc"
    "$llvm/clang" -w -O2 -march=x86-64 --target=x86_64-apple-macosx13.0 -c "$work/$name.bc" -o "$out/$name.o"
    echo "$name: $("$llvm/llvm-objdump" -d "$out/$name.o" | grep -cE '[yz]mm' || true) lines use AVX registers"
}

mkdir "$work/probe" "$work/packages"
cp "$here"/probe/* "$work/probe"
cp "$here"/probe/*.c "$out"
cp -R "$here/../../awdl_helper" "$work/packages/"
printf 'Workspace {\n    toolchain: "0.0.23"\n    members: ["awdl_helper"]\n}\n' > "$work/packages/workspace.blood"
(cd "$work/probe" && object reach.main reach)
(cd "$work/packages" && object awdl_helper.main awdl_helper_awdl0)
# Hosted Macs have no awdl0, so the comparison there uses a stand-in interface.
sed -i 's/"awdl0"/"feth7"/' "$work/packages/awdl_helper/system.blood"
(cd "$work/packages" && object awdl_helper.main awdl_helper_feth7)
