#!/usr/bin/env bash
# Runs one session in the window of the Rust and of the Blood `opennow-streamer`, and shows where they differ.
# Needs an X server of SCREEN_SIZE (1280x720) on DISPLAY with nothing on it, FFmpeg's programs and Python's cryptography.
# BACKEND names the decoder. Both programs decode with OpenH264 unless their FFmpeg has every codec: Rust's own has no AV1
# decoder, so to compare `software` through Vulkan, build it with `ffmpeg-sys-next/build-lib-dav1d` as well.
# Rust decodes with `vulkan` and `cuda` only when built with `--features linux-ffmpeg-bundled`; else it uses OpenH264.
# PEER is nvst-peer-probe from Qt's build. Usage: window_session.sh WORK RUST_PROGRAM BLOOD_PROGRAM PEER
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$1 rust=$2 blood=$3 peer=$4
export SCREEN_SIZE=${SCREEN_SIZE:-1280x720} SDL_VIDEODRIVER=x11 OPENNOW_NATIVE_EXTERNAL_RENDERER=1 OPENNOW_NATIVE_INPUT_OWNER=native OPENNOW_NATIVE_VIDEO_BACKEND=${BACKEND:-software}
export SDL_AUDIODRIVER=${SDL_AUDIODRIVER:-dummy}
mkdir -p "$work"
rm -f "$work"/{rust,blood}.{json,rgb} "$work/diff"
if [[ ! -f $work/seat.pem ]]; then
    new_key=(-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes)
    openssl req -x509 "${new_key[@]}" -days 30 -subj "/CN=Stand-in seat authority" -keyout "$work/authority.key" -out "$work/authority.pem" 2>/dev/null
    openssl req "${new_key[@]}" -subj "/CN=127.0.0.1" -keyout "$work/seat.key" -out "$work/seat.csr" 2>/dev/null
    openssl x509 -req -in "$work/seat.csr" -CA "$work/authority.pem" -CAkey "$work/authority.key" -days 30 -extfile <(echo "subjectAltName=IP:127.0.0.1") -out "$work/seat.pem" 2>/dev/null
fi
system=/etc/ssl/certs/ca-certificates.crt
cat "$system" "$work/authority.pem" >"$work/roots.crt"
for side in rust blood; do
    export OPENNOW_STREAMER_LOG_FILE=$work/$side.native
    rm -f "$OPENNOW_STREAMER_LOG_FILE"
    unshare -rm bash -c 'mount --bind "$1" "$2" && shift 2 && exec python3 "$@"' _ "$work/roots.crt" "$system" \
        "$here/window_session.py" "${!side}" "$peer" "$work/seat.pem" "$work/seat.key" window "$work/$side.rgb" >"$work/$side.json" 2>"$work/$side.log" || echo "$side failed, see $work/$side.log"
done
for side in rust blood; do
    # What the window logged.
    grep -E "External |GFN |surface-update|Linux presentation" "$work/$side.log" >>"$work/$side.json" || true
    # Another thread's line, which may land anywhere among them.
    grep "Dedicated " "$work/$side.log" >>"$work/$side.json" || true
done
if [[ -s $work/rust.json ]] && diff "$work/rust.json" "$work/blood.json" >"$work/diff"; then
    echo "session: same"
else
    echo "session: DIFFERENT, see $work/diff"
fi
python3 - "$work/rust.rgb" "$work/blood.rgb" <<'PY'
import sys
one, two = (open(p, "rb").read() for p in sys.argv[1:3])
apart = [abs(a - b) for a, b in zip(one, two)]
print(f"screens: {len(one)} and {len(two)} bytes, {sum(apart) / len(apart):.2f} levels apart on average, {max(apart)} at most")
PY
