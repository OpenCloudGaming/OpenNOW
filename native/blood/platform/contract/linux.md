# `platform_linux`

```blood
pub bundle Host

pub enum Subsystem { MediaCodec, VaApi, V4l2, Vulkan, Ffmpeg, Opus, PipeWire, Alsa, Session }
pub fn Subsystem.debug_name(s: Subsystem) -> str
pub enum Error {
    FrameNotReady
    ReferenceLost { subsystem: Subsystem, reason: str }
    Unavailable { subsystem: Subsystem, reason: str }
    DeviceLost { subsystem: Subsystem, reason: str }
    OutputStalled { subsystem: Subsystem, reason: str }
    ImportUnsupported { reason: str }
    InvalidFormat { reason: str }
    QueueClosed
    NotRunning
    Io { subsystem: Subsystem, source: str }
    Backend { subsystem: Subsystem, reason: str }
    WorkerPanic { worker: str }
}
pub fn Error.message(e: Error) -> str

pub enum VideoCodec { H264, H265, Av1 }
pub enum PixelFormat { Nv12, P010, Nv24, P410, I420, Bgra8, Rgba8 }
pub enum ColorRange { Limited, Full }
pub enum ColorMatrix { Bt601, Bt709, Bt2020 }
pub enum ColorTransfer { Sdr, Pq, Hlg }
pub enum ColorPrimaries { Bt709, Bt2020 }
pub enum ChromaLocation { Left, Center, TopLeft }
pub struct StreamFormat {
    pub width: u32
    pub height: u32
    pub pixel_format: PixelFormat
    pub color_range: ColorRange
    pub color_matrix: ColorMatrix
    pub color_transfer: ColorTransfer
    pub color_primaries: ColorPrimaries
    pub chroma_location: ChromaLocation
}
pub fn StreamFormat.video_default(width: u32, height: u32) -> StreamFormat fails { Error }

pub struct EncodedVideoFrame { pub data: Vec<u8>, pub timestamp_us: u64, pub keyframe: bool }
pub fn EncodedVideoFrame.new(move data: Vec<u8>, timestamp_us: u64, keyframe: bool) -> EncodedVideoFrame fails { Error }
pub struct AudioPacket { pub data: Vec<u8>, pub rtp_timestamp: u32, pub clock_rate_hz: u32, pub ssrc: u32 }
pub fn AudioPacket.new(move data: Vec<u8>, rtp_timestamp: u32, clock_rate_hz: u32, ssrc: u32) -> AudioPacket fails { Error }

pub struct FramePlane { pub data: Vec<u8>, pub stride: u64, pub rows: u64 }
pub linear struct DecodedVideoFrame
pub fn DecodedVideoFrame.from_planes(format: StreamFormat, move planes: Vec<FramePlane>, timestamp_us: u64) -> DecodedVideoFrame
pub fn DecodedVideoFrame.format(f: DecodedVideoFrame) -> StreamFormat
pub fn DecodedVideoFrame.timestamp_us(f: DecodedVideoFrame) -> u64
pub fn DecodedVideoFrame.planes(f: DecodedVideoFrame) -> [FramePlane]
pub fn DecodedVideoFrame.is_gpu_only(f: DecodedVideoFrame) -> bool
pub fn DecodedVideoFrame.is_vulkan(f: DecodedVideoFrame) -> bool
pub fn DecodedVideoFrame.download_nv12(f: DecodedVideoFrame) -> Vec<FramePlane> needs { Host } fails { Error }
pub fn DecodedVideoFrame.release(move f: DecodedVideoFrame) needs { Host }

pub enum DecoderBackend { MediaCodec, Vulkan, Cuda, VaApi, V4l2, Ffmpeg }
pub enum DecoderPreference { MediaCodecOnly, Automatic, HardwareOnly, VulkanOnly, CudaOnly, VaApiThenV4l2, V4l2ThenVaApi, VaApiOnly, V4l2Only, SoftwareOnly }
pub enum LifecycleState { Starting, Running, Reconfiguring, Stopping, Stopped, Failed }
pub enum PushOutcome { Queued, DroppedOldest, Paused, AudioDisabled }
pub enum AudioBackend { PipeWire, Alsa }
pub enum AudioBackendPreference { PipeWireThenAlsa, AlsaThenPipeWire, PipeWireOnly, AlsaOnly }
pub struct AudioConfig {
    pub sample_rate: u32
    pub channels: u8
    pub queue_depth: u64
    pub preference: AudioBackendPreference
    pub alsa_device: str
    pub output_device: str
}
pub fn AudioConfig.default() -> AudioConfig
pub struct SessionConfig {
    pub codec: VideoCodec
    pub stream_format: StreamFormat
    pub decoder_preference: DecoderPreference
    pub embedded_presentation: bool
    pub v4l2_device: Option<str>
    pub mediacodec_socket: Option<str>
    pub encoded_queue_depth: u64
    pub decoded_queue_depth: u64
    pub audio: Option<AudioConfig>
}
pub fn SessionConfig.new(stream_format: StreamFormat) -> SessionConfig
pub enum BackendEvent {
    StateChanged { state: LifecycleState }
    DecoderSelected { backend: DecoderBackend }
    DecoderChanged { from: DecoderBackend, to: DecoderBackend, reason: str }
    AudioSelected { backend: AudioBackend }
    AudioDecodeError { message: str, consecutive: u32 }
    AudioOutputError { backend: AudioBackend, message: str }
    AudioOutputRecovered { from: AudioBackend, to: AudioBackend }
    AudioUnavailable { backend: AudioBackend, reason: str, rejected: u64 }
    FormatChanged { format: StreamFormat }
    NeedKeyframe
    QueueOverflow { media: str, count: u64 }
    DeviceLost { subsystem: Subsystem, reason: str }
    Error { message: str }
}
pub struct DecodeStagePercentiles { pub p50_us: u64, pub p95_us: u64, pub max_us: u64 }
pub struct DecodeTimings {
    pub call: Option<DecodeStagePercentiles>
    pub residence: Option<DecodeStagePercentiles>
    pub call_window_samples: u64
    pub residence_window_samples: u64
    pub submissions_total: u64
    pub outputs_total: u64
    pub output_calls_total: u64
    pub last_submission_at: Option<std.time.Instant>
    pub last_output_at: Option<std.time.Instant>
    pub in_flight: u64
    pub oldest_in_flight_at: Option<std.time.Instant>
    pub epoch: u64
    pub epoch_started_at: Option<std.time.Instant>
    pub unmatched_outputs: u64
    pub unmatched_submissions: u64
    pub duplicate_timestamps: u64
}
pub fn DecodeTimings.has_observable_state(t: DecodeTimings) -> bool

pub linear struct LinuxSession
pub fn LinuxSession.start(move config: SessionConfig, move vulkan_device: Option<SharedVulkanDevice>, move audio_muted: Option<Shared<std.sync.Atomic<bool>>>) -> LinuxSession needs { Host } fails { Error }
pub fn LinuxSession.start_with_output_notifications(move config: SessionConfig, move vulkan_device: Option<SharedVulkanDevice>, move audio_muted: Option<Shared<std.sync.Atomic<bool>>>) -> (LinuxSession, std.sync.Channel<()>) needs { Host } fails { Error }
pub fn LinuxSession.decode_timings(s: LinuxSession) -> DecodeTimings needs { Host }
pub fn LinuxSession.submit_video(s: LinuxSession, move frame: EncodedVideoFrame) -> PushOutcome needs { Host } fails { Error }
pub fn LinuxSession.submit_audio(s: LinuxSession, move packet: AudioPacket) -> PushOutcome needs { Host } fails { Error }
pub fn LinuxSession.set_paused(s: LinuxSession, paused: bool) needs { Host } fails { Error }
pub fn LinuxSession.try_recv_frame(s: LinuxSession) -> Option<DecodedVideoFrame> needs { Host }
pub fn LinuxSession.try_recv_latest_frame(s: LinuxSession) -> Option<(DecodedVideoFrame, u64)> needs { Host }
pub fn LinuxSession.try_recv_event(s: LinuxSession) -> Option<BackendEvent> needs { Host }
pub fn LinuxSession.notify_output(s: LinuxSession)
pub fn LinuxSession.stop(move s: LinuxSession) needs { Host } fails { Error }

pub struct VulkanDeviceInfo { pub instance: u64, pub physical_device: u64, pub device: u64, pub graphics_queue: u64, pub graphics_queue_family_index: u32, pub graphics_queue_index: u32, pub api_version: u32 }
pub linear struct SharedVulkanDevice
pub fn SharedVulkanDevice.create() -> SharedVulkanDevice needs { Host } fails { Error }
pub fn SharedVulkanDevice.share(d: SharedVulkanDevice) -> SharedVulkanDevice
pub fn SharedVulkanDevice.release(move d: SharedVulkanDevice) needs { Host }
pub fn SharedVulkanDevice.info(d: SharedVulkanDevice) -> VulkanDeviceInfo
pub fn SharedVulkanDevice.codec_format_support(d: SharedVulkanDevice, codec: VideoCodec, pixel_format: PixelFormat) -> bool
pub fn SharedVulkanDevice.max_decode_dimensions(d: SharedVulkanDevice, codec: VideoCodec) -> Option<(u32, u32)>
pub fn SharedVulkanDevice.supports_format(d: SharedVulkanDevice, codec: VideoCodec, pixel_format: PixelFormat, width: u32, height: u32) -> bool

pub struct VulkanRenderDevice { pub instance: u64, pub physical_device: u64, pub device: u64, pub queue: u64, pub queue_family: u32, pub dmabuf_import_enabled: bool, pub dmabuf_buffer_import_enabled: bool }
pub enum LinuxTextureColorSpace { Sdr709, Pq2020, Hlg2020 }
pub enum GpuTextureFormat { Rgba8, Rgb10A2, Rgba16Float }
pub struct RecordedGpuFrame { pub slot: u32, pub generation: u64, pub image: u64, pub image_view: u64, pub texture_format: GpuTextureFormat, pub width: u32, pub height: u32, pub timestamp_us: u64, pub color_space: LinuxTextureColorSpace }
pub linear struct LinuxGpuFrameProducer
pub fn LinuxGpuFrameProducer.new(slot_count: u32) -> LinuxGpuFrameProducer fails { Error }
pub fn LinuxGpuFrameProducer.frame(p: LinuxGpuFrameProducer, move frame: DecodedVideoFrame) -> LinuxGpuFrame needs { Host } fails { Error }
pub fn LinuxGpuFrameProducer.share(p: LinuxGpuFrameProducer) -> LinuxGpuFrameProducer
pub fn LinuxGpuFrameProducer.release(move p: LinuxGpuFrameProducer) needs { Host }
pub linear struct LinuxGpuRenderResources
pub fn LinuxGpuRenderResources.same(a: LinuxGpuRenderResources, b: LinuxGpuRenderResources) -> bool
pub fn LinuxGpuRenderResources.share(r: LinuxGpuRenderResources) -> LinuxGpuRenderResources
pub fn LinuxGpuRenderResources.retire(r: LinuxGpuRenderResources) needs { Host } fails { Error }
pub fn LinuxGpuRenderResources.release(move r: LinuxGpuRenderResources) needs { Host }
pub linear struct LinuxGpuFrame
pub fn LinuxGpuFrame.width(f: LinuxGpuFrame) -> u32
pub fn LinuxGpuFrame.height(f: LinuxGpuFrame) -> u32
pub fn LinuxGpuFrame.sequence(f: LinuxGpuFrame) -> u64
pub fn LinuxGpuFrame.presentation_time_ns(f: LinuxGpuFrame) -> u64
pub fn LinuxGpuFrame.render_resources(f: LinuxGpuFrame) -> LinuxGpuRenderResources
pub fn LinuxGpuFrame.record(f: LinuxGpuFrame, device: VulkanRenderDevice, command_buffer: u64, frame_slot: u32) -> RecordedGpuFrame needs { Host } fails { Error }
pub fn LinuxGpuFrame.release(move f: LinuxGpuFrame) needs { Host }

pub enum NativeSurface { X11 { display: u64, window: u64, screen: i32 }, Wayland { display: u64, surface: u64 } }
pub linear struct VulkanPresenter
pub fn VulkanPresenter.new(target: NativeSurface, width: u32, height: u32) -> VulkanPresenter needs { Host } fails { Error }
pub fn VulkanPresenter.new_for_vulkan_video(target: NativeSurface, width: u32, height: u32, frame: DecodedVideoFrame) -> VulkanPresenter needs { Host } fails { Error }
pub fn VulkanPresenter.matches_vulkan_video_device(p: VulkanPresenter, frame: DecodedVideoFrame) -> bool
pub fn VulkanPresenter.extent(p: VulkanPresenter) -> (u32, u32)
pub fn VulkanPresenter.reconfigure(mut p: VulkanPresenter, width: u32, height: u32) needs { Host } fails { Error }
pub fn VulkanPresenter.present(mut p: VulkanPresenter, frame: DecodedVideoFrame) -> bool needs { Host } fails { Error }
pub fn VulkanPresenter.release(move p: VulkanPresenter) needs { Host }

pub struct BackendCapability { pub name: str, pub available: bool, pub detail: str, pub max_decode_dimensions: Option<(u32, u32)> }
pub struct PresentationCapability { pub available: bool, pub api: str, pub window_systems: Vec<str>, pub detail: str }
pub fn probe_video_capabilities() -> (Vec<BackendCapability>, PresentationCapability) needs { Host }
pub struct VaapiColorSupport { pub eight_bit_420: bool, pub ten_bit_420: bool }
pub fn vaapi_color_support(codec: VideoCodec) -> VaapiColorSupport needs { Host }
pub const MEDIACODEC_MAX_WIDTH: u32 = 2560
pub const MEDIACODEC_MAX_HEIGHT: u32 = 1440
pub struct ProbeError { pub message: str }
pub fn probe_mediacodec() -> str needs { Host } fails { ProbeError }
pub struct AudioOutputDevice { pub id: str, pub name: str }
pub fn audio_output_devices() -> Vec<AudioOutputDevice> needs { Host } fails { Error }
```

