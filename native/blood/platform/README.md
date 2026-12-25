# platform

Port of `native/opennow-streamer/crates/opennow-streamer-platform`. Names, limits and messages match
the Rust crate. It covers what the Qt application uses inside its own process. The separate
`opennow-streamer` program and its SDL window are not ported yet.

## Still missing

- Embedded sessions on Windows. `start_with_audio_device` fails with a message there.
- Opening the microphone. `start_microphone` fails with a message, and stops the previous session.
- Listing sound outputs on Windows. `audio_devices` fails with a message there.

## What callers need to know

- **Services.** Code needs `platform.Host`, and creating a runtime also needs `std.sys.Env`. A root
  writes `provide { std.sys.Host, std.Unsafe } { provide { platform.Host } { .. } }`.
- **Handles are linear.** `MediaRuntime`, `MediaSink`, `MediaControl`, `MicrophoneReceiver`,
  `CapturedInputQueue`, `GraphicsFramePublisher` and `RenderThreadGraphics` have `share()`, and every
  share needs a `release()`. `MediaSession` ends with `stop`, which waits for its threads.
- **Creating a runtime gives two values,** `(MediaRuntimeHost, MediaRuntime)`. Rust leaves the host
  thread running on its own. Here, call `runtime.shutdown()`, then `host.join()`.
- **`create_embedded_runtime` takes the options one by one:** the frame publisher, the captured input,
  a `Sink<CursorUpdate>` in place of the cursor callback, Qt's Vulkan device, and the Windows adapter.
- **`start_with_audio_device` borrows the feedback sink** and keeps its own share. There is no
  `start` or `start_with_backend`: pass `"auto"` and `AudioOutputDevice.new("")`. Keep one sink for as
  long as the channel is used: a Blood channel closes for good when its last sink is released.
- **`set_paused` cannot fail.** It decides whether the next session starts paused. Pause a running
  session with `MediaSession.set_paused`.
- **`update_surface` and `control` are not here.** They only act on the separate program's window. In
  Rust they do nothing and succeed for an embedded runtime.
- **Pasted text** reaches the engine as `CapturedInput.Text { paste }`, a number. Collect the text with
  `CapturedInputQueue.take_text`.
- **On macOS the server's cursor updates go nowhere,** as in Rust: its embedded session ignores them.
- **Errors use `fails`.** Runtime calls fail with `MediaError`, and its `message` has Rust's text.
- **Only the host thread touches the microphone device.** Stopping a session drops new sound at once.
  The device closes shortly after.

`create_test_runtime` gives sessions with real queues, recording and replay, but no decoder and no
sound device. Its two threads empty the queues, as in Rust.

## Tests

Some tests need more than the package, and say `SKIPPED` without it:

- The live Linux sessions need FFmpeg 9 and a sound output. See `platform_linux/README.md`.
- The live macOS session needs a Mac with a hardware H.264 decoder. Its decisions are tested on every system.
- The X11 mouse test needs an X server, for example through `xvfb-run`.

`parity/` compares recordings, clips, codec records, queues, audio playout and shortcuts with the Rust
crate, byte for byte:

```sh
(cd platform/parity && cargo build --release)
BLOOD_CPU=generic blood build platform.parity.main -o /tmp/platform-blood
python3 platform/parity/compare.py platform/parity/target/release/platform-parity /tmp/platform-blood --seed 1
```
