# Native Linux ARM64 Qt 6.11.3 qualification

`.github/workflows/qt-sdk-linux-qualification.yml` is a standalone, opt-in
[qualification workflow](qt-sdk-qualification.md#run-the-native-qualification-lanes).
It builds the selected checkout natively on `blacksmith-8vcpu-ubuntu-2404-arm`,
the Linux ARM64 release runner, and requires Ubuntu 24.04 (Noble), AArch64,
and glibc 2.39. It does not use the prebuilt release SDK or a cross-build.
To run the same checks locally on a native Noble ARM64 machine, install the
dependencies listed in the workflow and its Linux dependencies action, use a
fresh checkout, and run:

```sh
work="$(mktemp -d)"
bash .github/scripts/qualify-linux-arm64-qt-sdk.sh "$work"
```

The lane [stages the reviewed Qt sources](qt-sdk-qualification.md) and checks
the hashes of SDL 3.2.30 and both FFmpeg archives. Qt deploys its shared
FFmpeg 7.1.6 into the SDK and checks that the deployed libraries match the
source-built originals before removing the temporary FFmpeg prefix. The
Rust streamer builds separately from the pinned FFmpeg 9.0.3 archive with
the repo's ARM64 patchset.

### Retrying qualification

Only this workflow caches the installed Qt and SDL prefixes and their
file manifest. The exact key covers the SDK build recipe, source and patch
pins, native OS/architecture/glibc and installed package versions, the
compiler and build tools, and the install path. It excludes the OpenNOW
checkout SHA and application inputs. SDK builds use the native GCC from
`/usr/bin` and the runner's system tools in `/usr/local/bin:/usr/bin:/bin`
with an isolated home; the application uses the separately selected
native Rust toolchain.

A cache miss builds the pinned sources. An exact hit must match every
recorded file hash, executable mode and symlink target; no stale or system
SDK is substituted. Both paths check SDK package metadata, QML modules,
platform plugins, AArch64 ELF dependencies, and the glibc floor before
the cache is saved. An invalid cache fails the job rather than silently
rebuilding; remove that specific Actions cache entry before retrying.
Saving before OpenNOW configure/build/smoke means a failed application
audit does not discard the verified SDK. The key is scoped to the current
ref, so labeling or rerunning the same PR can reuse its merge-ref cache
when the SDK identity is unchanged. Manual dispatch builds from source,
and production workflows do not read the cache.

The cold build retains the proven four-job limit on the 8-vCPU runner;
no peak-memory measurements justify raising Qt's compiler concurrency.
The pre-cache run `48464165442` spent about 50 minutes compiling Qt and
58 minutes in the combined step before reaching the OpenNOW configure
audit. The new workflow reports each SDK phase, SDK verification, and
OpenNOW build/audit timings, plus installed SDK/build-tree sizes and free
disk. The cache step reports the compressed size; SDK source, build
trees, and the application are not archived.

OpenNOW still builds from scratch on every run. It checks that CMake
selected Qt and SDL from the verified SDK, hides the application build
tree, and runs the installed app offscreen. The installed audit checks
the native core and streamer handshakes, the SDK and app ELF closure,
glibc symbols, XCB and Wayland platform plugins, and Qt Multimedia's
shared FFmpeg dependency paths.

This is **unsigned installed-app smoke**, not DEB, AppImage, or Flatpak
qualification. It does not publish artifacts or exercise a real Wayland
compositor, hardware decode, live gameplay, or final signed packages.
