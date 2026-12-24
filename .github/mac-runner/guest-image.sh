#!/bin/bash
# Prepares the image that every virtual Mac is copied from. Runs once, inside the virtual Mac, started
# by build-image.sh. Expects Xcode.tar in the shared folder "setup".
set -euo pipefail
export PATH=/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin

HOMEBREW_NO_AUTO_UPDATE=1 brew install --quiet cmake ninja nasm pkg-config python xcodegen

sudo rm -rf /Applications/Xcode.app
sudo tar -x -C /Applications -f "/Volumes/My Shared Files/setup/Xcode.tar"
codesign --verify --strict /Applications/Xcode.app
sudo xcode-select --switch /Applications/Xcode.app
sudo xcodebuild -license accept
sudo xcodebuild -runFirstLaunch
# With both installed, `xcrun --show-sdk-version` asks the command line tools and fails.
sudo rm -rf /Library/Developer/CommandLineTools
xcodebuild -version
xcrun --show-sdk-version

# The virtual Mac cannot reach the Mac it runs on, which would otherwise answer its DNS questions.
sudo networksetup -setdnsservers Ethernet 1.1.1.1 9.9.9.9

# The release checks its signature the way a player's Mac does, so Gatekeeper has to be on and accept
# notarized apps. The base image turns both off, and spctl can only turn on the first.
sudo spctl --global-enable
sudo sqlite3 /var/db/SystemPolicyConfiguration/SystemPolicy \
  "update authority set disabled = 0 where label in ('Notarized Developer ID', 'Unnotarized Developer ID')"
sudo killall syspolicyd

# A new copy of the image looks for updates a few minutes after it starts. Replacing the malware
# scanner's rules then stops every new program from starting for minutes, in the middle of the tests.
sudo xprotect update
for key in AutomaticDownload ConfigDataInstall CriticalUpdateInstall AutomaticallyInstallMacOSUpdates; do
  sudo defaults write /Library/Preferences/com.apple.SoftwareUpdate "$key" -bool false
done
for service in com.apple.softwareupdated com.apple.mobile.softwareupdated \
    com.apple.XProtect.daemon.scan com.apple.XProtect.daemon.scan.startup; do
  sudo launchctl disable "system/$service"
done
sudo mdutil -a -i off

test -x ~/actions-runner/run.sh
sync
