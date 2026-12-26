# OpenNOW Linux platform backend

This crate owns the Linux hardware decode, audio, and Vulkan presentation path used by the native-streamer workspace.

The backend accepts H.264, HEVC/H.265, and AV1 video plus Opus audio. The supported Qt application uses the embedded GPU frame path described below, without an SDL video window or a second presenter. It decodes Opus from its static library and sends PCM through its bundled SDL audio path; the standalone Linux-session API also exposes PipeWire and ALSA sinks.

The standalone development host retains its existing decoder order: with the `ffmpeg` feature, automatic decode prefers CUDA/NVDEC when an NVIDIA driver is present, then Vulkan Video, and finally FFmpeg's software decoder. CUDA probes and session startup query `cuvidGetDecoderCaps` on FFmpeg's selected CUDA context before opening the decoder. They require the requested codec's 8-bit 4:2:0 NV12 output and dimensions to fit the driver limits. CUDA device creation alone does not establish NVDEC support. Native VA-API and stateful V4L2 M2M remain available for H.264. That standalone presentation path normalizes output to NV12, prefers a Vulkan swapchain attached to a caller-owned X11 or Wayland surface, and falls back to an SDL NV12 texture when Vulkan presentation is unavailable.

Runtime probing opens the real device or service. A compiled feature or a shared library by itself is never reported as an available decoder, presenter, or audio sink.

CUDA probing also submits one synthetic 1920x1080 8-bit 4:2:0 keyframe per codec and requires a CUDA output frame. FFmpeg checks NVDEC codec support on the first packet, not when opening the decoder. The probe receives the hardware frame without downloading or converting it. Unsupported codecs retain the FFmpeg failure reason and stay unavailable during session preflight. This checks the probed codec profile, not the device's maximum resolution or decode throughput. Other backends keep their existing probes. The fixtures and their generation commands are in `src/video/fixtures/README.md`.

`LinuxSession` owns the bounded decode and audio workers. Submit complete encoded access units and Opus packets, drain decoded frames and typed events, and call `reconfigure` or `stop` explicitly. Queue overflow drops the oldest media, flushes video reference state, and emits `NeedKeyframe` instead of allowing corrupted prediction chains to continue. If a decoder fails, the session advances through the configured fallback order and reuses the current keyframe when possible. Audio failures stay in the audio domain: the worker skips Opus packets libopus rejects, rebuilds its decoder after eight consecutive rejections, and after two rebuilds without recovery disables audio for the rest of the session and reports `AudioUnavailable` instead of failing the shared session. A sink that cannot be recovered, including a fixed output device that forbids fallback, ends the same way, so video continues without audio.

Standalone presentation stays on the caller's window-system thread. Construct `NativeSurface::borrow_x11` or `NativeSurface::borrow_wayland` from handles that the caller owns, then create `VulkanPresenter` and feed it frames returned by the session. The standalone development runtime obtains either pair from SDL's raw window handles: X11 is reparented into the host-owned surface, while Wayland remains a compositor-managed top-level surface. The presenter owns its Vulkan instance, device, swapchain, and `VkSurfaceKHR`; it never destroys the borrowed X11 window, Xlib display, `wl_surface`, or `wl_display`. Its lifetime is tied to `NativeSurface`, and it is intentionally not `Send`.

## Audio output recovery

PipeWire and ALSA use nonblocking output with a 250 ms write budget, longer than the maximum 120 ms Opus frame. A full pipe or persistent backpressure becomes an audio device-loss event instead of pinning the worker. Suspended ALSA output is treated as device loss rather than entering ALSA's blocking resume loop.

On PipeWire output failure, the audio worker kills and reaps its `pw-cat` child before attempting an immediate restart with the same output selection. A second failure within five seconds forbids another immediate restart. The existing backend fallback policy still applies. If a write or persistent PipeWire backlog hits its deadline and immediate repair fails, the worker closes the sink before retrying the configured output. It makes at most six reopen attempts with cancellable 0.5, 1, 2, 4, 4, and 4 second delays. Reopening discards queued stale audio, and only sustained PCM acceptance resets the retry budget. Opening a device or trimming a PipeWire backlog does not report recovery; PCM must be accepted first. Exhausted retries and unrecoverable output failures disable audio alone. Cancellation interrupts pending writes and retry delays; shutdown kills and reaps the child without draining its pipe. The receive and video workers do not wait for audio output.

