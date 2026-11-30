#!/usr/bin/env bash
set -euo pipefail

# Package installs do not use AppStream or command-not-found indexes.
exec apt-get \
  -o Acquire::IndexTargets::deb::DEP-11::DefaultEnabled=false \
  -o Acquire::IndexTargets::deb::CNF::DefaultEnabled=false \
  update "$@"
