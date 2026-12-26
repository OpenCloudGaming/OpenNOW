# platform_linux

The Linux media backend: decode, audio, frame production and presentation. It replaces
`opennow-streamer-platform-linux` and the H.264-over-VA-API part of cros-codecs. `platform` calls the
signatures in [`platform/contract/linux.md`](../platform/contract/linux.md); every other public item
keeps its Rust name, arguments and error cases.

## Layout

| Path | Holds |
|---|---|
| `error`, `format`, `queue`, `timing`, `owner`, `host` | Types and services every part shares |
| `session`, `video_worker`, `video` | The session, its video thread, and which decoder it opens |
| `decoder_guard` | Every call into a decoder, made so that a trap in one does not end the video thread |
| `presentation` | The window presenter; `capability` reports what works here |
| `audio*.blood` | Audio settings, the Opus decoder, the ALSA and PipeWire outputs, device listing and the audio thread |
| `parity/` | Comparisons with the Rust code. `main.blood` is the package's one program and picks a part |
| `sys/` | C calls, C memory helpers, runtime library loading, child processes |
| `vk/` | Vulkan bindings. `generated.blood` comes from `tools/vkgen.py` |
| `shaders/` | The GLSL, and its SPIR-V in `shaders.blood`, written by `tools/spvgen.py` |
| `frame_producer/` | Decoded frames as RGBA textures in Qt's command buffer. `producer` is what `platform` calls, `renderer` records, `direct`, `dmabuf` and `sand` bring each kind of frame to the GPU |
| `av/` | FFmpeg bindings. `generated.blood` comes from `tools/avgen.py`, the fixtures from `tools/fixturegen.py`; `state.c` holds the state Blood has no place for |
| `ffmpeg_decoder`, `vaapi_probe`, `cuda_probe` | Decoding through libavcodec, which render node suits it, and what NVIDIA's driver decodes |
| `vulkan_device`, `vulkan_select`, `vulkan_copy` | The device shared with Qt, how it is chosen, and the copies the presenter keeps |
| `v4l2/` | The stateful H.264 decoder of boards such as the Raspberry Pi, and the probe for request API decoders. `device` is every system call it makes, `queue` the mapped buffers, `format` what the driver negotiated |
| `mediacodec/` | The client of the Android bridge that decodes in MediaCodec. `wire` is its socket protocol |
| `h264/` | The H.264 parser, picture buffer and decoding process of cros-codecs. It does no I/O: it returns the commands a backend runs |
| `vaapi/`, `vaapi_decoder` | libva bindings, the backend that runs those commands, and H.264 decoding on it |
| `build_options.blood` | Packager choices, such as the hardware-only build |
| `**/memory.blood` | Copies between `@repr(C)` structs and C memory, from `tools/memgen.py` |

## Conventions

- A function that touches the system says `needs { Host }`, or the narrower services it uses. Only a
  root opens `provide { std.Unsafe } { provide { Host } { .. } }`. Nothing else may need `std.Unsafe`,
  because Blood does not let a thread capture it.
- C memory is read and written with the generated `T.load(address)`, `x.store(address)` and
  `x.put(mut scratch)`, and `sys.load_u32` and friends. Rerun `tools/memgen.py` after adding an
  `@repr(C)` struct. Every field needs a default.
- Vulkan, VA-API, ALSA, PipeWire, Opus, CUDA and FFmpeg are opened with `dlopen` and called through
  `@indirect` extern services, which belong in `Host`.
- FFmpeg is the build OpenNOW ships, as a shared library beside the streamer. Its struct layouts are
  generated from that version's headers, so loading checks the major version first.
- Anything C must free is a `linear struct` with a `release`. A decoded frame holds its native memory
  through `FrameOwner`, which has one variant per kind of memory.
- PipeWire is reached only through the programs `pw-cat` and `pw-dump`, as in Rust. Opus and ALSA are
  libraries.
- Write to a pipe with `sys.write_pipe`. Rust programs ignore SIGPIPE and Blood ones do not, so a plain
  `write` to a child that closed its input ends the process.
- Interpolating an enum prints its type too. Use `debug_name(value)` where Rust printed `{:?}`.
- Audio tests give the worker an output with `run_audio_link` and `AudioSink.Scripted`.
- Queue calls that can discard an item take a `drop` function for it.

## Differences from the Rust crate

