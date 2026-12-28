#!/usr/bin/env bash
# Runs what build_programs.sh built. Usage: run_programs.sh DIR
set -uo pipefail

sw_vers
sysctl -n machdep.cpu.brand_string
cd "$1"
chmod +x ./*
failed=0
for program in os_sync reach host; do
    for calls in system private; do
        "./$program-$calls" || { echo "$program-$calls: exit $?"; failed=1; }
    done
done
exit $failed
