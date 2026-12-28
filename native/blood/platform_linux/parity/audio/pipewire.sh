#!/bin/bash
# Runs a command beside an isolated PipeWire server whose only output is the silent sink
# opennow_test_output. Nothing it does reaches the machine's own sound server or devices.
#
# usage: pipewire.sh COMMAND [ARGUMENT..]
#   pipewire.sh blood test platform_linux -k "real pw-cat"
#   pipewire.sh blood test platform_linux -k "PipeWire output is linked"
#
# Run those one at a time: pw-dump prints two lists when a client comes or goes meanwhile, and the
# backend refuses that, as the Rust one does.
set -eu
if [ "${1:-}" != --inside ]; then
    runtime=$(mktemp -d)
    trap 'rm -rf "$runtime"' EXIT
    env -u PIPEWIRE_REMOTE -u PIPEWIRE_RUNTIME_DIR XDG_RUNTIME_DIR="$runtime" XDG_STATE_HOME="$runtime/state" \
        XDG_CONFIG_HOME="$runtime/config" dbus-run-session -- "$(realpath "$0")" --inside "$@"
    exit
fi
shift
trap 'kill $(jobs -p) 2>/dev/null; wait' EXIT
# Without this WirePlumber would add the machine's own outputs.
mkdir -p "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d"
echo 'wireplumber.profiles = { main = { hardware.audio = disabled, hardware.bluetooth = disabled, hardware.video-capture = disabled } }' \
    > "$XDG_CONFIG_HOME/wireplumber/wireplumber.conf.d/no-hardware.conf"
pipewire 2>"$XDG_RUNTIME_DIR/pipewire.log" &
until pw-cli info 0 >/dev/null 2>&1; do sleep 0.05; done
wireplumber 2>"$XDG_RUNTIME_DIR/wireplumber.log" &
pw-cli create-node adapter '{ factory.name = support.null-audio-sink, node.name = opennow_test_output, node.description = "OpenNOW test output", media.class = Audio/Sink, object.linger = true, audio.position = [ FL FR ] }' >/dev/null
until [ "$(pw-link -i 2>/dev/null | grep -c '^opennow_test_output:playback_')" = 2 ]; do sleep 0.05; done
# Blood would otherwise repeat the result it saved without a server.
OPENNOW_TEST_PIPEWIRE=1 BLOOD_NO_VERDICT_CACHE=1 "$@"