## Embedded shared Vulkan decode

`SharedVulkanDevice::create` creates an owned Vulkan Video device when both `ffmpeg` and `vulkan` are enabled. The Qt shell obtains it through streamer FFI ABI 5, adopts the returned instance, device, and graphics queue, and passes the opaque owner into engine creation. The runtime clones the same `Arc<SharedVulkanDevice>` into `SessionConfig::vulkan_device`; it does not open an unrelated decode device for the embedded session.

Embedded capability reporting uses the attached device's codec profiles. Session creation also checks the negotiated codec, dimensions, bit depth, and chroma subsampling. Supported 4:2:0 8-bit streams use NV12; supported 4:2:0 10-bit streams use P010. Shared Vulkan supports 4:4:4 through NV24 (8-bit) and P410 (10-bit) only when the exact codec profile, two-plane decode output format, and sampled snapshot formats are available on the attached device. Chroma remains full resolution through the GPU snapshot and conversion; unsupported formats are rejected rather than converted to 4:2:0. Without a shared owner, embedded Vulkan decode remains unavailable and Auto retains the existing non-Vulkan fallback path. Standalone probe results cannot enable embedded Vulkan.

The 4:4:4 format mappings and codec profiles follow bundled FFmpeg 9.0's `libavcodec/vulkan_video.c`. This is an implementation capability, not a guarantee that a GPU or provider supports each profile. CUDA/NVDEC does not have an embedded GPU import path here; its CPU transfer cannot enable HDR or 4:4:4. VA-API's supported DMA-BUF path remains NV12/P010 only. Neither decoder availability nor an HDR-capable source establishes HDR display support: Qt must separately enable a suitable output surface. Conversion preserves PQ/HLG with BT.2020 metadata in float textures, while 10-bit SDR uses a 10-bit RGB texture.

The shared-device probe matches FFmpeg's distinct/coincident decoded-picture-buffer usage and conservatively rejects profiles exposing competing output layouts. FFmpeg may prefer three-plane storage over an available two-plane format, so merely finding NV24/P410 in the driver's format list is not enough to advertise support. Such mixed-format devices remain unavailable until their selected storage has an implemented GPU snapshot path.

The hello report carries per-codec `colorQualities` from those same profiles. Qt forwards it to the application core, which checks both Auto and manual codec choices against the user's color quality before CloudMatch allocates a seat. Main10 and 4:4:4 therefore fail at preflight when unsupported, rather than only after transport starts.

Decode workers copy decoded images into bounded GPU snapshots isolated from FFmpeg's decoded-picture buffer. Only completed, immutable snapshots are published to Qt; retaining or sampling a snapshot cannot race with decoder reuse of a reference image. Qt records conversion and synchronization into its own command stream and keeps the snapshot alive until its GPU use completes. This is GPU-only presentation without CPU readback, not zero-copy. Device owners must outlive all adopted Qt resources, sessions, and outstanding frame resources; scene-graph retirement still occurs before Qt graphics teardown.

## Build requirements

The default developer build needs a Linux C toolchain, Linux UAPI headers, libclang (for `v4l2-sys`), and a Vulkan loader at runtime. VA-API is optional because its maintained Rust bindings generate against the host libva headers. The `ffmpeg` feature uses installed FFmpeg development libraries. Production uses `ffmpeg-bundled`, which builds FFmpeg statically and needs CMake, Make, NASM, pkg-config, and Git but no FFmpeg development package:

```sh
cargo test -p opennow-streamer-platform-linux
cargo test -p opennow-streamer-platform-linux --features ffmpeg-bundled
cargo check -p opennow-streamer-platform-linux --all-targets
cargo check -p opennow-streamer-platform-linux --all-targets --all-features
./scripts/check-linux.sh
```

The last command additionally needs the libva and DRM development packages. Cross-check the architecture-independent path with:

