# Qt 6.11.3 SDK qualification

This is a **qualification recipe**, not a production SDK switch. It stages the
same source inputs used for the Linux x86_64 SDK and OpenNOW smoke proof. It
does not build a package, change the application’s Qt pin, or authorize release.
Keep macOS 13 support on both Intel and Apple Silicon.

## Stage the reviewed inputs

Use Python 3.12+, Git, and a cache outside the repository. Download the
[Qt 6.11.3 source archive](https://download.qt.io/official_releases/qt/6.11/6.11.3/single/qt-everywhere-src-6.11.3.tar.xz)
and these files from the [official 6.11 patch directory](https://download.qt.io/official_releases/qt/6.11/):

- `CVE-2026-116337-qtbase-6.11-0001.diff`
- `CVE-2026-116337-qtbase-6.11-0002.diff`
- `CVE-2026-131915-qtbase-6.11.zip`
- `CVE-2026-123706-qtdeclarative-6.11.diff`

```sh
python3 opennow-qt/packaging/qt-sdk/stage_source.py \
  --cache "$HOME/qt-sdk-cache" --destination "$HOME/qt-sdk-staged"
```

The script checks SHA-256 before extraction or application, applies the
numbered QtBase patches in order, and removes incomplete staging on error.
Use a destination that does not exist yet.

The Qt 6.11 attachment for CVE-2026-118968 contains unresolved conflict markers.
Do not add it to this profile. The separately pinned downstream patch ports the
bounded WAV reader from
[Qt Multimedia 6.12.1](https://download.qt.io/official_releases/qt/6.12/6.12.1/submodules/qtmultimedia-everywhere-src-6.12.1.tar.xz)
(SHA-256 `5a125bc2bede8c6512296e0f3204a9922741fd144fcae7d4a66b3c007bb125e3`)
to the existing 6.11.3 sample-cache path. It is maintained by OpenNOW, not
approved by Qt. The imported `qdrawavaudiodecoder_p.h` helper is
Copyright (C) 2026 The Qt Company Ltd., under
`LicenseRef-Qt-Commercial OR LGPL-3.0-only OR GPL-2.0-only OR GPL-3.0-only`.
The recipient file retains its existing Qt copyright and license notice.
A future distribution must include the corresponding Qt source, patches,
and license notices.

## Run the native qualification lanes

These opt-in workflows do not sign or publish and do not change the
production Qt SDK:

- [macOS Intel and Apple Silicon](qt-sdk-macos-qualification.md)
- [Windows x64 and ARM64 cross-build](qt-sdk-windows-qualification.md)
- [Native Linux ARM64](qt-sdk-linux-qualification.md)

Before the workflows are on `main`, add the `Testing` label to run all lanes,
or use `Linux`, `macOS`, or `Windows` to run only that platform, on a reviewed
same-repository PR that changes their inputs. Jobs use the PR merge ref;
record its source tree with the results. Pushes do not retrigger these
builds: remove and reapply the relevant label to test a changed head. A new
run cancels its older job for the same PR and target. Once the
workflows are on `main`, they can also be dispatched manually on the intended
branch or tag. No result from a different tree qualifies the release source.

PR retries reuse only exact, verified installed SDKs for that PR. Cache misses
build from the pinned sources and save the verified SDK before app and package
checks run. Each attempt still builds and tests OpenNOW on that attempt's
source. Manual dispatch and production do not consume these PR caches.

## Qualification gates

The Linux x86_64 proof used Ubuntu 24.04, GCC, SDL 3.2.30 and a shared
FFmpeg 7.1.6 prefix (Qt Multimedia's dependency). With `SRC` set to the
path printed by `stage_source.py`, build out of tree:

```sh
mkdir "$HOME/qt-sdk-build"
cd "$HOME/qt-sdk-build"
PKG_CONFIG_PATH="$FFMPEG/lib/pkgconfig" "$SRC/configure" \
  -prefix "$QT_PREFIX" -opensource -confirm-license -release -shared \
  -nomake examples -nomake tests \
  -submodules qtbase,qtshadertools,qtsvg,qtimageformats,qtdeclarative,qtmultimedia,qtwayland \
  -skip qtlanguageserver -skip qtquick3d -skip qtquicktimeline \
  -xcb -feature-vulkan -feature-brotli \
  -feature-ffmpeg -no-feature-gstreamer -ffmpeg-dir "$FFMPEG" -ffmpeg-deploy
cmake --build . --parallel 4
cmake --install .
```

Configure OpenNOW in a fresh build directory with `Qt6_DIR` pointing to
`$QT_PREFIX/lib/cmake/Qt6` and `SDL3_DIR` pointing to the verified SDL3
prefix. Check that the app, QML tools, and deployed plugins all resolve
against the chosen SDK, not a preinstalled Qt.

- Build a shared, relocatable SDK with matching tools, modules, plugins and
  private headers on each target. The Linux proof used Qt Multimedia FFmpeg
  7.1.6; OpenNOW’s separate native streamer used FFmpeg 9.0.3. Verify both
  dependency closures in the actual packages.
- Verify native Windows and macOS packages, Linux ARM64, and the oldest
  supported OS/library versions. macOS runner builds alone do not prove the
  runtime floor: inspect every bundled binary and boot the packages on actual
  macOS 13 systems on both architectures. Verify the separate Flatpak runtime.
- Verify the exact signed packages on the
  [live hardware matrix](qt-acceptance.md) and complete the staged rollout.
  A Linux offscreen test does not establish hardware playback or release
  readiness. Recheck Qt advisories before the candidate build.
