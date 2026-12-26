#!/bin/bash
# Runs a command with a private session bus, home folder and open KWallet that serves the Secret Service, so that
# nothing of the person's own is touched. Usage: with_kwallet.sh COMMAND [ARGUMENT...]
# Needs dbus-x11, libkf5wallet-bin and libsecret-tools.
set -euo pipefail
# rustup and Cargo stay where they are.
export RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup} CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
HOME=$(mktemp -d)
XDG_RUNTIME_DIR=$(mktemp -d)
chmod 700 "$XDG_RUNTIME_DIR"
export HOME XDG_RUNTIME_DIR QT_QPA_PLATFORM=offscreen
unset DBUS_SESSION_BUS_ADDRESS
mkdir "$HOME/.config"
printf '[Wallet]\nEnabled=true\nFirst Use=false\nDefault Wallet=kdewallet\nPrompt on Open=false\n[org.freedesktop.secrets]\napiEnabled=true\n' > "$HOME/.config/kwalletrc"
exec dbus-run-session -- bash -c '
    kwalletd5 >"$HOME/kwallet.log" 2>&1 &
    trap "kill $!" EXIT
    gdbus wait --session --timeout 20 org.kde.kwalletd5
    # What the login does: it makes and opens the wallet with a hash of 56 bytes, so that nothing asks for a password.
    hash=$(printf "0x07,%.0s" {1..56})
    for try in {1..20}; do
        gdbus call --session --dest org.kde.kwalletd5 --object-path /modules/kwalletd5 --method org.kde.KWallet.pamOpen kdewallet "[byte ${hash%,}]" 0 >/dev/null 2>&1 || true
        echo -n x | timeout 3 secret-tool store --label=probe probe p 2>/dev/null || true
        if [ "$(timeout 3 secret-tool lookup probe p 2>/dev/null)" = x ]; then "$@"; exit; fi
        sleep 1
    done
    cat "$HOME/kwallet.log" >&2
    echo "KWallet did not open" >&2
    exit 9' with_kwallet "$@"
