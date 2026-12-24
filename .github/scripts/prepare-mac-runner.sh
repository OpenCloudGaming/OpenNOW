#!/bin/bash
# Puts the Qt SDK and a `python` command on the job's PATH on the self-hosted Mac (docs/mac-runner.md).
# setup-python and install-qt-action need the folders and Python that only GitHub's Macs have.
set -euo pipefail

: "${QT_VERSION:?}" "${RUNNER_TEMP:?}" "${RUNNER_TOOL_CACHE:?}" "${GITHUB_ENV:?}" "${GITHUB_PATH:?}"

venv="$RUNNER_TEMP/python"
python3 -m venv "$venv"

# The tool cache outlives the job. Only a complete, checksum-verified download is moved into it.
sdk="$RUNNER_TOOL_CACHE/opennow-qt/$QT_VERSION-multimedia-shadertools"
if [[ ! -d "$sdk" ]]; then
  "$venv/bin/python" -m pip install --quiet --disable-pip-version-check aqtinstall==3.3.0
  download="$RUNNER_TEMP/qt-download"
  # aqt takes the checksums from download.qt.io whichever mirror serves the files, and stops when one
  # does not match. The mirror download.qt.io picks can be broken, so try fixed ones as well.
  for mirror in https://download.qt.io https://ftp.fau.de/qtproject https://qt.mirror.constant.com none; do
    if [[ "$mirror" == none ]]; then echo "No mirror served a valid Qt $QT_VERSION." >&2; exit 1; fi
    rm -rf "$download"
    if "$venv/bin/python" -m aqt install-qt mac desktop "$QT_VERSION" clang_64 \
        -m qtmultimedia qtshadertools -b "$mirror" -O "$download"; then break; fi
  done
  mkdir -p "$(dirname "$sdk")"
  mv "$download/$QT_VERSION/macos" "$sdk"
fi

# The relocation test hides the SDK, so each job works on its own copy (instant on APFS).
qt="$RUNNER_TEMP/qt"
cp -Rc "$sdk" "$qt"
test -x "$qt/bin/qmake"
# Qt 6.8 tells every app to link the obsolete AGL framework, which the SDK in Xcode 26 and later lacks.
sed -i '' '/target_link_libraries(.*__opengl_agl_fw_path/d' "$qt/lib/cmake/Qt6/FindWrapOpenGL.cmake"
printf '%s\n' "$venv/bin" "$qt/bin" >> "$GITHUB_PATH"
printf '%s\n' "QT_ROOT_DIR=$qt" "Qt6_DIR=$qt" >> "$GITHUB_ENV"