Notes:

- `Host` holds no `std.Unsafe`, so a `std.sys.Thread` may capture it. The root that provides it still
  writes `provide { std.Unsafe } { provide { platform_linux.Host } { .. } }`.
- `platform` builds a `DecodedVideoFrame` only from CPU planes, for its tests. `from_planes` checks nothing;
  `validate` does. The DMA-BUF and Vulkan parts stay private. The Rust
  field reads became the accessors above. `is_gpu_only` is true when the frame has a DMA-BUF or a
  Vulkan image and no CPU planes. `is_vulkan` matches Rust's `frame.vulkan.is_some()`.
- `SessionConfig` and `AudioConfig` lost their handle fields, `vulkan_device` and `muted`. They are
  separate arguments of `start`, so a config is plain data.
- `LinuxSession` is used from the submit and publisher threads behind one mutex in `platform`, so it
  must be `Portable`. `stop` consumes it.
- `Drop` for `LinuxSession` is `stop`; there is no separate `release`.
- `start_with_output_notifications` returns the `Channel` itself, where Rust returned the receiver. In
  Blood a `Receiver` stops working once its `Channel` is released, so the caller must own the channel.
  Wait with `recv_timeout`, and `release` it after `stop`.
- A trap in a decoder cannot be caught. `submit_video` notices the dead worker, reports
  `worker thread panicked: video` and fails the session, where Rust moved to the next decoder.
