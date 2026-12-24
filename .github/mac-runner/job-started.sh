#!/bin/bash
# Runs before every job on this Mac. OpenNOW is a public repository, so refuse everything except
# the workflows meant for this machine: TestFlight uploads from main, releases from a tag, and the
# checks of a pull request that a person opened from a branch of this repository. A failing hook alone does not
# stop steps marked always(), so a refused job is ended by killing its worker process.
allowed=no
case "$GITHUB_REPOSITORY|$GITHUB_EVENT_NAME|$GITHUB_REF|$GITHUB_WORKFLOW_REF" in
  "volturine/OpenNOW|push|refs/heads/main|volturine/OpenNOW/.github/workflows/ios-testflight.yml@refs/heads/main" | \
  "volturine/OpenNOW|workflow_dispatch|refs/heads/main|volturine/OpenNOW/.github/workflows/ios-testflight.yml@refs/heads/main")
    allowed=yes ;;
  "volturine/OpenNOW|push|refs/tags/v"*"|volturine/OpenNOW/.github/workflows/qt-release.yml@$GITHUB_REF")
    if [[ "$GITHUB_REF" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then allowed=yes; fi ;;
  "volturine/OpenNOW|pull_request|refs/pull/"*"/merge|volturine/OpenNOW/.github/workflows/qt-ci.yml@$GITHUB_REF")
    # GitHub writes this file, so a pull request cannot change what it says about itself.
    source=$(/usr/bin/jq -r '.pull_request | "\(.head.repo.full_name) \(.user.type)"' "$GITHUB_EVENT_PATH") || source=
    if [[ "$source" == "volturine/OpenNOW User" ]]; then allowed=yes; fi ;;
esac
if [[ "$allowed" == yes ]]; then
  echo "Accepted $GITHUB_WORKFLOW_REF ($GITHUB_EVENT_NAME)."
  exit 0
fi
echo "Refused: this Mac runs only OpenNOW releases, TestFlight uploads from main, and checks of its own pull requests." >&2
sleep 1
pid=$PPID
while [[ "$pid" -gt 1 ]]; do
  if [[ "$(/bin/ps -o comm= -p "$pid")" == *Runner.Worker ]]; then /bin/kill -9 "$pid"; break; fi
  pid=$(/bin/ps -o ppid= -p "$pid" | /usr/bin/tr -d ' ')
done
exit 1
