#!/usr/bin/env bash
# Builds what run_programs.sh runs, for one architecture. Usage: build_programs.sh arm64|x86_64 OUTPUT_DIR
# Each program comes twice: `system` as it ships, and `private` as it behaves below macOS 14.4.
set -euo pipefail

arch=$1
out=$(mkdir -p "$2" && cd "$2" && pwd)
blood=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export ARCH=$arch MACOSX_DEPLOYMENT_TARGET=13.0

"$blood/platform_macos/opus/build_opus.sh"
mkdir "$work/packages" "$work/probe"
cp -R "$blood/awdl_helper" "$work/packages/"
printf 'Workspace {\n    toolchain: "0.0.23"\n    members: ["awdl_helper"]\n}\n' > "$work/packages/workspace.blood"
cp -R "$work/packages" "$work/stand-in"
# Hosted Macs have no awdl0, so the comparison there also uses a stand-in interface.
sed -i '' 's/"awdl0"/"feth7"/' "$work/stand-in/awdl_helper/system.blood"
cp "$blood"/platform_macos/ci/probe/* "$work/probe"

build() { (cd "$1" && shift && "$blood/platform_macos/build.sh" "$@"); }
for calls in system private; do
    if [ $calls = private ]; then export OPENNOW_OS_SYNC_PRIVATE=1; fi
    clang -target "$arch-apple-macosx13.0" -Wall -Wextra -Werror ${OPENNOW_OS_SYNC_PRIVATE:+-DOPENNOW_OS_SYNC_PRIVATE} \
        "$blood/platform_macos/ci/os_sync_test.c" -o "$out/os_sync-$calls"
    build "$work/probe" reach.main exe "$arch" "$out/reach-$calls"
    build "$work/probe" reach cdylib "$arch" "$out/libreach-$calls.dylib"
    clang -target "$arch-apple-macosx13.0" "$work/probe/host.c" "$out/libreach-$calls.dylib" -Wl,-rpath,@executable_path -o "$out/host-$calls"
    build "$work/packages" awdl_helper.main exe "$arch" "$out/awdl_helper-awdl0-$calls"
    build "$work/stand-in" awdl_helper.main exe "$arch" "$out/awdl_helper-feth7-$calls"
done
ls -l "$out"
