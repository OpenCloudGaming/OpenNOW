#!/bin/bash
# Installs or updates the service that runs GitHub's Mac jobs in virtual Macs; see docs/mac-runner.md.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
home="$HOME/opennow-ci-vm"
name=io.github.volturine.opennow-ci
plist="$HOME/Library/LaunchAgents/$name.plist"

test -x "$home/tools/tart.app/Contents/MacOS/tart"
test -u /usr/local/libexec/opennow-ci/softnet
mkdir -p "$home/service" "$home/logs"
install -m 500 "$here/serve.py" "$here/guest-job.sh" "$home/service/"

cat > "$plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$name</string>
  <key>ProgramArguments</key>
  <array><string>/usr/bin/python3</string><string>$home/service/serve.py</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardOutPath</key><string>$home/logs/service.log</string>
  <key>StandardErrorPath</key><string>$home/logs/service.log</string>
</dict>
</plist>
PLIST
plutil -lint "$plist"
launchctl bootout "gui/$(id -u)/$name" 2> /dev/null || true
launchctl bootstrap "gui/$(id -u)" "$plist"