- `cfg` features do not exist: every backend is always built, and a missing library is reported at
  runtime as `Unavailable`.
- `BoundedQueue` and `FrameOwner` handles are shared with `share()` and given up with `release()`,
  where Rust cloned and dropped an `Arc`.
- The decoders sit in one linear enum, `VideoDecoder`, because Blood has no trait objects.
- Rust caught a decoder panic and moved to the next decoder. Blood contains a trap only where C called into a
  Blood library, so `decoder_guard` takes every decoder call through C and back, and the session goes on as in Rust.
  In a Blood program, `blood test` included, a trap still ends the process. A decoder that trapped is not reused or
  freed: its device, socket or `AVCodecContext` is closed, and the rest of its memory stays until the process ends.
  VA-API keeps its display and surfaces too, because pictures on their way to the screen may use them. A trap while
  opening any decoder moves on; Rust caught that only for VA-API.
- `DmaBufFrame.retain_owner` and `VulkanVideoFrame.retain_owner` are the public `owner` field.
- `LinuxGpuFrameProducer.share` and `release` replace Rust's `Clone` and `Drop`. `LinuxFrameProducer.record_frame`
  borrows a `Shared<Mutex<DecodedVideoFrame>>` instead of taking a cloned frame.
- The cache of imported DMA-BUFs is the set of imports the frame slots hold, which is what Rust's `Weak` map kept.
- When building a pipeline or importing a buffer fails half way, the frame producer destroys what it had made. Rust
  leaked some of it.
- On the decoder's device, the presenter waits for its own queue, under FFmpeg's lock, before it rebuilds the swapchain.
  Rust waits for the whole device while the decoder may be submitting, which Vulkan forbids; an NVIDIA GPU was lost
  that way under load. The presenter also holds the device from the start, where Rust does so from its first picture.
- `VulkanVideoFrame.with_cpu_nv12_fallback` is the `cpu_nv12_fallback` field, and `download_nv12` is on
  `DecodedVideoFrame`.
- A Vulkan copy the GPU has not confirmed is waited for on a thread that starts when the decoder closes,
  where Rust started one per decoder.
- An `AVFrame` is held by `FrameOwner.Native`, whose release function frees it. `VulkanCopyPool.copy` is called
  `snapshot`, because Blood reserves `copy`.
- The software decoder's thread count follows CPU affinity and cgroup v2 quotas. Rust also read cgroup v1.
- `probe_vaapi` is Rust's `VaApiDecoder::probe`. libva is opened when it is needed, so a machine without it reports
  VA-API as unavailable, where the Rust program did not start.
- A picture's VA-API buffers are destroyed as soon as it is submitted. Rust keeps them a little longer, and Intel's
  driver then fails streams with several slices per picture.
- H.264 over VA-API submits each picture at the end of its own access unit. Rust waits for the first slice of the
  next one, so it shows every picture one frame late and never shows the last. `parity/vaapi/one-picture-late.patch`
  is the same fix for Rust.
- H.264 over VA-API decodes into surfaces it used before, once no picture needs them and nobody shows them. At most 8
  wait for that. Rust makes a surface per picture, about 12 MB at 4K, which the kernel clears each time. A picture is
  still exported anew each time, and its export is held until the GPU has read it, so that count says who shows it.
- The shaders stop at the middle of the last visible row and column. Rust's blend chroma from rows a decoder padded on
  into the last row, so its color is wrong there with VA-API and V4L2 DMA-BUFs.
- The window crops Vulkan pictures to their visible size. FFmpeg's images are as large as the coded picture, 1088 rows
  for 1080, and Rust shows all of them.
- Stopping a session waits at most 3 seconds for a video thread that is stuck in its decoder, then leaves the thread
  behind and fails. A start that times out does not wait for it at all. Rust joins the thread without a limit.
- When a driver refuses a surface, the H.264 decoder reports a VA-API error. Rust panicked and the session
  reported that. The first context is also made once instead of twice.
- `h264` turns input that made cros-codecs panic into decode errors.
- The unused `exportable_vulkan_frames` branch of FFmpeg's `get_format` is gone; Rust never turned it on.
- `AudioConfig` has no `muted` flag. The functions that open or write an output take it as an argument.
- `PlayoutClock` is left out. Only FreeBSD used it; Linux asks the pipe how much it holds.
- An invalid `pw-dump` response says what was expected at which byte, not in serde_json's words.

