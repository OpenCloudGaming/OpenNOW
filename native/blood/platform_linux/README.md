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
| `presentation` | The window presenter; `capability` reports what works here |
| `sys/` | C calls, C memory helpers, runtime library loading |
| `vk/` | Vulkan bindings. `generated.blood` comes from `tools/vkgen.py` |
| `shaders/` | SPIR-V from the Rust crate, written by `tools/spvgen.py` |
| `frame_producer/` | Decoded frames as RGBA textures in Qt's command buffer. `producer` is what `platform` calls, `renderer` records, `direct`, `dmabuf` and `sand` bring each kind of frame to the GPU |
| `ffmpeg/` | FFmpeg bindings. `generated.blood` comes from `tools/ffgen.py`, `fixtures.blood` from `tools/fixturegen.py`; `state.c` holds the log callback |
| `ffmpeg_decoder`, `vaapi_probe` | Decoding through libavcodec, and which render node suits it |
| `vulkan_device`, `vulkan_select`, `vulkan_copy` | The device shared with Qt, how it is chosen, and the copies the presenter keeps |
| `h264/` | The H.264 parser, picture buffer and decoding process of cros-codecs. It does no I/O: it returns the commands a backend runs |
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
- Queue calls that can discard an item take a `drop` function for it.

## Differences from the Rust crate

- `cfg` features do not exist: every backend is always built, and a missing library is reported at
  runtime as `Unavailable`.
- `BoundedQueue` and `FrameOwner` handles are shared with `share()` and given up with `release()`,
  where Rust cloned and dropped an `Arc`.
- The decoders sit in one linear enum, `VideoDecoder`, because Blood has no trait objects.
- Rust caught a decoder panic and moved to the next decoder. Blood cannot catch a trap: the worker dies,
  the process and the other thread live on, and the next `submit_video` fails the session.
- `DmaBufFrame.retain_owner` and `VulkanVideoFrame.retain_owner` are the public `owner` field.
- `LinuxGpuFrameProducer.share` and `release` replace Rust's `Clone` and `Drop`. `LinuxFrameProducer.record_frame`
  borrows a `Shared<Mutex<DecodedVideoFrame>>` instead of taking a cloned frame.
- The cache of imported DMA-BUFs is the set of imports the frame slots hold, which is what Rust's `Weak` map kept.
- When building a pipeline or importing a buffer fails half way, the frame producer destroys what it had made. Rust
  leaked some of it.
- `VulkanVideoFrame.with_cpu_nv12_fallback` is the `cpu_nv12_fallback` field, and `download_nv12` is on
  `DecodedVideoFrame`.
- A Vulkan copy the GPU has not confirmed is waited for on a thread that starts when the decoder closes,
  where Rust started one per decoder.
- The unused `exportable_vulkan_frames` branch of FFmpeg's `get_format` is gone; Rust never turned it on.

## FFmpeg

The libraries are opened as `libavcodec.so.63`, `libavutil.so.61` and `libswscale.so.10`, so they must be
where the dynamic loader looks for the streamer. Tests that need them pass without checking anything when
they are missing. To run those, link the static libraries of the bundled build into shared ones with
these names and point `LD_LIBRARY_PATH` at them. After an FFmpeg update, run `tools/ffgen.py` with the new
headers and change the names in `ffmpeg/ffmpeg.blood`.

## H.264 comparison

`h264/parity/` runs cros-codecs and `h264` on the same streams and compares every parsed header, picture
order count, reference list and output decision. The streams are the cros-codecs test streams, ones encoded
with x264, damaged copies and synthetic slice headers. It needs `ffmpeg` with libx264. From `native/blood`:

```sh
(cd platform_linux/h264/parity && cargo build --release)
BLOOD_CPU=generic blood build platform_linux.h264.parity.main -o /tmp/h264-blood
python3 platform_linux/h264/parity/compare.py platform_linux/h264/parity/target/release/h264-parity /tmp/h264-blood
```
