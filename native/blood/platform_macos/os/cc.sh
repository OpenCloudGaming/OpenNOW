#!/usr/bin/env bash
# The compiler Blood runs for build.sh: clang, with three changes.
# - Everything targets OPENNOW_MACOS_TARGET instead of the oldest macOS Blood accepts.
# - Every link gets os_sync.c, which stands in for calls that macOS 14.4 added.
# - For Intel, Blood's LLVM IR stays bitcode until the link. Its trap records subtract symbols from
#   other units, which clang refuses for Intel, and the linker sees all units as one.
set -euo pipefail

linking= ir=
args=()
for arg in "$@"; do
    case $arg in
        --target=*-apple-macosx*) arg=--target=$OPENNOW_MACOS_TARGET ;;
        -o) linking=${linking:-yes} ;;
        -c | -E | -S | -fsyntax-only) linking=no ;;
        *.ll) ir=yes ;;
    esac
    args+=("$arg")
done

lto=()
case $OPENNOW_MACOS_TARGET in x86_64-*) lto=(-flto=full) ;; esac
if [ "$linking" = yes ]; then
    # shellcheck disable=SC2086
    exec "$OPENNOW_CLANG" $OPENNOW_LINK_FLAGS "${args[@]}" ${lto[@]+"${lto[@]}"} \
        ${OPENNOW_OS_SYNC_PRIVATE:+-DOPENNOW_OS_SYNC_PRIVATE} -O2 "$(dirname "$0")/os_sync.c" --target="$OPENNOW_MACOS_TARGET"
fi
if [ "$ir" = yes ]; then exec "$OPENNOW_CLANG" ${lto[@]+"${lto[@]}"} "${args[@]}"; fi
exec "$OPENNOW_CLANG" "${args[@]}"
