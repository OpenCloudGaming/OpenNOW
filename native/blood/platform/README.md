# platform

Port of `native/opennow-streamer/crates/opennow-streamer-platform`. Names, limits and messages match
the Rust crate. It covers what the Qt application uses inside its own process, and what the separate
`opennow-streamer` program needs: to describe the machine, and to show sessions in a window of its own. The
hardware decoders of Linux, Windows and macOS draw there, and where they fail, software takes over: OpenH264 for
H.264, and Media Foundation's software decoders for H.265 and AV1 on Windows. The window has run
on Linux, and on a virtual Mac through VideoToolbox and Metal with H.264.

## Libraries to ship

The microphone everywhere, and the stream's sound on Windows, go through SDL2 and Opus. The
`opennow-streamer` program also decodes H.264 with OpenH264 where the hardware cannot. All three are opened
when they are first needed, so the package itself builds and links without them:

```sh
cmake -S platform/libraries -B build-libraries -DCMAKE_BUILD_TYPE=Release
cmake --build build-libraries --config Release
```

The results in `build-libraries/lib` belong beside the program or library that holds the Blood code:

| System | Files |
| --- | --- |
| Windows | `opennow-sdl2.dll`, `opennow-opus.dll`, beside the program's `.exe` |
| macOS | `libopennow-sdl2.dylib`, `libopennow-opus.dylib` |
| Linux | `libopennow-sdl2.so`, `libopennow-opus.so` |

`opennow-openh264`, named the same way, belongs beside `opennow-streamer` only. Qt's process never
opens it. The same build makes `opennow-streamer` itself: a small C program that starts the code in the streamer
library, which has to be in its folder.

They are the SDL2, Opus and OpenH264 sources that Rust links, so sound devices keep the names that settings hold.
The build downloads SDL2 and OpenH264 unless `OPENNOW_SDL2_SOURCE` and `OPENNOW_OPENH264_SOURCE` name copies.
On Linux it needs the PulseAudio, ALSA and X11 headers. On x86 it needs NASM, or H.264 decodes much slower.
Without these files a Windows session and the microphone fail with a message that names the
missing one, except that Linux then tries the system's own SDL2 and Opus.

## What callers need to know

- **Services.** Code needs `platform.Host`, and creating a runtime also needs `std.sys.Env`. A root
  writes `provide { std.sys.Host, std.Unsafe } { provide { platform.Host } { .. } }`.
- **Handles are linear.** `MediaRuntime`, `MediaSink`, `MediaControl`, `MicrophoneReceiver`,
  `CapturedInputQueue`, `GraphicsFramePublisher` and `RenderThreadGraphics` have `share()`, and every
  share needs a `release()`. `MediaSession` ends with `stop`, which waits for its threads.
- **Creating a runtime gives two values,** `(MediaRuntimeHost, MediaRuntime)`. Rust leaves the host
  thread running on its own. Here, call `runtime.shutdown()`, then `host.join()`.
- **`create_runtime` is for the `opennow-streamer` program.** Call it on the main thread. It gives
  `(MainThreadHost, MediaRuntime)`; the main thread then calls `host.run()`, which returns after
  `runtime.shutdown()` from any other thread.
- **`create_embedded_runtime` takes the options one by one:** the frame publisher, the captured input,
  a `Sink<CursorUpdate>` in place of the cursor callback, Qt's Vulkan device, and the Windows adapter.
- **`start_with_audio_device` borrows the feedback sink** and keeps its own share. There is no
  `start` or `start_with_backend`: pass `"auto"` and `AudioOutputDevice.new("")`. Keep one sink for as
  long as the channel is used: a Blood channel closes for good when its last sink is released.
- **`set_paused` cannot fail.** It decides whether the next session starts paused. Pause a running
  session with `MediaSession.set_paused`.
- **`update_surface` and `toggle_pointer_lock` act on the separate program's window.** For an embedded
  runtime they do nothing and succeed, as in Rust. `toggle_pointer_lock` is Rust's `control(PointerLock)`.
- **The window's main thread starts its sessions,** and needs `platform.StreamWindowCalls` besides
  `platform.Host`. Nothing else leads to the window or to OpenH264. Only
  `streamer_ffi/program.blood` provides them, so Qt's process has the code but cannot reach it.
- **Pasted text** reaches the engine as `CapturedInput.Text { paste }`, a number. Collect the text with
  `CapturedInputQueue.take_text`.
- **On macOS the server's cursor updates go nowhere inside Qt,** as in Rust: its embedded session ignores them.
- **Errors use `fails`.** Runtime calls fail with `MediaError`, and its `message` has Rust's text.
- **Only the host thread touches the microphone device.** Stopping a session drops new sound at once.
  The device closes shortly after.

`create_test_runtime` gives sessions with real queues, recording and replay, but no decoder and no
sound device. Its two threads empty the queues, as in Rust.

## Tests

Some tests need more than the package. Without it they count as skipped, and `--show-output` says why:

- The live Linux sessions need FFmpeg 9 and a sound output. See `platform_linux/README.md`.
- The live macOS session needs a Mac with a hardware H.264 decoder. Its decisions are tested on every system.
- The sound tests need the libraries above where the system finds libraries, and `SDL_AUDIODRIVER=dummy`
  on a machine without sound devices.
- The X11 mouse test and some window tests need an X server, for example through `xvfb-run`. The Vulkan window
  test draws with SDL instead where there is no Vulkan driver.

The parity program also plays a short clip in the streamer's real window, to see how this machine shows it. It
prints the decoders used, and ends with an error unless a picture appeared and pausing, hiding and moving worked.
On a Mac that never says when a picture was displayed, as virtual ones do, it looks at the screen instead:

```sh
OPENNOW_NATIVE_EXTERNAL_RENDERER=1 /tmp/platform-blood window
```

On Windows, leave the variable out to test the usual window, which lies inside another. macOS and Linux need it.

`streamer/parity/window_session.sh` plays whole sessions in the window of the Rust and the Blood program on an X
server, against the stand-in seat in `streamer_ffi/host`. It compares the last picture on the screen, what the seat
gets for keys, buttons, the wheel and the mouse, free and locked, and what the window does when it moves, hides and pauses.
On hosted Macs, `platform_macos/ci/play_window.sh` plays the same session through the packaged `opennow-streamer`.

`parity/` compares recordings, clips, codec records, queues, audio playout and shortcuts with the Rust
crate, byte for byte:

```sh
(cd platform/parity && cargo build --release)
BLOOD_CPU=generic blood build platform.parity.main -o /tmp/platform-blood
python3 platform/parity/compare.py platform/parity/target/release/platform-parity /tmp/platform-blood --seed 1
```
