# `platform_macos`

```blood
pub bundle Host

pub enum BackendSubsystem { VideoToolbox, Metal, AudioWorker }
pub fn BackendSubsystem.name(s: BackendSubsystem) -> str
pub struct BackendFailure { pub subsystem: BackendSubsystem, pub message: str }
pub struct VideoDecodeLoss { pub status: Option<i32> }
pub struct BackendError
pub fn BackendError.message(e: BackendError) -> str
pub struct FormatError
pub fn FormatError.message(e: FormatError) -> str

pub enum H264Framing { AnnexB, Avcc }
pub enum VideoColorSpace { Bt601, Bt709, Bt2020 }
pub enum VideoChroma { Yuv420, Yuv444 }
pub enum VideoTransfer { Sdr, Pq }
pub enum VideoBitDepth { Eight, Ten }
pub enum MetalFrameFormat { Rgba8Unorm, Rgb10a2Unorm, Rgba16Float }
pub struct FrameTiming { pub presentation_value: i64, pub duration_value: i64, pub timescale: i32 }
pub struct H264ParameterSets
pub fn H264ParameterSets.new(sequence: [u8], picture: [u8]) -> H264ParameterSets fails { FormatError }
pub fn H264ParameterSets.sequence(p: H264ParameterSets) -> [u8]
pub fn H264ParameterSets.picture(p: H264ParameterSets) -> [u8]
pub struct H265ParameterSets
pub fn H265ParameterSets.new(video: [u8], sequence: [u8], picture: [u8]) -> H265ParameterSets fails { FormatError }
pub fn H265ParameterSets.video(p: H265ParameterSets) -> [u8]
pub fn H265ParameterSets.sequence(p: H265ParameterSets) -> [u8]
pub fn H265ParameterSets.picture(p: H265ParameterSets) -> [u8]
pub struct H264Format { pub parameter_sets: H264ParameterSets, pub color_space: VideoColorSpace, pub bit_depth: VideoBitDepth, pub chroma: VideoChroma, pub transfer: VideoTransfer }
pub fn H264Format.new(move parameter_sets: H264ParameterSets, color_space: VideoColorSpace) -> H264Format
pub struct H265Format { pub parameter_sets: H265ParameterSets, pub color_space: VideoColorSpace, pub bit_depth: VideoBitDepth, pub chroma: VideoChroma, pub transfer: VideoTransfer }
pub struct Av1Format
pub fn Av1Format.new(codec_configuration: [u8], width: u32, height: u32, color_space: VideoColorSpace) -> Av1Format fails { FormatError }
pub fn Av1Format.with_transfer(move f: Av1Format, transfer: VideoTransfer) -> Av1Format
pub enum VideoFormat { H264 { format: H264Format }, H265 { format: H265Format }, Av1 { format: Av1Format } }
pub struct AudioFormat { pub sample_rate: u32, pub channels: u8 }
pub struct QueueLimits
pub fn QueueLimits.default() -> QueueLimits
pub struct ScreenRect { pub x: f64, pub y: f64, pub width: f64, pub height: f64 }
pub struct OwnedOverlayConfig { pub screen_rect: ScreenRect, pub visible: bool }
pub struct BorrowedNsView
pub fn BorrowedNsView.from_raw(view: u64) -> Option<BorrowedNsView>
pub fn BorrowedNsView.as_ptr(v: BorrowedNsView) -> u64
pub struct WindowSurfaceConfig
pub enum SurfaceTarget { OwnedOverlay { config: OwnedOverlayConfig }, NsView { view: BorrowedNsView }, NsWindow { config: WindowSurfaceConfig } }
pub struct BackendConfig { pub surface: SurfaceTarget, pub video: VideoFormat, pub audio: AudioFormat, pub audio_output_device: Option<str>, pub queues: QueueLimits }
pub struct EmbeddedBackendConfig { pub video: VideoFormat, pub audio: AudioFormat, pub audio_output_device: Option<str>, pub queues: QueueLimits }

pub enum SubmitOutcome { Accepted, ReplacedOldest, Backpressured, Paused }
pub struct BackendStats {
    pub video_submitted: u64
    pub video_submitted_bytes: u64
    pub video_backpressured: u64
    pub video_decoded: u64
    pub video_decode_errors: u64
    pub video_frames_dropped: u64
    pub video_decoded_queue_dropped: u64
    pub video_metal_submitted: u64
    pub video_metal_completed: u64
    pub video_display_underflows: u64
    pub video_scanout_skipped: u64
    pub video_presented: u64
    pub video_present_errors: u64
    pub opus_submitted: u64
    pub opus_packets_dropped: u64
    pub opus_decode_errors: u64
    pub pcm_samples_dropped: u64
    pub pcm_underrun_frames: u64
}
pub linear struct StreamSink
pub fn StreamSink.share(s: StreamSink) -> StreamSink
pub fn StreamSink.release(move s: StreamSink) needs { Host }
pub fn StreamSink.submit_h264(s: StreamSink, access_unit: [u8], framing: H264Framing, timing: FrameTiming) -> SubmitOutcome needs { Host } fails { BackendError }
pub fn StreamSink.submit_h265(s: StreamSink, access_unit: [u8], framing: H264Framing, timing: FrameTiming) -> SubmitOutcome needs { Host } fails { BackendError }
pub fn StreamSink.submit_av1(s: StreamSink, temporal_unit: [u8], timing: FrameTiming) -> SubmitOutcome needs { Host } fails { BackendError }
pub fn StreamSink.submit_opus(s: StreamSink, packet: [u8]) -> SubmitOutcome needs { Host } fails { BackendError }
pub fn StreamSink.reconfigure_h264(s: StreamSink, move format: H264Format) needs { Host } fails { BackendError }
pub fn StreamSink.reconfigure_h265(s: StreamSink, move format: H265Format) needs { Host } fails { BackendError }
pub fn StreamSink.reconfigure_av1(s: StreamSink, move format: Av1Format) needs { Host } fails { BackendError }
pub fn StreamSink.reconfigure_audio(s: StreamSink, format: AudioFormat) needs { Host } fails { BackendError }
pub fn StreamSink.stats(s: StreamSink) -> BackendStats
pub fn StreamSink.pop_video_decode_loss(s: StreamSink) -> Option<VideoDecodeLoss>
pub fn StreamSink.fatal_failure(s: StreamSink) -> Option<BackendFailure>

pub linear struct MacOsBackend
pub fn MacOsBackend.start(move config: BackendConfig, move audio_muted: Shared<std.sync.Atomic<bool>>) -> MacOsBackend needs { Host } fails { BackendError }
pub fn MacOsBackend.start_embedded(move config: EmbeddedBackendConfig, move audio_muted: Shared<std.sync.Atomic<bool>>, move frame_ready: std.sync.Sink<()>) -> MacOsBackend needs { Host } fails { BackendError }
pub fn MacOsBackend.sink(b: MacOsBackend) -> StreamSink
pub fn MacOsBackend.frame_producer(b: MacOsBackend) -> Option<EmbeddedFrameProducer>
pub fn MacOsBackend.update_owned_overlay(mut b: MacOsBackend, config: OwnedOverlayConfig) needs { Host } fails { BackendError }
pub fn MacOsBackend.refresh_overlay_ordering(mut b: MacOsBackend) needs { Host } fails { BackendError }
pub fn MacOsBackend.stats(b: MacOsBackend) -> BackendStats
pub fn MacOsBackend.fatal_failure(b: MacOsBackend) -> Option<BackendFailure>
pub fn MacOsBackend.set_paused(mut b: MacOsBackend, paused: bool) needs { Host } fails { BackendError }
pub fn MacOsBackend.stop(move b: MacOsBackend) needs { Host }

pub struct AdoptedMetalContext { pub device: u64, pub command_buffer: u64, pub upscale_width: u32, pub upscale_height: u32, pub upscale_sharpness: u32, pub upscale_denoise: u32 }
pub struct MetalRecordedFrame { pub texture: u64, pub format: MetalFrameFormat, pub color_space: VideoColorSpace, pub transfer: VideoTransfer, pub width: u32, pub height: u32, pub frame_slot: u32, pub generation: u64, pub presentation_time_ns: u64 }
pub linear struct EmbeddedFrameProducer
pub fn EmbeddedFrameProducer.share(p: EmbeddedFrameProducer) -> EmbeddedFrameProducer
pub fn EmbeddedFrameProducer.acquire_latest(p: EmbeddedFrameProducer) -> Option<MetalFrame>
pub fn EmbeddedFrameProducer.release(move p: EmbeddedFrameProducer) needs { Host }
pub linear struct MetalFrame
pub fn MetalFrame.width(f: MetalFrame) -> u32
pub fn MetalFrame.height(f: MetalFrame) -> u32
pub fn MetalFrame.sequence(f: MetalFrame) -> u64
pub fn MetalFrame.presentation_time_ns(f: MetalFrame) -> u64
pub fn MetalFrame.record(f: MetalFrame, adopted: AdoptedMetalContext, frame_slot: u32) -> MetalRecordedFrame needs { Host } fails { BackendError }
pub fn MetalFrame.release(move f: MetalFrame) needs { Host }

pub fn probe_h264_hardware() -> bool needs { Host }
pub fn probe_h265_hardware() -> bool needs { Host }
pub fn probe_av1_hardware() -> bool needs { Host }
pub fn probe_h265_444_ten_bit_hardware() -> bool needs { Host }
pub fn probe_h265_hdr_hardware() -> bool needs { Host }
pub fn probe_h265_hdr_444_hardware() -> bool needs { Host }
pub fn pump_app_events() needs { Host }
pub fn activate_stream_application() needs { Host }
pub struct AudioOutputDevice { pub id: str, pub name: str }
pub fn audio_output_devices() -> Vec<AudioOutputDevice> needs { Host } fails { BackendError }
```

Notes:

- `start_embedded_with_publisher(config, publish)` became `start_embedded` with `frame_ready`. The
  VideoToolbox callback stores the frame in the `LatestMailbox` you already have, counts a replaced frame
  as today, and signals. `platform` then calls `EmbeddedFrameProducer.acquire_latest`.
- `BackendError` and `FormatError` may be enums with the Rust variants; `platform` only calls `message`.
- `audio_muted` moved out of the config structs, so a config is plain data.
