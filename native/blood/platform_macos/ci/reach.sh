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
    let total = exported_total()
    std.sys.Stdio.eprintln("reach: total $total")
    if total == 10 { 0 } else { 1 }
}
BLOOD

# macOS 14.4 added os_sync_*. These are the same waits through the older libSystem calls.
cat > "$work/os_sync.c" <<'C'
#include <errno.h>
#include <mach/mach_time.h>
#include <stddef.h>
#include <stdint.h>
extern int __ulock_wait2(uint32_t operation, void *address, uint64_t value, uint64_t timeout_ns, uint64_t value2);
extern int __ulock_wake(uint32_t operation, void *address, uint64_t wake_value);
static uint32_t operation(size_t size, uint32_t flags) {
    if (size == 4) return flags & 1 ? 3 : 1;
    return flags & 1 ? 6 : 5;
}
static int bad(void *address, size_t size) { return !address || (size != 4 && size != 8); }
int os_sync_wait_on_address(void *address, uint64_t value, size_t size, uint32_t flags) {
    if (bad(address, size)) { errno = EINVAL; return -1; }
    return __ulock_wait2(operation(size, flags), address, value, 0, 0);
}
int os_sync_wait_on_address_with_timeout(void *address, uint64_t value, size_t size, uint32_t flags, uint32_t clock, uint64_t timeout_ns) {
    if (bad(address, size) || clock != 32 || !timeout_ns) { errno = EINVAL; return -1; }
    return __ulock_wait2(operation(size, flags), address, value, timeout_ns, 0);
}
int os_sync_wake_by_address_any(void *address, size_t size, uint32_t flags) {
    if (bad(address, size)) { errno = EINVAL; return -1; }
    return __ulock_wake(operation(size, flags), address, 0);
}
int os_sync_wake_by_address_all(void *address, size_t size, uint32_t flags) {
    if (bad(address, size)) { errno = EINVAL; return -1; }
    return __ulock_wake(operation(size, flags) | 0x100, address, 0);
}
C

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

attempt host-static-13.0-shim clang -mmacosx-version-min=13.0 host.c os_sync.c "$out/arm64-static-default.a" -o "$out/host-static-13.0-shim"

# Clang refuses each Intel unit alone because its trap records subtract symbols from other units.
# Merged into one unit the symbols are all defined.
llvm=
for candidate in /opt/homebrew/opt/llvm@18 /opt/homebrew/opt/llvm@20 /opt/homebrew/opt/llvm; do
    if [ -x "$candidate/bin/llvm-link" ]; then llvm=$candidate/bin; break; fi
done
if [ -z "$llvm" ]; then brew install llvm@18 && llvm=/opt/homebrew/opt/llvm@18/bin; fi
merge() {
    blood build reach.main --target macos-x64 --emit ir -o ir &&
        "$llvm/llvm-link" ir/*.ll -o merged.bc &&
        "$llvm/clang" -w -O2 -march=x86-64 --target=x86_64-apple-macosx13.0 -c merged.bc -o merged.o
}
intel=(clang -arch x86_64 -mmacosx-version-min=13.0)
attempt x64-merge merge
attempt x64-exe-merged "${intel[@]}" merged.o os_sync.c -o "$out/x64-exe-merged"
attempt x64-shared-merged "${intel[@]}" merged.o os_sync.c -dynamiclib -install_name @rpath/x64-shared-merged.dylib -Wl,-exported_symbol,_reach_total -o "$out/x64-shared-merged.dylib"
attempt x64-exe-host "${intel[@]}" host.c "$out/x64-shared-merged.dylib" -Wl,-rpath,@executable_path -o "$out/x64-exe-host"

{
    sw_vers
    for file in "$out"/*; do
        case $file in *.log | *.txt) ;; *) inspect "$file" ;; esac
    done
} | tee "$out/summary.txt"

for program in arm64-exe-default arm64-exe-14.4 host-static-13.0 host-static-13.0-shim host-static-14.4-from-14.4 x64-exe-merged x64-exe-host; do
    if [ -x "$out/$program" ]; then attempt "run-$program" "$out/$program"; fi
done
