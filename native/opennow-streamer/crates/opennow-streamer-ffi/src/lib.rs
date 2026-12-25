use std::ffi::{CStr, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use opennow_streamer_core::presentation_timing::{
    PresentationSample, PresentationTimestampPrecision, PresentationTimingState,
};
use opennow_streamer_core::{Engine, EngineCancellation, EventSender, StartupToken};
use opennow_streamer_hid::generic::{
    GenericAdmission, GenericDevice, GenericError, GenericInterface, GenericReport,
};
use opennow_streamer_hid::{
    HidRuntime, InventoryOutcome, SdlDeviceClaim, SnapshotAdmission, SonySnapshot,
};
use opennow_streamer_platform::{
    CapturedInput, CapturedInputQueue, CursorUpdate, EmbeddedInputCapture, EmbeddedLocalAction,
    EmbeddedRuntimeConfig, GraphicsApi, GraphicsContext, GraphicsFramePublisher,
    GraphicsFrameToken, GraphicsRecordCommand, GraphicsRecordedFrame, GraphicsRuntimeError,
    GraphicsTextureFormat, RenderThreadGraphics, SharedVulkanDevice, WindowsAdapterLuid,
    create_embedded_runtime_with_config,
};
use opennow_streamer_protocol::log;
use opennow_streamer_protocol::{Command, error};
use serde_json::Value;

static FIRST_FRAME_LOGGED: AtomicBool = AtomicBool::new(false);

pub const OPENNOW_STREAMER_FFI_ABI_VERSION: u32 = 18;
pub const OPENNOW_STREAMER_FRAME_TIMING_CAPTURE: u32 = 1;
pub const OPENNOW_STREAMER_FRAME_TIMING_PACED: u32 = 2;
pub const OPENNOW_STREAMER_FRAME_TIMING_PRESENTATION: u32 = 4;
pub const OPENNOW_STREAMER_PRESENTATION_VERSION: u32 = 1;
pub const OPENNOW_STREAMER_PRESENTATION_QT_QUEUED: u32 = 1;
pub const OPENNOW_STREAMER_PRESENTATION_PRESENT_RETURN: u32 = 2;
pub const OPENNOW_STREAMER_PRESENTATION_PLATFORM_PRESENTED: u32 = 3;
pub const OPENNOW_STREAMER_PRESENTATION_RENDER_DURATION: u32 = 1;
pub const OPENNOW_STREAMER_PRESENTATION_COMPLETION_DURATION: u32 = 2;
pub const OPENNOW_STREAMER_PRESENTATION_VSYNC_INTERVAL: u32 = 4;
pub const OPENNOW_STREAMER_PRESENTATION_COMPLETION_AGE: u32 = 8;
pub const OPENNOW_STREAMER_PRESENTATION_REQUIRED_FIELDS: u32 = 15;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenNowStreamerPresentationConfig {
    pub version: u32,
    pub struct_size: usize,
    pub generation: u64,
    pub scene_epoch: u64,
    pub active: u32,
    pub fps: u32,
    pub cloud_gsync: u32,
    pub feedback_mode: u32,
    pub sender_pacing: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenNowStreamerPresentationSample {
    pub version: u32,
    pub struct_size: usize,
    pub generation: u64,
    pub scene_epoch: u64,
    pub presentation_time_ns: u64,
    pub render_duration_ns: u64,
    pub render_present_to_complete_ns: u64,
    pub completion_age_ns: u64,
    pub vsync_interval_ns: u64,
    pub completion_kind: u32,
    pub valid_fields: u32,
}
pub const OPENNOW_STREAMER_MAX_TEXT_BYTES: usize =
    opennow_streamer_protocol::text_input::MAX_TEXT_BYTES;
pub const OPENNOW_STREAMER_VULKAN_DEVICE_INFO_VERSION: u32 = 1;
const DEFAULT_MAX_COMMAND_BYTES: usize = 1024 * 1024;
const MAX_QUEUE_CAPACITY: usize = 4096;
const MAX_COMMAND_BYTES: usize = 16 * 1024 * 1024;

pub type OpenNowStreamerCallback =
    Option<unsafe extern "C" fn(bytes: *const u8, length: usize, user_data: *mut c_void)>;
pub type OpenNowStreamerFrameAvailableCallback =
    Option<unsafe extern "C" fn(user_data: *mut c_void)>;
pub type OpenNowStreamerCursorCallback = Option<
    unsafe extern "C" fn(
        start_id: *const u8,
        start_id_length: usize,
        bytes: *const u8,
        length: usize,
        user_data: *mut c_void,
    ),
>;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenNowSdlDeviceClaim {
    pub slot: u8,
    pub reserved: [u8; 7],
    pub incarnation: u64,
    pub vendor: u16,
    pub product: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenNowSonySnapshot {
    pub version: u32,
    pub struct_size: usize,
    pub slot: u8,
    pub touchpad_click: u8,
    pub reserved: [u8; 2],
    pub incarnation: u64,
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub left_stick_x: i16,
    pub left_stick_y: i16,
    pub right_stick_x: i16,
    pub right_stick_y: i16,
    pub contact_active: [u8; 2],
    pub reserved2: [u8; 2],
    pub contact_x: [f32; 2],
    pub contact_y: [f32; 2],
    pub reserved3: u32,
    pub observed_at_us: u64,
}

pub const OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION: u32 = 1;

pub const OPENNOW_STREAMER_GENERIC_HID_VERSION: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct OpenNowGenericHidAdmission {
    pub slot: u8,
    pub admission: u8,
    pub reserved: [u8; 6],
    pub incarnation: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenNowGenericHidAdmissions {
    pub version: u32,
    pub struct_size: usize,
    pub count: usize,
    pub devices: [OpenNowGenericHidAdmission; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenNowGenericHidInterface {
    pub version: u32,
    pub struct_size: usize,
    pub slot: u8,
    pub interface_number: u8,
    pub reserved: u16,
    pub incarnation: u64,
    pub vendor: u16,
    pub product: u16,
    pub revision: u16,
    pub reserved2: u16,
    pub descriptor: *const u8,
    pub descriptor_len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenNowGenericHidReport {
    pub version: u32,
    pub struct_size: usize,
    pub slot: u8,
    pub interface_number: u8,
    pub operation: u8,
    pub error: u8,
    pub incarnation: u64,
    pub bytes: *const u8,
    pub byte_count: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenNowGenericHidOutput {
    pub version: u32,
    pub struct_size: usize,
    pub slot: u8,
    pub interface_number: u8,
    pub operation: u8,
    pub reserved: u8,
    pub incarnation: u64,
    pub byte_count: usize,
    pub bytes: [u8; 256],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenNowStreamerConfig {
    pub abi_version: u32,
    pub struct_size: usize,
    pub command_queue_capacity: usize,
    pub response_queue_capacity: usize,
    pub event_queue_capacity: usize,
    pub max_command_bytes: usize,
    pub response_callback: OpenNowStreamerCallback,
    pub event_callback: OpenNowStreamerCallback,
    pub frame_available_callback: OpenNowStreamerFrameAvailableCallback,
    pub cursor_callback: OpenNowStreamerCursorCallback,
    pub user_data: *mut c_void,
    pub vulkan_device: *const OpenNowStreamerVulkanDevice,
    pub windows_adapter_luid: u64,
}

pub struct OpenNowStreamerVulkanDevice {
    device: Arc<SharedVulkanDevice>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OpenNowStreamerVulkanDeviceInfo {
    pub version: u32,
    pub struct_size: usize,
    pub instance: *mut c_void,
    pub physical_device: *mut c_void,
    pub device: *mut c_void,
    pub graphics_queue: *mut c_void,
    pub graphics_queue_family_index: u32,
    pub graphics_queue_index: u32,
    pub api_version: u32,
}

#[unsafe(no_mangle)]
/// Creates an owned device for adoption by the shell and embedded decoder.
///
/// # Safety
/// `output` must point to writable storage for one handle pointer.
pub unsafe extern "C" fn opennow_streamer_vulkan_device_create(
    output: *mut *mut OpenNowStreamerVulkanDevice,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if output.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        unsafe { output.write(ptr::null_mut()) };
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            let device = match SharedVulkanDevice::create() {
                Ok(device) => device,
                Err(error) => {
                    use std::io::Write as _;
                    let reason: String = error
                        .to_string()
                        .chars()
                        .take(1536)
                        .map(|character| {
                            if character.is_control() {
                                ' '
                            } else {
                                character
                            }
                        })
                        .collect();
                    log::log_line("WARN", "vulkan-device", &reason);
                    let _ = writeln!(
                        std::io::stderr().lock(),
                        "embedded Vulkan unavailable: {reason}"
                    );
                    return OpenNowStreamerStatus::GraphicsUnavailable;
                }
            };
            unsafe {
                output.write(Box::into_raw(Box::new(OpenNowStreamerVulkanDevice {
                    device,
                })))
            };
            OpenNowStreamerStatus::Ok
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        OpenNowStreamerStatus::GraphicsUnavailable
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Returns borrowed native objects retained by the device owner.
///
/// # Safety
/// `handle` must be live and must not race with destroy. `output` must point to writable
/// storage for one complete info structure. Native objects must not outlive their owner.
pub unsafe extern "C" fn opennow_streamer_vulkan_device_info(
    handle: *const OpenNowStreamerVulkanDevice,
    output: *mut OpenNowStreamerVulkanDeviceInfo,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || output.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            let info = unsafe { &*handle }.device.info();
            unsafe {
                output.write(OpenNowStreamerVulkanDeviceInfo {
                    version: OPENNOW_STREAMER_VULKAN_DEVICE_INFO_VERSION,
                    struct_size: size_of::<OpenNowStreamerVulkanDeviceInfo>(),
                    instance: info.instance as *mut c_void,
                    physical_device: info.physical_device as *mut c_void,
                    device: info.device as *mut c_void,
                    graphics_queue: info.graphics_queue as *mut c_void,
                    graphics_queue_family_index: info.graphics_queue_family_index,
                    graphics_queue_index: info.graphics_queue_index,
                    api_version: info.api_version,
                });
            }
            OpenNowStreamerStatus::Ok
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        OpenNowStreamerStatus::GraphicsUnavailable
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Releases the device owner after the shell has stopped using its native objects.
///
/// # Safety
/// `handle` must be a live handle returned by device creation and consumed exactly once,
/// without concurrent access. The shell must release all adopted graphics resources first.
pub unsafe extern "C" fn opennow_streamer_vulkan_device_destroy(
    handle: *mut OpenNowStreamerVulkanDevice,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        unsafe { drop(Box::from_raw(handle)) };
        OpenNowStreamerStatus::Ok
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenNowStreamerStatus {
    Ok = 0,
    NullPointer = 1,
    InvalidConfig = 2,
    MessageTooLarge = 3,
    QueueFull = 4,
    Closed = 5,
    NoFrame = 6,
    GraphicsUnavailable = 7,
    WrongThread = 8,
    StaleFrame = 9,
    RenderFailed = 10,
    SceneGraphActive = 11,
    FrameAlreadyRecorded = 12,
    SonyInactive = 13,
    SdlClaimRejected = 14,
    GraphicsUnsupported = 15,
    Panic = 255,
}

pub const OPENNOW_STREAMER_GRAPHICS_CONTEXT_VERSION: u32 = 3;
pub const OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT: u32 = 1;
pub const OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_BUFFER_IMPORT: u32 = 2;
pub const OPENNOW_STREAMER_RENDER_COMMAND_VERSION: u32 = 3;
pub const OPENNOW_STREAMER_GRAPHICS_API_D3D11: u32 = 1;
pub const OPENNOW_STREAMER_GRAPHICS_API_VULKAN: u32 = 2;
pub const OPENNOW_STREAMER_GRAPHICS_API_METAL: u32 = 3;
pub const OPENNOW_STREAMER_GRAPHICS_API_OPENGL: u32 = 4;
pub const OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA8: u32 = 1;
pub const OPENNOW_STREAMER_TEXTURE_FORMAT_RGB10A2: u32 = 2;
pub const OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA16F: u32 = 3;
pub const OPENNOW_STREAMER_COLOR_SPACE_SDR709: u32 = 0;
pub const OPENNOW_STREAMER_COLOR_SPACE_PQ2020: u32 = 1;
pub const OPENNOW_STREAMER_COLOR_SPACE_HLG2020: u32 = 2;
pub const OPENNOW_STREAMER_LOCAL_ACTION_GUIDE: u32 = 1;
pub const OPENNOW_STREAMER_LOCAL_ACTION_SCREENSHOT: u32 = 2;
pub const OPENNOW_STREAMER_LOCAL_ACTION_RECORDING_TOGGLE: u32 = 3;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OpenNowStreamerGraphicsContext {
    pub version: u32,
    pub struct_size: usize,
    pub graphics_api: u32,
    pub instance: *mut c_void,
    pub physical_device: *mut c_void,
    pub device: *mut c_void,
    pub queue: *mut c_void,
    pub queue_family_index: u32,
    pub enabled_capabilities: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OpenNowStreamerRecordCommand {
    pub version: u32,
    pub struct_size: usize,
    pub command_buffer: *mut c_void,
    pub frame_slot: u32,
    pub upscale_width: u32,
    pub upscale_height: u32,
    pub upscale_sharpness: u32,
    pub upscale_denoise: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenNowStreamerFrameInfo {
    pub width: u32,
    pub height: u32,
    pub sequence: u64,
    pub presentation_time_ns: u64,
    pub sender_generation: u64,
    pub sender_scene_epoch: u64,
    pub sender_frame_index: u32,
    pub sender_timing_flags: u32,
    pub sender_capture_time_us: u32,
    pub sender_paced: u32,
    pub sender_presentation_time_us: u64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenNowStreamerRecordedFrame {
    pub resource: u64,
    pub resource_view: u64,
    pub graphics_api: u32,
    pub texture_format: u32,
    pub color_space: u32,
    pub width: u32,
    pub height: u32,
    pub frame_slot: u32,
    pub generation: u64,
    pub presentation_time_ns: u64,
}

#[repr(C)]
pub struct OpenNowStreamerNv12Plane {
    pub fd: i32,
    pub offset: i32,
    pub pitch: i32,
    pub modifier: u64,
}

#[repr(C)]
pub struct OpenNowStreamerNv12DmaBuf {
    pub planes: [OpenNowStreamerNv12Plane; 2],
    pub matrix: u32,
    pub full_range: u32,
    pub chroma_offset: [f32; 2],
}

/// Returns borrowed DMA-BUF descriptors, valid until the acquired frame is released.
/// # Safety
/// The frame must be live and output must point to a writable version 1 descriptor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn opennow_streamer_frame_nv12_dmabuf_v1(
    frame: *const OpenNowStreamerFrame,
    output: *mut OpenNowStreamerNv12DmaBuf,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if frame.is_null() || output.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let descriptor = match unsafe { &*frame }.token.nv12_dmabuf() {
            Ok(descriptor) => descriptor,
            Err(error) => return graphics_status(error),
        };
        unsafe {
            output.write(OpenNowStreamerNv12DmaBuf {
                planes: descriptor.planes.map(|plane| OpenNowStreamerNv12Plane {
                    fd: plane.fd,
                    offset: plane.offset,
                    pitch: plane.pitch,
                    modifier: plane.modifier,
                }),
                matrix: descriptor.matrix,
                full_range: u32::from(descriptor.full_range),
                chroma_offset: descriptor.chroma_offset,
            });
        }
        OpenNowStreamerStatus::Ok
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

pub struct OpenNowStreamerFrame {
    token: GraphicsFrameToken,
}

#[derive(Clone, Copy)]
struct Callback {
    function: OpenNowStreamerCallback,
    user_data: usize,
}

#[derive(Clone, Copy)]
struct FrameAvailableCallback {
    function: OpenNowStreamerFrameAvailableCallback,
    user_data: usize,
}

impl FrameAvailableCallback {
    fn invoke(self) {
        let Some(function) = self.function else {
            return;
        };
        unsafe {
            function(self.user_data as *mut c_void);
        }
    }
}

impl Callback {
    fn invoke(self, value: &Value) {
        let Some(function) = self.function else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec(value) else {
            return;
        };
        unsafe {
            function(bytes.as_ptr(), bytes.len(), self.user_data as *mut c_void);
        }
    }
}

enum WorkerCommand {
    Send(Vec<u8>, StartupToken),
    Destroy,
}

pub struct OpenNowStreamer {
    presentation: Arc<PresentationTimingState>,
    commands: Option<SyncSender<WorkerCommand>>,
    cancellation: EngineCancellation,
    command_admission: Mutex<()>,
    worker: Option<JoinHandle<()>>,
    response_dispatcher: Option<JoinHandle<()>>,
    event_dispatcher: Option<JoinHandle<()>>,
    cursor_dispatcher: Option<JoinHandle<()>>,
    max_command_bytes: usize,
    graphics: RenderThreadGraphics,
    frame_publisher: GraphicsFramePublisher,
    frame_available: Arc<Mutex<Option<FrameAvailableCallback>>>,
    input: EmbeddedInputCapture,
    hid: Arc<HidRuntime>,
    #[cfg(target_os = "windows")]
    windows_adapter_luid: Option<WindowsAdapterLuid>,
}

impl OpenNowStreamer {
    fn create(
        config: OpenNowStreamerConfig,
        captured_input: Arc<CapturedInputQueue>,
        hid: Arc<HidRuntime>,
        engine_factory: impl FnOnce(
            EventSender,
            GraphicsFramePublisher,
            SyncSender<CursorUpdate>,
        ) -> Engine
        + Send
        + 'static,
        exit_hook: impl FnOnce() + Send + 'static,
    ) -> Result<Self, OpenNowStreamerStatus> {
        validate_config(&config)?;
        let frame_available = Arc::new(Mutex::new(Some(FrameAvailableCallback {
            function: config.frame_available_callback,
            user_data: config.user_data as usize,
        })));
        let callback = Arc::clone(&frame_available);
        let (graphics, frame_publisher) = RenderThreadGraphics::new(move || {
            let callback = callback.lock().unwrap_or_else(|error| error.into_inner());
            if let Some(callback) = *callback {
                callback.invoke();
            }
        });
        let callback = |function| Callback {
            function,
            user_data: config.user_data as usize,
        };
        let engine_frame_publisher = frame_publisher.clone();
        let presentation = Arc::new(PresentationTimingState::default());
        let engine_presentation = Arc::clone(&presentation);
        let (commands, command_receiver) = sync_channel(config.command_queue_capacity);
        let (responses, response_receiver) = sync_channel(config.response_queue_capacity);
        let (events, event_receiver) = sync_channel(config.event_queue_capacity);
        let (cursor_updates, cursor_receiver) = sync_channel(config.event_queue_capacity);
        let response_dispatcher = spawn_dispatcher(
            "opennow-ffi-responses",
            response_receiver,
            callback(config.response_callback),
        )?;
        let event_dispatcher = match spawn_dispatcher(
            "opennow-ffi-events",
            event_receiver,
            callback(config.event_callback),
        ) {
            Ok(dispatcher) => dispatcher,
            Err(status) => {
                drop(responses);
                let _ = response_dispatcher.join();
                return Err(status);
            }
        };
        let cursor_dispatcher = match spawn_cursor_dispatcher(
            cursor_receiver,
            config.cursor_callback,
            config.user_data as usize,
        ) {
            Ok(dispatcher) => dispatcher,
            Err(status) => {
                drop(responses);
                drop(events);
                let _ = response_dispatcher.join();
                let _ = event_dispatcher.join();
                return Err(status);
            }
        };
        let cancellation = EngineCancellation::default();
        let engine_cancellation = cancellation.clone();
        let worker = match thread::Builder::new()
            .name("opennow-ffi-engine".to_owned())
            .spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    run_engine(
                        command_receiver,
                        responses,
                        EventSender::bounded(events),
                        move |events| {
                            let mut engine =
                                engine_factory(events, engine_frame_publisher, cursor_updates)
                                    .with_presentation_timing(engine_presentation);
                            engine.set_cancellation(engine_cancellation);
                            engine
                        },
                    );
                }));
                exit_hook();
            }) {
            Ok(worker) => worker,
            Err(_) => {
                drop(commands);
                let _ = response_dispatcher.join();
                let _ = event_dispatcher.join();
                let _ = cursor_dispatcher.join();
                return Err(OpenNowStreamerStatus::Closed);
            }
        };
        Ok(Self {
            presentation,
            commands: Some(commands),
            cancellation,
            command_admission: Mutex::new(()),
            worker: Some(worker),
            response_dispatcher: Some(response_dispatcher),
            event_dispatcher: Some(event_dispatcher),
            cursor_dispatcher: Some(cursor_dispatcher),
            max_command_bytes: if config.max_command_bytes == 0 {
                DEFAULT_MAX_COMMAND_BYTES
            } else {
                config.max_command_bytes
            },
            graphics,
            frame_publisher,
            frame_available,
            input: EmbeddedInputCapture::new(captured_input),
            hid,
            #[cfg(target_os = "windows")]
            windows_adapter_luid: WindowsAdapterLuid::new(config.windows_adapter_luid),
        })
    }

    fn send(&self, bytes: &[u8]) -> OpenNowStreamerStatus {
        if bytes.len() > self.max_command_bytes {
            return OpenNowStreamerStatus::MessageTooLarge;
        }
        let Some(commands) = self.commands.as_ref() else {
            return OpenNowStreamerStatus::Closed;
        };
        let cancels_startup = serde_json::from_slice::<Command>(bytes)
            .is_ok_and(|command| matches!(command.kind.as_str(), "stop" | "shutdown"));
        let Ok(_admission) = self.command_admission.lock() else {
            return OpenNowStreamerStatus::Closed;
        };
        if cancels_startup {
            self.cancellation.cancel();
        }
        match commands.try_send(WorkerCommand::Send(
            bytes.to_vec(),
            self.cancellation.token(),
        )) {
            Ok(()) => OpenNowStreamerStatus::Ok,
            Err(TrySendError::Full(_)) => OpenNowStreamerStatus::QueueFull,
            Err(TrySendError::Disconnected(_)) => OpenNowStreamerStatus::Closed,
        }
    }

    fn shutdown(&mut self) {
        // A Media Foundation worker can outlive the scene and the engine. Close
        // its callback and wait for any active notification before freeing user_data.
        self.frame_available
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        self.cancellation.cancel();
        if let Some(commands) = self.commands.take() {
            let _ = commands.send(WorkerCommand::Destroy);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(dispatcher) = self.response_dispatcher.take() {
            let _ = dispatcher.join();
        }
        if let Some(dispatcher) = self.event_dispatcher.take() {
            let _ = dispatcher.join();
        }
        if let Some(dispatcher) = self.cursor_dispatcher.take() {
            let _ = dispatcher.join();
        }
    }

    #[cfg(test)]
    fn frame_publisher(&self) -> GraphicsFramePublisher {
        self.frame_publisher.clone()
    }
}

impl Drop for OpenNowStreamer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn validate_config(config: &OpenNowStreamerConfig) -> Result<(), OpenNowStreamerStatus> {
    let valid_capacity = |capacity| (1..=MAX_QUEUE_CAPACITY).contains(&capacity);
    if config.abi_version != OPENNOW_STREAMER_FFI_ABI_VERSION
        || config.struct_size < size_of::<OpenNowStreamerConfig>()
        || !valid_capacity(config.command_queue_capacity)
        || !valid_capacity(config.response_queue_capacity)
        || !valid_capacity(config.event_queue_capacity)
        || config.max_command_bytes > MAX_COMMAND_BYTES
        || config.response_callback.is_none()
    {
        return Err(OpenNowStreamerStatus::InvalidConfig);
    }
    Ok(())
}

#[cfg(any(target_os = "windows", test))]
fn validate_windows_adapter_luid(
    configured: WindowsAdapterLuid,
    actual: WindowsAdapterLuid,
) -> Result<(), String> {
    if configured == actual {
        return Ok(());
    }
    Err(format!(
        "configured Windows adapter LUID {:#018x} does not match Qt D3D11 device LUID {:#018x}",
        configured.get(),
        actual.get(),
    ))
}

fn spawn_dispatcher(
    name: &str,
    receiver: Receiver<Value>,
    callback: Callback,
) -> Result<JoinHandle<()>, OpenNowStreamerStatus> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let mut last_telemetry = std::time::Instant::now();
            while let Ok(value) = receiver.recv() {
                let kind = value["type"].as_str().unwrap_or("");
                if should_log_event(kind, &mut last_telemetry, std::time::Instant::now()) {
                    log::log_line(
                        match (kind, value["level"].as_str()) {
                            ("error", _) | (_, Some("error")) => "ERROR",
                            (_, Some("warn")) => "WARN",
                            (_, Some("debug")) => "DEBUG",
                            _ => "INFO",
                        },
                        "native-to-qt",
                        &log::message_summary(&value),
                    );
                }
                callback.invoke(&value);
            }
        })
        .map_err(|_| OpenNowStreamerStatus::Closed)
}

fn should_log_event(
    kind: &str,
    last_telemetry: &mut std::time::Instant,
    now: std::time::Instant,
) -> bool {
    if kind == "controller-rumble" {
        return false;
    }
    if !matches!(kind, "telemetry" | "stats") {
        return true;
    }
    if now.duration_since(*last_telemetry) < std::time::Duration::from_secs(10) {
        return false;
    }
    *last_telemetry = now;
    true
}

fn spawn_cursor_dispatcher(
    receiver: Receiver<CursorUpdate>,
    callback: OpenNowStreamerCursorCallback,
    user_data: usize,
) -> Result<JoinHandle<()>, OpenNowStreamerStatus> {
    thread::Builder::new()
        .name("opennow-ffi-cursor".to_owned())
        .spawn(move || {
            while let Ok(update) = receiver.recv() {
                if let Some(callback) = callback {
                    unsafe {
                        callback(
                            update.start_id.as_ptr(),
                            update.start_id.len(),
                            update.bytes.as_ptr(),
                            update.bytes.len(),
                            user_data as *mut c_void,
                        );
                    }
                }
            }
        })
        .map_err(|_| OpenNowStreamerStatus::Closed)
}

fn run_engine(
    commands: Receiver<WorkerCommand>,
    responses: SyncSender<Value>,
    events: EventSender,
    engine_factory: impl FnOnce(EventSender) -> Engine,
) {
    let mut engine = engine_factory(events);
    while let Ok(command) = commands.recv() {
        let (bytes, token) = match command {
            WorkerCommand::Send(bytes, token) => (bytes, token),
            WorkerCommand::Destroy => break,
        };
        let command: Command = match serde_json::from_slice(&bytes) {
            Ok(command) => command,
            Err(parse_error) => {
                if responses
                    .send(error(None, "invalid-command", parse_error.to_string()))
                    .is_err()
                {
                    break;
                }
                continue;
            }
        };
        let (messages, keep_running) = engine.handle_with_startup_token(command, token);
        for message in messages {
            if responses.send(message).is_err() {
                return;
            }
        }
        if !keep_running {
            break;
        }
    }
}

fn graphics_context(
    context: OpenNowStreamerGraphicsContext,
) -> Result<GraphicsContext, OpenNowStreamerStatus> {
    if context.version != OPENNOW_STREAMER_GRAPHICS_CONTEXT_VERSION
        || context.struct_size < size_of::<OpenNowStreamerGraphicsContext>()
    {
        return Err(OpenNowStreamerStatus::InvalidConfig);
    }
    let api = match context.graphics_api {
        OPENNOW_STREAMER_GRAPHICS_API_D3D11 => GraphicsApi::D3d11,
        OPENNOW_STREAMER_GRAPHICS_API_VULKAN => GraphicsApi::Vulkan,
        OPENNOW_STREAMER_GRAPHICS_API_METAL => GraphicsApi::Metal,
        OPENNOW_STREAMER_GRAPHICS_API_OPENGL => GraphicsApi::OpenGl,
        _ => return Err(OpenNowStreamerStatus::InvalidConfig),
    };
    let supported_capabilities = OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT
        | OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_BUFFER_IMPORT;
    if context.enabled_capabilities & !supported_capabilities != 0
        || (api != GraphicsApi::Vulkan && context.enabled_capabilities != 0)
    {
        return Err(OpenNowStreamerStatus::InvalidConfig);
    }
    Ok(GraphicsContext {
        api,
        instance: context.instance as usize,
        physical_device: context.physical_device as usize,
        device: context.device as usize,
        queue: context.queue as usize,
        queue_family_index: context.queue_family_index,
        vulkan_dmabuf_import_enabled: context.enabled_capabilities
            & OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT
            != 0,
        vulkan_dmabuf_buffer_import_enabled: context.enabled_capabilities
            & OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_BUFFER_IMPORT
            != 0,
    })
}

fn render_command(
    command: OpenNowStreamerRecordCommand,
) -> Result<GraphicsRecordCommand, OpenNowStreamerStatus> {
    if command.version != OPENNOW_STREAMER_RENDER_COMMAND_VERSION
        || command.struct_size < size_of::<OpenNowStreamerRecordCommand>()
        || command.upscale_sharpness > 15
        || command.upscale_denoise > 20
    {
        return Err(OpenNowStreamerStatus::InvalidConfig);
    }
    Ok(GraphicsRecordCommand {
        command_buffer: command.command_buffer as usize,
        frame_slot: command.frame_slot,
        upscale_width: command.upscale_width,
        upscale_height: command.upscale_height,
        upscale_sharpness: command.upscale_sharpness,
        upscale_denoise: command.upscale_denoise,
    })
}

fn recorded_frame(
    api: GraphicsApi,
    frame: GraphicsRecordedFrame,
) -> Result<OpenNowStreamerRecordedFrame, OpenNowStreamerStatus> {
    if frame.resource == 0 || frame.width == 0 || frame.height == 0 {
        return Err(OpenNowStreamerStatus::RenderFailed);
    }
    if frame.color_space != opennow_streamer_platform::GraphicsColorSpace::Sdr709
        && frame.texture_format == GraphicsTextureFormat::Rgba8
    {
        return Err(OpenNowStreamerStatus::RenderFailed);
    }
    Ok(OpenNowStreamerRecordedFrame {
        resource: frame.resource,
        resource_view: frame.resource_view,
        graphics_api: match api {
            GraphicsApi::D3d11 => OPENNOW_STREAMER_GRAPHICS_API_D3D11,
            GraphicsApi::Vulkan => OPENNOW_STREAMER_GRAPHICS_API_VULKAN,
            GraphicsApi::Metal => OPENNOW_STREAMER_GRAPHICS_API_METAL,
            GraphicsApi::OpenGl => OPENNOW_STREAMER_GRAPHICS_API_OPENGL,
        },
        texture_format: match frame.texture_format {
            GraphicsTextureFormat::Rgba8 => OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA8,
            GraphicsTextureFormat::Rgb10A2 => OPENNOW_STREAMER_TEXTURE_FORMAT_RGB10A2,
            GraphicsTextureFormat::Rgba16Float => OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA16F,
        },
        color_space: match frame.color_space {
            opennow_streamer_platform::GraphicsColorSpace::Sdr709 => {
                OPENNOW_STREAMER_COLOR_SPACE_SDR709
            }
            opennow_streamer_platform::GraphicsColorSpace::Pq2020 => {
                OPENNOW_STREAMER_COLOR_SPACE_PQ2020
            }
            opennow_streamer_platform::GraphicsColorSpace::Hlg2020 => {
                OPENNOW_STREAMER_COLOR_SPACE_HLG2020
            }
        },
        width: frame.width,
        height: frame.height,
        frame_slot: frame.frame_slot,
        generation: frame.generation,
        presentation_time_ns: frame.presentation_time_ns,
    })
}

fn graphics_status(error: GraphicsRuntimeError) -> OpenNowStreamerStatus {
    match error {
        GraphicsRuntimeError::InvalidContext(_) | GraphicsRuntimeError::InvalidRenderCommand(_) => {
            OpenNowStreamerStatus::InvalidConfig
        }
        GraphicsRuntimeError::SceneGraphInactive => OpenNowStreamerStatus::GraphicsUnavailable,
        GraphicsRuntimeError::WrongThread => OpenNowStreamerStatus::WrongThread,
        GraphicsRuntimeError::NoFrame => OpenNowStreamerStatus::NoFrame,
        GraphicsRuntimeError::StaleFrame => OpenNowStreamerStatus::StaleFrame,
        GraphicsRuntimeError::FrameAlreadyRecorded => OpenNowStreamerStatus::FrameAlreadyRecorded,
        GraphicsRuntimeError::RecordUnsupported(_) => OpenNowStreamerStatus::GraphicsUnsupported,
        GraphicsRuntimeError::RecordFailed(_) => OpenNowStreamerStatus::RenderFailed,
    }
}

fn graphics_api_name(api: u32) -> &'static str {
    match api {
        OPENNOW_STREAMER_GRAPHICS_API_D3D11 => "d3d11",
        OPENNOW_STREAMER_GRAPHICS_API_VULKAN => "vulkan",
        OPENNOW_STREAMER_GRAPHICS_API_METAL => "metal",
        OPENNOW_STREAMER_GRAPHICS_API_OPENGL => "opengl",
        _ => "unknown",
    }
}

/// Best-effort command-type label for the log. Payloads may carry session
/// secrets, so only the `type` discriminator is ever extracted.
fn command_kind_label(bytes: &[u8]) -> String {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|value| value.get("type")?.as_str().map(str::to_owned))
        .map(|kind| kind.chars().take(64).collect())
        .unwrap_or_else(|| "<unparsed>".to_owned())
}

fn ffi_status(body: impl FnOnce() -> OpenNowStreamerStatus) -> OpenNowStreamerStatus {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(OpenNowStreamerStatus::Panic)
}

#[unsafe(no_mangle)]
/// Points the embedded file log at `path` (UTF-8, NUL-terminated), creating
/// parent directories and rotating a previous log over 2 MiB to
/// `<path>.previous`. The Qt shell passes its diagnostics
/// `native-streamer.log` here at startup so packaged builds — which never
/// spawn the legacy child streamer — still produce video-pipeline logs.
/// Safe to call more than once; logging never affects streaming results.
///
/// # Safety
///
/// `path` must point to readable NUL-terminated bytes for this call.
pub unsafe extern "C" fn opennow_streamer_set_log_file(
    path: *const c_char,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if path.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let path = unsafe { CStr::from_ptr(path) };
        let path = match path.to_str() {
            Ok(path) => path,
            Err(_) => return OpenNowStreamerStatus::InvalidConfig,
        };
        match log::set_log_file(path) {
            Ok(()) => {
                #[cfg(target_os = "windows")]
                log::install_panic_logging();
                log::log_line("INFO", "engine", "file log configured");
                OpenNowStreamerStatus::Ok
            }
            Err(reason) => {
                log::log_line("WARN", "engine", &format!("file log unavailable: {reason}"));
                OpenNowStreamerStatus::InvalidConfig
            }
        }
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Creates one engine handle owned by the caller.
///
/// # Safety
///
/// `config` must point to a readable configuration whose first `struct_size` bytes remain valid
/// for this call. `output` must point to writable storage for one handle pointer. Callback pointers
/// and `user_data` must remain valid until destroy returns. A non-null `vulkan_device` must be
/// live throughout this call; the engine retains its own reference before the worker starts.
pub unsafe extern "C" fn opennow_streamer_create(
    config: *const OpenNowStreamerConfig,
    output: *mut *mut OpenNowStreamer,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if config.is_null() || output.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        unsafe {
            output.write(ptr::null_mut());
        }
        let abi_version = unsafe { ptr::addr_of!((*config).abi_version).read() };
        let struct_size = unsafe { ptr::addr_of!((*config).struct_size).read() };
        if abi_version != OPENNOW_STREAMER_FFI_ABI_VERSION
            || struct_size < size_of::<OpenNowStreamerConfig>()
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let config = unsafe { config.read() };
        let vulkan_device =
            unsafe { config.vulkan_device.as_ref() }.map(|owner| Arc::clone(&owner.device));
        let windows_adapter_luid = WindowsAdapterLuid::new(config.windows_adapter_luid);
        let captured_input = Arc::new(CapturedInputQueue::default());
        let runtime_input = Arc::clone(&captured_input);
        let hid = Arc::new(HidRuntime::new());
        let engine_hid = Arc::clone(&hid);
        match OpenNowStreamer::create(
            config,
            captured_input,
            Arc::clone(&hid),
            move |events, frames, cursor_updates| {
                let cursor_update = Arc::new(move |update: CursorUpdate| {
                    let _ = cursor_updates.try_send(update);
                });
                Engine::with_embedded_media_runtime_and_hid(
                    events,
                    create_embedded_runtime_with_config(
                        frames,
                        runtime_input,
                        Some(cursor_update),
                        EmbeddedRuntimeConfig {
                            vulkan_device,
                            windows_adapter_luid,
                        },
                    ),
                    engine_hid,
                )
            },
            || {},
        ) {
            Ok(handle) => {
                unsafe {
                    output.write(Box::into_raw(Box::new(handle)));
                }
                log::log_line(
                    "INFO",
                    "engine",
                    &format!(
                        "engine created (abi={abi_version} cmdq={} rspq={} evtq={} max_bytes={})",
                        config.command_queue_capacity,
                        config.response_queue_capacity,
                        config.event_queue_capacity,
                        config.max_command_bytes,
                    ),
                );
                OpenNowStreamerStatus::Ok
            }
            Err(status) => {
                log::log_line(
                    "WARN",
                    "engine",
                    &format!("engine create failed: {status:?}"),
                );
                status
            }
        }
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Atomically admits one nonempty UTF-8 paste to the bounded captured input queue.
/// Success acknowledges local admission, not remote delivery.
///
/// # Safety
///
/// `handle` must be null or point to a live handle not being destroyed.
/// `text` must be null or readable for `text_len` bytes for the duration of the call.
pub unsafe extern "C" fn opennow_streamer_submit_text(
    handle: *const OpenNowStreamer,
    text: *const u8,
    text_len: usize,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        use opennow_streamer_protocol::text_input::TextInputError;
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if text_len > OPENNOW_STREAMER_MAX_TEXT_BYTES {
            return OpenNowStreamerStatus::MessageTooLarge;
        }
        if text.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        if text_len == 0 {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let bytes = unsafe { std::slice::from_raw_parts(text, text_len) };
        if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        match handle.input.submit_text(bytes) {
            Ok(()) => OpenNowStreamerStatus::Ok,
            Err(TextInputError::Invalid) => OpenNowStreamerStatus::InvalidConfig,
            Err(TextInputError::TooLarge) => OpenNowStreamerStatus::MessageTooLarge,
            Err(TextInputError::Busy) => OpenNowStreamerStatus::QueueFull,
            Err(TextInputError::Unavailable) => OpenNowStreamerStatus::Closed,
        }
    })
}

#[unsafe(no_mangle)]
/// Submits one keyboard transition to the embedded input queue.
///
/// # Safety
///
/// `handle` must be null or point to a live engine handle that is not being destroyed.
pub unsafe extern "C" fn opennow_streamer_submit_key(
    handle: *const OpenNowStreamer,
    virtual_key: u16,
    modifiers: u16,
    pressed: bool,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        handle.input.submit(CapturedInput::Key {
            virtual_key,
            modifiers,
            pressed,
        });
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
/// Submits one relative mouse movement to the embedded input queue.
///
/// # Safety
///
/// `handle` must be null or point to a live engine handle that is not being destroyed.
pub unsafe extern "C" fn opennow_streamer_submit_mouse_relative(
    handle: *const OpenNowStreamer,
    delta_x: i16,
    delta_y: i16,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        handle
            .input
            .submit(CapturedInput::MouseMove { delta_x, delta_y });
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
/// Submits one absolute mouse position to the embedded input queue.
///
/// # Safety
///
/// `handle` must be null or point to a live engine handle that is not being destroyed.
pub unsafe extern "C" fn opennow_streamer_submit_mouse_absolute(
    handle: *const OpenNowStreamer,
    x: u16,
    y: u16,
    width: u16,
    height: u16,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if width == 0 || height == 0 {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        handle.input.submit(CapturedInput::MouseAbsolute {
            x,
            y,
            width,
            height,
        });
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
/// Submits one mouse-button transition to the embedded input queue.
///
/// # Safety
///
/// `handle` must be null or point to a live engine handle that is not being destroyed.
pub unsafe extern "C" fn opennow_streamer_submit_mouse_button(
    handle: *const OpenNowStreamer,
    button: u8,
    pressed: bool,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if !(1..=5).contains(&button) {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        handle
            .input
            .submit(CapturedInput::MouseButton { button, pressed });
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
/// Submits one mouse-wheel movement to the embedded input queue.
///
/// # Safety
///
/// `handle` must be null or point to a live engine handle that is not being destroyed.
pub unsafe extern "C" fn opennow_streamer_submit_mouse_wheel(
    handle: *const OpenNowStreamer,
    delta_x: i16,
    delta_y: i16,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        handle
            .input
            .submit(CapturedInput::MouseWheel { delta_x, delta_y });
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
/// Submits one gamepad state snapshot to the embedded input queue.
///
/// # Safety
///
/// `handle` must be null or point to a live engine handle that is not being destroyed.
pub unsafe extern "C" fn opennow_streamer_submit_gamepad(
    handle: *const OpenNowStreamer,
    controller_id: u8,
    bitmap: u16,
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    left_stick_x: i16,
    left_stick_y: i16,
    right_stick_x: i16,
    right_stick_y: i16,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if controller_id >= 4 {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        handle.input.submit(CapturedInput::Gamepad {
            controller_id,
            bitmap,
            buttons,
            left_trigger,
            right_trigger,
            left_stick_x,
            left_stick_y,
            right_stick_x,
            right_stick_y,
        });
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn opennow_streamer_replace_sdl_device_claims(
    handle: *const OpenNowStreamer,
    claims: *const OpenNowSdlDeviceClaim,
    claim_count: usize,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if claim_count > 4 {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        if claim_count > 0 && claims.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let mut entries = [None; 4];
        for (index, entry) in entries.iter_mut().enumerate().take(claim_count) {
            let claim = unsafe { claims.add(index).read() };
            let Some(claim) =
                SdlDeviceClaim::new(claim.slot, claim.incarnation, claim.vendor, claim.product)
            else {
                return OpenNowStreamerStatus::SdlClaimRejected;
            };
            *entry = Some(claim);
        }
        match handle.hid.replace_inventory(&entries).outcome {
            InventoryOutcome::Replaced => OpenNowStreamerStatus::Ok,
            InventoryOutcome::DuplicateSlot
            | InventoryOutcome::DuplicateIncarnation
            | InventoryOutcome::MalformedEntry => OpenNowStreamerStatus::SdlClaimRejected,
        }
    })
}

fn generic_hid_status(result: Result<(), GenericError>) -> OpenNowStreamerStatus {
    match result {
        Ok(()) => OpenNowStreamerStatus::Ok,
        Err(GenericError::StaleSource | GenericError::Unbound | GenericError::Inactive) => {
            OpenNowStreamerStatus::Closed
        }
        Err(GenericError::Overflow | GenericError::Faulted) => OpenNowStreamerStatus::QueueFull,
        Err(GenericError::DescriptorTooLarge) => OpenNowStreamerStatus::MessageTooLarge,
        Err(_) => OpenNowStreamerStatus::InvalidConfig,
    }
}

#[unsafe(no_mangle)]
/// Atomically replaces generic HID inventory, copying all descriptors before returning.
///
/// # Safety
///
/// `handle` must be null or a live handle not being destroyed. `interfaces` must be null
/// or point to `count` readable entries, each with a readable version and size header.
/// Entries with a valid header must be fully readable and their nonempty descriptors
/// must point to `descriptor_len` readable bytes for the duration of this call.
pub unsafe extern "C" fn opennow_streamer_replace_generic_hid_inventory(
    handle: *const OpenNowStreamer,
    interfaces: *const OpenNowGenericHidInterface,
    count: usize,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if count > 128 {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        if count > 0 && interfaces.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let mut devices: Vec<GenericDevice> = Vec::with_capacity(8);
        for index in 0..count {
            let entry = unsafe { interfaces.add(index) };
            let version = unsafe { ptr::addr_of!((*entry).version).read() };
            let struct_size = unsafe { ptr::addr_of!((*entry).struct_size).read() };
            if version != OPENNOW_STREAMER_GENERIC_HID_VERSION
                || struct_size < size_of::<OpenNowGenericHidInterface>()
            {
                return OpenNowStreamerStatus::InvalidConfig;
            }
            let entry = unsafe { entry.read() };
            if entry.slot >= 8
                || entry.incarnation == 0
                || entry.reserved != 0
                || entry.reserved2 != 0
            {
                return OpenNowStreamerStatus::InvalidConfig;
            }
            if entry.descriptor_len > 4096 {
                return OpenNowStreamerStatus::MessageTooLarge;
            }
            if entry.descriptor_len > 0 && entry.descriptor.is_null() {
                return OpenNowStreamerStatus::NullPointer;
            }
            let device =
                if let Some(device) = devices.iter_mut().find(|device| device.slot == entry.slot) {
                    if device.incarnation != entry.incarnation
                        || device.vendor != entry.vendor
                        || device.product != entry.product
                        || device.revision != entry.revision
                    {
                        return OpenNowStreamerStatus::InvalidConfig;
                    }
                    device
                } else {
                    devices.push(GenericDevice {
                        slot: entry.slot,
                        incarnation: entry.incarnation,
                        vendor: entry.vendor,
                        product: entry.product,
                        revision: entry.revision,
                        interfaces: Vec::new(),
                    });
                    devices.last_mut().expect("inserted device")
                };
            if device.interfaces.len() >= 16 {
                return OpenNowStreamerStatus::InvalidConfig;
            }
            let descriptor = if entry.descriptor_len == 0 {
                Vec::new()
            } else {
                unsafe { std::slice::from_raw_parts(entry.descriptor, entry.descriptor_len) }
                    .to_vec()
            };
            device.interfaces.push(GenericInterface {
                number: entry.interface_number,
                descriptor,
            });
        }
        generic_hid_status(handle.hid.generic.replace_inventory(devices))
    })
}

#[unsafe(no_mangle)]
/// Copies one bounded generic HID report into the runtime queue.
///
/// # Safety
///
/// `handle` must be null or a live handle not being destroyed. `report` must be null
/// or have a readable version and size header. A valid header requires a fully
/// readable report and `byte_count` readable bytes when the payload is nonempty.
pub unsafe extern "C" fn opennow_streamer_submit_generic_hid_report(
    handle: *const OpenNowStreamer,
    report: *const OpenNowGenericHidReport,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if report.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let version = unsafe { ptr::addr_of!((*report).version).read() };
        let struct_size = unsafe { ptr::addr_of!((*report).struct_size).read() };
        if version != OPENNOW_STREAMER_GENERIC_HID_VERSION
            || struct_size < size_of::<OpenNowGenericHidReport>()
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let report = unsafe { report.read() };
        if report.slot >= 8 || report.incarnation == 0 || report.error > 1 || report.operation > 4 {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        if report.byte_count > 256 {
            return OpenNowStreamerStatus::MessageTooLarge;
        }
        if report.byte_count > 0 && report.bytes.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let bytes = if report.byte_count == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(report.bytes, report.byte_count) }.to_vec()
        };
        generic_hid_status(handle.hid.generic.submit_report(GenericReport {
            slot: report.slot,
            incarnation: report.incarnation,
            interface: report.interface_number,
            operation: report.operation,
            error: report.error == 1,
            bytes,
        }))
    })
}

#[unsafe(no_mangle)]
/// Takes one pending generic HID output command, or returns Closed if none is pending.
///
/// # Safety
///
/// `handle` must be null or a live handle not being destroyed. `output` must be null
/// or have a readable version and size header. A valid header requires writable
/// storage for one complete `OpenNowGenericHidOutput` for the duration of this call.
pub unsafe extern "C" fn opennow_streamer_take_generic_hid_output(
    handle: *const OpenNowStreamer,
    output: *mut OpenNowGenericHidOutput,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if output.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let version = unsafe { ptr::addr_of!((*output).version).read() };
        let struct_size = unsafe { ptr::addr_of!((*output).struct_size).read() };
        if version != OPENNOW_STREAMER_GENERIC_HID_VERSION
            || struct_size < size_of::<OpenNowGenericHidOutput>()
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let Some(command) = handle.hid.generic.take_output() else {
            return OpenNowStreamerStatus::Closed;
        };
        let mut result = OpenNowGenericHidOutput {
            version: OPENNOW_STREAMER_GENERIC_HID_VERSION,
            struct_size: size_of::<OpenNowGenericHidOutput>(),
            slot: command.slot,
            interface_number: command.interface,
            operation: command.operation,
            reserved: 0,
            incarnation: command.incarnation,
            byte_count: command.bytes.len(),
            bytes: [0; 256],
        };
        result.bytes[..command.bytes.len()].copy_from_slice(&command.bytes);
        unsafe { output.write(result) };
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
/// # Safety
/// `handle` must be null or live and not being destroyed. `admissions` must be null
/// or have a readable version/size header and writable storage for the complete snapshot.
pub unsafe extern "C" fn opennow_streamer_get_generic_hid_admissions(
    handle: *const OpenNowStreamer,
    admissions: *mut OpenNowGenericHidAdmissions,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if admissions.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let version = unsafe { ptr::addr_of!((*admissions).version).read() };
        let struct_size = unsafe { ptr::addr_of!((*admissions).struct_size).read() };
        if version != OPENNOW_STREAMER_GENERIC_HID_VERSION
            || struct_size < size_of::<OpenNowGenericHidAdmissions>()
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let snapshot = handle.hid.generic.admissions_snapshot();
        let mut result = OpenNowGenericHidAdmissions {
            version: OPENNOW_STREAMER_GENERIC_HID_VERSION,
            struct_size: size_of::<OpenNowGenericHidAdmissions>(),
            count: snapshot.len(),
            devices: [OpenNowGenericHidAdmission::default(); 8],
        };
        for (target, source) in result.devices.iter_mut().zip(snapshot) {
            *target = OpenNowGenericHidAdmission {
                slot: source.slot,
                incarnation: source.incarnation,
                admission: match source.admission {
                    GenericAdmission::Pending => 0,
                    GenericAdmission::Admitted => 1,
                    GenericAdmission::Declined => 2,
                },
                reserved: [0; 6],
            };
        }
        unsafe { admissions.write(result) };
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn opennow_streamer_submit_sony_snapshot(
    handle: *const OpenNowStreamer,
    snapshot: *const OpenNowSonySnapshot,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        let Some(raw) = (unsafe { snapshot.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        if raw.version != OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION
            || raw.struct_size < size_of::<OpenNowSonySnapshot>()
            || raw.reserved != [0; 2]
            || raw.reserved2 != [0; 2]
            || raw.reserved3 != 0
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        if raw.touchpad_click > 1 || raw.contact_active.iter().any(|flag| *flag > 1) {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        if raw
            .contact_x
            .iter()
            .chain(raw.contact_y.iter())
            .any(|coordinate| !coordinate.is_finite())
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let mut snapshot = SonySnapshot::neutral(raw.slot, raw.incarnation, raw.observed_at_us);
        snapshot.buttons = raw.buttons;
        snapshot.left_trigger = raw.left_trigger;
        snapshot.right_trigger = raw.right_trigger;
        snapshot.left_stick_x = raw.left_stick_x;
        snapshot.left_stick_y = raw.left_stick_y;
        snapshot.right_stick_x = raw.right_stick_x;
        snapshot.right_stick_y = raw.right_stick_y;
        snapshot.touchpad_click = raw.touchpad_click == 1;
        for index in 0..2 {
            snapshot.contacts[index] = opennow_streamer_hid::SonyContact {
                active: raw.contact_active[index] == 1,
                x: opennow_streamer_hid::ds4::normalize_touch_axis(raw.contact_x[index]),
                y: opennow_streamer_hid::ds4::normalize_touch_axis(raw.contact_y[index]),
            };
        }
        match handle
            .hid
            .submit_snapshot_with(snapshot, |snapshot, bitmap| {
                handle.input.submit(CapturedInput::Gamepad {
                    controller_id: snapshot.slot,
                    bitmap,
                    buttons: snapshot.buttons,
                    left_trigger: snapshot.left_trigger,
                    right_trigger: snapshot.right_trigger,
                    left_stick_x: snapshot.left_stick_x,
                    left_stick_y: snapshot.left_stick_y.saturating_neg(),
                    right_stick_x: snapshot.right_stick_x,
                    right_stick_y: snapshot.right_stick_y.saturating_neg(),
                });
            }) {
            SnapshotAdmission::Admitted => OpenNowStreamerStatus::Ok,
            SnapshotAdmission::AdmittedInactive => OpenNowStreamerStatus::SonyInactive,
            SnapshotAdmission::Unbound | SnapshotAdmission::StaleSource => {
                OpenNowStreamerStatus::Closed
            }
            SnapshotAdmission::Faulted | SnapshotAdmission::Overflow => {
                OpenNowStreamerStatus::QueueFull
            }
        }
    })
}

#[unsafe(no_mangle)]
/// Submits one shell-local action to the embedded input queue.
///
/// # Safety
///
/// `handle` must be null or point to a live engine handle that is not being destroyed.
pub unsafe extern "C" fn opennow_streamer_submit_local_action(
    handle: *const OpenNowStreamer,
    action: u32,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return OpenNowStreamerStatus::NullPointer;
        };
        let action = match action {
            OPENNOW_STREAMER_LOCAL_ACTION_GUIDE => EmbeddedLocalAction::Guide,
            OPENNOW_STREAMER_LOCAL_ACTION_SCREENSHOT => EmbeddedLocalAction::Screenshot,
            OPENNOW_STREAMER_LOCAL_ACTION_RECORDING_TOGGLE => EmbeddedLocalAction::RecordingToggle,
            _ => return OpenNowStreamerStatus::InvalidConfig,
        };
        handle.input.submit_local_action(action);
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
/// Changes native input capture state for the Qt window.
///
/// # Safety
///
/// `handle` must be null or point to a live engine handle that is not being destroyed.
/// `raw_input_active` must be null or point to writable storage for one `bool`.
pub unsafe extern "C" fn opennow_streamer_set_capture_active(
    handle: *const OpenNowStreamer,
    active: bool,
    relative_mouse: bool,
    window_handle: usize,
    raw_input_active: *mut bool,
) -> OpenNowStreamerStatus {
    ffi_status(|| {
        if handle.is_null() || raw_input_active.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let handle = unsafe { &*handle };
        handle.hid.set_active(active);
        let raw = handle
            .input
            .set_active(active, relative_mouse, window_handle);
        unsafe {
            raw_input_active.write(raw);
        }
        OpenNowStreamerStatus::Ok
    })
}

#[unsafe(no_mangle)]
/// Binds the caller's live graphics objects to the current scene-graph render thread.
///
/// Repeating the call with an identical context is idempotent. A changed context invalidates any
/// queued or acquired frame from the previous context.
///
/// # Safety
///
/// `handle` must be live and must not race with destroy. `context` must point to a readable
/// versioned context. Its native graphics objects must remain live until scene-graph shutdown,
/// and this call must run on the thread that will acquire and record frames.
pub unsafe extern "C" fn opennow_streamer_set_graphics_context(
    handle: *const OpenNowStreamer,
    context: *const OpenNowStreamerGraphicsContext,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || context.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let version = unsafe { ptr::addr_of!((*context).version).read() };
        let struct_size = unsafe { ptr::addr_of!((*context).struct_size).read() };
        if version != OPENNOW_STREAMER_GRAPHICS_CONTEXT_VERSION
            || struct_size < size_of::<OpenNowStreamerGraphicsContext>()
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let api_name = graphics_api_name(unsafe { ptr::addr_of!((*context).graphics_api).read() });
        let context = match graphics_context(unsafe { context.read() }) {
            Ok(context) => context,
            Err(status) => {
                log::log_line(
                    "WARN",
                    "graphics",
                    &format!("graphics context rejected (api={api_name}): {status:?}"),
                );
                return status;
            }
        };
        let handle = unsafe { &*handle };
        #[cfg(target_os = "windows")]
        if context.api == GraphicsApi::D3d11
            && let Some(configured) = handle.windows_adapter_luid
        {
            let validation = unsafe {
                opennow_streamer_platform::d3d11_adapter_luid(context.device as *mut c_void)
            }
            .and_then(|actual| validate_windows_adapter_luid(configured, actual));
            if let Err(error) = validation {
                log::log_line(
                    "WARN",
                    "graphics",
                    &format!("graphics context rejected: {error}"),
                );
                return OpenNowStreamerStatus::GraphicsUnavailable;
            }
        }
        let status = handle
            .graphics
            .initialize(context)
            .map_or_else(graphics_status, |()| OpenNowStreamerStatus::Ok);
        log::log_line(
            if status == OpenNowStreamerStatus::Ok {
                "INFO"
            } else {
                "WARN"
            },
            "graphics",
            &format!(
                "graphics context initialized (api={api_name} dmabuf_image_import={} dmabuf_buffer_import={}): {status:?}",
                context.vulkan_dmabuf_import_enabled, context.vulkan_dmabuf_buffer_import_enabled
            ),
        );
        status
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Acquires the newest pending GPU frame and transfers one retained reference to the caller.
///
/// # Safety
///
/// `handle` must be live. `output` and `info` must point to writable storage. The call must run on
/// the bound render thread. A successful token must be released exactly once.
pub unsafe extern "C" fn opennow_streamer_acquire_latest_frame(
    handle: *const OpenNowStreamer,
    output: *mut *mut OpenNowStreamerFrame,
    info: *mut OpenNowStreamerFrameInfo,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || output.is_null() || info.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        unsafe {
            output.write(ptr::null_mut());
            info.write(OpenNowStreamerFrameInfo::default());
        }
        let token = match unsafe { &*handle }.graphics.acquire_latest() {
            Ok(token) => token,
            Err(error) => {
                let status = graphics_status(error);
                if status != OpenNowStreamerStatus::NoFrame {
                    log::log_throttled(
                        "acquire-latest-frame",
                        "WARN",
                        "present",
                        &format!("acquire latest frame failed: {status:?}"),
                    );
                }
                return status;
            }
        };
        let frame_info = token.info();
        let mut acquired_info = OpenNowStreamerFrameInfo {
            width: frame_info.width,
            height: frame_info.height,
            sequence: frame_info.sequence,
            presentation_time_ns: frame_info.presentation_time_ns,
            ..OpenNowStreamerFrameInfo::default()
        };
        let precision = if cfg!(target_os = "windows") {
            Some(PresentationTimestampPrecision::Windows)
        } else if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            Some(PresentationTimestampPrecision::Linux)
        } else if cfg!(target_os = "macos") {
            Some(PresentationTimestampPrecision::MacOs)
        } else {
            None
        };
        let presentation = &unsafe { &*handle }.presentation;
        let config = presentation.config();
        if let Some(source) = precision.and_then(|precision| {
            presentation.lookup_source(
                config.generation,
                config.scene_epoch,
                frame_info.presentation_time_ns,
                precision,
                std::time::Instant::now(),
            )
        }) {
            acquired_info.sender_generation = source.generation;
            acquired_info.sender_scene_epoch = source.scene_epoch;
            acquired_info.sender_frame_index = source.frame_index;
            acquired_info.sender_timing_flags = OPENNOW_STREAMER_FRAME_TIMING_CAPTURE
                | if source.timing.sender_paced.is_some() {
                    OPENNOW_STREAMER_FRAME_TIMING_PACED
                } else {
                    0
                }
                | if source.timing.presentation_time_us.is_some() {
                    OPENNOW_STREAMER_FRAME_TIMING_PRESENTATION
                } else {
                    0
                };
            acquired_info.sender_capture_time_us = source.timing.capture_time_us;
            acquired_info.sender_paced = u32::from(source.timing.sender_paced.unwrap_or(0));
            acquired_info.sender_presentation_time_us =
                source.timing.presentation_time_us.unwrap_or(0);
        }
        if !FIRST_FRAME_LOGGED.swap(true, Ordering::Relaxed) {
            log::log_line(
                "INFO",
                "present",
                &format!(
                    "first frame acquired ({}x{} seq={})",
                    frame_info.width, frame_info.height, frame_info.sequence,
                ),
            );
        }
        unsafe {
            info.write(acquired_info);
            output.write(Box::into_raw(Box::new(OpenNowStreamerFrame { token })));
        }
        OpenNowStreamerStatus::Ok
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Records the acquired frame into the caller's current GPU command stream.
///
/// # Safety
///
/// `handle` and `frame` must be live and belong to the same streamer. `command` must describe a
/// writable command buffer owned by the bound graphics context. This call must happen before the
/// QQuickRhiItem render pass begins. `output` receives textures that can then be sampled inside the
/// item pass. All native objects must remain valid for the call, which must run on the bound render
/// thread.
pub unsafe extern "C" fn opennow_streamer_record_frame(
    handle: *const OpenNowStreamer,
    frame: *const OpenNowStreamerFrame,
    command: *const OpenNowStreamerRecordCommand,
    output: *mut OpenNowStreamerRecordedFrame,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || frame.is_null() || command.is_null() || output.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        unsafe {
            output.write(OpenNowStreamerRecordedFrame::default());
        }
        let version = unsafe { ptr::addr_of!((*command).version).read() };
        let struct_size = unsafe { ptr::addr_of!((*command).struct_size).read() };
        if version != OPENNOW_STREAMER_RENDER_COMMAND_VERSION
            || struct_size < size_of::<OpenNowStreamerRecordCommand>()
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let command = match render_command(unsafe { command.read() }) {
            Ok(command) => command,
            Err(status) => return status,
        };
        let handle = unsafe { &*handle };
        let recorded = match handle.graphics.record(&unsafe { &*frame }.token, command) {
            Ok(recorded) => recorded,
            Err(error) => {
                // Expected during asynchronous decoder bootstrap. Qt keeps the
                // current surface and waits for the decoder's frame-ready event.
                if error == GraphicsRuntimeError::NoFrame {
                    log::log_throttled(
                        "record-not-ready",
                        "INFO",
                        "present",
                        "decoder output pending; waiting for frame-ready",
                    );
                    return OpenNowStreamerStatus::NoFrame;
                }
                // Preserve the platform failure before collapsing it to an ABI
                // status. Graphics errors contain local stage/device details,
                // not session context; bound the diagnostic on the render path.
                let detail: String = error.to_string().chars().take(512).collect();
                let status = graphics_status(error);
                log::log_throttled(
                    "record-frame",
                    "WARN",
                    "present",
                    &format!("record frame failed: {status:?} detail={detail}"),
                );
                return status;
            }
        };
        let api = match handle.frame_publisher.context() {
            Some(lease) => lease.context().api,
            None => return OpenNowStreamerStatus::GraphicsUnavailable,
        };
        let recorded = match recorded_frame(api, recorded) {
            Ok(recorded) => recorded,
            Err(status) => return status,
        };
        unsafe {
            output.write(recorded);
        }
        OpenNowStreamerStatus::Ok
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Releases one acquired frame token.
///
/// # Safety
///
/// `frame` must be a live token returned by acquire and must be released exactly once. Release may
/// run on any thread and remains valid after scene-graph shutdown.
pub unsafe extern "C" fn opennow_streamer_release_frame(
    frame: *mut OpenNowStreamerFrame,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if frame.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        drop(unsafe { Box::from_raw(frame) });
        OpenNowStreamerStatus::Ok
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Invalidates queued frames and releases all scene-graph-owned graphics state.
///
/// Acquired tokens remain releasable but cannot be recorded. The handle can later bind a new
/// context, including from a replacement render thread.
///
/// # Safety
///
/// `handle` must be live and the call must run on the currently bound render thread. It must not
/// race with another graphics operation or destroy. Submit and drain commands and release host
/// texture wrappers first, while the borrowed device is still live. RenderFailed still invalidates
/// the graphics context; WrongThread does not.
pub unsafe extern "C" fn opennow_streamer_scene_graph_shutdown(
    handle: *const OpenNowStreamer,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let status = unsafe { &*handle }
            .graphics
            .shutdown()
            .map_or_else(graphics_status, |()| OpenNowStreamerStatus::Ok);
        if status != OpenNowStreamerStatus::WrongThread {
            unsafe { &*handle }.presentation.invalidate_scene();
        }
        FIRST_FRAME_LOGGED.store(false, Ordering::Relaxed);
        log::log_line(
            "INFO",
            "graphics",
            &format!("scene graph shutdown: {status:?}"),
        );
        status
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Reads negotiated session presentation policy without using the engine command queue.
///
/// # Safety
/// `handle` must be live and must not race with destroy. `output` must contain a readable
/// version/size prefix and a writable allocation of its declared size.
pub unsafe extern "C" fn opennow_streamer_get_presentation_config(
    handle: *const OpenNowStreamer,
    output: *mut OpenNowStreamerPresentationConfig,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || output.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let version = unsafe { ptr::addr_of!((*output).version).read() };
        let struct_size = unsafe { ptr::addr_of!((*output).struct_size).read() };
        if version != OPENNOW_STREAMER_PRESENTATION_VERSION
            || struct_size < size_of::<OpenNowStreamerPresentationConfig>()
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let config = unsafe { &*handle }.presentation.config();
        unsafe {
            output.write(OpenNowStreamerPresentationConfig {
                version: OPENNOW_STREAMER_PRESENTATION_VERSION,
                struct_size: size_of::<OpenNowStreamerPresentationConfig>(),
                generation: config.generation,
                scene_epoch: config.scene_epoch,
                active: u32::from(config.active),
                fps: config.fps,
                cloud_gsync: u32::from(config.cloud_gsync),
                feedback_mode: config.feedback_mode,
                sender_pacing: config.sender_pacing,
            });
        }
        OpenNowStreamerStatus::Ok
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Admits a bounded, explicitly sourced presentation observation.
///
/// # Safety
/// `handle` must be live and must not race with destroy. `sample` must have a readable
/// version/size prefix and a readable allocation of its declared size.
pub unsafe extern "C" fn opennow_streamer_submit_presentation_sample(
    handle: *const OpenNowStreamer,
    sample: *const OpenNowStreamerPresentationSample,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || sample.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        let version = unsafe { ptr::addr_of!((*sample).version).read() };
        let struct_size = unsafe { ptr::addr_of!((*sample).struct_size).read() };
        if version != OPENNOW_STREAMER_PRESENTATION_VERSION
            || struct_size < size_of::<OpenNowStreamerPresentationSample>()
        {
            return OpenNowStreamerStatus::InvalidConfig;
        }
        let handle = unsafe { &*handle };
        let sample = unsafe { sample.read() };
        let accepted = handle.presentation.submit(
            PresentationSample {
                generation: sample.generation,
                scene_epoch: sample.scene_epoch,
                presentation_time_ns: sample.presentation_time_ns,
                render_duration_ns: sample.render_duration_ns,
                render_present_to_complete_ns: sample.render_present_to_complete_ns,
                completion_age_ns: sample.completion_age_ns,
                vsync_interval_ns: sample.vsync_interval_ns,
                completion_kind: sample.completion_kind,
                valid_fields: sample.valid_fields,
            },
            std::time::Instant::now(),
        );
        if accepted {
            OpenNowStreamerStatus::Ok
        } else {
            OpenNowStreamerStatus::StaleFrame
        }
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Copies and queues one serialized protocol command.
///
/// # Safety
///
/// `handle` must be a live handle returned by create and must not race with destroy. When `length`
/// is nonzero, `bytes` must identify a readable allocation of at least `length` bytes.
pub unsafe extern "C" fn opennow_streamer_send(
    handle: *const OpenNowStreamer,
    bytes: *const u8,
    length: usize,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() || (bytes.is_null() && length != 0) {
            return OpenNowStreamerStatus::NullPointer;
        }
        let handle = unsafe { &*handle };
        let bytes = if length == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(bytes, length) }
        };
        let summary = serde_json::from_slice::<Value>(bytes)
            .map(|value| log::message_summary(&value))
            .unwrap_or_else(|_| command_kind_label(bytes));
        let status = handle.send(bytes);
        log::log_line(
            "INFO",
            "qt-to-native",
            &format!("{summary} bytes={length} queue_result={status:?}"),
        );
        status
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[unsafe(no_mangle)]
/// Stops the engine, drains callbacks, and consumes the handle.
///
/// # Safety
///
/// `handle` must be a live handle returned by create. It must be passed to destroy exactly once,
/// with no concurrent or subsequent access through the pointer.
pub unsafe extern "C" fn opennow_streamer_destroy(
    handle: *mut OpenNowStreamer,
) -> OpenNowStreamerStatus {
    match catch_unwind(AssertUnwindSafe(|| {
        if handle.is_null() {
            return OpenNowStreamerStatus::NullPointer;
        }
        if unsafe { &*handle }.graphics.is_active() {
            return OpenNowStreamerStatus::SceneGraphActive;
        }
        let mut handle = unsafe { Box::from_raw(handle) };
        handle.shutdown();
        FIRST_FRAME_LOGGED.store(false, Ordering::Relaxed);
        log::log_line("INFO", "engine", "engine destroyed");
        OpenNowStreamerStatus::Ok
    })) {
        Ok(status) => status,
        Err(_) => OpenNowStreamerStatus::Panic,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex};
    use std::time::{Duration, Instant};

    use opennow_streamer_platform::{GraphicsFrame, GraphicsFrameInfo, create_test_runtime};
    use serde_json::json;

    use super::*;
    use opennow_streamer_hid::SourceMode;

    #[test]
    fn logging_throttles_only_periodic_snapshots_not_drop_deltas_or_warnings() {
        let now = Instant::now();
        let mut last_telemetry = now;
        for seconds in 0..10 {
            let current = now + Duration::from_secs(seconds);
            assert!(!should_log_event("telemetry", &mut last_telemetry, current));
            assert!(!should_log_event("stats", &mut last_telemetry, current));
            for kind in ["log", "error", "status"] {
                assert!(should_log_event(kind, &mut last_telemetry, current));
            }
            assert_eq!(last_telemetry, now);
        }
        assert!(should_log_event(
            "telemetry",
            &mut last_telemetry,
            now + Duration::from_secs(10)
        ));
        assert_eq!(last_telemetry, now + Duration::from_secs(10));
    }

    #[test]
    fn hdr_recorded_frames_preserve_color_space_and_precision() {
        use opennow_streamer_platform::GraphicsColorSpace;
        for (color_space, wire_color) in [
            (
                GraphicsColorSpace::Sdr709,
                OPENNOW_STREAMER_COLOR_SPACE_SDR709,
            ),
            (
                GraphicsColorSpace::Pq2020,
                OPENNOW_STREAMER_COLOR_SPACE_PQ2020,
            ),
            (
                GraphicsColorSpace::Hlg2020,
                OPENNOW_STREAMER_COLOR_SPACE_HLG2020,
            ),
        ] {
            for (texture_format, wire_format) in [
                (
                    GraphicsTextureFormat::Rgba8,
                    OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA8,
                ),
                (
                    GraphicsTextureFormat::Rgb10A2,
                    OPENNOW_STREAMER_TEXTURE_FORMAT_RGB10A2,
                ),
                (
                    GraphicsTextureFormat::Rgba16Float,
                    OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA16F,
                ),
            ] {
                let result = recorded_frame(
                    GraphicsApi::Vulkan,
                    GraphicsRecordedFrame {
                        resource: 1,
                        resource_view: 2,
                        texture_format,
                        color_space,
                        width: 1920,
                        height: 1080,
                        frame_slot: 0,
                        generation: 7,
                        presentation_time_ns: 123456789,
                    },
                );
                if color_space != GraphicsColorSpace::Sdr709
                    && texture_format == GraphicsTextureFormat::Rgba8
                {
                    assert_eq!(result, Err(OpenNowStreamerStatus::RenderFailed));
                } else {
                    let frame = result.expect("supported color texture");
                    assert_eq!(frame.color_space, wire_color);
                    assert_eq!(frame.texture_format, wire_format);
                    assert_eq!(frame.generation, 7);
                    assert_eq!(frame.presentation_time_ns, 123456789);
                }
            }
        }
    }

    #[test]
    fn hdr_abi_rejects_pre_color_metadata_clients() {
        let messages = CallbackMessages::default();
        let mut config = test_config(&messages);
        config.abi_version = 5;
        assert_eq!(
            validate_config(&config),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        assert_eq!(
            std::mem::offset_of!(OpenNowStreamerRecordedFrame, color_space),
            std::mem::offset_of!(OpenNowStreamerRecordedFrame, texture_format) + size_of::<u32>()
        );
    }

    #[test]
    fn abi_five_appends_the_shared_vulkan_owner() {
        assert_eq!(OPENNOW_STREAMER_VULKAN_DEVICE_INFO_VERSION, 1);
        assert_eq!(
            std::mem::offset_of!(OpenNowStreamerConfig, vulkan_device),
            std::mem::offset_of!(OpenNowStreamerConfig, user_data) + size_of::<*mut c_void>(),
        );
        assert_eq!(
            std::mem::offset_of!(OpenNowStreamerVulkanDeviceInfo, physical_device),
            std::mem::offset_of!(OpenNowStreamerVulkanDeviceInfo, instance)
                + size_of::<*mut c_void>(),
        );
        assert_eq!(
            std::mem::offset_of!(OpenNowStreamerVulkanDeviceInfo, graphics_queue_index),
            std::mem::offset_of!(OpenNowStreamerVulkanDeviceInfo, graphics_queue_family_index)
                + size_of::<u32>(),
        );
        let messages = CallbackMessages::default();
        let mut config = test_config(&messages);
        config.abi_version = 4;
        assert_eq!(
            validate_config(&config),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        config.abi_version = OPENNOW_STREAMER_FFI_ABI_VERSION;
        config.struct_size = std::mem::offset_of!(OpenNowStreamerConfig, vulkan_device);
        assert_eq!(
            validate_config(&config),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
    }

    #[test]
    fn abi_twelve_adds_the_deterministic_graphics_unsupported_status() {
        assert_eq!(OPENNOW_STREAMER_FFI_ABI_VERSION, 18);
        assert_eq!(OpenNowStreamerStatus::GraphicsUnsupported as i32, 15);
        let header = include_str!("../include/opennow_streamer_ffi.h");
        assert!(header.contains("OPENNOW_STREAMER_GRAPHICS_UNSUPPORTED = 15,"));
    }

    #[test]
    fn abi_eleven_appends_the_sony_snapshot_contract() {
        const { assert!(OPENNOW_STREAMER_FFI_ABI_VERSION >= 11) };
        assert_eq!(std::mem::offset_of!(OpenNowSdlDeviceClaim, incarnation), 8);
        assert_eq!(std::mem::offset_of!(OpenNowSdlDeviceClaim, vendor), 16);
        assert_eq!(std::mem::offset_of!(OpenNowSdlDeviceClaim, product), 18);
        assert_eq!(size_of::<OpenNowSdlDeviceClaim>(), 24);
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, struct_size), 8);
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, slot), 16);
        assert_eq!(
            std::mem::offset_of!(OpenNowSonySnapshot, touchpad_click),
            17
        );
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, incarnation), 24);
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, buttons), 32);
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, left_trigger), 34);
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, left_stick_x), 36);
        assert_eq!(
            std::mem::offset_of!(OpenNowSonySnapshot, contact_active),
            44
        );
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, contact_x), 48);
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, contact_y), 56);
        assert_eq!(std::mem::offset_of!(OpenNowSonySnapshot, reserved3), 64);
        assert_eq!(
            std::mem::offset_of!(OpenNowSonySnapshot, observed_at_us),
            72
        );
        assert_eq!(size_of::<OpenNowSonySnapshot>(), 80);
    }

    #[test]
    fn abi_ten_appends_the_windows_adapter_luid() {
        const { assert!(OPENNOW_STREAMER_FFI_ABI_VERSION >= 10) };
        assert_eq!(
            std::mem::offset_of!(OpenNowStreamerConfig, windows_adapter_luid),
            std::mem::offset_of!(OpenNowStreamerConfig, vulkan_device)
                + size_of::<*const OpenNowStreamerVulkanDevice>(),
        );
        let messages = CallbackMessages::default();
        let mut config = test_config(&messages);
        config.struct_size = std::mem::offset_of!(OpenNowStreamerConfig, windows_adapter_luid);
        assert_eq!(
            validate_config(&config),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        config.struct_size = size_of::<OpenNowStreamerConfig>();
        config.windows_adapter_luid = 0;
        assert_eq!(WindowsAdapterLuid::new(config.windows_adapter_luid), None);
        config.windows_adapter_luid = 0x1122_3344_ffff_fffe;
        assert_eq!(
            WindowsAdapterLuid::new(config.windows_adapter_luid).map(WindowsAdapterLuid::get),
            Some(0x1122_3344_ffff_fffe)
        );
    }

    #[test]
    fn configured_windows_adapter_must_match_the_adopted_device() {
        let configured = WindowsAdapterLuid::new(0x0000_0001_1122_3344).expect("configured LUID");
        assert_eq!(
            validate_windows_adapter_luid(configured, configured),
            Ok(())
        );
        let actual = WindowsAdapterLuid::new(0x0000_0002_5566_7788).expect("actual LUID");
        assert_eq!(
            validate_windows_adapter_luid(configured, actual),
            Err("configured Windows adapter LUID 0x0000000111223344 does not match Qt D3D11 device LUID 0x0000000255667788".to_owned())
        );
    }

    #[test]
    fn vulkan_owner_exports_reject_null_pointers() {
        assert_eq!(
            unsafe { opennow_streamer_vulkan_device_create(ptr::null_mut()) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_vulkan_device_info(ptr::null(), ptr::null_mut()) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_vulkan_device_destroy(ptr::null_mut()) },
            OpenNowStreamerStatus::NullPointer
        );
    }

    #[cfg(not(all(
        any(target_os = "linux", target_os = "freebsd"),
        any(feature = "linux-ffmpeg", feature = "linux-ffmpeg-bundled")
    )))]
    #[test]
    fn unsupported_vulkan_creation_clears_the_output() {
        let mut output = ptr::dangling_mut::<OpenNowStreamerVulkanDevice>();
        assert_eq!(
            unsafe { opennow_streamer_vulkan_device_create(&mut output) },
            OpenNowStreamerStatus::GraphicsUnavailable
        );
        assert!(output.is_null());
    }

    #[derive(Default)]
    struct CallbackMessages {
        values: Mutex<Vec<Value>>,
        changed: Condvar,
        frames_available: AtomicUsize,
        response_gate: Mutex<Option<CallbackGate>>,
        frame_gate: Mutex<Option<CallbackGate>>,
        worker_exited: Option<std::sync::mpsc::Sender<()>>,
    }

    struct CallbackGate {
        id: &'static str,
        entered: std::sync::mpsc::Sender<()>,
        release: std::sync::mpsc::Receiver<()>,
        completed: std::sync::mpsc::Sender<()>,
    }

    impl CallbackMessages {
        fn wait_for_id(&self, id: &str) -> Value {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut values = self.values.lock().expect("callback values");
            loop {
                if let Some(value) = values.iter().find(|value| value["id"] == id) {
                    return value.clone();
                }
                let timeout = deadline.saturating_duration_since(Instant::now());
                assert!(!timeout.is_zero(), "timed out waiting for response {id}");
                let (next, result) = self
                    .changed
                    .wait_timeout(values, timeout)
                    .expect("callback wait");
                values = next;
                assert!(!result.timed_out(), "timed out waiting for response {id}");
            }
        }
    }

    unsafe extern "C" fn collect_response(bytes: *const u8, length: usize, user_data: *mut c_void) {
        let bytes = unsafe { std::slice::from_raw_parts(bytes, length) };
        let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
            return;
        };
        let messages = unsafe { &*(user_data as *const CallbackMessages) };
        let gate = {
            let mut gate = messages.response_gate.lock().expect("callback gate");
            if gate.as_ref().is_some_and(|gate| value["id"] == gate.id) {
                gate.take()
            } else {
                None
            }
        };
        if let Some(gate) = &gate {
            let _ = gate.entered.send(());
            let _ = gate.release.recv_timeout(Duration::from_secs(5));
        }
        messages.values.lock().expect("callback values").push(value);
        messages.changed.notify_all();
        if let Some(gate) = gate {
            let _ = gate.completed.send(());
        }
    }

    unsafe extern "C" fn collect_frame_available(user_data: *mut c_void) {
        let messages = unsafe { &*(user_data as *const CallbackMessages) };
        let gate = messages.frame_gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.entered.send(());
            let _ = gate.release.recv_timeout(Duration::from_secs(5));
            let _ = gate.completed.send(());
        }
        messages.frames_available.fetch_add(1, Ordering::Relaxed);
    }

    fn test_config(messages: &CallbackMessages) -> OpenNowStreamerConfig {
        OpenNowStreamerConfig {
            abi_version: OPENNOW_STREAMER_FFI_ABI_VERSION,
            struct_size: size_of::<OpenNowStreamerConfig>(),
            command_queue_capacity: 4,
            response_queue_capacity: 4,
            event_queue_capacity: 4,
            max_command_bytes: 4096,
            response_callback: Some(collect_response),
            event_callback: None,
            frame_available_callback: Some(collect_frame_available),
            cursor_callback: None,
            user_data: ptr::from_ref(messages).cast_mut().cast(),
            vulkan_device: ptr::null(),
            windows_adapter_luid: 0,
        }
    }

    #[test]
    fn cursor_dispatcher_preserves_producer_identity_and_rejects_old_abi() {
        unsafe extern "C" fn collect_cursor(
            start_id: *const u8,
            start_id_length: usize,
            bytes: *const u8,
            length: usize,
            user_data: *mut c_void,
        ) {
            let sender = unsafe { &*user_data.cast::<SyncSender<CursorUpdate>>() };
            let start_id = unsafe { std::slice::from_raw_parts(start_id, start_id_length) };
            let bytes = unsafe { std::slice::from_raw_parts(bytes, length) };
            sender
                .send(CursorUpdate {
                    start_id: String::from_utf8(start_id.to_vec()).unwrap(),
                    bytes: bytes.to_vec(),
                })
                .unwrap();
        }

        let messages = CallbackMessages::default();
        let mut config = test_config(&messages);
        config.abi_version = 15;
        assert_eq!(
            validate_config(&config),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        let (callbacks, received) = sync_channel::<CursorUpdate>(2);
        let (sender, receiver) = sync_channel(2);
        sender
            .send(CursorUpdate {
                start_id: "old".into(),
                bytes: vec![0, 0],
            })
            .unwrap();
        sender
            .send(CursorUpdate {
                start_id: "replacement".into(),
                bytes: vec![1, 12, 0],
            })
            .unwrap();
        drop(sender);
        let dispatcher = spawn_cursor_dispatcher(
            receiver,
            Some(collect_cursor),
            ptr::from_ref(&callbacks) as usize,
        )
        .unwrap();
        dispatcher.join().unwrap();
        assert_eq!(
            received.recv().unwrap(),
            CursorUpdate {
                start_id: "old".into(),
                bytes: vec![0, 0]
            }
        );
        assert_eq!(
            received.recv().unwrap(),
            CursorUpdate {
                start_id: "replacement".into(),
                bytes: vec![1, 12, 0]
            }
        );
        let header = include_str!("../include/opennow_streamer_ffi.h");
        assert!(header.contains("OpenNowStreamerCursorCallback cursor_callback;"));
    }

    #[test]
    fn controller_rumble_crosses_the_event_callback_without_per_packet_logging() {
        let messages = CallbackMessages::default();
        let (sender, receiver) = sync_channel(1);
        let dispatcher = spawn_dispatcher(
            "test-rumble-events",
            receiver,
            Callback {
                function: Some(collect_response),
                user_data: ptr::from_ref(&messages) as usize,
            },
        )
        .unwrap();
        let event = json!({"type":"controller-rumble", "startId":"start-7",
            "controllerId":3, "lowFrequency":65535, "highFrequency":12345, "durationMs":65535});
        sender.send(event.clone()).unwrap();
        drop(sender);
        dispatcher.join().unwrap();
        assert_eq!(*messages.values.lock().unwrap(), vec![event]);
        let now = Instant::now();
        let mut last = now;
        assert!(!should_log_event("controller-rumble", &mut last, now));
    }

    #[test]
    fn server_timer_and_termination_cross_the_bounded_json_callback() {
        let messages = CallbackMessages::default();
        let (sender, receiver) = sync_channel(3);
        let dispatcher = spawn_dispatcher(
            "test-server-control-events",
            receiver,
            Callback {
                function: Some(collect_response),
                user_data: ptr::from_ref(&messages) as usize,
            },
        )
        .unwrap();
        let events = vec![
            json!({"type":"session-timer", "startId":"start-7", "timerType":4,"secondsLeft":60,"active":true}),
            json!({"type":"session-timer", "startId":"start-7", "timerType":4,"secondsLeft":0,"active":false}),
            json!({"type":"status", "status":"stopped", "termination":{"source":"nvst-server","wireCode":0x8003_0023_u32,"reason":56,"extendedCode":0x8003_0007_u32,"resumable":false}}),
        ];
        for event in &events {
            sender.send(event.clone()).unwrap();
        }
        drop(sender);
        dispatcher.join().unwrap();
        assert_eq!(*messages.values.lock().unwrap(), events);
        let header = include_str!("../include/opennow_streamer_ffi.h");
        assert!(header.contains("#define OPENNOW_STREAMER_EVENT_SESSION_TIMER \"session-timer\""));
        assert!(
            header.contains("#define OPENNOW_STREAMER_TERMINATION_SOURCE_SERVER \"nvst-server\"")
        );
        assert!(header.contains("#define OPENNOW_STREAMER_TIMER_IDLE_WARNING 4u"));
        assert!(header.contains("#define OPENNOW_STREAMER_TIMER_IDLE_EXPIRY 5u"));
    }

    #[test]
    fn text_input_rejection_crosses_the_bounded_json_callback() {
        let messages = CallbackMessages::default();
        let (sender, receiver) = sync_channel(1);
        let dispatcher = spawn_dispatcher(
            "test-text-input-events",
            receiver,
            Callback {
                function: Some(collect_response),
                user_data: ptr::from_ref(&messages) as usize,
            },
        )
        .unwrap();
        let event = json!({"type":"text-input-error", "startId":"paste-session", "reason":"paste-queue-full"});
        sender.send(event.clone()).unwrap();
        drop(sender);
        dispatcher.join().unwrap();
        assert_eq!(*messages.values.lock().unwrap(), vec![event]);
        assert!(
            include_str!("../include/opennow_streamer_ffi.h")
                .contains("#define OPENNOW_STREAMER_EVENT_TEXT_INPUT_ERROR \"text-input-error\"")
        );
    }

    #[test]
    fn recording_completion_metadata_crosses_the_unchanged_json_callback() {
        use opennow_streamer_protocol::{
            PROTOCOL_VERSION, RecordingCompletion, RecordingCutReason,
        };

        let messages = CallbackMessages::default();
        let (sender, receiver) = sync_channel(4);
        let dispatcher = spawn_dispatcher(
            "test-recording-events",
            receiver,
            Callback {
                function: Some(collect_response),
                user_data: ptr::from_ref(&messages) as usize,
            },
        )
        .unwrap();
        let mut expected: Vec<_> = [
            RecordingCompletion::Complete,
            RecordingCompletion::Cut {
                reason: RecordingCutReason::Discontinuity,
            },
            RecordingCompletion::Cut {
                reason: RecordingCutReason::QueueOverflow,
            },
            RecordingCompletion::Cut {
                reason: RecordingCutReason::Interrupted,
            },
        ]
        .into_iter()
        .map(|completion| {
            json!({"type":"recording-state", "state":"saved",
            "requestId":"recording-start-9", "path":"fixture.mkv", "videoPackets":3,
            "audioPackets":3, "completion":completion})
        })
        .collect();
        expected.push(json!({"type":"recording-state", "state":"failed",
            "requestId":"recording-start-10", "message":"recording ended before a decodable video keyframe arrived",
            "completion":{"kind":"cut","reason":"interrupted"}}));
        for event in &expected {
            sender.send(event.clone()).unwrap();
        }
        drop(sender);
        dispatcher.join().unwrap();
        assert_eq!(*messages.values.lock().unwrap(), expected);
        assert_eq!(PROTOCOL_VERSION, 8);
    }

    fn create_with_test_runtime(
        messages: &CallbackMessages,
    ) -> (
        OpenNowStreamer,
        opennow_streamer_platform::TestMediaRuntimeHost,
    ) {
        let (host, runtime) = create_test_runtime();
        let shutdown_runtime = runtime.clone();
        let worker_exited = messages.worker_exited.clone();
        let handle = OpenNowStreamer::create(
            test_config(messages),
            runtime.captured_input(),
            Arc::new(HidRuntime::new()),
            move |events, _frames, _cursor| Engine::with_embedded_media_runtime(events, runtime),
            move || {
                shutdown_runtime.shutdown();
                if let Some(exited) = worker_exited {
                    let _ = exited.send(());
                }
            },
        )
        .expect("FFI handle");
        (handle, host)
    }

    #[derive(Default)]
    struct RecordedCommands {
        values: Mutex<Vec<(GraphicsContext, GraphicsRecordCommand)>>,
        drops: AtomicUsize,
    }

    struct TestGraphicsFrame {
        sequence: u64,
        recorded: Arc<RecordedCommands>,
        panic_on_record: bool,
        error: Option<opennow_streamer_platform::GraphicsFrameError>,
    }

    impl GraphicsFrame for TestGraphicsFrame {
        fn info(&self) -> GraphicsFrameInfo {
            GraphicsFrameInfo {
                width: 2560,
                height: 1440,
                sequence: self.sequence,
                presentation_time_ns: 8_333_333 * self.sequence,
            }
        }

        fn record(
            &self,
            context: GraphicsContext,
            command: GraphicsRecordCommand,
        ) -> Result<GraphicsRecordedFrame, opennow_streamer_platform::GraphicsFrameError> {
            assert!(!self.panic_on_record, "injected render panic");
            if let Some(error) = &self.error {
                return Err(error.clone());
            }
            self.recorded
                .values
                .lock()
                .expect("recorded commands")
                .push((context, command));
            Ok(GraphicsRecordedFrame {
                resource: 0xfeed,
                resource_view: 0xbeef,
                texture_format: GraphicsTextureFormat::Rgb10A2,
                color_space: opennow_streamer_platform::GraphicsColorSpace::Sdr709,
                width: 2560,
                height: 1440,
                frame_slot: command.frame_slot,
                generation: self.sequence,
                presentation_time_ns: 8_333_333 * self.sequence,
            })
        }
    }

    impl Drop for TestGraphicsFrame {
        fn drop(&mut self) {
            self.recorded.drops.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn ffi_graphics_context() -> OpenNowStreamerGraphicsContext {
        OpenNowStreamerGraphicsContext {
            version: OPENNOW_STREAMER_GRAPHICS_CONTEXT_VERSION,
            struct_size: size_of::<OpenNowStreamerGraphicsContext>(),
            graphics_api: OPENNOW_STREAMER_GRAPHICS_API_VULKAN,
            instance: ptr::dangling_mut(),
            physical_device: ptr::dangling_mut(),
            device: ptr::dangling_mut(),
            queue: ptr::dangling_mut(),
            queue_family_index: 5,
            enabled_capabilities: 0,
        }
    }

    #[test]
    fn graphics_capabilities_are_explicit_versioned_and_vulkan_only() {
        let mut context = ffi_graphics_context();
        assert!(
            !graphics_context(context)
                .unwrap()
                .vulkan_dmabuf_import_enabled
        );
        context.enabled_capabilities = OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT;
        assert!(
            graphics_context(context)
                .unwrap()
                .vulkan_dmabuf_import_enabled
        );
        assert!(
            !graphics_context(context)
                .unwrap()
                .vulkan_dmabuf_buffer_import_enabled
        );
        context.enabled_capabilities = OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_BUFFER_IMPORT;
        let buffer_only = graphics_context(context).unwrap();
        assert!(buffer_only.vulkan_dmabuf_buffer_import_enabled);
        assert!(!buffer_only.vulkan_dmabuf_import_enabled);
        context.enabled_capabilities |= OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT;
        let both = graphics_context(context).unwrap();
        assert!(both.vulkan_dmabuf_import_enabled);
        assert!(both.vulkan_dmabuf_buffer_import_enabled);
        context.enabled_capabilities = 4;
        assert_eq!(
            graphics_context(context),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        context.enabled_capabilities = OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT;
        context.graphics_api = OPENNOW_STREAMER_GRAPHICS_API_D3D11;
        assert_eq!(
            graphics_context(context),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        context.enabled_capabilities = OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_BUFFER_IMPORT;
        assert_eq!(
            graphics_context(context),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        context = ffi_graphics_context();
        for version in [1, 2] {
            context.version = version;
            assert_eq!(
                graphics_context(context),
                Err(OpenNowStreamerStatus::InvalidConfig)
            );
        }
        context = ffi_graphics_context();
        context.struct_size -= 1;
        assert_eq!(
            graphics_context(context),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
    }

    fn ffi_render_command() -> OpenNowStreamerRecordCommand {
        OpenNowStreamerRecordCommand {
            version: OPENNOW_STREAMER_RENDER_COMMAND_VERSION,
            struct_size: size_of::<OpenNowStreamerRecordCommand>(),
            command_buffer: ptr::dangling_mut(),
            frame_slot: 2,
            upscale_width: 0,
            upscale_height: 0,
            upscale_sharpness: 10,
            upscale_denoise: 0,
        }
    }

    #[test]
    fn render_command_three_preserves_controls_and_rejects_previous_layout_and_ranges() {
        let mut command = ffi_render_command();
        let native = render_command(command).unwrap();
        assert_eq!(native.upscale_sharpness, 10);
        assert_eq!(native.upscale_denoise, 0);
        command.upscale_sharpness = 15;
        command.upscale_denoise = 20;
        let native = render_command(command).unwrap();
        assert_eq!(native.upscale_sharpness, 15);
        assert_eq!(native.upscale_denoise, 20);
        command.version = 2;
        assert_eq!(
            render_command(command),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        command.version = OPENNOW_STREAMER_RENDER_COMMAND_VERSION;
        command.struct_size = std::mem::offset_of!(OpenNowStreamerRecordCommand, upscale_sharpness);
        assert_eq!(
            render_command(command),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        for (sharpness, denoise) in [(16, 0), (0, 21), (u32::MAX, u32::MAX)] {
            command = ffi_render_command();
            command.upscale_sharpness = sharpness;
            command.upscale_denoise = denoise;
            assert_eq!(
                render_command(command),
                Err(OpenNowStreamerStatus::InvalidConfig)
            );
        }
        let messages = CallbackMessages::default();
        let mut config = test_config(&messages);
        config.abi_version = 7;
        assert_eq!(
            validate_config(&config),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
    }

    #[test]
    fn render_command_two_preserves_upscaling_and_rejects_old_layouts() {
        let mut command = ffi_render_command();
        assert_eq!(OPENNOW_STREAMER_RENDER_COMMAND_VERSION, 3);
        assert_eq!(render_command(command).unwrap().upscale_width, 0);
        assert_eq!(render_command(command).unwrap().upscale_height, 0);
        command.upscale_width = 2560;
        command.upscale_height = 1440;
        let native = render_command(command).unwrap();
        assert_eq!(native.upscale_width, 2560);
        assert_eq!(native.upscale_height, 1440);
        assert_eq!(native.frame_slot, command.frame_slot);
        command.version = 1;
        assert_eq!(
            render_command(command),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        command.version = OPENNOW_STREAMER_RENDER_COMMAND_VERSION;
        command.struct_size = std::mem::offset_of!(OpenNowStreamerRecordCommand, upscale_width);
        assert_eq!(
            render_command(command),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
        let messages = CallbackMessages::default();
        let mut config = test_config(&messages);
        config.abi_version = 6;
        assert_eq!(
            validate_config(&config),
            Err(OpenNowStreamerStatus::InvalidConfig)
        );
    }

    fn graphics_test_handle(messages: &CallbackMessages) -> OpenNowStreamer {
        OpenNowStreamer::create(
            test_config(messages),
            Arc::new(CapturedInputQueue::default()),
            Arc::new(HidRuntime::new()),
            |events, _frames, _cursor| Engine::embedded(events),
            || {},
        )
        .expect("FFI handle")
    }

    #[test]
    fn presentation_config_is_versioned_and_reads_native_policy_without_commands() {
        let messages = CallbackMessages::default();
        let handle = graphics_test_handle(&messages);
        let mut output = OpenNowStreamerPresentationConfig::default();
        assert_eq!(
            unsafe { opennow_streamer_get_presentation_config(&handle, &mut output) },
            OpenNowStreamerStatus::InvalidConfig
        );
        output.version = OPENNOW_STREAMER_PRESENTATION_VERSION;
        output.struct_size = size_of::<OpenNowStreamerPresentationConfig>();
        assert_eq!(
            unsafe { opennow_streamer_get_presentation_config(&handle, &mut output) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(output.active, 0);
        assert_eq!(output.sender_pacing, 0);
        handle.presentation.activate(42, 120, false, 1, true);
        handle.presentation.register_source(
            42,
            Some(1),
            900,
            90_000,
            Some(opennow_streamer_core::presentation_timing::SenderFrameTiming::default()),
            std::time::Instant::now(),
        );
        assert_eq!(
            unsafe { opennow_streamer_get_presentation_config(&handle, &mut output) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            (
                output.generation,
                output.active,
                output.fps,
                output.cloud_gsync,
                output.feedback_mode,
                output.sender_pacing
            ),
            (42, 1, 120, 0, 1, 1)
        );
        assert_eq!(
            unsafe { opennow_streamer_get_presentation_config(ptr::null(), &mut output) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_get_presentation_config(&handle, ptr::null_mut()) },
            OpenNowStreamerStatus::NullPointer
        );
    }

    #[test]
    fn presentation_samples_validate_provenance_and_scene_epoch() {
        let messages = CallbackMessages::default();
        let handle = graphics_test_handle(&messages);
        handle.presentation.activate(42, 120, true, 1, true);
        let mut sample = OpenNowStreamerPresentationSample {
            version: OPENNOW_STREAMER_PRESENTATION_VERSION,
            struct_size: size_of::<OpenNowStreamerPresentationSample>(),
            generation: 42,
            scene_epoch: handle.presentation.config().scene_epoch,
            presentation_time_ns: 1_000_000,
            render_duration_ns: 1_000,
            render_present_to_complete_ns: 2_000,
            completion_age_ns: 0,
            vsync_interval_ns: 0,
            completion_kind: OPENNOW_STREAMER_PRESENTATION_PLATFORM_PRESENTED,
            valid_fields: OPENNOW_STREAMER_PRESENTATION_REQUIRED_FIELDS,
        };
        assert_eq!(
            unsafe { opennow_streamer_submit_presentation_sample(&handle, &sample) },
            OpenNowStreamerStatus::Ok
        );
        sample.completion_kind = OPENNOW_STREAMER_PRESENTATION_QT_QUEUED;
        assert_eq!(
            unsafe { opennow_streamer_submit_presentation_sample(&handle, &sample) },
            OpenNowStreamerStatus::StaleFrame
        );
        sample.completion_kind = OPENNOW_STREAMER_PRESENTATION_PLATFORM_PRESENTED;
        sample.valid_fields &= !OPENNOW_STREAMER_PRESENTATION_VSYNC_INTERVAL;
        assert_eq!(
            unsafe { opennow_streamer_submit_presentation_sample(&handle, &sample) },
            OpenNowStreamerStatus::StaleFrame
        );
        sample.valid_fields = OPENNOW_STREAMER_PRESENTATION_REQUIRED_FIELDS;
        handle.presentation.invalidate_scene();
        assert_eq!(
            unsafe { opennow_streamer_submit_presentation_sample(&handle, &sample) },
            OpenNowStreamerStatus::StaleFrame
        );
        sample.struct_size = 0;
        assert_eq!(
            unsafe { opennow_streamer_submit_presentation_sample(&handle, &sample) },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_presentation_sample(&handle, ptr::null()) },
            OpenNowStreamerStatus::NullPointer
        );
    }

    #[test]
    fn presentation_boundary_checks_only_readable_prefix_before_full_struct() {
        #[repr(C)]
        struct Prefix {
            version: u32,
            struct_size: usize,
        }
        let messages = CallbackMessages::default();
        let handle = graphics_test_handle(&messages);
        let mut prefix = Prefix {
            version: OPENNOW_STREAMER_PRESENTATION_VERSION,
            struct_size: size_of::<Prefix>(),
        };
        assert_eq!(
            unsafe {
                opennow_streamer_get_presentation_config(&handle, ptr::from_mut(&mut prefix).cast())
            },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            unsafe {
                opennow_streamer_submit_presentation_sample(&handle, ptr::from_ref(&prefix).cast())
            },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            std::mem::offset_of!(OpenNowStreamerPresentationConfig, scene_epoch),
            std::mem::offset_of!(OpenNowStreamerPresentationSample, scene_epoch)
        );
    }

    #[test]
    fn sender_timing_abi_matches_header_and_appends_fields_without_reordering() {
        let header = include_str!("../include/opennow_streamer_ffi.h");
        assert!(header.contains("#define OPENNOW_STREAMER_FFI_ABI_VERSION 18u"));
        for (name, value) in [
            ("CAPTURE", OPENNOW_STREAMER_FRAME_TIMING_CAPTURE),
            ("PACED", OPENNOW_STREAMER_FRAME_TIMING_PACED),
            ("PRESENTATION", OPENNOW_STREAMER_FRAME_TIMING_PRESENTATION),
        ] {
            assert!(header.contains(&format!(
                "#define OPENNOW_STREAMER_FRAME_TIMING_{name} {value}u"
            )));
        }
        for ((field, offset, c_type), expected) in [
            (
                "sender_generation",
                std::mem::offset_of!(OpenNowStreamerFrameInfo, sender_generation),
                "uint64_t",
            ),
            (
                "sender_scene_epoch",
                std::mem::offset_of!(OpenNowStreamerFrameInfo, sender_scene_epoch),
                "uint64_t",
            ),
            (
                "sender_frame_index",
                std::mem::offset_of!(OpenNowStreamerFrameInfo, sender_frame_index),
                "uint32_t",
            ),
            (
                "sender_timing_flags",
                std::mem::offset_of!(OpenNowStreamerFrameInfo, sender_timing_flags),
                "uint32_t",
            ),
            (
                "sender_capture_time_us",
                std::mem::offset_of!(OpenNowStreamerFrameInfo, sender_capture_time_us),
                "uint32_t",
            ),
            (
                "sender_paced",
                std::mem::offset_of!(OpenNowStreamerFrameInfo, sender_paced),
                "uint32_t",
            ),
            (
                "sender_presentation_time_us",
                std::mem::offset_of!(OpenNowStreamerFrameInfo, sender_presentation_time_us),
                "uint64_t",
            ),
        ]
        .into_iter()
        .zip([24, 32, 40, 44, 48, 52, 56])
        {
            assert_eq!(offset, expected, "{field}");
            assert!(header.contains(&format!("{c_type} {field};")));
        }
        assert_eq!(size_of::<OpenNowStreamerFrameInfo>(), 64);
        assert_eq!(
            std::mem::offset_of!(OpenNowStreamerPresentationConfig, sender_pacing),
            48
        );
        assert_eq!(size_of::<OpenNowStreamerPresentationConfig>(), 56);
        assert!(header.contains("uint32_t sender_pacing;"));
        let messages = CallbackMessages::default();
        let mut config = test_config(&messages);
        for version in [16, 17] {
            config.abi_version = version;
            assert_eq!(
                validate_config(&config),
                Err(OpenNowStreamerStatus::InvalidConfig)
            );
        }
    }

    #[test]
    fn acquisition_correlates_actual_gpu_pts_and_preserves_raw_sender_fields() {
        use opennow_streamer_core::presentation_timing::SenderFrameTiming;
        let messages = Box::new(CallbackMessages::default());
        let mut handle = graphics_test_handle(&messages);
        let context = ffi_graphics_context();
        assert_eq!(
            unsafe { opennow_streamer_set_graphics_context(&handle, &context) },
            OpenNowStreamerStatus::Ok
        );
        let publisher = handle.frame_publisher();
        let lease = publisher.context().unwrap();
        let recorded = Arc::new(RecordedCommands::default());
        handle
            .presentation
            .activate(7, 120, false, 0, cfg!(target_os = "windows"));
        for (index, raw) in [
            SenderFrameTiming {
                capture_time_us: 0,
                sender_paced: None,
                presentation_time_us: None,
            },
            SenderFrameTiming {
                capture_time_us: u32::MAX,
                sender_paced: Some(0),
                presentation_time_us: Some(0),
            },
            SenderFrameTiming {
                capture_time_us: 42,
                sender_paced: Some(9),
                presentation_time_us: Some(u64::MAX),
            },
        ]
        .into_iter()
        .enumerate()
        {
            let sequence = (index as u64 + 1) * 1_000;
            let pts = 8_333_333 * sequence;
            handle.presentation.register_source(
                7,
                Some(100 + index as u32),
                pts / 1_000,
                1_000_000,
                Some(raw),
                std::time::Instant::now(),
            );
            publisher
                .publish(
                    lease,
                    Arc::new(TestGraphicsFrame {
                        sequence,
                        recorded: Arc::clone(&recorded),
                        panic_on_record: false,
                        error: None,
                    }),
                )
                .unwrap();
            let mut token = ptr::null_mut();
            let mut info = OpenNowStreamerFrameInfo::default();
            assert_eq!(
                unsafe { opennow_streamer_acquire_latest_frame(&handle, &mut token, &mut info) },
                OpenNowStreamerStatus::Ok
            );
            assert_eq!(info.sequence, sequence);
            assert_eq!(info.presentation_time_ns, pts);
            assert_eq!(info.sender_frame_index, 100 + index as u32);
            assert_eq!(info.sender_generation, 7);
            assert_eq!(
                info.sender_scene_epoch,
                handle.presentation.config().scene_epoch
            );
            assert_eq!(info.sender_capture_time_us, raw.capture_time_us);
            assert_eq!(info.sender_paced, u32::from(raw.sender_paced.unwrap_or(0)));
            assert_eq!(
                info.sender_presentation_time_us,
                raw.presentation_time_us.unwrap_or(0)
            );
            assert_eq!(
                info.sender_timing_flags,
                1 | if raw.sender_paced.is_some() { 2 } else { 0 }
                    | if raw.presentation_time_us.is_some() {
                        4
                    } else {
                        0
                    }
            );
            assert_eq!(
                unsafe { opennow_streamer_release_frame(token) },
                OpenNowStreamerStatus::Ok
            );
        }
        handle.shutdown();
    }

    #[test]
    fn acquisition_never_attaches_metadata_for_ambiguous_or_invalidated_gpu_pts() {
        use opennow_streamer_core::presentation_timing::SenderFrameTiming;
        for invalidation in 0..9 {
            let messages = Box::new(CallbackMessages::default());
            let mut handle = graphics_test_handle(&messages);
            let context = ffi_graphics_context();
            assert_eq!(
                unsafe { opennow_streamer_set_graphics_context(&handle, &context) },
                OpenNowStreamerStatus::Ok
            );
            let publisher = handle.frame_publisher();
            let lease = publisher.context().unwrap();
            let recorded = Arc::new(RecordedCommands::default());
            handle
                .presentation
                .activate(7, 120, false, 0, cfg!(target_os = "windows"));
            handle.presentation.register_source(
                7,
                Some(1),
                8_333_333,
                1_000_000,
                Some(SenderFrameTiming::default()),
                std::time::Instant::now()
                    - if invalidation == 8 {
                        std::time::Duration::from_secs(3)
                    } else {
                        std::time::Duration::ZERO
                    },
            );
            match invalidation {
                0 => handle.presentation.register_source(
                    7,
                    Some(2),
                    8_333_333,
                    1_000_000,
                    Some(SenderFrameTiming::default()),
                    std::time::Instant::now(),
                ),
                1 => handle.presentation.invalidate_scene(),
                2 => handle.presentation.set_feedback_mode(1),
                3 => handle.presentation.deactivate(),
                4 => handle.presentation.register_source(
                    7,
                    Some(2),
                    8_333_333,
                    1_000_000,
                    None,
                    std::time::Instant::now(),
                ),
                5 => handle.presentation.register_source(
                    7,
                    Some(2),
                    833_333_301,
                    100_000_000,
                    Some(SenderFrameTiming::default()),
                    std::time::Instant::now(),
                ),
                7 => handle
                    .presentation
                    .activate(8, 120, false, 0, cfg!(target_os = "windows")),
                _ => {}
            }
            let sequence = if invalidation == 6 { 2_000 } else { 1_000 };
            publisher
                .publish(
                    lease,
                    Arc::new(TestGraphicsFrame {
                        sequence,
                        recorded: Arc::clone(&recorded),
                        panic_on_record: false,
                        error: None,
                    }),
                )
                .unwrap();
            let mut token = ptr::null_mut();
            let mut info = OpenNowStreamerFrameInfo::default();
            assert_eq!(
                unsafe { opennow_streamer_acquire_latest_frame(&handle, &mut token, &mut info) },
                OpenNowStreamerStatus::Ok
            );
            assert_eq!(
                info,
                OpenNowStreamerFrameInfo {
                    width: 2560,
                    height: 1440,
                    sequence,
                    presentation_time_ns: 8_333_333 * sequence,
                    ..OpenNowStreamerFrameInfo::default()
                }
            );
            assert_eq!(
                unsafe { opennow_streamer_release_frame(token) },
                OpenNowStreamerStatus::Ok
            );
            handle.shutdown();
        }
    }

    #[test]
    fn typed_submit_api_routes_only_captured_events_to_the_rust_queue() {
        let messages = Box::new(CallbackMessages::default());
        let mut handle = graphics_test_handle(&messages);
        handle.input.set_active(true, false, 0);

        assert_eq!(
            unsafe { opennow_streamer_submit_key(&handle, 0x57, 0x02, true) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_mouse_relative(&handle, -12, 34) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_mouse_absolute(&handle, 20, 30, 640, 360) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_mouse_button(&handle, 5, true) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_mouse_wheel(&handle, 0, -120) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe {
                opennow_streamer_submit_gamepad(&handle, 2, 0x0404, 0x1001, 4, 5, -6, 7, -8, 9)
            },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe {
                opennow_streamer_submit_local_action(&handle, OPENNOW_STREAMER_LOCAL_ACTION_GUIDE)
            },
            OpenNowStreamerStatus::Ok
        );

        let queue = handle.input.queue();
        assert_eq!(
            queue.take(),
            Some(CapturedInput::Key {
                virtual_key: 0x57,
                modifiers: 0x02,
                pressed: true,
            })
        );
        assert_eq!(
            queue.take(),
            Some(CapturedInput::MouseMove {
                delta_x: -12,
                delta_y: 34,
            })
        );
        assert_eq!(
            queue.take(),
            Some(CapturedInput::MouseAbsolute {
                x: 20,
                y: 30,
                width: 640,
                height: 360,
            })
        );
        assert_eq!(
            queue.take(),
            Some(CapturedInput::MouseButton {
                button: 5,
                pressed: true,
            })
        );
        assert_eq!(
            queue.take(),
            Some(CapturedInput::MouseWheel {
                delta_x: 0,
                delta_y: -120,
            })
        );
        assert_eq!(
            queue.take(),
            Some(CapturedInput::Gamepad {
                controller_id: 2,
                bitmap: 0x0404,
                buttons: 0x1001,
                left_trigger: 4,
                right_trigger: 5,
                left_stick_x: -6,
                left_stick_y: 7,
                right_stick_x: -8,
                right_stick_y: 9,
            })
        );
        assert_eq!(queue.take(), Some(CapturedInput::Guide));
        assert_eq!(queue.take(), None);

        handle.shutdown();
    }

    #[test]
    fn typed_text_submission_validates_copies_and_bounds_the_whole_paste() {
        let messages = Box::new(CallbackMessages::default());
        let mut handle = graphics_test_handle(&messages);
        let submit = |bytes: &[u8]| unsafe {
            opennow_streamer_submit_text(&handle, bytes.as_ptr(), bytes.len())
        };
        assert_eq!(
            unsafe { opennow_streamer_submit_text(ptr::null(), b"a".as_ptr(), 1) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_text(&handle, ptr::null(), 1) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_text(&handle, ptr::null(), usize::MAX) },
            OpenNowStreamerStatus::MessageTooLarge
        );
        for invalid in [
            &b""[..],
            &b"a\0b"[..],
            &[0xff],
            &[0xc0, 0x80],
            &[0xed, 0xa0, 0x80],
        ] {
            assert_eq!(submit(invalid), OpenNowStreamerStatus::InvalidConfig);
        }
        assert_eq!(
            submit(&vec![b'a'; OPENNOW_STREAMER_MAX_TEXT_BYTES + 1]),
            OpenNowStreamerStatus::MessageTooLarge
        );
        assert_eq!(submit(b"paste"), OpenNowStreamerStatus::Closed);
        handle.input.set_active(true, false, 0);
        assert_eq!(submit(b"paste"), OpenNowStreamerStatus::Closed);
        let queue = handle.input.queue();
        queue.set_text_ready(1, true);
        let mut bytes = "café 世界 🦫\r\n".as_bytes().to_vec();
        assert_eq!(submit(&bytes), OpenNowStreamerStatus::Ok);
        bytes.fill(b'x');
        assert_eq!(submit(b"again"), OpenNowStreamerStatus::QueueFull);
        let Some(CapturedInput::Text(text)) = queue.take() else {
            panic!("missing paste")
        };
        assert_eq!(text.as_str(), "café 世界 🦫\r\n");
        assert_eq!(submit(b"again"), OpenNowStreamerStatus::QueueFull);
        drop(text);
        assert_eq!(
            submit(&vec![b'a'; OPENNOW_STREAMER_MAX_TEXT_BYTES]),
            OpenNowStreamerStatus::Ok
        );
        handle.input.set_active(false, false, 0);
        assert!(queue.take().is_none());
        handle.shutdown();
    }

    #[test]
    fn abi_10_header_and_text_bound_match_rust() {
        let header = include_str!("../include/opennow_streamer_ffi.h");
        assert!(header.contains(&format!(
            "#define OPENNOW_STREAMER_FFI_ABI_VERSION {}u",
            OPENNOW_STREAMER_FFI_ABI_VERSION
        )));
        assert!(header.contains("uint64_t windows_adapter_luid;"));
        assert!(header.contains(&format!(
            "#define OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION {}u",
            OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION
        )));
        assert!(header.contains("OpenNowSonySnapshot"));
        assert!(header.contains("opennow_streamer_submit_sony_snapshot("));
        assert!(header.contains("opennow_streamer_replace_sdl_device_claims("));
        assert!(header.contains("#define OPENNOW_STREAMER_MAX_TEXT_BYTES 65536u"));
        assert_eq!(OPENNOW_STREAMER_MAX_TEXT_BYTES, 65_536);
        assert!(header.contains("opennow_streamer_submit_text("));
    }

    fn generic_interface(slot: u8, number: u8) -> OpenNowGenericHidInterface {
        OpenNowGenericHidInterface {
            version: OPENNOW_STREAMER_GENERIC_HID_VERSION,
            struct_size: size_of::<OpenNowGenericHidInterface>(),
            slot,
            interface_number: number,
            reserved: 0,
            incarnation: u64::from(slot) + 41,
            vendor: 0x044f,
            product: 0x0402,
            revision: 1,
            reserved2: 0,
            descriptor: ptr::null(),
            descriptor_len: 0,
        }
    }

    #[test]
    fn generic_inventory_boundary_validates_before_atomic_replacement() {
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        let replace = |entries: &[OpenNowGenericHidInterface]| unsafe {
            opennow_streamer_replace_generic_hid_inventory(&handle, entries.as_ptr(), entries.len())
        };
        assert_eq!(
            unsafe { opennow_streamer_replace_generic_hid_inventory(ptr::null(), ptr::null(), 0) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_replace_generic_hid_inventory(&handle, ptr::null(), 129) },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            unsafe { opennow_streamer_replace_generic_hid_inventory(&handle, ptr::null(), 1) },
            OpenNowStreamerStatus::NullPointer
        );
        let descriptor = [0x05, 0x01];
        let mut entry = generic_interface(0, 3);
        entry.descriptor = descriptor.as_ptr();
        entry.descriptor_len = descriptor.len();
        assert_eq!(
            replace(&[entry, generic_interface(0, 4)]),
            OpenNowStreamerStatus::Ok
        );
        let inventory = handle.hid.generic.inventory_snapshot().0;
        assert_eq!(inventory.len(), 1);
        assert_eq!(inventory[0].interfaces.len(), 2);
        assert_eq!(inventory[0].interfaces[0].descriptor, descriptor);
        for malformed in [
            OpenNowGenericHidInterface {
                version: 2,
                ..entry
            },
            OpenNowGenericHidInterface {
                struct_size: size_of::<OpenNowGenericHidInterface>() - 1,
                ..entry
            },
            OpenNowGenericHidInterface { slot: 8, ..entry },
            OpenNowGenericHidInterface {
                incarnation: 0,
                ..entry
            },
            OpenNowGenericHidInterface {
                reserved: 1,
                ..entry
            },
            OpenNowGenericHidInterface {
                reserved2: 1,
                ..entry
            },
            OpenNowGenericHidInterface {
                product: 0xffff,
                ..entry
            },
        ] {
            assert_eq!(replace(&[malformed]), OpenNowStreamerStatus::InvalidConfig);
            assert_eq!(handle.hid.generic.inventory_snapshot().0, inventory);
        }
        for malformed in [
            OpenNowGenericHidInterface {
                incarnation: 99,
                ..entry
            },
            OpenNowGenericHidInterface {
                vendor: 0x046d,
                ..entry
            },
            OpenNowGenericHidInterface {
                product: 0xb67c,
                ..entry
            },
            OpenNowGenericHidInterface {
                revision: 2,
                ..entry
            },
            entry,
        ] {
            assert_eq!(
                replace(&[entry, malformed]),
                OpenNowStreamerStatus::InvalidConfig
            );
            assert_eq!(handle.hid.generic.inventory_snapshot().0, inventory);
        }
        assert_eq!(
            replace(&[OpenNowGenericHidInterface {
                descriptor: ptr::null(),
                ..entry
            }]),
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            replace(&[OpenNowGenericHidInterface {
                descriptor_len: 4097,
                ..entry
            }]),
            OpenNowStreamerStatus::MessageTooLarge
        );
        let entries: Vec<_> = (0..17).map(|number| generic_interface(0, number)).collect();
        assert_eq!(replace(&entries), OpenNowStreamerStatus::InvalidConfig);
        let entries: Vec<_> = (0..8)
            .flat_map(|slot| (0..16).map(move |number| generic_interface(slot, number)))
            .collect();
        assert_eq!(replace(&entries), OpenNowStreamerStatus::Ok);
        assert_eq!(handle.hid.generic.inventory_snapshot().0.len(), 8);
        assert_eq!(
            unsafe { opennow_streamer_replace_generic_hid_inventory(&handle, ptr::null(), 0) },
            OpenNowStreamerStatus::Ok
        );
        assert!(handle.hid.generic.inventory_snapshot().0.is_empty());
    }

    #[test]
    fn generic_reports_reject_malformed_and_stale_sources_and_copy_payloads() {
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        assert_eq!(
            unsafe {
                opennow_streamer_replace_generic_hid_inventory(&handle, &generic_interface(0, 3), 1)
            },
            OpenNowStreamerStatus::Ok
        );
        handle.hid.generic.bind_session(1);
        handle.hid.generic.set_capture(true);
        let mut bytes = [7u8; 256];
        let report = OpenNowGenericHidReport {
            version: OPENNOW_STREAMER_GENERIC_HID_VERSION,
            struct_size: size_of::<OpenNowGenericHidReport>(),
            slot: 0,
            interface_number: 3,
            operation: 0,
            error: 0,
            incarnation: 41,
            bytes: bytes.as_ptr(),
            byte_count: bytes.len(),
        };
        let submit = |report: &OpenNowGenericHidReport| unsafe {
            opennow_streamer_submit_generic_hid_report(&handle, report)
        };
        assert_eq!(
            unsafe { opennow_streamer_submit_generic_hid_report(&handle, ptr::null()) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_generic_hid_report(ptr::null(), &report) },
            OpenNowStreamerStatus::NullPointer
        );
        for malformed in [
            OpenNowGenericHidReport {
                version: 2,
                ..report
            },
            OpenNowGenericHidReport {
                struct_size: size_of::<OpenNowGenericHidReport>() - 1,
                ..report
            },
            OpenNowGenericHidReport { slot: 8, ..report },
            OpenNowGenericHidReport {
                incarnation: 0,
                ..report
            },
            OpenNowGenericHidReport {
                operation: 5,
                ..report
            },
            OpenNowGenericHidReport { error: 2, ..report },
            OpenNowGenericHidReport {
                interface_number: 4,
                ..report
            },
        ] {
            assert_eq!(submit(&malformed), OpenNowStreamerStatus::InvalidConfig);
        }
        assert_eq!(
            submit(&OpenNowGenericHidReport {
                incarnation: 40,
                ..report
            }),
            OpenNowStreamerStatus::Closed
        );
        assert_eq!(
            submit(&OpenNowGenericHidReport {
                byte_count: 257,
                ..report
            }),
            OpenNowStreamerStatus::MessageTooLarge
        );
        assert_eq!(
            submit(&OpenNowGenericHidReport {
                bytes: ptr::null(),
                ..report
            }),
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(submit(&report), OpenNowStreamerStatus::Ok);
        bytes.fill(9);
        let queued = handle.hid.generic.drain(1);
        let opennow_streamer_hid::generic_runtime::GenericIngress::Report(queued) = &queued[0]
        else {
            panic!("report expected")
        };
        assert_eq!(queued.bytes, vec![7; 256]);
        for operation in 0..=4 {
            assert_eq!(
                submit(&OpenNowGenericHidReport {
                    operation,
                    error: 1,
                    ..report
                }),
                OpenNowStreamerStatus::Ok
            );
        }
    }

    #[test]
    fn generic_output_contract_is_versioned_bounded_and_matches_header() {
        let header = include_str!("../include/opennow_streamer_ffi.h");
        assert!(header.contains("#define OPENNOW_STREAMER_FFI_ABI_VERSION 18u"));
        assert!(header.contains("#define OPENNOW_STREAMER_GENERIC_HID_VERSION 1u"));
        for name in [
            "OpenNowGenericHidInterface",
            "OpenNowGenericHidReport",
            "OpenNowGenericHidOutput",
            "opennow_streamer_replace_generic_hid_inventory(",
            "opennow_streamer_submit_generic_hid_report(",
            "opennow_streamer_take_generic_hid_output(",
        ] {
            assert!(header.contains(name));
        }
        assert_eq!(size_of::<OpenNowGenericHidInterface>(), 56);
        assert_eq!(size_of::<OpenNowGenericHidReport>(), 48);
        assert_eq!(size_of::<OpenNowGenericHidOutput>(), 296);
        assert_eq!(
            std::mem::offset_of!(OpenNowGenericHidInterface, incarnation),
            24
        );
        assert_eq!(std::mem::offset_of!(OpenNowGenericHidReport, bytes), 32);
        assert_eq!(std::mem::offset_of!(OpenNowGenericHidOutput, bytes), 40);
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        let mut output = OpenNowGenericHidOutput {
            version: OPENNOW_STREAMER_GENERIC_HID_VERSION,
            struct_size: size_of::<OpenNowGenericHidOutput>(),
            slot: 0,
            interface_number: 0,
            operation: 0,
            reserved: 0,
            incarnation: 0,
            byte_count: 0,
            bytes: [0; 256],
        };
        assert_eq!(
            unsafe { opennow_streamer_take_generic_hid_output(&handle, ptr::null_mut()) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_take_generic_hid_output(ptr::null(), &mut output) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe {
                opennow_streamer_replace_generic_hid_inventory(&handle, &generic_interface(0, 3), 1)
            },
            OpenNowStreamerStatus::Ok
        );
        handle.hid.generic.bind_session(1);
        handle.hid.generic.set_capture(true);
        handle
            .hid
            .generic
            .push_output(opennow_streamer_hid::generic::GenericOutput {
                slot: 0,
                incarnation: 41,
                interface: 3,
                operation: 4,
                bytes: vec![8; 256],
            })
            .expect("queued output");
        output.version = 2;
        assert_eq!(
            unsafe { opennow_streamer_take_generic_hid_output(&handle, &mut output) },
            OpenNowStreamerStatus::InvalidConfig
        );
        output.version = OPENNOW_STREAMER_GENERIC_HID_VERSION;
        output.struct_size -= 1;
        assert_eq!(
            unsafe { opennow_streamer_take_generic_hid_output(&handle, &mut output) },
            OpenNowStreamerStatus::InvalidConfig
        );
        output.struct_size += 1;
        assert_eq!(
            unsafe { opennow_streamer_take_generic_hid_output(&handle, &mut output) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            (
                output.slot,
                output.interface_number,
                output.operation,
                output.incarnation
            ),
            (0, 3, 4, 41)
        );
        assert_eq!(output.reserved, 0);
        assert_eq!(output.byte_count, 256);
        assert_eq!(output.bytes, [8; 256]);
        assert_eq!(
            unsafe { opennow_streamer_take_generic_hid_output(&handle, &mut output) },
            OpenNowStreamerStatus::Closed
        );
    }

    #[test]
    fn generic_admission_query_is_versioned_bounded_and_keyed_by_identity() {
        use opennow_streamer_hid::generic::GenericSession;
        let header = include_str!("../include/opennow_streamer_ffi.h");
        assert!(header.contains("opennow_streamer_get_generic_hid_admissions("));
        assert_eq!(size_of::<OpenNowGenericHidAdmission>(), 16);
        assert_eq!(size_of::<OpenNowGenericHidAdmissions>(), 152);
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        let mut output = OpenNowGenericHidAdmissions {
            version: OPENNOW_STREAMER_GENERIC_HID_VERSION,
            struct_size: size_of::<OpenNowGenericHidAdmissions>(),
            count: 0,
            devices: [OpenNowGenericHidAdmission::default(); 8],
        };
        assert_eq!(
            unsafe { opennow_streamer_get_generic_hid_admissions(ptr::null(), &mut output) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe { opennow_streamer_get_generic_hid_admissions(&handle, ptr::null_mut()) },
            OpenNowStreamerStatus::NullPointer
        );
        output.version = 2;
        assert_eq!(
            unsafe { opennow_streamer_get_generic_hid_admissions(&handle, &mut output) },
            OpenNowStreamerStatus::InvalidConfig
        );
        output.version = OPENNOW_STREAMER_GENERIC_HID_VERSION;
        output.struct_size -= 1;
        assert_eq!(
            unsafe { opennow_streamer_get_generic_hid_admissions(&handle, &mut output) },
            OpenNowStreamerStatus::InvalidConfig
        );
        output.struct_size += 1;
        let interfaces = (0..8)
            .map(|slot| generic_interface(slot, 3))
            .collect::<Vec<_>>();
        assert_eq!(
            unsafe {
                opennow_streamer_replace_generic_hid_inventory(
                    &handle,
                    interfaces.as_ptr(),
                    interfaces.len(),
                )
            },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_get_generic_hid_admissions(&handle, &mut output) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(output.count, 8);
        for (slot, row) in output.devices.iter().enumerate() {
            assert_eq!(row.slot, slot as u8);
            assert_eq!(row.incarnation, slot as u64 + 41);
            assert_eq!(row.admission, 0);
            assert_eq!(row.reserved, [0; 6]);
        }
        handle.hid.generic.bind_session(1);
        let mut session = GenericSession::new(1);
        let (inventory, _) = handle.hid.generic.inventory_snapshot();
        for action in session.reconcile(&inventory, true) {
            session.sent(&action);
        }
        session.handle_response(10, 1, 0, 22);
        session.handle_response(11, 0, 0, 23);
        handle.hid.generic.publish_admissions(&session);
        assert_eq!(
            unsafe { opennow_streamer_get_generic_hid_admissions(&handle, &mut output) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(output.devices[0].admission, 1);
        assert_eq!(output.devices[1].admission, 2);
        handle.hid.generic.unbind_session(1);
        assert_eq!(
            unsafe { opennow_streamer_get_generic_hid_admissions(&handle, &mut output) },
            OpenNowStreamerStatus::Ok
        );
        assert!(output.devices.iter().all(|row| row.admission == 0));
    }

    #[test]
    fn sdl_claims_replace_atomically_and_reject_malformed_entries() {
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        let claim = |slot: u8, incarnation: u64| OpenNowSdlDeviceClaim {
            slot,
            reserved: [0; 7],
            incarnation,
            vendor: 0x054c,
            product: 0x05c4,
        };
        assert_eq!(
            unsafe {
                opennow_streamer_replace_sdl_device_claims(
                    &handle,
                    [claim(0, 11), claim(1, 12)].as_ptr(),
                    2,
                )
            },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(handle.hid.inventory().incarnation(0), Some(11));
        assert_eq!(handle.hid.inventory().incarnation(1), Some(12));
        assert_eq!(
            unsafe {
                opennow_streamer_replace_sdl_device_claims(
                    &handle,
                    [claim(0, 21), claim(0, 22)].as_ptr(),
                    2,
                )
            },
            OpenNowStreamerStatus::SdlClaimRejected
        );
        assert_eq!(handle.hid.inventory().incarnation(0), Some(11));
        assert_eq!(handle.hid.inventory().incarnation(1), Some(12));
        assert_eq!(
            unsafe {
                opennow_streamer_replace_sdl_device_claims(&handle, [claim(4, 31)].as_ptr(), 1)
            },
            OpenNowStreamerStatus::SdlClaimRejected
        );
        assert_eq!(
            unsafe {
                opennow_streamer_replace_sdl_device_claims(&handle, [claim(0, 0)].as_ptr(), 1)
            },
            OpenNowStreamerStatus::SdlClaimRejected
        );
        assert_eq!(
            unsafe { opennow_streamer_replace_sdl_device_claims(&handle, std::ptr::null(), 1) },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe {
                opennow_streamer_replace_sdl_device_claims(std::ptr::null(), std::ptr::null(), 0)
            },
            OpenNowStreamerStatus::NullPointer
        );
        assert_eq!(
            unsafe {
                opennow_streamer_replace_sdl_device_claims(&handle, [claim(0, 11)].as_ptr(), 5)
            },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            unsafe { opennow_streamer_replace_sdl_device_claims(&handle, std::ptr::null(), 0) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(handle.hid.inventory().incarnation(0), None);
        assert_eq!(handle.hid.inventory().incarnation(1), None);
    }

    #[test]
    fn sony_snapshots_validate_version_size_and_source_incarnation() {
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, std::ptr::null()) },
            OpenNowStreamerStatus::NullPointer
        );
        let mut snapshot = OpenNowSonySnapshot {
            version: OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION,
            struct_size: size_of::<OpenNowSonySnapshot>(),
            slot: 0,
            touchpad_click: 0,
            reserved: [0; 2],
            incarnation: 41,
            buttons: 0,
            left_trigger: 0,
            right_trigger: 0,
            left_stick_x: 0,
            left_stick_y: 0,
            right_stick_x: 0,
            right_stick_y: 0,
            contact_active: [0; 2],
            reserved2: [0; 2],
            contact_x: [0.0; 2],
            contact_y: [0.0; 2],
            reserved3: 0,
            observed_at_us: 1000,
        };
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Closed
        );
        let claim = OpenNowSdlDeviceClaim {
            slot: 0,
            reserved: [0; 7],
            incarnation: 41,
            vendor: 0x054c,
            product: 0x05c4,
        };
        assert_eq!(
            unsafe { opennow_streamer_replace_sdl_device_claims(&handle, [claim].as_ptr(), 1) },
            OpenNowStreamerStatus::Ok
        );
        handle.hid.set_active(true);
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Closed
        );
        handle.hid.open_endpoint();
        assert!(handle.hid.bind_session(1).is_some());
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Closed
        );
        handle
            .hid
            .set_session_admission(0b0001, handle.hid.inventory_snapshot().1);
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Ok
        );
        snapshot.incarnation = 42;
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Closed
        );
        snapshot.incarnation = 41;
        snapshot.version = OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION + 1;
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::InvalidConfig
        );
        snapshot.version = OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION;
        snapshot.reserved = [1; 2];
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::InvalidConfig
        );
        snapshot.reserved = [0; 2];
        snapshot.struct_size = 8;
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::InvalidConfig
        );
        snapshot.struct_size = size_of::<OpenNowSonySnapshot>();
        snapshot.buttons = 0x1000;
        let mut accepted = 0_usize;
        while unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) }
            == OpenNowStreamerStatus::Ok
        {
            accepted += 1;
            assert!(accepted <= 64);
        }
        assert!(accepted > 0);
        assert_eq!(handle.hid.pending_states(), 0);
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::QueueFull
        );
        handle.hid.set_active(false);
        snapshot.buttons = 0x1000;
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::SonyInactive
        );
        assert_eq!(handle.hid.pending_states(), 0);
        snapshot.buttons = 0;
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::SonyInactive
        );
        assert_eq!(handle.hid.pending_states(), 0);
    }

    #[test]
    fn fallback_admission_is_linearized_against_session_unbinding() {
        let messages = Box::new(CallbackMessages::default());
        let queue = Arc::new(CapturedInputQueue::default());
        let hid = Arc::new(HidRuntime::new());
        let handle = OpenNowStreamer::create(
            test_config(&messages),
            Arc::clone(&queue),
            Arc::clone(&hid),
            |events, _frames, _cursor| Engine::embedded(events),
            || {},
        )
        .expect("FFI handle");
        handle.input.set_active(true, false, 0);
        let claim = OpenNowSdlDeviceClaim {
            slot: 1,
            reserved: [0; 7],
            incarnation: 41,
            vendor: 0x054c,
            product: 0x05c4,
        };
        assert_eq!(
            unsafe { opennow_streamer_replace_sdl_device_claims(&handle, [claim].as_ptr(), 1) },
            OpenNowStreamerStatus::Ok
        );
        let endpoint = hid.open_endpoint();
        assert!(hid.bind_session(7).is_some());
        hid.set_active(true);
        hid.set_session_admission(0, hid.inventory_snapshot().1);

        let entered = Arc::new(Barrier::new(2));
        let unbind_requested = Arc::new(Barrier::new(2));
        let unbind_completed = Arc::new(AtomicBool::new(false));
        let unbinder = {
            let hid = Arc::clone(&hid);
            let entered = Arc::clone(&entered);
            let unbind_requested = Arc::clone(&unbind_requested);
            let unbind_completed = Arc::clone(&unbind_completed);
            std::thread::spawn(move || {
                entered.wait();
                unbind_requested.wait();
                hid.unbind_session(7);
                unbind_completed.store(true, Ordering::Release);
            })
        };

        let mut snapshot = opennow_streamer_hid::SonySnapshot::neutral(1, 41, 5_000);
        snapshot.buttons = 0x1000;
        let admission = hid.submit_snapshot_with(snapshot, |snapshot, bitmap| {
            entered.wait();
            unbind_requested.wait();
            assert_eq!(bitmap, 0x0202);
            handle.input.submit(CapturedInput::Gamepad {
                controller_id: snapshot.slot,
                bitmap,
                buttons: snapshot.buttons,
                left_trigger: snapshot.left_trigger,
                right_trigger: snapshot.right_trigger,
                left_stick_x: snapshot.left_stick_x,
                left_stick_y: snapshot.left_stick_y,
                right_stick_x: snapshot.right_stick_x,
                right_stick_y: snapshot.right_stick_y,
            });
        });
        assert_eq!(admission, SnapshotAdmission::Admitted);
        unbinder.join().unwrap();
        assert!(unbind_completed.load(Ordering::Acquire));
        assert!(
            queue.take().is_some(),
            "the linearized admission must be enqueued before the unbind wins"
        );
        assert_eq!(hid.session_generation(), None);
        let mut rejected = opennow_streamer_hid::SonySnapshot::neutral(1, 41, 6_000);
        rejected.buttons = 0x1000;
        assert_eq!(
            hid.submit_snapshot_with(rejected, |_, _| {
                panic!("unbound sessions must not admit fallback input")
            }),
            SnapshotAdmission::Unbound
        );
        hid.close_endpoint(endpoint);
    }

    #[test]
    fn parent_review_fallback_rejects_stale_incarnation() {
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        handle.input.set_active(true, false, 0);
        let claim = OpenNowSdlDeviceClaim {
            slot: 1,
            reserved: [0; 7],
            incarnation: 41,
            vendor: 0x054c,
            product: 0x05c4,
        };
        assert_eq!(
            unsafe { opennow_streamer_replace_sdl_device_claims(&handle, [claim].as_ptr(), 1) },
            OpenNowStreamerStatus::Ok
        );
        handle.hid.open_endpoint();
        assert!(handle.hid.bind_session(1).is_some());
        handle.hid.set_active(true);
        handle
            .hid
            .set_session_admission(0, handle.hid.inventory_snapshot().1);
        let mut snapshot = OpenNowSonySnapshot {
            version: OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION,
            struct_size: size_of::<OpenNowSonySnapshot>(),
            slot: 1,
            touchpad_click: 0,
            reserved: [0; 2],
            incarnation: 41,
            buttons: 0x1000,
            left_trigger: 7,
            right_trigger: 0,
            left_stick_x: 0,
            left_stick_y: 12_000,
            right_stick_x: 0,
            right_stick_y: -12_000,
            contact_active: [0; 2],
            reserved2: [0; 2],
            contact_x: [0.0; 2],
            contact_y: [0.0; 2],
            reserved3: 0,
            observed_at_us: 1000,
        };
        snapshot.incarnation = 99;
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Closed
        );
        assert!(handle.input.queue().take().is_none());
    }

    #[test]
    fn parent_review_changed_inventory_requires_reconciliation() {
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        handle.input.set_active(true, false, 0);
        let claim = OpenNowSdlDeviceClaim {
            slot: 1,
            reserved: [0; 7],
            incarnation: 41,
            vendor: 0x054c,
            product: 0x05c4,
        };
        assert_eq!(
            unsafe { opennow_streamer_replace_sdl_device_claims(&handle, [claim].as_ptr(), 1) },
            OpenNowStreamerStatus::Ok
        );
        handle.hid.open_endpoint();
        assert!(handle.hid.bind_session(1).is_some());
        handle.hid.set_active(true);
        handle
            .hid
            .set_session_admission(0, handle.hid.inventory_snapshot().1);
        assert_eq!(
            handle.hid.source_mode(1),
            Some(SourceMode::OrdinaryFallback)
        );
        let snapshot = OpenNowSonySnapshot {
            version: OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION,
            struct_size: size_of::<OpenNowSonySnapshot>(),
            slot: 1,
            touchpad_click: 0,
            reserved: [0; 2],
            incarnation: 41,
            buttons: 0x1000,
            left_trigger: 7,
            right_trigger: 0,
            left_stick_x: 0,
            left_stick_y: 12_000,
            right_stick_x: 0,
            right_stick_y: -12_000,
            contact_active: [0; 2],
            reserved2: [0; 2],
            contact_x: [0.0; 2],
            contact_y: [0.0; 2],
            reserved3: 0,
            observed_at_us: 1000,
        };
        let mut replacement = claim;
        replacement.incarnation = 99;
        assert_eq!(
            unsafe {
                opennow_streamer_replace_sdl_device_claims(&handle, [replacement].as_ptr(), 1)
            },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(handle.hid.source_mode(snapshot.slot), None);
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Closed
        );
        assert!(handle.input.queue().take().is_none());
        let stale_epoch = handle.hid.inventory_snapshot().1 - 1;
        assert!(!handle.hid.set_session_admission(0, stale_epoch));
        assert_eq!(handle.hid.source_mode(snapshot.slot), None);
    }

    #[test]
    fn session_unbinding_closes_snapshot_admission_for_the_next_association() {
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        let claim = OpenNowSdlDeviceClaim {
            slot: 0,
            reserved: [0; 7],
            incarnation: 41,
            vendor: 0x054c,
            product: 0x05c4,
        };
        assert_eq!(
            unsafe { opennow_streamer_replace_sdl_device_claims(&handle, [claim].as_ptr(), 1) },
            OpenNowStreamerStatus::Ok
        );
        handle.input.set_active(true, false, 0);
        assert_eq!(handle.hid.session_generation(), None);
        let endpoint = handle.hid.open_endpoint();
        assert!(handle.hid.bind_session(7).is_some());
        handle.hid.set_active(true);
        handle
            .hid
            .set_session_admission(0b0001, handle.hid.inventory_snapshot().1);
        let snapshot = OpenNowSonySnapshot {
            version: OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION,
            struct_size: size_of::<OpenNowSonySnapshot>(),
            slot: 0,
            touchpad_click: 0,
            reserved: [0; 2],
            incarnation: 41,
            buttons: 0x1000,
            left_trigger: 0,
            right_trigger: 0,
            left_stick_x: 0,
            left_stick_y: 0,
            right_stick_x: 0,
            right_stick_y: 0,
            contact_active: [0; 2],
            reserved2: [0; 2],
            contact_x: [0.0; 2],
            contact_y: [0.0; 2],
            reserved3: 0,
            observed_at_us: 1000,
        };
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(handle.hid.pending_states(), 1);
        handle.hid.unbind_session(7);
        assert_eq!(handle.hid.session_generation(), None);
        assert_eq!(handle.hid.pending_states(), 0);
        assert!(handle.hid.drain(8).is_empty());
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Closed
        );
        assert_eq!(handle.hid.source_mode(0), None);
        handle.hid.close_endpoint(endpoint);
        assert!(handle.hid.bind_session(8).is_none());
        assert_eq!(handle.hid.session_generation(), None);
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Closed
        );
        handle.hid.open_endpoint();
        assert!(handle.hid.bind_session(8).is_some());
        assert_eq!(handle.hid.session_generation(), Some(8));
        assert_eq!(handle.hid.source_mode(0), None);
        assert_eq!(handle.hid.pending_states(), 0);
    }

    #[test]
    fn sony_fallback_routes_snapshots_through_the_ordinary_formatter() {
        let messages = Box::new(CallbackMessages::default());
        let handle = graphics_test_handle(&messages);
        handle.input.set_active(true, false, 0);
        let claim = OpenNowSdlDeviceClaim {
            slot: 1,
            reserved: [0; 7],
            incarnation: 41,
            vendor: 0x054c,
            product: 0x05c4,
        };
        assert_eq!(
            unsafe { opennow_streamer_replace_sdl_device_claims(&handle, [claim].as_ptr(), 1) },
            OpenNowStreamerStatus::Ok
        );
        handle.hid.open_endpoint();
        assert!(handle.hid.bind_session(1).is_some());
        handle.hid.set_active(true);
        handle
            .hid
            .set_session_admission(0, handle.hid.inventory_snapshot().1);
        assert_eq!(
            handle.hid.source_mode(1),
            Some(SourceMode::OrdinaryFallback)
        );
        let snapshot = OpenNowSonySnapshot {
            version: OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION,
            struct_size: size_of::<OpenNowSonySnapshot>(),
            slot: 1,
            touchpad_click: 0,
            reserved: [0; 2],
            incarnation: 41,
            buttons: 0x1000,
            left_trigger: 7,
            right_trigger: 0,
            left_stick_x: 0,
            left_stick_y: 12_000,
            right_stick_x: 0,
            right_stick_y: -12_000,
            contact_active: [0; 2],
            reserved2: [0; 2],
            contact_x: [0.0; 2],
            contact_y: [0.0; 2],
            reserved3: 0,
            observed_at_us: 1000,
        };
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Ok
        );
        let queue = handle.input.queue();
        let Some(CapturedInput::Gamepad {
            controller_id,
            bitmap,
            buttons,
            left_trigger,
            left_stick_y,
            right_stick_y,
            ..
        }) = queue.take()
        else {
            panic!("missing fallback gamepad report")
        };
        assert_eq!(controller_id, 1);
        assert_eq!(bitmap, 0x0202);
        assert_eq!(buttons, 0x1000);
        assert_eq!(left_trigger, 7);
        assert_eq!(left_stick_y, -12_000);
        assert_eq!(right_stick_y, 12_000);
        assert_eq!(handle.hid.pending_states(), 0);
        handle
            .hid
            .set_session_admission(0b0010, handle.hid.inventory_snapshot().1);
        assert_eq!(handle.hid.source_mode(1), Some(SourceMode::Rich));
        assert_eq!(
            unsafe { opennow_streamer_submit_sony_snapshot(&handle, &snapshot) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(handle.hid.pending_states(), 1);
        assert!(handle.input.queue().take().is_none());
    }

    #[test]
    fn typed_submit_api_validates_boundaries_without_crossing_the_ffi() {
        let messages = Box::new(CallbackMessages::default());
        let mut handle = graphics_test_handle(&messages);
        assert_eq!(
            unsafe { opennow_streamer_submit_mouse_absolute(&handle, 0, 0, 0, 1) },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_mouse_button(&handle, 6, true) },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_gamepad(&handle, 4, 0, 0, 0, 0, 0, 0, 0, 0) },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_local_action(&handle, u32::MAX) },
            OpenNowStreamerStatus::InvalidConfig
        );
        assert_eq!(
            unsafe { opennow_streamer_submit_key(ptr::null(), 0, 0, false) },
            OpenNowStreamerStatus::NullPointer
        );
        handle.shutdown();
    }

    #[test]
    fn graphics_ffi_waits_for_decoder_without_losing_context_or_masking_errors() {
        use opennow_streamer_platform::GraphicsFrameError;
        let messages = Box::new(CallbackMessages::default());
        let mut handle = graphics_test_handle(&messages);
        let context = ffi_graphics_context();
        assert_eq!(
            unsafe { opennow_streamer_set_graphics_context(&handle, &context) },
            OpenNowStreamerStatus::Ok
        );
        let publisher = handle.frame_publisher();
        let lease = publisher.context().unwrap();
        let recorded = Arc::new(RecordedCommands::default());
        let cases = [
            (
                Some(GraphicsFrameError::NotReady),
                OpenNowStreamerStatus::NoFrame,
            ),
            (
                Some(GraphicsFrameError::NotReady),
                OpenNowStreamerStatus::NoFrame,
            ),
            (None, OpenNowStreamerStatus::Ok),
            (
                Some(GraphicsFrameError::Unsupported("no DMA-BUF import".into())),
                OpenNowStreamerStatus::GraphicsUnsupported,
            ),
            (
                Some(GraphicsFrameError::Failed("device removed".into())),
                OpenNowStreamerStatus::RenderFailed,
            ),
        ];
        for (index, (error, expected)) in cases.into_iter().enumerate() {
            publisher
                .publish(
                    lease,
                    Arc::new(TestGraphicsFrame {
                        sequence: index as u64,
                        recorded: Arc::clone(&recorded),
                        panic_on_record: false,
                        error,
                    }),
                )
                .unwrap();
            let mut token = ptr::null_mut();
            let mut info = OpenNowStreamerFrameInfo::default();
            assert_eq!(
                unsafe { opennow_streamer_acquire_latest_frame(&handle, &mut token, &mut info) },
                OpenNowStreamerStatus::Ok
            );
            let mut output = OpenNowStreamerRecordedFrame::default();
            assert_eq!(
                unsafe {
                    opennow_streamer_record_frame(
                        &handle,
                        token,
                        &ffi_render_command(),
                        &mut output,
                    )
                },
                expected
            );
            assert_eq!(output.resource != 0, expected == OpenNowStreamerStatus::Ok);
            assert_eq!(
                unsafe { opennow_streamer_release_frame(token) },
                OpenNowStreamerStatus::Ok
            );
            assert_eq!(recorded.drops.load(Ordering::Relaxed), index + 1);
        }
        assert_eq!(messages.frames_available.load(Ordering::Relaxed), 5);
        assert_eq!(recorded.values.lock().unwrap().len(), 1);
        assert_eq!(
            unsafe { opennow_streamer_scene_graph_shutdown(&handle) },
            OpenNowStreamerStatus::Ok
        );
        handle.shutdown();
    }

    #[test]
    fn graphics_ffi_acquires_records_and_releases_the_latest_frame() {
        let messages = Box::new(CallbackMessages::default());
        let mut handle = graphics_test_handle(&messages);
        let context = ffi_graphics_context();
        assert_eq!(
            unsafe { opennow_streamer_set_graphics_context(&handle, &context) },
            OpenNowStreamerStatus::Ok
        );
        let publisher = handle.frame_publisher();
        let lease = publisher.context().expect("graphics context lease");
        let recorded = Arc::new(RecordedCommands::default());
        publisher
            .publish(
                lease,
                Arc::new(TestGraphicsFrame {
                    sequence: 42,
                    recorded: Arc::clone(&recorded),
                    panic_on_record: false,
                    error: None,
                }),
            )
            .expect("publish frame");
        assert_eq!(messages.frames_available.load(Ordering::Relaxed), 1);

        let mut token = ptr::null_mut();
        let mut info = OpenNowStreamerFrameInfo::default();
        assert_eq!(
            unsafe { opennow_streamer_acquire_latest_frame(&handle, &mut token, &mut info) },
            OpenNowStreamerStatus::Ok
        );
        assert!(!token.is_null());
        assert_eq!(
            info,
            OpenNowStreamerFrameInfo {
                width: 2560,
                height: 1440,
                sequence: 42,
                presentation_time_ns: 349_999_986,
                ..OpenNowStreamerFrameInfo::default()
            }
        );
        let command = ffi_render_command();
        let mut output = OpenNowStreamerRecordedFrame::default();
        assert_eq!(
            unsafe { opennow_streamer_record_frame(&handle, token, &command, &mut output) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(output.graphics_api, OPENNOW_STREAMER_GRAPHICS_API_VULKAN);
        assert_eq!(
            output.texture_format,
            OPENNOW_STREAMER_TEXTURE_FORMAT_RGB10A2
        );
        assert_eq!(output.width, 2560);
        assert_eq!(output.height, 1440);
        assert_eq!(output.frame_slot, 2);
        assert_eq!(output.generation, 42);
        assert_eq!(output.resource, 0xfeed);
        assert_eq!(output.resource_view, 0xbeef);
        assert_eq!(output.presentation_time_ns, 349_999_986);
        assert_eq!(
            unsafe { opennow_streamer_record_frame(&handle, token, &command, &mut output) },
            OpenNowStreamerStatus::FrameAlreadyRecorded
        );
        assert_eq!(recorded.drops.load(Ordering::Relaxed), 0);
        assert_eq!(
            unsafe { opennow_streamer_release_frame(token) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(recorded.drops.load(Ordering::Relaxed), 1);

        let values = recorded.values.lock().expect("recorded commands");
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].0.api, GraphicsApi::Vulkan);
        assert_eq!(values[0].0.device, context.device as usize);
        assert_eq!(values[0].0.queue, context.queue as usize);
        assert_eq!(values[0].1.command_buffer, command.command_buffer as usize);
        assert_eq!(values[0].1.frame_slot, 2);
        drop(values);

        assert_eq!(
            unsafe { opennow_streamer_scene_graph_shutdown(&handle) },
            OpenNowStreamerStatus::Ok
        );
        handle.shutdown();
    }

    #[test]
    fn scene_graph_shutdown_invalidates_tokens_without_leaking_them() {
        let messages = Box::new(CallbackMessages::default());
        let mut handle = graphics_test_handle(&messages);
        let context = ffi_graphics_context();
        assert_eq!(
            unsafe { opennow_streamer_set_graphics_context(&handle, &context) },
            OpenNowStreamerStatus::Ok
        );
        let publisher = handle.frame_publisher();
        let recorded = Arc::new(RecordedCommands::default());
        publisher
            .publish(
                publisher.context().expect("graphics context lease"),
                Arc::new(TestGraphicsFrame {
                    sequence: 1,
                    recorded: Arc::clone(&recorded),
                    panic_on_record: false,
                    error: None,
                }),
            )
            .expect("publish frame");
        let mut token = ptr::null_mut();
        let mut info = OpenNowStreamerFrameInfo::default();
        assert_eq!(
            unsafe { opennow_streamer_acquire_latest_frame(&handle, &mut token, &mut info) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_scene_graph_shutdown(&handle) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe {
                opennow_streamer_record_frame(
                    &handle,
                    token,
                    &ffi_render_command(),
                    &mut OpenNowStreamerRecordedFrame::default(),
                )
            },
            OpenNowStreamerStatus::GraphicsUnavailable
        );
        assert_eq!(recorded.drops.load(Ordering::Relaxed), 0);
        assert_eq!(
            unsafe { opennow_streamer_release_frame(token) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(recorded.drops.load(Ordering::Relaxed), 1);
        handle.shutdown();
    }

    #[test]
    fn graphics_ffi_contains_panics_from_frame_recording() {
        let messages = Box::new(CallbackMessages::default());
        let mut handle = graphics_test_handle(&messages);
        assert_eq!(
            unsafe { opennow_streamer_set_graphics_context(&handle, &ffi_graphics_context()) },
            OpenNowStreamerStatus::Ok
        );
        let publisher = handle.frame_publisher();
        let recorded = Arc::new(RecordedCommands::default());
        publisher
            .publish(
                publisher.context().expect("graphics context lease"),
                Arc::new(TestGraphicsFrame {
                    sequence: 1,
                    recorded,
                    panic_on_record: true,
                    error: None,
                }),
            )
            .expect("publish frame");
        let mut token = ptr::null_mut();
        let mut info = OpenNowStreamerFrameInfo::default();
        assert_eq!(
            unsafe { opennow_streamer_acquire_latest_frame(&handle, &mut token, &mut info) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe {
                opennow_streamer_record_frame(
                    &handle,
                    token,
                    &ffi_render_command(),
                    &mut OpenNowStreamerRecordedFrame::default(),
                )
            },
            OpenNowStreamerStatus::Panic
        );
        assert_eq!(
            unsafe { opennow_streamer_release_frame(token) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_scene_graph_shutdown(&handle) },
            OpenNowStreamerStatus::Ok
        );
        handle.shutdown();
    }

    #[test]
    fn destroy_rejects_an_active_scene_graph_without_consuming_the_handle() {
        let messages = Box::new(CallbackMessages::default());
        let handle = Box::into_raw(Box::new(graphics_test_handle(&messages)));
        assert_eq!(
            unsafe { opennow_streamer_set_graphics_context(handle, &ffi_graphics_context()) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_destroy(handle) },
            OpenNowStreamerStatus::SceneGraphActive
        );
        assert_eq!(
            unsafe { opennow_streamer_scene_graph_shutdown(handle) },
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            unsafe { opennow_streamer_destroy(handle) },
            OpenNowStreamerStatus::Ok
        );
    }

    #[test]
    fn destroy_drains_frame_notifications_from_a_detached_publisher() {
        use std::sync::mpsc;

        let (entered, callback_entered) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let (completed, callback_completed) = mpsc::channel();
        let messages = CallbackMessages {
            frame_gate: Mutex::new(Some(CallbackGate {
                id: "",
                entered,
                release: released,
                completed,
            })),
            ..CallbackMessages::default()
        };
        let handle = Box::new(graphics_test_handle(&messages));
        assert_eq!(
            unsafe { opennow_streamer_set_graphics_context(&*handle, &ffi_graphics_context()) },
            OpenNowStreamerStatus::Ok
        );
        let publisher = handle.frame_publisher();
        let lease = publisher.context().unwrap();
        let decoder = thread::spawn(move || {
            publisher
                .publish(
                    lease,
                    Arc::new(TestGraphicsFrame {
                        sequence: 1,
                        recorded: Arc::new(RecordedCommands::default()),
                        panic_on_record: false,
                        error: None,
                    }),
                )
                .unwrap();
        });
        callback_entered
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        handle.graphics.shutdown().unwrap();
        let (finished, completion) = mpsc::channel();
        let destroy = thread::spawn(move || {
            let status = unsafe { opennow_streamer_destroy(Box::into_raw(handle)) };
            finished.send(status).unwrap();
        });
        let early = completion.recv_timeout(Duration::from_millis(100));
        release.send(()).unwrap();
        callback_completed
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let returned_early = early.is_ok();
        let status =
            early.unwrap_or_else(|_| completion.recv_timeout(Duration::from_secs(5)).unwrap());
        decoder.join().unwrap();
        destroy.join().unwrap();
        assert!(
            !returned_early,
            "destroy returned with a live frame callback"
        );
        assert_eq!(status, OpenNowStreamerStatus::Ok);
        assert_eq!(messages.frames_available.load(Ordering::Relaxed), 1);
    }

    struct CancellationTestRuntime {
        handle: Option<Box<OpenNowStreamer>>,
        messages: Arc<CallbackMessages>,
        host: Option<opennow_streamer_platform::TestMediaRuntimeHost>,
    }

    impl CancellationTestRuntime {
        fn new() -> Self {
            Self::with_messages(Arc::new(CallbackMessages::default()))
        }

        fn with_messages(messages: Arc<CallbackMessages>) -> Self {
            let (handle, host) = create_with_test_runtime(&messages);
            Self {
                handle: Some(Box::new(handle)),
                messages,
                host: Some(host),
            }
        }

        fn send(&self, bytes: &[u8]) -> OpenNowStreamerStatus {
            unsafe {
                opennow_streamer_send(self.handle.as_deref().unwrap(), bytes.as_ptr(), bytes.len())
            }
        }

        fn destroy(&mut self) -> OpenNowStreamerStatus {
            unsafe { opennow_streamer_destroy(Box::into_raw(self.handle.take().unwrap())) }
        }
    }

    impl Drop for CancellationTestRuntime {
        fn drop(&mut self) {
            drop(self.handle.take());
            if let Some(host) = self.host.take() {
                let result = host.join();
                if !thread::panicking() {
                    result.unwrap();
                }
            }
        }
    }

    fn verify_in_flight_callback_drain(unwind: bool) {
        use std::sync::mpsc;

        let (entered, callback_entered) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let (completed, callback_completed) = mpsc::channel();
        let (exited, worker_exited) = mpsc::channel();
        let messages = Arc::new(CallbackMessages {
            response_gate: Mutex::new(Some(CallbackGate {
                id: "unwind",
                entered,
                release: released,
                completed,
            })),
            worker_exited: Some(exited),
            ..CallbackMessages::default()
        });
        let mut runtime = CancellationTestRuntime::with_messages(Arc::clone(&messages));
        let userdata = Arc::downgrade(&messages);
        assert_eq!(
            runtime.send(br#"{"id":"unwind","type":"hello","protocolVersion":8}"#),
            OpenNowStreamerStatus::Ok
        );
        callback_entered
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let (finished, completion) = mpsc::channel();
        let destroy = thread::spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(move || {
                if unwind {
                    let _runtime = runtime;
                    panic!("injected fixture failure");
                }
                runtime.destroy()
            }))
            .map_err(|_| ());
            finished.send(result).unwrap();
        });
        worker_exited.recv_timeout(Duration::from_secs(5)).unwrap();
        let early = completion.recv_timeout(Duration::from_millis(100));
        release.send(()).unwrap();
        callback_completed
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let returned_early = early.is_ok();
        let result =
            early.unwrap_or_else(|_| completion.recv_timeout(Duration::from_secs(5)).unwrap());
        destroy.join().unwrap();
        assert!(
            !returned_early,
            "runtime destruction returned with a live callback"
        );
        assert_eq!(
            result,
            if unwind {
                Err(())
            } else {
                Ok(OpenNowStreamerStatus::Ok)
            }
        );
        assert_eq!(messages.values.lock().unwrap()[0]["id"], "unwind");
        drop(messages);
        assert!(userdata.upgrade().is_none());
    }

    #[test]
    fn cancellation_fixture_unwind_destroys_runtime_before_callback_userdata() {
        verify_in_flight_callback_drain(true);
    }

    #[test]
    fn destroy_waits_for_an_in_flight_response_callback() {
        verify_in_flight_callback_drain(false);
    }

    #[test]
    fn stop_and_destroy_cancel_startup_while_the_tls_peer_stays_open() {
        use std::io::Read;
        use std::sync::mpsc;

        for stop in [true, false] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            listener.set_nonblocking(true).unwrap();
            let (accepted, acceptance) = mpsc::channel();
            let (release, released) = mpsc::channel();
            let peer = thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "startup did not connect");
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("accept failed: {error}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                assert!(socket.read(&mut [0; 4096]).unwrap() > 0);
                accepted.send(()).unwrap();
                let _ = released.recv_timeout(Duration::from_secs(5));
            });
            let mut runtime = CancellationTestRuntime::new();
            let messages = Arc::clone(&runtime.messages);
            let start = serde_json::to_vec(&json!({
                "id":"in-flight", "type":"start", "context": {
                    "session":{"sessionId":"ffi-startup-test", "serverIp":"127.0.0.1",
                               "rtspsEndpoints":[format!("rtsps://{address}")]},
                    "settings":{"transportMode":"nvst"}, "shortcuts":{}
                }
            }))
            .unwrap();
            assert_eq!(runtime.send(&start), OpenNowStreamerStatus::Ok);
            acceptance.recv_timeout(Duration::from_secs(5)).unwrap();
            let completed_while_peer_open;
            if stop {
                let command = br#"{"id":"stop-in-flight","type":"stop"}"#;
                assert_eq!(runtime.send(command), OpenNowStreamerStatus::Ok);
                let values = messages.values.lock().unwrap();
                let (values, _) = messages
                    .changed
                    .wait_timeout_while(values, Duration::from_secs(1), |values| {
                        !values.iter().any(|value| value["id"] == "stop-in-flight")
                    })
                    .unwrap();
                completed_while_peer_open = values.iter().any(|value| {
                    value["id"] == "in-flight" && value["code"] == "nvst-start-aborted"
                }) && values
                    .iter()
                    .any(|value| value["id"] == "stop-in-flight" && value["type"] == "ok");
                drop(values);
                release.send(()).unwrap();
                assert_eq!(runtime.destroy(), OpenNowStreamerStatus::Ok);
            } else {
                let (finished, completion) = mpsc::channel();
                let destroy = thread::spawn(move || {
                    let result = runtime.destroy();
                    finished.send(result).unwrap();
                });
                let result = completion.recv_timeout(Duration::from_secs(1));
                completed_while_peer_open = matches!(result, Ok(OpenNowStreamerStatus::Ok));
                release.send(()).unwrap();
                destroy.join().unwrap();
            }
            peer.join().unwrap();
            assert!(
                completed_while_peer_open,
                "cancellation waited for the TLS peer, stop={stop}"
            );
        }
    }

    #[test]
    fn hello_round_trips_through_the_response_callback_with_test_media_runtime() {
        let messages = Box::new(CallbackMessages::default());
        let (mut handle, host) = create_with_test_runtime(&messages);
        let command = serde_json::to_vec(&json!({
            "id": "hello-1",
            "type": "hello",
            "protocolVersion": 8
        }))
        .expect("hello command");

        assert_eq!(handle.send(&command), OpenNowStreamerStatus::Ok);
        let response = messages.wait_for_id("hello-1");
        assert_eq!(response["type"], "ready");
        assert!(
            response["capabilities"]
                .get("supportsOfferAnswer")
                .is_none()
        );
        assert!(response["capabilities"].get("microphoneDevices").is_none());

        handle.shutdown();
        host.join().expect("test media runtime");
    }

    #[test]
    fn audio_mute_round_trips_before_start_and_after_stop() {
        let messages = Box::new(CallbackMessages::default());
        let (mut handle, host) = create_with_test_runtime(&messages);
        for (id, command) in [
            (
                "mute-before-start",
                json!({"type": "setAudioMuted", "muted": true}),
            ),
            ("stop-muted", json!({"type": "stop"})),
            (
                "unmute-after-stop",
                json!({"type": "setAudioMuted", "muted": false}),
            ),
        ] {
            let mut command = command;
            command["id"] = json!(id);
            assert_eq!(
                handle.send(&serde_json::to_vec(&command).unwrap()),
                OpenNowStreamerStatus::Ok
            );
            assert_eq!(messages.wait_for_id(id)["type"], "ok");
        }
        assert_eq!(
            handle.send(br#"{"id":"missing-muted","type":"setAudioMuted"}"#),
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            messages.wait_for_id("missing-muted")["code"],
            "missing-muted"
        );
        handle.shutdown();
        host.join().expect("test media runtime");
    }

    #[test]
    fn audio_devices_round_trips_without_changing_the_media_runtime() {
        let messages = Box::new(CallbackMessages::default());
        let (mut handle, host) = create_with_test_runtime(&messages);
        assert_eq!(
            handle.send(br#"{"id":"audio-1","type":"audioDevices"}"#),
            OpenNowStreamerStatus::Ok
        );
        let response = messages.wait_for_id("audio-1");
        assert_eq!(response["type"], "audioDevices");
        assert_eq!(response["devices"], json!([]));
        assert_eq!(
            handle.send(br#"{"id":"hello-after-audio","type":"hello","protocolVersion":8}"#),
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(messages.wait_for_id("hello-after-audio")["type"], "ready");
        handle.shutdown();
        host.join().expect("test media runtime");
    }

    #[test]
    fn public_constructor_installs_the_production_in_process_media_runtime() {
        let messages = Box::new(CallbackMessages::default());
        let config = test_config(&messages);
        let mut handle = ptr::null_mut();
        assert_eq!(
            unsafe { opennow_streamer_create(&config, &mut handle) },
            OpenNowStreamerStatus::Ok
        );
        assert!(!handle.is_null());
        let command = serde_json::to_vec(&json!({
            "id": "hello-production",
            "type": "hello",
            "protocolVersion": 8
        }))
        .expect("hello command");
        assert_eq!(
            unsafe { &*handle }.send(&command),
            OpenNowStreamerStatus::Ok
        );
        let response = messages.wait_for_id("hello-production");
        assert!(
            response["capabilities"]
                .get("supportsOfferAnswer")
                .is_none()
        );
        assert_eq!(response["capabilities"]["supportsAudioDecode"], true);
        assert_eq!(response["capabilities"]["supportsAudioOutput"], true);
        assert_eq!(
            unsafe { opennow_streamer_destroy(handle) },
            OpenNowStreamerStatus::Ok
        );
    }

    #[test]
    fn replay_commands_cross_ffi_without_activating_disabled_capture() {
        let messages = Box::new(CallbackMessages::default());
        let (mut handle, host) = create_with_test_runtime(&messages);
        let path = std::env::temp_dir().join("opennow-ffi-clip.mkv");
        let command =
            serde_json::to_vec(&json!({"id":"clip-disabled","type":"clip-save","outputPath":path}))
                .unwrap();
        assert_eq!(handle.send(&command), OpenNowStreamerStatus::Ok);
        let response = messages.wait_for_id("clip-disabled");
        assert_eq!(response["code"], "replay-not-enabled");
        assert_eq!(
            handle.send(br#"{"id":"replay-stop","type":"replay-stop"}"#),
            OpenNowStreamerStatus::Ok
        );
        assert_eq!(
            messages.wait_for_id("replay-stop")["type"],
            "replay-stopped"
        );
        handle.shutdown();
        host.join().unwrap();
    }

    #[test]
    fn shutdown_responds_and_closes_the_command_queue() {
        let messages = Box::new(CallbackMessages::default());
        let (mut handle, host) = create_with_test_runtime(&messages);
        let command = br#"{"id":"shutdown-1","type":"shutdown","reason":"ffi test"}"#;

        assert_eq!(handle.send(command), OpenNowStreamerStatus::Ok);
        let response = messages.wait_for_id("shutdown-1");
        assert_eq!(response["type"], "ok");
        let deadline = Instant::now() + Duration::from_secs(5);
        while handle.send(br#"{"id":"late","type":"hello"}"#) != OpenNowStreamerStatus::Closed {
            assert!(Instant::now() < deadline, "command queue did not close");
            thread::yield_now();
        }

        handle.shutdown();
        host.join().expect("test media runtime");
    }
}
