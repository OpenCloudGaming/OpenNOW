# macOS streamer backend

The Blood port of `opennow-streamer-platform-macos`: VideoToolbox decoding, zero-copy Metal output into
Qt's command buffer, MetalFX scaling, the standalone window, and Opus playback through CoreAudio.
`platform/contract/macos.md` lists what `platform` calls.

```sh
platform_macos/opus/build_opus.sh             # builds the vendored Opus that package.blood links
MACOSX_DEPLOYMENT_TARGET=14.4 blood test platform_macos    # on a Mac; Linux skips the hardware tests
```

## Differences from the Rust crate

- `start_embedded_with_publisher` is `start_embedded` with a `frame_ready` signal, and `audio_muted` is
  an argument instead of a config field.
- `StreamSink`, `MacOsBackend`, `EmbeddedFrameProducer` and `MetalFrame` are linear: `share` and
  `release` replace `clone` and drop.
- The hardware profile probes are not cached. Each call decodes one small picture, so ask once.
- Recorded textures live as long as Qt's command buffer. If Qt drops a command buffer without running it,
  its completion report is never freed.
- Stopping the window does not wait for the diagnostics thread.

## macOS versions and Intel

Blood 0.0.23 alone builds for macOS 14.4 and newer and cannot link Intel programs. `build.sh` builds for
macOS 13.0 on both, from an Apple silicon Mac:

```sh
platform_macos/build.sh core_app.opennow_core.main exe x86_64 out/opennow-core    # from the workspace root
```

It runs `blood build` with `os/clang` in place of clang. `os/os_sync.c` stands in for the waiting calls
macOS 14.4 added: it uses Apple's public ones where they exist, and private ones on older systems. The
Blood workflow (`blood.yml`) builds everything for both processors and runs it on macOS 15, once with each kind
of waiting call, beside the Rust programs. It also runs the Intel programs on macOS 13 itself, in a virtual
machine (`ci/macos_13.py`), and the tests of every package on an Intel Mac. No hosted machine covers macOS 13
on Apple silicon, video decoding on Intel, or video on macOS 13.
