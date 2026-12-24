# Unsigned Windows Qt 6.11.3 qualification

The [Windows SDK qualification workflow](qt-sdk-qualification.md#run-the-native-qualification-lanes)
is independent of the production
Windows jobs. It uses the Blacksmith Windows Server 2025 x64 runner, the Visual Studio 2022
14.44 toolset and Windows SDK 10.0.26100.0. The default job builds patched Qt
and OpenNOW natively for x64, inspects a local CMake installation, and runs two
x64 offscreen QML smoke tests from the build tree. The optional `arm64` input
(or a labeled qualification PR) adds an independent job that builds the same
patched x64 SDK as its host toolchain and cross-compiles the ARM64 Qt SDK and
OpenNOW. It checks the ARM64
deployment from x64 and never runs the ARM64 application, tests, or tools.

Both jobs use the [reviewed Qt source stager](qt-sdk-qualification.md) and
SHA-256-pinned source archives for SDL 3.2.30 and shared FFmpeg 7.1.6. That
FFmpeg build is for Qt Multimedia only; it does not change the native
streamer's Windows decode path. FFmpeg uses pinned NASM on x64 and disables
assembly for MSVC ARM64 cross-compilation, following Qt's Windows provisioning
approach. The qualification SDK uses Windows Schannel and does not pick up a
runner Vulkan SDK. The short, fresh `oq` directory at the root of the runner's
temporary drive is local to each job.

Only same-repository qualification PR runs restore or save SDK caches. The PR
number namespaces separate, immutable x64 and ARM64 entries. Both jobs use the
same x64 key when their observed toolchains match; the ARM64 key also includes
the exact x64 inputs used for its host tools. On a cold run both jobs may build
x64 before either saves that entry. Manual dispatches build from pinned sources,
and production does not consume these caches.

The key hashes the Windows SDK build recipe, source stager and reviewed WAV
patch, which include the Qt and FFmpeg source pins and build options. It also
includes the target, absolute install prefix, and observed MSVC, Windows SDK,
MSYS2, CMake, Ninja, Git, Python and runner details. OpenNOW, SDL, packaging,
and application audit inputs are separate and do not invalidate the Qt SDK.
There are no fallback keys: a miss builds from pinned sources, a non-exact
match fails, and only successful SDK builds are saved. The entry contains only
the installed Qt prefix with its deployed FFmpeg and SHA-256 inventory, not the
sources, build tree, app, or debug symbols for `syncqt`. Before using a restore,
the lane verifies the inventory and fingerprint, then repeats Qt version/path
and PE checks. An invalid exact hit fails rather than falling back.

OpenNOW's configure checks exact Qt/SDL versions, Qt package directories,
and paths for imported libraries, private headers and host tools. The ARM64
job queries the target SDK using its generated `qtpaths` batch wrapper, which
invokes x64 `qtpaths` with the ARM64 SDK's configuration. Both jobs exercise
the existing deployment logic and check for the app and Rust binaries, Qt
plugins and QML imports, matching SDL and Qt Multimedia FFmpeg binaries,
and either a target-specific Visual C++ redistributable installer or an
app-local CRT. The deployment check matches installer bytes against the
selected Visual Studio installation and checks PE machine types for the
app and its libraries. It does not run the redistributable installer.

The workflow emits logs and a qualification summary, not a downloadable package
or artifact. There is no signing, installer creation, publication, or production
SDK change. This does not establish ARM64 runtime readiness, an older Windows
runtime floor, hardware decode or playback, live gameplay, or release readiness.

Linux-side contract checks:

```sh
actionlint .github/workflows/qt-sdk-windows-qualification.yml
python3 -m unittest discover -s opennow-qt/tests -p 'test_qt_sdk*.py'
```
