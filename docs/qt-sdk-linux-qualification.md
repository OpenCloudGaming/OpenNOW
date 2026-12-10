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
the hashes of SDL 3.2.30 and both FFmpeg archives. It builds Qt, SDL and
OpenNOW in fresh directories with up to four build jobs. Qt deploys its
shared FFmpeg 7.1.6 into the SDK; the Rust streamer builds separately from
the pinned FFmpeg 9.0.3 archive with the repo's ARM64 patchset. It then hides
the original Qt Multimedia FFmpeg prefix and the OpenNOW build tree. The
installed app runs offscreen with only the selected SDK and SDL prefixes in
its library and plugin environment. The verifier checks the native core and
streamer handshakes, the SDK and app ELF closure, the glibc symbol floor,
the XCB and Wayland platform plugins, and Qt Multimedia's shared FFmpeg
dependency paths.

This is **unsigned installed-app smoke**, not DEB, AppImage, or Flatpak
qualification. It does not publish artifacts or exercise a real Wayland
compositor, hardware decode, live gameplay, or final signed packages.