## FFmpeg

`av.Library.load` opens `libavutil.so.61`, `libavcodec.so.63` and `libswscale.so.10`. It looks in the folder of
the library this code is linked into, then where the dynamic loader looks. All three come from one place. It
refuses a library whose major version differs from the headers `av/generated.blood` was made from. When nothing
fits, every FFmpeg decoder and the shared Vulkan device report `Unavailable` and say where they looked.

### What packaging must produce

Put these three files, under exactly these names, in the same folder as the streamer library (or the executable,
when it is linked in):

- `libavutil.so.61`
- `libavcodec.so.63`
- `libswscale.so.10`

`native/blood/ffmpeg.sh` builds them, on the kind of processor they are for. It uses the sources and patches of `native/opennow-streamer/vendor/ffmpeg-sys-next`: FFmpeg 9.0.3 with
`patches/common`, and on aarch64 also `patches/v4l2-request`. `native/blood/ffmpeg-patches` adds two:

- `0001`: without it, drivers with `VK_KHR_internally_synchronized_queues` (Mesa 26.2) give no queue to
  `vkGetDeviceQueue`, and the shared device reports `Unavailable`.
- `0002`: without it, the `vulkan` decoder can hang for good when it runs on its own device, as seen on Intel after
  lost pictures. Drop it once FFmpeg includes f9808ae2ce. `tools/run_vulkan_drm_mock.py INCLUDE_DIR` checks it on any
  Vulkan device, Mesa's software one included.

The Rust build lacks both. Should its `patches/common` gain one of them, delete it here, or `ffmpeg.sh` fails.

Rust's `build.rs` makes static libraries, so change these parts of its `configure` call and keep the rest:

- `--enable-shared --disable-static` in place of `--enable-static --disable-shared`.
- Keep `--enable-pic --enable-vaapi --enable-libdrm --enable-vulkan --enable-ffnvcodec --enable-cuda --enable-cuvid
  --enable-nvdec`. On aarch64, also keep `--enable-libudev --enable-v4l2-request`.
- Set no `-march` or `-mtune`, as the `build-portable` feature does.
- Put `bundled-headers/include` on the include path, and `bundled-headers/lib/pkgconfig` on `PKG_CONFIG_PATH`.

`make install` writes each library with its full version and links it to the names above; copy the file behind the
link. The libraries need `libva.so.2`, `libva-drm.so.2` and `libdrm.so.2` at run time (and `libudev.so.1` on
aarch64), and without them do not load at all. They find each other because `libavutil` is opened first, so they
need no run path. FreeBSD packages use the system FFmpeg and ship none of this.

### Updating

`tools/avgen.py INCLUDE_DIR` rewrites `av/generated.blood` from any FFmpeg's headers, the library names included.
Run it after an FFmpeg update, and on FreeBSD when the system FFmpeg has another major version. FFmpeg 6 is too
old: it lacks the Vulkan queue list. The offsets are the same on x86-64 and aarch64.

### Tests

Tests that need FFmpeg, a Vulkan device or the CUDA mock log `SKIPPED` and pass without them;
`blood test platform_linux --show-output` shows that. To run them all, build the libraries as above and point
`LD_LIBRARY_PATH` at them. Adding `--enable-libdav1d` to that build also tests software AV1, which the shipped
build does not have. `tools/run_cuda_mock.py` runs the CUDA test against a mock driver.

## H.264 and VA-API comparisons

`parity/h264/` runs cros-codecs and `h264` on the same streams and compares every parsed header, picture
order count, reference list and output decision. The streams are the cros-codecs test streams, ones encoded
with x264, damaged copies and synthetic slice headers.

`parity/vaapi/` runs the Rust `vaapi.rs` and `VaApiDecoder` on a mock libva and compares every driver call,
buffer and shown picture, with drivers that refuse things and calls that fail. Nothing is decoded, so pixels
need a real GPU. `build.sh` builds the Rust side with `one-picture-late.patch`.

Both need `ffmpeg` with libx264, and the second `cc` and `libva-dev`. From `native/blood`:

```sh
(cd platform_linux/parity/h264 && cargo build --release)
platform_linux/parity/vaapi/build.sh
BLOOD_CPU=generic blood build platform_linux.parity.main -o /tmp/linux-parity
python3 platform_linux/parity/h264/compare.py platform_linux/parity/h264/target/release/h264-parity /tmp/linux-parity
python3 platform_linux/parity/vaapi/compare.py platform_linux/parity/vaapi/target/release/vaapi-parity /tmp/linux-parity
```

## V4L2 and MediaCodec

`v4l2/uapi.blood` holds the kernel's structs and `ioctl` numbers. After changing it, run
`tools/v4l2_layout.py cc aarch64-linux-gnu-gcc`, which has both compilers check every size and offset
against the kernel headers. Tests put a scripted device in place of `v4l2.Device`, and a socket server in
place of the bridge.

`V4l2RequestDevice` and `ProbeError` carry what Rust returned as tuples and strings. The decoders do not
implement what Rust's trait only defaulted: `V4l2Decoder` has no `close`, and neither has `reset_in_place`.

`parity/decoders/` runs both decoders and the probes from the same commands as the Rust crate.
`compare_mediacodec.py` answers both from a scripted bridge, damaged replies included, and compares what they
print and send. `compare_smoke.py` does that for the `mediacodec_smoke` example, which is the part
`mediacodec-smoke` here; `scripts/check-mediacodec-bridge.sh SOCKET blood` runs it on a device. `compare_v4l2.sh` boots a virtual machine with the kernel's `vicodec` and `visl` test drivers
and compares every frame and error; its header says what it needs. It takes about ten minutes without KVM. No test driver decodes H.264, so that
and a real bridge need a device. The program also runs there, for example
`echo devices | /tmp/linux-parity decoders`.

```sh
(cd platform_linux/parity/decoders && cargo build --release)
BLOOD_CPU=generic blood build platform_linux.parity.main -o /tmp/linux-parity
python3 platform_linux/parity/decoders/compare_mediacodec.py platform_linux/parity/decoders/target/release/decoders-parity /tmp/linux-parity
platform_linux/parity/decoders/compare_v4l2.sh KERNEL platform_linux/parity/decoders/target/release/decoders-parity /tmp/linux-parity
```

## Audio comparisons

`parity/audio/run.py` gives the Rust modules and this package the same scripts and compares every
answer. It needs cargo, libopus and alsa-lib, and plays nothing.

```sh
python3 platform_linux/parity/audio/run.py --seed 1 --rounds 300
```

`parity/audio/pipewire.sh` runs a command beside an isolated PipeWire server. Two tests skip
themselves without it.

## Frame producer comparison

`parity/frames/run.sh` converts the same frames, malformed ones included, with the Rust producer and this
one, and compares every pixel and error. Both draw with the shaders in `shaders/`. It needs cargo,
`glslangValidator` and a Vulkan driver such as Mesa's lavapipe.

```sh
platform_linux/parity/frames/run.sh
```

## Session comparison

`parity/session/run.py` plays H.264 and HEVC streams through a whole Rust session and a whole session of
this package: whole, damaged, paused, reconfigured and changing size. It compares every picture, event,
answer and timing count. It needs cargo, `ffmpeg` with libx264 and libx265, and the FFmpeg libraries above
in `LD_LIBRARY_PATH`.

```sh
python3 platform_linux/parity/session/run.py --seed 1 --damaged 100
```

`--decoder vaapi` (or `vulkan`, `cuda`, `v4l2`, `mediacodec`, `hardware`, `automatic`) does the same on a
machine's own hardware, and fails when that gives no pictures. `--embedded` asks for pictures the app can show, as the
app does; `v4l2` implies it. DMA-BUF pictures are compared by layout only. With `vaapi`, H.264 differs from a Rust
crate without `parity/vaapi/one-picture-late.patch`. With `vulkan`, the pixels of some damaged streams differ while Rust's
FFmpeg lacks `ffmpeg-patches/0002`; to compare those, build this package's FFmpeg without that patch.

## Staged crashes

`parity/crash/run.py` builds a library with a session whose first decoder traps on purpose while opening, decoding,
polling, flushing, resetting or closing, or never returns. A C program loads it, as Qt loads the streamer, and the script checks that
the program lives, that the next decoder takes over, and which pictures and events come out. It needs `cc`,
`ffmpeg` with libx264, and the FFmpeg libraries in `LD_LIBRARY_PATH`.

```sh
python3 platform_linux/parity/crash/run.py --rounds 100
```
