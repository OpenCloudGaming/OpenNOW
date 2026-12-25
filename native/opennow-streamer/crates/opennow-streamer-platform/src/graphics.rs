use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphicsApi {
    D3d11,
    Vulkan,
    Metal,
    OpenGl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphicsTextureFormat {
    Rgba8,
    Rgb10A2,
    Rgba16Float,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum GraphicsColorSpace {
    #[default]
    Sdr709,
    Pq2020,
    Hlg2020,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsContext {
    pub api: GraphicsApi,
    pub instance: usize,
    pub physical_device: usize,
    pub device: usize,
    pub queue: usize,
    pub queue_family_index: u32,
    pub vulkan_dmabuf_import_enabled: bool,
    pub vulkan_dmabuf_buffer_import_enabled: bool,
}

impl GraphicsContext {
    fn validate(self) -> Result<Self, GraphicsRuntimeError> {
        if self.device == 0 || self.queue == 0 {
            return Err(GraphicsRuntimeError::InvalidContext(
                "the graphics device and queue must be non-null",
            ));
        }
        if self.api == GraphicsApi::Vulkan && (self.instance == 0 || self.physical_device == 0) {
            return Err(GraphicsRuntimeError::InvalidContext(
                "Vulkan requires non-null instance and physical-device handles",
            ));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsRecordCommand {
    pub command_buffer: usize,
    pub frame_slot: u32,
    pub upscale_width: u32,
    pub upscale_height: u32,
    pub upscale_sharpness: u32,
    pub upscale_denoise: u32,
}

impl GraphicsRecordCommand {
    fn validate(self) -> Result<Self, GraphicsRuntimeError> {
        if self.command_buffer == 0 {
            return Err(GraphicsRuntimeError::InvalidRenderCommand(
                "the command buffer must be non-null",
            ));
        }
        if (self.upscale_width == 0) != (self.upscale_height == 0)
            || self.upscale_width > 16384
            || self.upscale_height > 16384
        {
            return Err(GraphicsRuntimeError::InvalidRenderCommand(
                "upscale dimensions must both be zero or between 1 and 16384",
            ));
        }
        if self.upscale_sharpness > 15 || self.upscale_denoise > 20 {
            return Err(GraphicsRuntimeError::InvalidRenderCommand(
                "upscale sharpness must be between 0 and 15 and denoise between 0 and 20",
            ));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsRecordedFrame {
    pub resource: u64,
    pub resource_view: u64,
    pub texture_format: GraphicsTextureFormat,
    pub color_space: GraphicsColorSpace,
    pub width: u32,
    pub height: u32,
    pub frame_slot: u32,
    pub generation: u64,
    pub presentation_time_ns: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsFrameInfo {
    pub width: u32,
    pub height: u32,
    pub sequence: u64,
    pub presentation_time_ns: u64,
}

/// A bootstrap frame can initialize an asynchronous decoder on the render
/// thread without having decoded output yet. This is not a render failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphicsFrameError {
    NotReady,
    Unsupported(String),
    Failed(String),
}

impl From<String> for GraphicsFrameError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

pub trait GraphicsRenderResources: Send + Sync + 'static {
    /// Releases borrowed-device state on the render thread after host submission
    /// has drained. Even on error, no subsequent drop may use the retired device.
    fn retire(&self) -> Result<(), String>;
}

#[derive(Clone, Copy)]
pub struct Nv12Plane {
    pub fd: i32,
    pub offset: i32,
    pub pitch: i32,
    pub modifier: u64,
}

pub struct Nv12DmaBuf {
    pub planes: [Nv12Plane; 2],
    pub matrix: u32,
    pub full_range: bool,
    pub chroma_offset: [f32; 2],
}

pub trait GraphicsFrame: Send + Sync + 'static {
    fn info(&self) -> GraphicsFrameInfo;

    fn nv12_dmabuf(&self) -> Option<Nv12DmaBuf> {
        None
    }

    fn acquire(
        &self,
        _context: GraphicsContext,
    ) -> Result<Option<Arc<dyn GraphicsFrame>>, GraphicsFrameError> {
        Ok(None)
    }

    fn render_resources(&self) -> Option<Arc<dyn GraphicsRenderResources>> {
        None
    }

    fn record(
        &self,
        context: GraphicsContext,
        command: GraphicsRecordCommand,
    ) -> Result<GraphicsRecordedFrame, GraphicsFrameError>;
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
impl GraphicsRenderResources for opennow_streamer_platform_linux::LinuxGpuRenderResources {
    fn retire(&self) -> Result<(), String> {
        self.retire().map_err(|error| error.to_string())
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
impl GraphicsFrame for opennow_streamer_platform_linux::LinuxGpuFrame {
    fn nv12_dmabuf(&self) -> Option<Nv12DmaBuf> {
        use opennow_streamer_platform_linux::{ChromaLocation, ColorMatrix, ColorRange};
        let (objects, planes, format) = self.nv12_dmabuf()?;
        let plane = |index: usize| {
            Some(Nv12Plane {
                fd: objects[index].fd,
                offset: i32::try_from(planes[index].offset).ok()?,
                pitch: i32::try_from(planes[index].pitch).ok()?,
                modifier: objects[index].format_modifier,
            })
        };
        Some(Nv12DmaBuf {
            planes: [plane(0)?, plane(1)?],
            matrix: match format.color_matrix {
                ColorMatrix::Bt601 => 0,
                ColorMatrix::Bt709 => 1,
                ColorMatrix::Bt2020 => 2,
            },
            full_range: format.color_range == ColorRange::Full,
            chroma_offset: [
                if format.chroma_location == ChromaLocation::Center {
                    0.0
                } else {
                    0.5 / format.width as f32
                },
                if format.chroma_location == ChromaLocation::TopLeft {
                    0.5 / format.height as f32
                } else {
                    0.0
                },
            ],
        })
    }

    fn render_resources(&self) -> Option<Arc<dyn GraphicsRenderResources>> {
        Some(self.render_resources())
    }

    fn info(&self) -> GraphicsFrameInfo {
        GraphicsFrameInfo {
            width: self.width(),
            height: self.height(),
            sequence: self.sequence(),
            presentation_time_ns: self.presentation_time_ns(),
        }
    }

    fn record(
        &self,
        context: GraphicsContext,
        command: GraphicsRecordCommand,
    ) -> Result<GraphicsRecordedFrame, GraphicsFrameError> {
        if context.api != GraphicsApi::Vulkan {
            return Err("a Linux decoded frame requires a Vulkan graphics context"
                .to_owned()
                .into());
        }
        let frame = unsafe {
            self.record(
                opennow_streamer_platform_linux::VulkanRenderDevice {
                    instance: context.instance,
                    physical_device: context.physical_device,
                    device: context.device,
                    queue: context.queue,
                    queue_family: context.queue_family_index,
                    dmabuf_import_enabled: context.vulkan_dmabuf_import_enabled,
                    dmabuf_buffer_import_enabled: context.vulkan_dmabuf_buffer_import_enabled,
                },
                command.command_buffer,
                command.frame_slot,
            )
        }
        .map_err(|error| match error {
            opennow_streamer_platform_linux::Error::FrameNotReady => GraphicsFrameError::NotReady,
            error @ opennow_streamer_platform_linux::Error::ImportUnsupported(_) => {
                GraphicsFrameError::Unsupported(error.to_string())
            }
            error => GraphicsFrameError::from(error.to_string()),
        })?;
        Ok(GraphicsRecordedFrame {
            resource: frame.image,
            resource_view: frame.image_view,
            texture_format: match frame.texture_format {
                opennow_streamer_platform_linux::GpuTextureFormat::Rgba8 => {
                    GraphicsTextureFormat::Rgba8
                }
                opennow_streamer_platform_linux::GpuTextureFormat::Rgb10A2 => {
                    GraphicsTextureFormat::Rgb10A2
                }
                opennow_streamer_platform_linux::GpuTextureFormat::Rgba16Float => {
                    GraphicsTextureFormat::Rgba16Float
                }
            },
            color_space: match frame.color_space {
                opennow_streamer_platform_linux::LinuxTextureColorSpace::Sdr709 => {
                    GraphicsColorSpace::Sdr709
                }
                opennow_streamer_platform_linux::LinuxTextureColorSpace::Pq2020 => {
                    GraphicsColorSpace::Pq2020
                }
                opennow_streamer_platform_linux::LinuxTextureColorSpace::Hlg2020 => {
                    GraphicsColorSpace::Hlg2020
                }
            },
            width: frame.width,
            height: frame.height,
            frame_slot: frame.slot,
            generation: frame.generation,
            presentation_time_ns: frame.timestamp_us.saturating_mul(1_000),
        })
    }
}

#[cfg(target_os = "macos")]
impl GraphicsFrame for opennow_streamer_platform_macos::MetalFrame {
    fn info(&self) -> GraphicsFrameInfo {
        GraphicsFrameInfo {
            width: self.width(),
            height: self.height(),
            sequence: self.sequence(),
            presentation_time_ns: self.presentation_time_ns(),
        }
    }

    fn record(
        &self,
        context: GraphicsContext,
        command: GraphicsRecordCommand,
    ) -> Result<GraphicsRecordedFrame, GraphicsFrameError> {
        if context.api != GraphicsApi::Metal {
            return Err(
                "a macOS VideoToolbox frame requires a Metal graphics context"
                    .to_owned()
                    .into(),
            );
        }
        let frame = unsafe {
            self.record(
                opennow_streamer_platform_macos::AdoptedMetalContext {
                    device: context.device as *mut std::ffi::c_void,
                    command_buffer: command.command_buffer as *mut std::ffi::c_void,
                    upscale_width: command.upscale_width,
                    upscale_height: command.upscale_height,
                    upscale_sharpness: command.upscale_sharpness,
                    upscale_denoise: command.upscale_denoise,
                },
                command.frame_slot,
            )
        }
        .map_err(|error| error.to_string())?;
        let color_space = macos_frame_color_space(frame.color_space, frame.transfer, frame.format)?;
        Ok(GraphicsRecordedFrame {
            resource: frame.texture as usize as u64,
            resource_view: 0,
            color_space,
            texture_format: match frame.format {
                opennow_streamer_platform_macos::MetalFrameFormat::Rgba8Unorm => {
                    GraphicsTextureFormat::Rgba8
                }
                opennow_streamer_platform_macos::MetalFrameFormat::Rgb10a2Unorm => {
                    GraphicsTextureFormat::Rgb10A2
                }
                opennow_streamer_platform_macos::MetalFrameFormat::Rgba16Float => {
                    GraphicsTextureFormat::Rgba16Float
                }
            },
            width: frame.width,
            height: frame.height,
            frame_slot: frame.frame_slot,
            generation: frame.generation,
            presentation_time_ns: frame.presentation_time_ns,
        })
    }
}

#[cfg(target_os = "macos")]
fn macos_frame_color_space(
    color_space: opennow_streamer_platform_macos::VideoColorSpace,
    transfer: opennow_streamer_platform_macos::VideoTransfer,
    format: opennow_streamer_platform_macos::MetalFrameFormat,
) -> Result<GraphicsColorSpace, GraphicsFrameError> {
    use opennow_streamer_platform_macos::{MetalFrameFormat, VideoColorSpace, VideoTransfer};
    match (color_space, transfer, format) {
        (VideoColorSpace::Bt2020, VideoTransfer::Pq, MetalFrameFormat::Rgba16Float) => {
            Ok(GraphicsColorSpace::Pq2020)
        }
        (
            VideoColorSpace::Bt601 | VideoColorSpace::Bt709,
            VideoTransfer::Sdr,
            MetalFrameFormat::Rgba8Unorm | MetalFrameFormat::Rgb10a2Unorm,
        ) => Ok(GraphicsColorSpace::Sdr709),
        _ => Err(
            "Metal frame color metadata does not match its texture format"
                .to_owned()
                .into(),
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphicsRuntimeError {
    InvalidContext(&'static str),
    InvalidRenderCommand(&'static str),
    SceneGraphInactive,
    WrongThread,
    NoFrame,
    StaleFrame,
    FrameAlreadyRecorded,
    RecordUnsupported(String),
    RecordFailed(String),
}

impl fmt::Display for GraphicsRuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidContext(message) | Self::InvalidRenderCommand(message) => {
                formatter.write_str(message)
            }
            Self::SceneGraphInactive => formatter.write_str("the scene graph is not initialized"),
            Self::WrongThread => {
                formatter.write_str("graphics access must stay on the render thread")
            }
            Self::NoFrame => formatter.write_str("no decoded GPU frame is pending"),
            Self::StaleFrame => {
                formatter.write_str("the GPU frame belongs to an older scene graph")
            }
            Self::FrameAlreadyRecorded => {
                formatter.write_str("the GPU frame token was already recorded")
            }
            Self::RecordUnsupported(message) => {
                write!(formatter, "GPU frame recording is unsupported: {message}")
            }
            Self::RecordFailed(message) => {
                write!(formatter, "GPU frame recording failed: {message}")
            }
        }
    }
}

impl std::error::Error for GraphicsRuntimeError {}

impl From<GraphicsFrameError> for GraphicsRuntimeError {
    fn from(error: GraphicsFrameError) -> Self {
        match error {
            GraphicsFrameError::NotReady => Self::NoFrame,
            GraphicsFrameError::Unsupported(message) => Self::RecordUnsupported(message),
            GraphicsFrameError::Failed(message) => Self::RecordFailed(message),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphicsPublishOutcome {
    Published,
    Replaced,
}

pub struct GraphicsFrameToken {
    epoch: u64,
    frame: Arc<dyn GraphicsFrame>,
    owner: Arc<GraphicsRuntimeInner>,
    recorded: AtomicBool,
}

impl GraphicsFrameToken {
    pub fn nv12_dmabuf(&self) -> Result<Nv12DmaBuf, GraphicsRuntimeError> {
        let scene = lock_scene(&self.owner.scene);
        require_render_thread(&scene)?;
        if self.epoch != scene.epoch {
            return Err(GraphicsRuntimeError::StaleFrame);
        }
        if scene.context.is_none_or(|context| context.api != GraphicsApi::OpenGl) {
            return Err(GraphicsRuntimeError::SceneGraphInactive);
        }
        self.frame.nv12_dmabuf().ok_or_else(|| {
            GraphicsFrameError::Unsupported("OpenGL requires SDR NV12 DMA-BUF frames".into()).into()
        })
    }

    pub fn info(&self) -> GraphicsFrameInfo {
        self.frame.info()
    }
}

#[derive(Clone)]
pub struct GraphicsFramePublisher {
    inner: Arc<GraphicsRuntimeInner>,
}

impl GraphicsFramePublisher {
    pub fn published_frames(&self) -> u64 {
        self.inner.published_frames.load(Ordering::Relaxed)
    }

    pub fn clear(&self) {
        lock_scene(&self.inner.scene).latest = None;
    }

    pub fn context(&self) -> Option<GraphicsContextLease> {
        let scene = lock_scene(&self.inner.scene);
        scene.context.map(|context| GraphicsContextLease {
            context,
            epoch: scene.epoch,
        })
    }

    pub fn publish(
        &self,
        lease: GraphicsContextLease,
        frame: Arc<dyn GraphicsFrame>,
    ) -> Result<GraphicsPublishOutcome, GraphicsRuntimeError> {
        self.publish_frame(lease, frame, true)
    }

    #[cfg(any(windows, test))]
    pub(crate) fn publish_pending(
        &self,
        lease: GraphicsContextLease,
        frame: Arc<dyn GraphicsFrame>,
    ) -> Result<GraphicsPublishOutcome, GraphicsRuntimeError> {
        self.publish_frame(lease, frame, false)
    }

    fn publish_frame(
        &self,
        lease: GraphicsContextLease,
        frame: Arc<dyn GraphicsFrame>,
        decoded: bool,
    ) -> Result<GraphicsPublishOutcome, GraphicsRuntimeError> {
        let outcome = {
            let mut scene = lock_scene(&self.inner.scene);
            if scene.context.is_none() {
                return Err(GraphicsRuntimeError::SceneGraphInactive);
            }
            if scene.epoch != lease.epoch || scene.context != Some(lease.context) {
                return Err(GraphicsRuntimeError::StaleFrame);
            }
            let replaced = scene.latest.replace(FrameSlot {
                epoch: lease.epoch,
                frame,
            });
            if decoded {
                self.inner.published_frames.fetch_add(1, Ordering::Relaxed);
            }
            if replaced.is_some() {
                GraphicsPublishOutcome::Replaced
            } else {
                GraphicsPublishOutcome::Published
            }
        };
        (self.inner.frame_available)();
        Ok(outcome)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicsContextLease {
    context: GraphicsContext,
    epoch: u64,
}

impl GraphicsContextLease {
    pub fn context(self) -> GraphicsContext {
        self.context
    }
}

#[derive(Clone)]
pub struct RenderThreadGraphics {
    inner: Arc<GraphicsRuntimeInner>,
}

impl RenderThreadGraphics {
    pub fn new(
        frame_available: impl Fn() + Send + Sync + 'static,
    ) -> (Self, GraphicsFramePublisher) {
        let inner = Arc::new(GraphicsRuntimeInner {
            scene: Mutex::new(SceneGraphState::default()),
            frame_available: Box::new(frame_available),
            published_frames: AtomicU64::new(0),
        });
        (
            Self {
                inner: Arc::clone(&inner),
            },
            GraphicsFramePublisher { inner },
        )
    }

    pub fn initialize(&self, context: GraphicsContext) -> Result<(), GraphicsRuntimeError> {
        let context = context.validate()?;
        let current_thread = thread::current().id();
        let mut scene = lock_scene(&self.inner.scene);
        if let Some(render_thread) = scene.render_thread {
            if render_thread != current_thread {
                return Err(GraphicsRuntimeError::WrongThread);
            }
            if scene.context == Some(context) {
                return Ok(());
            }
            return Err(GraphicsRuntimeError::InvalidContext(
                "shut down the previous scene graph before replacing its device",
            ));
        }
        scene.latest = None;
        scene.epoch = scene.epoch.wrapping_add(1);
        scene.context = Some(context);
        scene.render_thread = Some(current_thread);
        Ok(())
    }

    pub fn acquire_latest(&self) -> Result<GraphicsFrameToken, GraphicsRuntimeError> {
        let (context, slot) = {
            let mut scene = lock_scene(&self.inner.scene);
            require_render_thread(&scene)?;
            let context = scene
                .context
                .ok_or(GraphicsRuntimeError::SceneGraphInactive)?;
            let slot = scene.latest.take().ok_or(GraphicsRuntimeError::NoFrame)?;
            if slot.epoch != scene.epoch {
                return Err(GraphicsRuntimeError::StaleFrame);
            }
            scene.retain_frame_resources(slot.frame.as_ref())?;
            (context, slot)
        };
        let acquired = slot.frame.acquire(context);
        let mut scene = lock_scene(&self.inner.scene);
        if slot.epoch != scene.epoch || scene.context != Some(context) {
            return Err(GraphicsRuntimeError::StaleFrame);
        }
        require_render_thread(&scene)?;
        let frame = acquired?.unwrap_or(slot.frame);
        scene.retain_frame_resources(frame.as_ref())?;
        Ok(GraphicsFrameToken {
            epoch: slot.epoch,
            frame,
            owner: Arc::clone(&self.inner),
            recorded: AtomicBool::new(false),
        })
    }

    pub fn record(
        &self,
        frame: &GraphicsFrameToken,
        command: GraphicsRecordCommand,
    ) -> Result<GraphicsRecordedFrame, GraphicsRuntimeError> {
        let command = command.validate()?;
        if !Arc::ptr_eq(&self.inner, &frame.owner) {
            return Err(GraphicsRuntimeError::StaleFrame);
        }
        let context = {
            let mut scene = lock_scene(&self.inner.scene);
            require_render_thread(&scene)?;
            if frame.epoch != scene.epoch {
                return Err(GraphicsRuntimeError::StaleFrame);
            }
            if frame.recorded.swap(true, Ordering::AcqRel) {
                return Err(GraphicsRuntimeError::FrameAlreadyRecorded);
            }
            scene.retain_frame_resources(frame.frame.as_ref())?;
            scene
                .context
                .ok_or(GraphicsRuntimeError::SceneGraphInactive)?
        };
        frame
            .frame
            .record(context, command)
            .map_err(GraphicsRuntimeError::from)
    }

    /// The host must submit and drain all commands and release its imported
    /// texture wrappers before shutdown, while the borrowed device is still live.
    pub fn shutdown(&self) -> Result<(), GraphicsRuntimeError> {
        let mut scene = lock_scene(&self.inner.scene);
        if scene.context.is_none() {
            return Ok(());
        }
        require_render_thread(&scene)?;
        let retirement = scene.retire_resources();
        scene.latest = None;
        scene.context = None;
        scene.render_thread = None;
        scene.epoch = scene.epoch.wrapping_add(1);
        retirement
    }

    pub fn is_active(&self) -> bool {
        lock_scene(&self.inner.scene).context.is_some()
    }
}

struct GraphicsRuntimeInner {
    scene: Mutex<SceneGraphState>,
    frame_available: Box<dyn Fn() + Send + Sync>,
    published_frames: AtomicU64,
}

#[derive(Default)]
struct SceneGraphState {
    context: Option<GraphicsContext>,
    render_thread: Option<ThreadId>,
    epoch: u64,
    latest: Option<FrameSlot>,
    resources: Option<Arc<dyn GraphicsRenderResources>>,
}

impl SceneGraphState {
    fn retain_frame_resources(
        &mut self,
        frame: &dyn GraphicsFrame,
    ) -> Result<(), GraphicsRuntimeError> {
        if let Some(resources) = frame.render_resources() {
            if self
                .resources
                .as_ref()
                .is_some_and(|active| !Arc::ptr_eq(active, &resources))
            {
                return Err(GraphicsRuntimeError::RecordFailed(
                    "retire the previous session renderer before recording a new session"
                        .to_owned(),
                ));
            }
            self.resources = Some(resources);
        }
        Ok(())
    }

    fn retire_resources(&mut self) -> Result<(), GraphicsRuntimeError> {
        if let Some(resources) = self.resources.take() {
            resources
                .retire()
                .map_err(GraphicsRuntimeError::RecordFailed)?;
        }
        Ok(())
    }
}

struct FrameSlot {
    epoch: u64,
    frame: Arc<dyn GraphicsFrame>,
}

fn require_render_thread(scene: &SceneGraphState) -> Result<(), GraphicsRuntimeError> {
    let render_thread = scene
        .render_thread
        .ok_or(GraphicsRuntimeError::SceneGraphInactive)?;
    if render_thread != thread::current().id() {
        return Err(GraphicsRuntimeError::WrongThread);
    }
    Ok(())
}

fn lock_scene(scene: &Mutex<SceneGraphState>) -> std::sync::MutexGuard<'_, SceneGraphState> {
    scene
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn metal_hdr_metadata_requires_bt2020_pq_float_output() {
        use opennow_streamer_platform_macos::{MetalFrameFormat, VideoColorSpace, VideoTransfer};
        assert!(matches!(
            macos_frame_color_space(
                VideoColorSpace::Bt2020,
                VideoTransfer::Pq,
                MetalFrameFormat::Rgba16Float,
            ),
            Ok(GraphicsColorSpace::Pq2020)
        ));
        assert!(matches!(
            macos_frame_color_space(
                VideoColorSpace::Bt709,
                VideoTransfer::Sdr,
                MetalFrameFormat::Rgb10a2Unorm,
            ),
            Ok(GraphicsColorSpace::Sdr709)
        ));
        for (color, transfer, format) in [
            (
                VideoColorSpace::Bt709,
                VideoTransfer::Pq,
                MetalFrameFormat::Rgba16Float,
            ),
            (
                VideoColorSpace::Bt2020,
                VideoTransfer::Sdr,
                MetalFrameFormat::Rgb10a2Unorm,
            ),
            (
                VideoColorSpace::Bt2020,
                VideoTransfer::Pq,
                MetalFrameFormat::Rgb10a2Unorm,
            ),
            (
                VideoColorSpace::Bt2020,
                VideoTransfer::Pq,
                MetalFrameFormat::Rgba8Unorm,
            ),
        ] {
            assert!(macos_frame_color_space(color, transfer, format).is_err());
        }
    }

    struct RetainedResources(Arc<Mutex<Vec<ThreadId>>>);

    impl GraphicsRenderResources for RetainedResources {
        fn retire(&self) -> Result<(), String> {
            self.0.lock().unwrap().push(thread::current().id());
            Ok(())
        }
    }

    struct ResourceFrame(Arc<dyn GraphicsRenderResources>);

    struct FailedRetirement;

    impl GraphicsRenderResources for FailedRetirement {
        fn retire(&self) -> Result<(), String> {
            Err("device retirement failed".to_owned())
        }
    }

    impl GraphicsFrame for ResourceFrame {
        fn info(&self) -> GraphicsFrameInfo {
            GraphicsFrameInfo {
                width: 2,
                height: 2,
                sequence: 1,
                presentation_time_ns: 1,
            }
        }

        fn render_resources(&self) -> Option<Arc<dyn GraphicsRenderResources>> {
            Some(self.0.clone())
        }

        fn record(
            &self,
            _: GraphicsContext,
            _: GraphicsRecordCommand,
        ) -> Result<GraphicsRecordedFrame, GraphicsFrameError> {
            Err(GraphicsFrameError::NotReady)
        }
    }

    #[test]
    fn session_stop_keeps_render_resources_until_render_thread_retirement() {
        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        let retired = Arc::new(Mutex::new(Vec::new()));
        for _ in 0..3 {
            graphics.initialize(context()).unwrap();
            let resources = Arc::new(RetainedResources(retired.clone()));
            let weak = Arc::downgrade(&resources);
            publisher
                .publish(
                    publisher.context().unwrap(),
                    Arc::new(ResourceFrame(resources.clone())),
                )
                .unwrap();
            let token = graphics.acquire_latest().unwrap();
            assert_eq!(
                graphics.record(&token, command()),
                Err(GraphicsRuntimeError::NoFrame)
            );
            drop(token);
            let worker_publisher = publisher.clone();
            thread::spawn(move || {
                worker_publisher.clear();
                drop(resources);
            })
            .join()
            .unwrap();
            assert!(weak.upgrade().is_some());
            graphics.shutdown().unwrap();
            assert!(weak.upgrade().is_none());
        }
        assert_eq!(*retired.lock().unwrap(), vec![thread::current().id(); 3]);
    }

    #[test]
    fn replacing_a_live_device_requires_explicit_shutdown() {
        let (graphics, _) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).unwrap();
        let replacement = GraphicsContext {
            device: 9,
            ..context()
        };
        assert!(matches!(
            graphics.initialize(replacement),
            Err(GraphicsRuntimeError::InvalidContext(_))
        ));
        graphics.shutdown().unwrap();
        graphics.initialize(replacement).unwrap();
        graphics.shutdown().unwrap();
    }

    #[test]
    fn failed_retirement_still_invalidates_the_borrowed_context() {
        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).unwrap();
        publisher
            .publish(
                publisher.context().unwrap(),
                Arc::new(ResourceFrame(Arc::new(FailedRetirement))),
            )
            .unwrap();
        let token = graphics.acquire_latest().unwrap();
        assert_eq!(
            graphics.record(&token, command()),
            Err(GraphicsRuntimeError::NoFrame)
        );
        assert!(matches!(
            graphics.shutdown(),
            Err(GraphicsRuntimeError::RecordFailed(_))
        ));
        assert!(!graphics.is_active());
        assert!(publisher.context().is_none());
        assert_eq!(
            graphics.record(&token, command()),
            Err(GraphicsRuntimeError::SceneGraphInactive)
        );
        graphics.shutdown().unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_frame_implements_shared_graphics_frame_contract() {
        fn assert_graphics_frame<T: GraphicsFrame>() {}
        assert_graphics_frame::<opennow_streamer_platform_macos::MetalFrame>();
    }

    struct TestFrame {
        sequence: u64,
        drops: Arc<AtomicUsize>,
        records: Arc<Mutex<Vec<(GraphicsContext, GraphicsRecordCommand)>>>,
    }

    impl GraphicsFrame for TestFrame {
        fn info(&self) -> GraphicsFrameInfo {
            GraphicsFrameInfo {
                width: 1920,
                height: 1080,
                sequence: self.sequence,
                presentation_time_ns: self.sequence * 1_000,
            }
        }

        fn record(
            &self,
            context: GraphicsContext,
            command: GraphicsRecordCommand,
        ) -> Result<GraphicsRecordedFrame, GraphicsFrameError> {
            self.records
                .lock()
                .expect("record calls")
                .push((context, command));
            Ok(GraphicsRecordedFrame {
                resource: 10,
                resource_view: 11,
                texture_format: GraphicsTextureFormat::Rgba8,
                color_space: GraphicsColorSpace::Sdr709,
                width: 1920,
                height: 1080,
                frame_slot: command.frame_slot,
                generation: self.sequence,
                presentation_time_ns: self.sequence * 1_000,
            })
        }
    }

    impl Drop for TestFrame {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn context() -> GraphicsContext {
        GraphicsContext {
            api: GraphicsApi::Vulkan,
            instance: 1,
            physical_device: 2,
            device: 3,
            queue: 4,
            queue_family_index: 5,
            vulkan_dmabuf_import_enabled: false,
            vulkan_dmabuf_buffer_import_enabled: false,
        }
    }

    fn command() -> GraphicsRecordCommand {
        GraphicsRecordCommand {
            command_buffer: 6,
            frame_slot: 7,
            upscale_width: 0,
            upscale_height: 0,
            upscale_sharpness: 10,
            upscale_denoise: 0,
        }
    }

    #[test]
    fn upscale_target_is_optional_and_bounded() {
        for (width, height, valid) in [
            (0, 0, true),
            (2560, 1440, true),
            (16384, 16384, true),
            (0, 1440, false),
            (2560, 0, false),
            (16385, 1440, false),
            (2560, u32::MAX, false),
        ] {
            let request = GraphicsRecordCommand {
                upscale_width: width,
                upscale_height: height,
                ..command()
            };
            assert_eq!(request.validate().is_ok(), valid, "{width}x{height}");
        }
    }

    #[test]
    fn upscale_controls_are_bounded_even_when_scaling_is_disabled() {
        for (sharpness, denoise, valid) in [
            (0, 0, true),
            (10, 0, true),
            (15, 20, true),
            (16, 0, false),
            (0, 21, false),
            (u32::MAX, u32::MAX, false),
        ] {
            for (width, height) in [(0, 0), (2560, 1440)] {
                let request = GraphicsRecordCommand {
                    upscale_width: width,
                    upscale_height: height,
                    upscale_sharpness: sharpness,
                    upscale_denoise: denoise,
                    ..command()
                };
                assert_eq!(request.validate().is_ok(), valid);
            }
        }
    }

    fn frame(
        sequence: u64,
        drops: &Arc<AtomicUsize>,
        records: &Arc<Mutex<Vec<(GraphicsContext, GraphicsRecordCommand)>>>,
    ) -> Arc<dyn GraphicsFrame> {
        Arc::new(TestFrame {
            sequence,
            drops: Arc::clone(drops),
            records: Arc::clone(records),
        })
    }

    type AcquireFrame = dyn Fn(GraphicsContext) -> Result<Option<Arc<dyn GraphicsFrame>>, GraphicsFrameError>
        + Send
        + Sync;

    struct AcquiringFrame {
        acquire: Box<AcquireFrame>,
        resources: Option<Arc<dyn GraphicsRenderResources>>,
    }

    impl GraphicsFrame for AcquiringFrame {
        fn info(&self) -> GraphicsFrameInfo {
            GraphicsFrameInfo {
                width: 1,
                height: 1,
                sequence: 0,
                presentation_time_ns: 0,
            }
        }

        fn acquire(
            &self,
            context: GraphicsContext,
        ) -> Result<Option<Arc<dyn GraphicsFrame>>, GraphicsFrameError> {
            (self.acquire)(context)
        }

        fn render_resources(&self) -> Option<Arc<dyn GraphicsRenderResources>> {
            self.resources.clone()
        }

        fn record(
            &self,
            _: GraphicsContext,
            _: GraphicsRecordCommand,
        ) -> Result<GraphicsRecordedFrame, GraphicsFrameError> {
            panic!("only the selected frame may be recorded")
        }
    }

    #[test]
    fn acquisition_selects_exact_frame_without_holding_scene_lock() {
        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        let records = Arc::new(Mutex::new(Vec::new()));
        let selected = frame(42, &drops, &records);
        let expected = selected.info();
        let callback_graphics = graphics.clone();
        publisher
            .publish_pending(
                publisher.context().unwrap(),
                Arc::new(AcquiringFrame {
                    acquire: Box::new(move |actual_context| {
                        assert_eq!(actual_context, context());
                        assert!(callback_graphics.inner.scene.try_lock().is_ok());
                        Ok(Some(selected.clone()))
                    }),
                    resources: None,
                }),
            )
            .unwrap();
        let token = graphics.acquire_latest().unwrap();
        assert_eq!(token.info(), expected);
        publisher
            .publish(publisher.context().unwrap(), frame(99, &drops, &records))
            .unwrap();
        let (other, _) = RenderThreadGraphics::new(|| {});
        other.initialize(context()).unwrap();
        assert_eq!(
            other.record(&token, command()),
            Err(GraphicsRuntimeError::StaleFrame)
        );
        let recorded = graphics.record(&token, command()).unwrap();
        assert_eq!(recorded.generation, 42);
        assert_eq!(recorded.presentation_time_ns, expected.presentation_time_ns);
        assert_eq!(
            graphics.record(&token, command()),
            Err(GraphicsRuntimeError::FrameAlreadyRecorded)
        );
        assert_eq!(records.lock().unwrap().len(), 1);
        assert_eq!(graphics.acquire_latest().unwrap().info().sequence, 99);
        graphics.shutdown().unwrap();
    }

    #[test]
    fn acquisition_errors_preserve_runtime_error_and_retirement_contracts() {
        for (error, expected) in [
            (GraphicsFrameError::NotReady, GraphicsRuntimeError::NoFrame),
            (
                GraphicsFrameError::Unsupported("unsupported".to_owned()),
                GraphicsRuntimeError::RecordUnsupported("unsupported".to_owned()),
            ),
            (
                GraphicsFrameError::Failed("failed".to_owned()),
                GraphicsRuntimeError::RecordFailed("failed".to_owned()),
            ),
        ] {
            let (graphics, publisher) = RenderThreadGraphics::new(|| {});
            graphics.initialize(context()).unwrap();
            let retired = Arc::new(Mutex::new(Vec::new()));
            publisher
                .publish_pending(
                    publisher.context().unwrap(),
                    Arc::new(AcquiringFrame {
                        acquire: Box::new(move |_| Err(error.clone())),
                        resources: Some(Arc::new(RetainedResources(retired.clone()))),
                    }),
                )
                .unwrap();
            assert_eq!(graphics.acquire_latest().err(), Some(expected));
            assert_eq!(
                graphics.acquire_latest().err(),
                Some(GraphicsRuntimeError::NoFrame)
            );
            assert!(retired.lock().unwrap().is_empty());
            graphics.shutdown().unwrap();
            graphics.shutdown().unwrap();
            assert_eq!(*retired.lock().unwrap(), vec![thread::current().id()]);
        }
    }

    #[test]
    fn acquisition_rejects_scene_invalidation_during_callback() {
        for replacement in [
            None,
            Some(context()),
            Some(GraphicsContext {
                device: 9,
                ..context()
            }),
        ] {
            let (graphics, publisher) = RenderThreadGraphics::new(|| {});
            graphics.initialize(context()).unwrap();
            let callback_graphics = graphics.clone();
            let retired = Arc::new(Mutex::new(Vec::new()));
            let callback_retired = retired.clone();
            publisher
                .publish_pending(
                    publisher.context().unwrap(),
                    Arc::new(AcquiringFrame {
                        acquire: Box::new(move |_| {
                            callback_graphics.shutdown().unwrap();
                            if let Some(context) = replacement {
                                callback_graphics.initialize(context).unwrap();
                            }
                            Ok(Some(Arc::new(ResourceFrame(Arc::new(RetainedResources(
                                callback_retired.clone(),
                            ))))))
                        }),
                        resources: None,
                    }),
                )
                .unwrap();
            assert_eq!(
                graphics.acquire_latest().err(),
                Some(GraphicsRuntimeError::StaleFrame)
            );
            graphics.shutdown().unwrap();
            assert!(retired.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn acquired_unrecorded_resources_are_retired_on_render_thread() {
        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).unwrap();
        let retired = Arc::new(Mutex::new(Vec::new()));
        let resources = Arc::new(RetainedResources(retired.clone()));
        let weak = Arc::downgrade(&resources);
        publisher
            .publish_pending(
                publisher.context().unwrap(),
                Arc::new(AcquiringFrame {
                    acquire: Box::new(move |_| {
                        Ok(Some(Arc::new(ResourceFrame(resources.clone()))))
                    }),
                    resources: None,
                }),
            )
            .unwrap();
        let token = graphics.acquire_latest().unwrap();
        assert!(weak.upgrade().is_some());
        graphics.shutdown().unwrap();
        assert_eq!(*retired.lock().unwrap(), vec![thread::current().id()]);
        assert_eq!(
            graphics.record(&token, command()),
            Err(GraphicsRuntimeError::SceneGraphInactive)
        );
        drop(token);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn acquisition_preserves_render_resource_owner_identity() {
        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).unwrap();
        let retired = Arc::new(Mutex::new(Vec::new()));
        let original: Arc<dyn GraphicsRenderResources> =
            Arc::new(RetainedResources(retired.clone()));
        let other_retired = Arc::new(Mutex::new(Vec::new()));
        let other: Arc<dyn GraphicsRenderResources> =
            Arc::new(RetainedResources(other_retired.clone()));
        publisher
            .publish_pending(
                publisher.context().unwrap(),
                Arc::new(AcquiringFrame {
                    acquire: Box::new(move |_| Ok(Some(Arc::new(ResourceFrame(other.clone()))))),
                    resources: Some(original.clone()),
                }),
            )
            .unwrap();
        assert!(matches!(
            graphics.acquire_latest(),
            Err(GraphicsRuntimeError::RecordFailed(_))
        ));
        publisher
            .publish_pending(
                publisher.context().unwrap(),
                Arc::new(AcquiringFrame {
                    acquire: Box::new(|_| {
                        panic!("a different owner cannot acquire the active device")
                    }),
                    resources: Some(Arc::new(RetainedResources(other_retired.clone()))),
                }),
            )
            .unwrap();
        assert!(matches!(
            graphics.acquire_latest(),
            Err(GraphicsRuntimeError::RecordFailed(_))
        ));
        publisher
            .publish_pending(
                publisher.context().unwrap(),
                Arc::new(AcquiringFrame {
                    acquire: Box::new(move |_| Ok(Some(Arc::new(ResourceFrame(original.clone()))))),
                    resources: None,
                }),
            )
            .unwrap();
        let token = graphics.acquire_latest().unwrap();
        assert_eq!(
            graphics.record(&token, command()),
            Err(GraphicsRuntimeError::NoFrame)
        );
        assert_eq!(
            graphics.record(&token, command()),
            Err(GraphicsRuntimeError::FrameAlreadyRecorded)
        );
        graphics.shutdown().unwrap();
        assert_eq!(*retired.lock().unwrap(), vec![thread::current().id()]);
        assert!(other_retired.lock().unwrap().is_empty());
    }

    #[test]
    fn decoded_resize_keeps_source_dimensions_on_retained_tokens() {
        struct DecodedFrame(GraphicsFrameInfo);

        impl GraphicsFrame for DecodedFrame {
            fn info(&self) -> GraphicsFrameInfo {
                self.0
            }

            fn record(
                &self,
                _: GraphicsContext,
                command: GraphicsRecordCommand,
            ) -> Result<GraphicsRecordedFrame, GraphicsFrameError> {
                Ok(GraphicsRecordedFrame {
                    resource: 10,
                    resource_view: 11,
                    texture_format: GraphicsTextureFormat::Rgba8,
                    color_space: GraphicsColorSpace::Sdr709,
                    width: self.0.width,
                    height: self.0.height,
                    frame_slot: command.frame_slot,
                    generation: 1,
                    presentation_time_ns: self.0.presentation_time_ns,
                })
            }
        }

        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).unwrap();
        let lease = publisher.context().unwrap();
        let mut retained: Vec<(GraphicsFrameToken, GraphicsFrameInfo)> = Vec::new();
        for (width, height, sequence) in [(1920, 1080, 42), (1600, 1200, 47), (3440, 1440, 53)] {
            let info = GraphicsFrameInfo {
                width,
                height,
                sequence,
                presentation_time_ns: sequence * 1_000,
            };
            publisher
                .publish(lease, Arc::new(DecodedFrame(info)))
                .unwrap();
            let token = graphics.acquire_latest().unwrap();
            assert_eq!(token.info(), info);
            let recorded = graphics.record(&token, command()).unwrap();
            assert_eq!((recorded.width, recorded.height), (width, height));
            assert_eq!(recorded.presentation_time_ns, info.presentation_time_ns);
            for (old, old_info) in &retained {
                assert_eq!(old.info(), *old_info);
            }
            retained.push((token, info));
        }
        drop(retained);
        graphics.shutdown().unwrap();
    }

    #[test]
    fn publication_progress_survives_consumption_and_rejects_stale_frames() {
        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).unwrap();
        let lease = publisher.context().unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        let records = Arc::new(Mutex::new(Vec::new()));
        assert_eq!(publisher.published_frames(), 0);
        publisher
            .publish_pending(lease, frame(0, &drops, &records))
            .unwrap();
        assert_eq!(publisher.published_frames(), 0);
        publisher
            .publish(lease, frame(1, &drops, &records))
            .unwrap();
        publisher
            .publish(lease, frame(2, &drops, &records))
            .unwrap();
        assert_eq!(publisher.published_frames(), 2);
        drop(graphics.acquire_latest().unwrap());
        publisher.clear();
        assert_eq!(publisher.published_frames(), 2);
        graphics.shutdown().unwrap();
        assert!(
            publisher
                .publish(lease, frame(3, &drops, &records))
                .is_err()
        );
        graphics.initialize(context()).unwrap();
        assert!(
            publisher
                .publish(lease, frame(4, &drops, &records))
                .is_err()
        );
        assert_eq!(publisher.published_frames(), 2);
        publisher
            .publish(publisher.context().unwrap(), frame(5, &drops, &records))
            .unwrap();
        assert_eq!(publisher.published_frames(), 3);
    }

    #[test]
    fn mailbox_keeps_only_the_latest_frame_and_transfers_ownership_to_the_token() {
        let notifications = Arc::new(AtomicUsize::new(0));
        let callback_notifications = Arc::clone(&notifications);
        let (graphics, publisher) = RenderThreadGraphics::new(move || {
            callback_notifications.fetch_add(1, Ordering::Relaxed);
        });
        graphics.initialize(context()).expect("graphics context");
        let lease = publisher.context().expect("context lease");
        let drops = Arc::new(AtomicUsize::new(0));
        let records = Arc::new(Mutex::new(Vec::new()));

        assert_eq!(
            publisher
                .publish(lease, frame(1, &drops, &records))
                .expect("first frame"),
            GraphicsPublishOutcome::Published
        );
        assert_eq!(
            publisher
                .publish(lease, frame(2, &drops, &records))
                .expect("replacement frame"),
            GraphicsPublishOutcome::Replaced
        );
        assert_eq!(drops.load(Ordering::Relaxed), 1);
        assert_eq!(notifications.load(Ordering::Relaxed), 2);

        let token = graphics.acquire_latest().expect("latest frame");
        assert_eq!(token.info().sequence, 2);
        assert_eq!(
            graphics.acquire_latest().err(),
            Some(GraphicsRuntimeError::NoFrame)
        );
        assert_eq!(drops.load(Ordering::Relaxed), 1);
        drop(token);
        assert_eq!(drops.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn record_uses_the_active_context_and_callers_command_stream() {
        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).expect("graphics context");
        let lease = publisher.context().expect("context lease");
        let drops = Arc::new(AtomicUsize::new(0));
        let records = Arc::new(Mutex::new(Vec::new()));
        publisher
            .publish(lease, frame(1, &drops, &records))
            .expect("frame");
        let token = graphics.acquire_latest().expect("latest frame");

        let output = graphics.record(&token, command()).expect("record frame");

        assert_eq!(
            &*records.lock().expect("record calls"),
            &[(context(), command())]
        );
        assert_eq!(output.resource, 10);
        assert_eq!(output.resource_view, 11);
    }

    #[test]
    fn shutdown_drops_pending_frames_and_invalidates_tokens_and_leases() {
        let (graphics, publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).expect("graphics context");
        let old_lease = publisher.context().expect("context lease");
        let drops = Arc::new(AtomicUsize::new(0));
        let records = Arc::new(Mutex::new(Vec::new()));
        publisher
            .publish(old_lease, frame(1, &drops, &records))
            .expect("first frame");
        let token = graphics.acquire_latest().expect("latest frame");
        publisher
            .publish(old_lease, frame(2, &drops, &records))
            .expect("pending frame");

        graphics.shutdown().expect("scene graph shutdown");
        assert_eq!(drops.load(Ordering::Relaxed), 1);
        assert_eq!(
            graphics.record(&token, command()).err(),
            Some(GraphicsRuntimeError::SceneGraphInactive)
        );
        assert_eq!(
            publisher
                .publish(old_lease, frame(3, &drops, &records))
                .err(),
            Some(GraphicsRuntimeError::SceneGraphInactive)
        );

        graphics.initialize(context()).expect("new scene graph");
        assert_eq!(
            graphics.record(&token, command()).err(),
            Some(GraphicsRuntimeError::StaleFrame)
        );
        assert_eq!(
            publisher
                .publish(old_lease, frame(4, &drops, &records))
                .err(),
            Some(GraphicsRuntimeError::StaleFrame)
        );
    }

    #[test]
    fn graphics_calls_are_bound_to_the_initializing_render_thread() {
        let (graphics, _publisher) = RenderThreadGraphics::new(|| {});
        graphics.initialize(context()).expect("graphics context");
        let other_thread = std::thread::spawn(move || graphics.acquire_latest().err())
            .join()
            .expect("render-thread check");
        assert_eq!(other_thread, Some(GraphicsRuntimeError::WrongThread));
    }
}
