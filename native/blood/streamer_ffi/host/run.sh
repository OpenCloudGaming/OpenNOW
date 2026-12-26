#!/usr/bin/env bash
# Runs host.c against the Blood library, then against one with deliberate faults. With the path of a Rust library
# as second argument, also checks that both print the same. Usage: run.sh WORK [RUST_LIBRARY]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
blood_root=$(cd "$here/../.." && pwd)
header=$(cd "$blood_root/../opennow-streamer/crates/opennow-streamer-ffi/include" && pwd)
work=$1
rust=${2:-}
mkdir -p "$work"/{good,faulty,rust}
export BLOOD_CPU=${BLOOD_CPU:-generic}

suffix=
case $(uname -s) in
Darwin) library=libopennow_streamer_ffi.dylib compiler=(cc) options=(-L{} -lopennow_streamer_ffi -Wl,-rpath,{} -pthread) ;;
Linux) library=libopennow_streamer_ffi.so compiler=(cc) options=(-L{} -lopennow_streamer_ffi -Wl,-rpath,{} -pthread) ;;
*) suffix=.exe library=opennow_streamer_ffi.dll compiler=(clang -D_CRT_SECURE_NO_WARNINGS) options=({}/opennow_streamer_ffi.lib) ;;
esac

build() {
    cd "$1"
    if [[ $(uname -s) == Darwin ]]; then
        # Blood's own --release build for the oldest arm64 processors stops Apple's linker. This is the build that ships.
        MACOSX_DEPLOYMENT_TARGET=13.0 platform_macos/build.sh streamer_ffi cdylib "$(uname -m)" "$2/$library"
    else
        blood build streamer_ffi --release --emit cdylib -o "$2/$library"
    fi
}
link() { "${compiler[@]}" -std=gnu11 -O2 -Wall -Wextra -Werror -I"$header" "$here/host.c" "${options[@]//\{\}/$1}" -o "$1/host$suffix"; }

(build "$blood_root" "$work/good")
link "$work/good"
"$work/good/host" run >"$work/good/output"
cat "$work/good/output"
if [[ $(uname -s) == Linux ]] && LD_DEBUG=files "$work/good/host" run 2>&1 | grep -q openh264; then
    echo "the library opened OpenH264, which is only for the opennow-streamer program"
    exit 1
fi

if [[ -n $rust ]]; then
    cp "$rust" "$work/rust/$library"
    link "$work/rust"
    echo "--- Rust"
    LD_LIBRARY_PATH=$(dirname "$rust") "$work/rust/host" run >"$work/rust/output"
    diff "$work/rust/output" "$work/good/output" && echo "the Rust and Blood libraries print the same"
fi

rm -rf "$work/source"
cp -r "$blood_root" "$work/source"
python3 "$here/add_faults.py" "$work/source/streamer_ffi/streamer.blood"
(build "$work/source" "$work/faulty")
link "$work/faulty"
echo "--- faults"
rm -f "$work/faulty/log"
"$work/faulty/host" trap "$work/faulty/log"
grep "internal panic" "$work/faulty/log"
