#!/usr/bin/env bash
set -euo pipefail

# AppStream's desktop software-catalog index is unused by package installs.
exec apt-get -o Acquire::IndexTargets::deb::DEP-11::DefaultEnabled=false update "$@"
