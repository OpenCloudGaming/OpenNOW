#!/usr/bin/env bash
# Records which macOS versions and Mac processors a Blood 0.0.23 build really reaches.
# Usage: reach.sh OUTPUT_DIR (run it on an Apple silicon Mac)
set -euo pipefail

out=$(mkdir -p "$1" && cd "$1" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cat > "$work/package.blood" <<'BLOOD'
Package {
    name: "reach"
    entry: "reach.main"
    ffi: Ffi { symbols: ["reach_*"] }
}
BLOOD

cat > "$work/reach.blood" <<'BLOOD'
namespace reach

priv fn contended_total() -> u64 needs { std.tasks.Tasks } {
    let total = Shared.new_mutex<u64>(0)
    std.tasks.par_for([1u64, 2, 3, 4]) { value: u64 => total.with_mutex { mut held => held += value } }
    let answer = total.with_mutex { mut held => held }
    Shared.release_mutex(move total)
    answer
}

@export("reach_total")
pub fn exported_total() -> u64 { provide { std.tasks.PoolTasks } { contended_total() } }

pub fn main() -> u8 needs { std.sys.Stdio } {
    let total = provide { std.tasks.PoolTasks } { contended_total() }
    std.sys.Stdio.eprintln("reach: total $total")
    if total == 10 { 0 } else { 1 }
}
BLOOD

cat > "$work/host.c" <<'C'
#include <stdint.h>
#include <stdio.h>
extern uint64_t reach_total(void);
int main(void) {
    uint64_t total = reach_total();
    printf("host: total %llu\n", (unsigned long long)total);
    return total == 10 ? 0 : 1;
}
C

attempt() {
    local label=$1
    shift
    echo "::group::$label"
    if "$@" > "$out/$label.log" 2>&1; then echo "$label: ok"; else echo "$label: failed ($?)"; fi
    tail -n 40 "$out/$label.log"
    echo "::endgroup::"
}

inspect() {
    [ -e "$1" ] || { echo "$(basename "$1"): not built"; return; }
    echo "$(basename "$1"): $(lipo -archs "$1" 2>/dev/null || echo '?')," \
        "minos $(otool -l "$1" | awk '/minos/ {print $2}' | sort -u | paste -sd, -)," \
        "strong os_sync symbols: $(nm -m -u "$1" 2>/dev/null | grep os_sync | grep -vc weak || true)," \
        "weak: $(nm -m -u "$1" 2>/dev/null | grep os_sync | grep -c weak || true)"
}

cd "$work"
blood --version
for floor in default 14.4 13.0; do
    if [ "$floor" = default ]; then unset MACOSX_DEPLOYMENT_TARGET; else export MACOSX_DEPLOYMENT_TARGET=$floor; fi
    attempt "arm64-exe-$floor" blood build reach.main -o "$out/arm64-exe-$floor"
    attempt "arm64-staticlib-$floor" blood build reach --emit staticlib -o "$out/arm64-static-$floor.a"
    attempt "arm64-cdylib-$floor" blood build reach --emit cdylib -o "$out/arm64-shared-$floor.dylib"
    attempt "x64-exe-$floor" blood build reach.main --target macos-x64 -o "$out/x64-exe-$floor"
    attempt "x64-cdylib-$floor" blood build reach --emit cdylib --target macos-x64 -o "$out/x64-shared-$floor.dylib"
done
unset MACOSX_DEPLOYMENT_TARGET
attempt x64-staticlib blood build reach --emit staticlib --target macos-x64 -o "$out/x64-static.a"
attempt x64-exe-generic env BLOOD_CPU=generic blood build reach.main --target macos-x64 -o "$out/x64-exe-generic"

for floor in 13.0 14.4 15.0; do
    attempt "host-static-$floor" clang -mmacosx-version-min="$floor" host.c "$out/arm64-static-default.a" -o "$out/host-static-$floor"
done
attempt host-static-14.4-from-14.4 clang -mmacosx-version-min=14.4 host.c "$out/arm64-static-14.4.a" -o "$out/host-static-14.4-from-14.4"

{
    sw_vers
    for file in "$out"/*; do
        case $file in *.log | *.txt) ;; *) inspect "$file" ;; esac
    done
} | tee "$out/summary.txt"

for program in arm64-exe-default arm64-exe-14.4 host-static-13.0 host-static-14.4-from-14.4; do
    if [ -x "$out/$program" ]; then attempt "run-$program" "$out/$program"; fi
done
