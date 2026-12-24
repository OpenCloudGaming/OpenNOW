#!/bin/bash
# Prepares a new virtual Mac for its one job; serve.py runs it before it starts the GitHub runner.
set -euo pipefail
export PATH=/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin
cache=/Volumes/opennow-cache

sudo chown admin:staff "$cache"
sudo mdutil -i off "$cache" > /dev/null
rm -rf "$cache/work"
mkdir -p "$cache/work" "$cache/toolcache"

export CARGO_HOME="$cache/cargo" RUSTUP_HOME="$cache/rustup"
if [[ ! -x "$CARGO_HOME/bin/rustup" ]]; then
  curl -fsSL https://sh.rustup.rs | sh -s -- -y --no-modify-path --default-toolchain none
fi

cat > ~/actions-runner/.env <<ENV
LANG=en_US.UTF-8
RUNNER_TOOL_CACHE=$cache/toolcache
AGENT_TOOLSDIRECTORY=$cache/toolcache
CARGO_HOME=$CARGO_HOME
RUSTUP_HOME=$RUSTUP_HOME
HOMEBREW_NO_AUTO_UPDATE=1
ENV
printf '%s' "$CARGO_HOME/bin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin" \
  > ~/actions-runner/.path
