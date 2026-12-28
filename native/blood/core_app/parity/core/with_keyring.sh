#!/bin/bash
# Runs a command with a private session bus, home folder and unlocked GNOME keyring, so that nothing of the person's own
# is touched. Without a display, so that a locked keyring refuses at once instead of asking the person.
# Usage: with_keyring.sh COMMAND [ARGUMENT...]
# Needs dbus-x11, gnome-keyring and libsecret-tools.
set -euo pipefail
# rustup and Cargo stay where they are.
export RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup} CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
HOME=$(mktemp -d)
XDG_RUNTIME_DIR=$(mktemp -d)
chmod 700 "$XDG_RUNTIME_DIR"
export HOME XDG_RUNTIME_DIR
unset DBUS_SESSION_BUS_ADDRESS DISPLAY WAYLAND_DISPLAY
exec dbus-run-session -- bash -c '
    for try in 1 2 3 4 5; do
        echo -n test | gnome-keyring-daemon --replace --unlock --components=secrets >/dev/null 2>&1 || true
        sleep 1
        echo -n x | timeout 3 secret-tool store --label=probe probe p 2>/dev/null || true
        if [ "$(timeout 3 secret-tool lookup probe p 2>/dev/null)" = x ]; then exec "$@"; fi
    done
    echo "the keyring did not unlock" >&2
    exit 9' with_keyring "$@"
