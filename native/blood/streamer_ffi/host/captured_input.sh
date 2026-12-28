#!/usr/bin/env bash
# Clicks and types into sessions of the Rust and of the Blood library on Windows, and checks what the server receives.
# Each library lies beside the libraries it loads. Adds a certificate authority to the ones this machine trusts and
# turns off the firewall's questions, so it is for CI machines. Needs Visual Studio's environment.
# Usage: captured_input.sh WORK BLOOD_LIBRARY RUST_LIBRARY
set -euo pipefail
# Git for Windows turns /c/... into C:/... only while it may touch arguments, which it must not do to a subject.
here=$(cygpath -m "$(cd "$(dirname "$0")" && pwd)")
work=$1 blood=$2 rust=$3
mkdir -p "$work"
cd "$work"

# Git for Windows has a `link` of its own, which Cargo would find first.
linker=$(cygpath -w "$VCToolsInstallDir/bin/Host$VSCMD_ARG_HOST_ARCH/$VSCMD_ARG_TGT_ARCH/link.exe")
CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=$linker CARGO_TARGET_AARCH64_PC_WINDOWS_MSVC_LINKER=$linker \
    cargo build --quiet --release --manifest-path "$here/../../../opennow-streamer/Cargo.toml" --target-dir "$work/peer" \
    -p opennow-streamer-transport --features sony-peer-probe --bin nvst-peer-probe

python -m pip install --quiet cryptography

export MSYS_NO_PATHCONV=1
source "$here/certificates.sh"
make_certificates
certutil -addstore -f Root authority.pem

# GitHub's ARM64 machines start with Windows' first-run questions over the whole screen, which keep the focus.
taskkill /f /im WWAHost.exe && sleep 5 || true
# The firewall would ask about each program that takes network traffic, over the whole screen too.
netsh advfirewall set allprofiles settings inboundusernotification disable

# CI machines have no sound device.
export SDL_AUDIODRIVER=dummy
failed=0
for library in "$rust" "$blood"; do
    echo "== $library"
    # 3 says that another program's window took the focus, which happens on a new machine.
    for _ in 1 2 3; do
        status=0
        python "$here/captured_input.py" "$library" peer/release/nvst-peer-probe.exe seat.pem seat.key plays || status=$?
        [ "$status" = 3 ] || break
    done
    [ "$status" = 0 ] || failed=1
done
exit $failed
