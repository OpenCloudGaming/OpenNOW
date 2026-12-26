#!/usr/bin/env bash
# Plays a session from a stand-in seat in the window of `opennow-streamer`, as packages ship it: the C launcher beside
# the streamer library. Prints what the player and the seat saw, and fails unless the session went as it should.
# Usage: play_window.sh WORK PACKAGES, where build_packages.sh filled PACKAGES. For a hosted Mac that is thrown away:
# it makes the whole Mac trust the seat's authority, which cannot be taken back without a password, and blackens the desktop.
set -euo pipefail

work=$(mkdir -p "$1" && cd "$1" && pwd)
packages=$(cd "$2" && pwd)
cd "$(dirname "$0")/../.."
chmod +x "$packages/opennow-streamer"
cargo build --quiet --release --manifest-path ../opennow-streamer/Cargo.toml --target-dir "$work/cargo" -p opennow-streamer-transport --features sony-peer-probe --bin nvst-peer-probe

python3 -m venv "$work/python"
"$work/python/bin/pip" install --quiet cryptography imageio-ffmpeg
ln -sf "$("$work/python/bin/python3" -c 'import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())')" "$work/python/bin/ffmpeg"
export PATH=$work/python/bin:$(brew --prefix openssl@3)/bin:$PATH

new_key=(-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes)
openssl req -x509 "${new_key[@]}" -days 2 -subj "/CN=Stand-in seat authority" -keyout "$work/authority.key" -out "$work/authority.pem" 2>/dev/null
openssl req "${new_key[@]}" -subj "/CN=127.0.0.1" -keyout "$work/seat.key" -out "$work/seat.csr" 2>/dev/null
openssl x509 -req -in "$work/seat.csr" -CA "$work/authority.pem" -CAkey "$work/authority.key" -days 2 -extfile <(echo "subjectAltName=IP:127.0.0.1") -out "$work/seat.pem" 2>/dev/null
rm "$work/authority.key"
sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain "$work/authority.pem"

ffmpeg -v error -y -f lavfi -i color=black:s=64x64 -frames:v 1 "$work/black.png"
osascript -l JavaScript - "$work/black.png" <<'JS'
ObjC.import("AppKit")
function run([picture]) {
    for (const screen of $.NSScreen.screens.js) $.NSWorkspace.sharedWorkspace.setDesktopImageURLForScreenOptionsError($.NSURL.fileURLWithPath(picture), screen, $(), null)
}
JS
# A program of an earlier step may have left macOS asking whether it may use the local network, in the middle of the screen.
screencapture -x "$work/before.png"
killall UserNotificationCenter 2>/dev/null || true
sleep 2

export SCREEN_SIZE=$(python3 streamer/parity/mac_desktop.py) OPENNOW_NATIVE_EXTERNAL_RENDERER=1 OPENNOW_NATIVE_INPUT_OWNER=native OPENNOW_STREAMER_LOG_FILE=$work/native.log
failed=0
python3 streamer/parity/window_session.py "$packages/opennow-streamer" "$work/cargo/release/nvst-peer-probe" "$work/seat.pem" "$work/seat.key" window "$work/screen" \
    >"$work/seen.json" 2>"$work/errors.log" || failed=1
for picture in screen screen.unclear; do
    if [ -f "$work/$picture" ]; then ffmpeg -v error -y -f rawvideo -pix_fmt rgb24 -video_size "$SCREEN_SIZE" -i "$work/$picture" "$work/$picture.png"; fi
done
if [ $failed = 1 ]; then cat "$work/errors.log"; exit 1; fi
python3 platform_macos/ci/check_window.py "$work/seen.json" "$work/errors.log"
