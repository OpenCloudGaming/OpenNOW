#!/bin/bash
# Builds the image that every virtual Mac is copied from; see docs/mac-runner.md. Takes about 15 minutes.
# serve.py uses the new image from its next job on.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
home="$HOME/opennow-ci-vm"
export TART_HOME="$home/tart"
tart="$home/tools/tart.app/Contents/MacOS/tart"
# Pinned, because releases are signed in copies of it. Look at what changed before you update it:
# https://github.com/cirruslabs/macos-image-templates
base=${1:-ghcr.io/cirruslabs/macos-golden-gate-base@sha256:c0d35e8553bbf76548ee27eaf7399b87520ce9774c21d1872cfac3c41dee79f6}

mkdir -p "$home/setup"
trap 'rm -rf "$home/setup"; "$tart" stop image-new 2> /dev/null || true' EXIT
# Copying the app itself through the shared folder breaks its symbolic links.
COPYFILE_DISABLE=1 tar -C /Applications -cf "$home/setup/Xcode.tar" Xcode.app

"$tart" delete image-new 2> /dev/null || true
"$tart" clone "$base" image-new
"$tart" set image-new --cpu 8 --memory 12288 --disk-size 90
"$tart" run image-new --no-graphics --no-audio --no-clipboard --dir="setup:$home/setup:ro" &
until "$tart" exec image-new true 2> /dev/null; do
  kill -0 $! # Stop waiting when the virtual Mac did not start.
  sleep 2
done
"$tart" exec -i image-new /bin/bash -s < "$here/guest-image.sh"
"$tart" stop image-new --timeout 60
wait $! || true

"$tart" delete image 2> /dev/null || true
"$tart" rename image-new image
