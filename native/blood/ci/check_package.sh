#!/usr/bin/env bash
# Unpacks a finished package and runs what is in it: the streamer program, and on macOS and Windows the application.
# Usage: check_package.sh WORK PACKAGE [hardware-only]
# A hardware-only streamer must refuse to start here, because no CI machine has a hardware decoder.
set -euo pipefail
rm -rf "$1"
mkdir -p "$1"
exe=''
application=()
case $2 in
*.deb) dpkg-deb -x "$2" "$1" ;;
*Darwin*.zip)
    ditto -x -k "$2" "$1"
    bundle=$(find "$1" -name OpenNOW.app -maxdepth 2)
    codesign --verify --deep --strict --verbose=2 "$bundle"
    for file in "$bundle"/Contents/MacOS/* "$bundle"/Contents/Helpers/*; do codesign --verify --strict "$file"; done
    application=("$bundle/Contents/MacOS/OpenNOW")
    ;;
*)
    python -m zipfile -e "$2" "$1"
    exe=.exe
    application=("$(find "$1" -name OpenNOW.exe)")
    ;;
esac
streamer=$(find "$1" -name "opennow-streamer$exe" -type f)
code=0
printf '%s\n' '{"id":"h","type":"hello","protocolVersion":8}' '{"id":"s","type":"shutdown"}' >"$1/commands"
env -u LD_LIBRARY_PATH -u DYLD_LIBRARY_PATH "$streamer" <"$1/commands" >"$1/answers" 2>"$1/errors" || code=$?
cat "$1/errors"
if [ "${3:-}" = hardware-only ]; then
    [ $code = 1 ]
    [ ! -s "$1/answers" ]
    grep -q '^Error: hardware-only build forbids software video decoding and composition: no Linux decoder is available' "$1/errors"
    echo "ok: opennow-streamer refuses to start without a hardware decoder"
    exit
fi
[ $code = 0 ]
grep -q '"type":"ready"' "$1/answers"
grep -qF '{"id":"s","type":"ok"}' "$1/answers"
echo "ok: opennow-streamer"
if [ ${#application[@]} != 0 ]; then
    env -u QT_PLUGIN_PATH -u QML2_IMPORT_PATH -u QML_IMPORT_PATH -u DYLD_LIBRARY_PATH -u DYLD_FRAMEWORK_PATH \
        "${application[0]}" --smoke-test --allow-multiple-instances --desktop --route home --reduced-motion
    echo "ok: OpenNOW"
fi
