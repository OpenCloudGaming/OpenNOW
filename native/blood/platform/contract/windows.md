# `platform_windows`

```blood
pub bundle Host

pub const ADAPTIVE_VIDEO_QUEUE_CAPACITY: u64 = 7
pub const MAX_DECODE_WIDTH: u32 = 4096
pub const MAX_DECODE_HEIGHT: u32 = 2304
pub enum LifecycleState { Starting, Running, Reconfiguring, Recovering, Stopping, Stopped, Failed }
pub enum Subsystem { VideoDecode, VideoPresentation, Audio }
pub enum WindowsGraphicsApi { D3d11, D3d12 }
pub enum WindowsDecoderMode { Hardware, Software }
pub struct WindowsAdapterLuid
pub fn WindowsAdapterLuid.new(raw: u64) -> Option<WindowsAdapterLuid>
pub fn WindowsAdapterLuid.get(l: WindowsAdapterLuid) -> u64
pub struct AdapterError { pub message: str }
pub fn d3d11_adapter_luid(device: u64) -> WindowsAdapterLuid needs { Host } fails { AdapterError }
pub enum BackendError {
    UnsupportedPlatform
    InvalidConfig { message: str }
    InvalidFrame { message: str }
    NotRunning { state: LifecycleState }
    Startup { message: str }
    Reconfigure { message: str }
    DeviceLost { subsystem: Subsystem, message: str }
    WorkerDisconnected
}
pub fn BackendError.message(e: BackendError) -> str

pub enum VideoCodec { H264, H265, Av1 }
pub enum VideoPixelFormat { Nv12, P010, Ayuv, Y410 }
pub enum VideoChromaFormat { Cs420, Cs444 }
pub enum VideoChromaSiting { Left, TopLeft }
pub enum VideoTransferFunction { Sdr, Pq, Hlg }
pub enum VideoColorPrimaries { Bt709, Bt2020 }
pub enum VideoColorMatrix { Bt601, Bt709, Bt2020 }
pub struct VideoFormat {
    pub codec: VideoCodec
    pub width: u32
    pub height: u32
    pub frame_rate_numerator: u32
    pub frame_rate_denominator: u32
    pub average_bitrate: u32
    pub pixel_format: VideoPixelFormat
    pub chroma_format: VideoChromaFormat
    pub chroma_siting: VideoChromaSiting
    pub full_range: bool
    pub transfer_function: VideoTransferFunction
    pub color_primaries: VideoColorPrimaries
    pub color_matrix: VideoColorMatrix
}
pub struct AudioFormat { pub sample_rate: u32, pub channels: u16 }
pub struct Bounds { pub x: i32, pub y: i32, pub width: u32, pub height: u32 }
pub struct WindowHandle
pub fn WindowHandle.new(raw: i64) -> Option<WindowHandle>
pub fn WindowHandle.get(h: WindowHandle) -> i64
pub struct ExistingWindow { pub hwnd: WindowHandle }
pub struct OwnedWindow { pub parent: Option<WindowHandle>, pub bounds: Bounds, pub visible: bool }
pub enum SurfaceTarget { Existing { window: ExistingWindow }, Owned { window: OwnedWindow } }
pub struct EncodedVideoFrame { pub codec: VideoCodec, pub data: Vec<u8>, pub timestamp_100ns: i64, pub duration_100ns: i64, pub key_frame: bool, pub reset_decoder: bool }
pub struct PcmFrame { pub samples: Vec<f32>, pub format: AudioFormat }
pub struct BackendConfig { pub video: VideoFormat, pub audio: AudioFormat, pub surface: SurfaceTarget, pub video_queue_capacity: u64, pub audio_queue_capacity: u64 }
pub enum BackendEvent {
    StateChanged { state: LifecycleState }
    FirstFramePresented
    QueueOverflow { subsystem: Subsystem }
    VideoFormatChanged { format: VideoFormat }
    DeviceLost { subsystem: Subsystem, message: str }
    DeviceRecovered { subsystem: Subsystem }
    KeyFrameRequired
    Fatal { error: BackendError }
}
pub struct CapabilityProbe {
    pub available: bool
    pub h264_hardware_decode: bool
    pub h265_hardware_decode: bool
    pub av1_hardware_decode: bool
    pub h265_hdr: bool
    pub av1_hdr: bool
    pub h265_10bit: bool
    pub av1_10bit: bool
    pub h265_444: bool
    pub h265_10bit_444: bool
    pub h265_hdr_444: bool
    pub h264_software_decode: bool
    pub h265_software_decode: bool
    pub av1_software_decode: bool
    pub d3d11_presentation: bool
    pub wasapi_render: bool
    pub reason: Option<str>
}
pub fn CapabilityProbe.supports_format(p: CapabilityProbe, codec: VideoCodec, pixel_format: VideoPixelFormat, hdr: bool) -> bool
pub fn CapabilityProbe.supports_hdr(p: CapabilityProbe, codec: VideoCodec) -> bool
pub fn CapabilityProbe.bundled_backend_available(p: CapabilityProbe) -> bool
pub fn CapabilityProbe.software_backend_available(p: CapabilityProbe) -> bool
pub fn graphics_adapter_capabilities(active_luid: Option<u64>) -> Vec<protocol.GraphicsAdapterCapability> needs { Host }

pub enum PushOutcome { Queued, DroppedOldest, Backpressured, Paused }
pub enum CompressedAdmit { Append, ReplaceWithKeyframe { dropped: u64 }, PreserveQueuedKeyframe, DiscardChain { dropped: u64 } }
pub fn admit_compressed_frame(len: u64, capacity: u64, incoming_is_keyframe: bool, queue_has_keyframe: bool) -> CompressedAdmit
pub enum ReferenceGap { Intact, BehindQueuedKeyframe, KeyframeRequested }
pub enum GapAdmit { Admit, Discard, DiscardAndRequestKeyframe }
pub fn ReferenceGap.admit(mut g: ReferenceGap, incoming_is_keyframe: bool, queue_has_keyframe: () -> bool) -> GapAdmit
pub fn ReferenceGap.record(mut g: ReferenceGap, admitted: CompressedAdmit)

pub linear struct WindowsBackend
pub fn WindowsBackend.probe_for(api: WindowsGraphicsApi, adapter_luid: Option<WindowsAdapterLuid>) -> CapabilityProbe needs { Host }
pub fn WindowsBackend.start_for_mode(api: WindowsGraphicsApi, mode: WindowsDecoderMode, config: BackendConfig, move audio_muted: Shared<std.sync.Atomic<bool>>) -> WindowsBackend needs { Host } fails { BackendError }
pub fn WindowsBackend.share(b: WindowsBackend) -> WindowsBackend
pub fn WindowsBackend.release(move b: WindowsBackend) needs { Host }
pub fn WindowsBackend.state(b: WindowsBackend) -> LifecycleState
pub fn WindowsBackend.presented_frames(b: WindowsBackend) -> u64
pub fn WindowsBackend.submit_video(b: WindowsBackend, move frame: EncodedVideoFrame) -> PushOutcome needs { Host } fails { BackendError }
pub fn WindowsBackend.submit_audio(b: WindowsBackend, move frame: PcmFrame) -> PushOutcome needs { Host } fails { BackendError }
pub fn WindowsBackend.set_surface(b: WindowsBackend, surface: SurfaceTarget) needs { Host } fails { BackendError }
pub fn WindowsBackend.set_paused(b: WindowsBackend, paused: bool) needs { Host } fails { BackendError }
pub fn WindowsBackend.try_event(b: WindowsBackend) -> Option<BackendEvent>
pub fn WindowsBackend.stop(b: WindowsBackend) needs { Host }

pub struct AdoptedD3d11Context { pub device: u64, pub immediate_context: u64 }
pub enum D3d11TextureFormat { Rgba8, Rgb10A2 }
pub enum D3d11ColorSpace { Sdr709, Pq2020, Hlg2020 }
pub struct D3d11RecordedFrame { pub texture: u64, pub texture_format: D3d11TextureFormat, pub color_space: D3d11ColorSpace, pub width: u32, pub height: u32, pub frame_slot: u32, pub generation: u64, pub presentation_time_ns: u64 }
pub linear struct D3d11FrameSubmitter
pub fn D3d11FrameSubmitter.submit_video(s: D3d11FrameSubmitter, move frame: EncodedVideoFrame) -> PushOutcome fails { BackendError }
pub fn D3d11FrameSubmitter.holds_keyframe(s: D3d11FrameSubmitter) -> bool
pub fn D3d11FrameSubmitter.release(move s: D3d11FrameSubmitter)
pub linear struct D3d11FrameProducer
pub fn D3d11FrameProducer.new(adopted: AdoptedD3d11Context, format: VideoFormat, decoder_mode: WindowsDecoderMode, move frame_ready: std.sync.Sink<()>) -> (D3d11FrameProducer, D3d11FrameSubmitter) needs { Host } fails { BackendError }
pub fn D3d11FrameProducer.acquire_latest(p: D3d11FrameProducer) -> Option<D3d11Frame> needs { Host } fails { BackendError }
pub fn D3d11FrameProducer.try_event(p: D3d11FrameProducer) -> Option<BackendEvent>
pub fn D3d11FrameProducer.release(move p: D3d11FrameProducer) needs { Host }
pub linear struct D3d11Frame
pub fn D3d11Frame.format(f: D3d11Frame) -> VideoFormat
pub fn D3d11Frame.width(f: D3d11Frame) -> u32
pub fn D3d11Frame.height(f: D3d11Frame) -> u32
pub fn D3d11Frame.sequence(f: D3d11Frame) -> u64
pub fn D3d11Frame.presentation_time_ns(f: D3d11Frame) -> u64
pub fn D3d11Frame.record(f: D3d11Frame, adopted: AdoptedD3d11Context, frame_slot: u32) -> D3d11RecordedFrame needs { Host } fails { BackendError }
pub fn D3d11Frame.release(move f: D3d11Frame) needs { Host }
```

Notes:

- The pure parts (`VideoFormat.validate`, the queue and gap rules, `CapabilityProbe`) must work on every
  target, because `platform`'s tests use them on Linux.
- `frame_rate_numerator` and `frame_rate_denominator` were `NonZeroU32`. Reject zero in `validate`.
- `D3d11FrameProducer` signals `frame_ready` after each decoded frame reaches its own queue. A decoder
  thread that is stuck in a driver keeps its sink after `release`, so never wait for that channel to close.
- `MAX_DECODE_*` and `graphics_adapter_capabilities` answer on every target, as in Rust.