```sh
rustup target add aarch64-unknown-linux-gnu
cargo check -p opennow-streamer-platform-linux --target aarch64-unknown-linux-gnu --no-default-features
```

The H.264 V4L2 fallback supports both single-planar and multi-planar stateful decoder nodes used on x86_64, aarch64, and Raspberry Pi 4. Bundled Linux aarch64 builds also patch FFmpeg 9.0 with the V4L2 Request hwaccels, so stateless H.264 (`S264`), HEVC (`S265`) and AV1 (`AV1F`) decoders are used on Raspberry Pi 4/5, Rockchip (Hantro, rkvdec, VPU981) and similar SoCs. When a stateful H.264 node is absent or fails to open, H.264 falls back to the request decoder. The request path is embedded-only, supports 8-bit 4:2:0 SDR, rejects resolutions the driver clamps below the stream size, and accepts only linear NV12 or SAND128 capture. Linear NV12 frames are imported as DMA-BUF images; SAND128 single-object NC12 and split-object Nc12 frames are copied into planar textures entirely on the GPU and require Qt's explicit DMA-BUF buffer-import capability. Tiled and 10-bit capture formats are rejected. See [Raspberry Pi requirements and acceptance](../../../../docs/raspberry-pi.md).

Actual decode tests require `/dev/video*` and, for V4L2 Request, `/dev/media*`; VA-API tests require `/dev/dri/renderD*`; Vulkan presentation requires a live X11 or Wayland surface; audio requires an SDL-supported system audio service. The audio failure-boundary tests are ordinary unit tests: they point `ALSA_CONFIG_PATH` at `tests/fixtures/audio-failure.conf`, which defines an in-process ALSA `null` output and an ALSA `file` output writing to `/dev/full`, so they need `libasound.so.2`, `libopus.so.0`, and the standard `/dev/full` device node rather than audio hardware. The ignored `v4l2_request_decode_is_drm_only` test exercises H.264 and HEVC Request output, and `local_hardware_decodes_all_required_codecs` exercises Vulkan Video and CUDA/NVDEC, when the corresponding hardware and FFmpeg command-line encoder are installed. Ordinary unit tests do not claim those devices exist.

Run `python3 crates/opennow-streamer-platform-linux/tests/run_vaapi_mock.py` from the streamer workspace to check the native H.264 VA-API decoder without a GPU: which device it picks, and that each access unit returns its own picture. It needs `libva-dev` and unprivileged user namespaces, and does not decode pixels.

Run `python3 crates/opennow-streamer-platform-linux/tests/run_vulkan_drm_mock.py` from the streamer workspace to check that the bundled FFmpeg releases a picture once its DMA-BUF mapping is gone, instead of hanging. It adds the DMA-BUF extensions to any Vulkan device, including Mesa software Vulkan, and does not decode video.

Run `python3 crates/opennow-streamer-platform-linux/tests/run_cuda_mock.py` from the streamer workspace to check CUDA capability queries without a GPU. The mock compiles against the bundled NVIDIA headers and verifies codec/chroma/depth inputs, unsupported AV1, driver query errors, and balanced push/pop on the caller-supplied context. It does not exercise FFmpeg device creation or replace real hardware decode validation.

The ignored shared-device HEVC tests exercise the embedded GPU-only snapshot path separately for NV12, P010, NV24, and P410. Run them on a Vulkan Video device supporting the corresponding HEVC profiles; 4:4:4 requires Range Extensions support. Compilation, ordinary unit tests, and synthetic conversion tests on Mesa software Vulkan do not establish hardware decode support:

```sh
cargo test -p opennow-streamer-platform-linux --features ffmpeg-bundled shared_vulkan_hevc_nv12_gpu_only -- --ignored --nocapture
cargo test -p opennow-streamer-platform-linux --features ffmpeg-bundled shared_vulkan_hevc_p010_gpu_only -- --ignored --nocapture
cargo test -p opennow-streamer-platform-linux --features ffmpeg-bundled shared_vulkan_hevc_nv24_gpu_only -- --ignored --nocapture
cargo test -p opennow-streamer-platform-linux --features ffmpeg-bundled shared_vulkan_hevc_p410_gpu_only -- --ignored --nocapture
```
