#!/bin/bash
# Runs the programs beside it and writes what they answer to got/. macos_13.py runs it twice: on the Mac that
# starts the virtual machine, with the address of its test server as argument, and on macOS 13 without one.
cd "$(dirname "$0")" || exit 1
mkdir got 2>/dev/null || exit 0
url=${1:-$(cat in/url)}
# Runs a program that reads INPUT and writes OUTPUT, for a minute at most.
limited() {
    local input=$1 output=$2 seconds=0
    shift 2
    "$@" < "$input" > "$output" &
    while [ $((seconds += 1)) -le 60 ] && kill -0 $! 2> /dev/null; do sleep 1; done
    kill -9 $! 2> /dev/null
    wait $!
    echo "${1##*/}: exit $?"
}
export TMPDIR=$PWD/tmp HOME=$PWD/tmp/home
mkdir -p "$HOME"
{
    sw_vers
    for calls in system private; do
        for program in os_sync reach host; do echo "$program-$calls: $("./programs/$program-$calls" 2>&1), exit $?"; done
    done
    for name in hid protocol platform; do
        "./packages/$name" < "in/$name" > "got/$name" 2> /dev/null
        echo "$name: exit $?"
    done
    ./packages/base "$url" > got/base 2>&1
    echo "base: exit $?"
    # The core works on requests side by side, so each one waits here for the answer to the one before.
    number=0
    while read -r line; do
        echo "$line"
        number=$((number + 1)) tries=0
        until grep -q "\"id\":\"$number\"" got/core || [ $((tries += 1)) -gt 60 ]; do sleep 1; done
    done < in/core | ./packages/opennow-core > got/core 2>&1
    echo "opennow-core: exit $?"
    limited in/streamer got/streamer ./packages/opennow-streamer
    limited /dev/null got/streamer-host ./packages/streamer-host run
    if [ -z "$1" ]; then
        ./programs/awdl_helper-awdl0-system & helper=$!
        sleep 3
        kill -TERM $helper
        wait $helper
        echo "awdl helper, stopped after three seconds: exit $?"
    fi
    ./packages/opennow-update-helper > got/update-helper 2>&1
    echo "update helper without a plan: exit $?"
} > got/log 2>&1
rm -rf tmp
if [ -z "$1" ]; then
    # bash has read this whole block, so it can go on once the disk that holds the script is gone.
    cd /
    sync
    umount -f /Volumes/TEST
    shutdown -h now || halt
fi
