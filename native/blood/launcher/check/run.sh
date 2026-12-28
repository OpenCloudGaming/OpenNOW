#!/usr/bin/env bash
# Checks the opennow-streamer program as the core sees it: its answers, its errors without the right library, and
# that a crash on any of its threads ends it with an error. LIBRARIES holds what build.py made.
# Usage: run.sh WORK LIBRARIES
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
blood_root=$(cd "$here/../.." && pwd)
mkdir -p "$1"
work=$(cd "$1" && pwd)
libraries=$(cd "$2" && pwd)
case $(uname -s) in
Darwin) exe='' library=libopennow_streamer_ffi.dylib other=libopennow-opus.dylib ;;
Linux) exe='' library=libopennow_streamer_ffi.so other=libopennow-opus.so ;;
*) exe=.exe library=opennow_streamer_ffi.dll other=opennow-opus.dll ;;
esac
hello='{"id":"h","type":"hello","protocolVersion":8}'

fail() { echo "FAILED: $*"; cat "$work/output" "$work/errors"; exit 1; }
# expect NAME CODE TEXT PROGRAM: what comes in goes to the program, which must end with CODE and print TEXT.
expect() {
    local code=0
    "$4" >"$work/output" 2>"$work/errors" || code=$?
    [[ $code == "$2" ]] || fail "$1 ended with $code, not $2"
    cat "$work/output" "$work/errors" | grep -qF -- "$3" || fail "$1 did not print $3"
    echo "ok: $1"
}

used=$(cd "$blood_root/streamer_ffi" && grep -l StreamWindowCalls *.blood)
[[ $used == program.blood ]] || { echo "FAILED: the window is within reach of $used"; exit 1; }

program=$libraries/opennow-streamer$exe
printf '%s\n' "$hello" '{"id":"s","type":"shutdown"}' | expect "hello and shutdown" 0 '{"id":"s","type":"ok"}' "$program"
printf '%s\n' "$hello" | expect "end of input" 0 '"id":"h"' "$program"
echo nonsense | expect "a command that is none" 0 invalid-command "$program"
if grep -q $'\r' "$work/output"; then fail "the output has carriage returns"; fi

rm -rf "$work/alone"
mkdir "$work/alone"
cp "$program" "$work/alone/"
expect "no library" 1 "could not be loaded" "$work/alone/opennow-streamer$exe" </dev/null
cp "$libraries/$other" "$work/alone/$library"
expect "a library without the program" 1 "from another version" "$work/alone/opennow-streamer$exe" </dev/null

# A launcher of another version, and the program with faults in it.
rm -rf "$work/faulty" "$work/source"
cp -R "$libraries" "$work/faulty"
sed 's/#define PROGRAM_INTERFACE .*/#define PROGRAM_INTERFACE 0/' "$here/../launcher.c" >"$work/other.c"
case $(uname -s) in
Linux) cc "$work/other.c" -o "$work/faulty/other" -ldl ;;
*) clang -D_CRT_SECURE_NO_WARNINGS "$work/other.c" -o "$work/faulty/other$exe" ;;
esac
expect "a launcher from another version" 1 "from another version" "$work/faulty/other$exe" </dev/null

cp -R "$blood_root" "$work/source"
"${PYTHON:-python3}" "$here/add_faults.py" "$work/source"
(
    cd "$work/source"
    if [[ $(uname -s) == Darwin ]]; then
        MACOSX_DEPLOYMENT_TARGET=13.0 platform_macos/build.sh streamer_ffi cdylib "$(uname -m)" "$work/faulty/$library"
    else
        BLOOD_CPU=${BLOOD_CPU:-generic} blood build streamer_ffi --emit cdylib --lto off -o "$work/faulty/$library"
    fi
)
program=$work/faulty/opennow-streamer$exe
# The input stays open for a while, and the program must not wait for its end.
at_once() {
    local started=$SECONDS
    expect "$@"
    ((SECONDS - started < 5)) || fail "$1 ended the program only after $((SECONDS - started)) seconds"
}
{ echo fault-commands; sleep 10; } | at_once "a crash on the commands' thread" 101 "blood trap" "$program"
sleep 10 | FAULT_MAIN=1 at_once "a crash on the main thread" 101 "blood trap" "$program"
printf '%s\n' "$hello" | FAULT_EVENTS=1 expect "a crash on the events' thread" 101 "blood trap" "$program"
