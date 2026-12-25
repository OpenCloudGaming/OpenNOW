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

`ci/reach.sh` and `ci/intel_objects.sh` test what Blood 0.0.23 reaches. Its own minimum is macOS 14.4 and
it cannot link Intel programs. `ci/probe/os_sync.c` replaces the calls that need 14.4, through private
Apple functions. `intel_objects.sh` merges Blood's LLVM IR into one unit so clang can compile it for Intel.
