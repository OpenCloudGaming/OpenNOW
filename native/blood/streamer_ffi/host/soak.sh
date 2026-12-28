#!/usr/bin/env bash
# Runs soak.py: 60 sessions and 200,000 frames in one process, with a watch on what they leave behind. On Windows and
# macOS this adds a certificate authority to the ones the machine trusts, so there it is for CI machines.
# Usage: soak.sh WORK FAULTY_LIBRARY, where run.sh built the library and the libraries it opens can be found.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$1 library=$2
mkdir -p "$work"
work=$(cd "$work" && pwd)
source "$here/certificates.sh"

case $(uname -s) in
Darwin | Linux) suffix= python=python3 ;;
*)
    suffix=.exe python=python here=$(cygpath -m "$here")
    # Git for Windows has a `link` of its own, which Cargo would find first.
    export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=$(cygpath -w "$VCToolsInstallDir/bin/Hostx64/x64/link.exe")
    ;;
esac
CARGO_TARGET_DIR=$work/peer cargo build --quiet --release --manifest-path "$here/../../../opennow-streamer/Cargo.toml" \
    -p opennow-streamer-transport --features sony-peer-probe --bin nvst-peer-probe

cd "$work"
make_certificates 2>/dev/null
# For video.py, without touching the system's Python.
"$python" -m venv environment
[[ -z $suffix ]] && python=$work/environment/bin/python || python=$work/environment/Scripts/python.exe
"$python" -m pip install --quiet --disable-pip-version-check cryptography

export SDL_AUDIODRIVER=dummy
soak=("$python" "$here/soak.py" "$library" "peer/release/nvst-peer-probe$suffix" seat.pem seat.key soak)
case $(uname -s) in
Linux)
    # A sound device that plays nothing, and the seat's authority trusted by this process alone.
    printf 'pcm.!default { type null }\nctl.!default { type null }\n' >silent.conf
    export ALSA_CONFIG_PATH=$work/silent.conf
    system=/etc/ssl/certs/ca-certificates.crt
    cat "$system" authority.pem >roots.crt
    sudo -E env LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}" unshare -m bash -c 'mount --bind roots.crt "$1" && shift && exec "$@"' _ "$system" "${soak[@]}"
    ;;
Darwin)
    sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain authority.pem
    "${soak[@]}"
    ;;
*)
    certutil -addstore -f Root authority.pem >/dev/null
    netsh advfirewall set allprofiles settings inboundusernotification disable >/dev/null
    "${soak[@]}"
    ;;
esac
