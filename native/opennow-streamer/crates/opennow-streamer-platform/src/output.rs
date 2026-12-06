#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};
use std::io::Cursor as IoCursor;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
#[cfg(test)]
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::audio_playout::AudioPlayoutBuffer;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use image::ImageReader;
use opennow_streamer_protocol::{AudioDevice as PlaybackDevice, AudioOutputDevice, RenderSurface};
use sdl2::audio::{AudioCallback, AudioDevice, AudioSpecDesired};
use sdl2::pixels::{Color, PixelFormatEnum};
use sdl2::rect::Rect;
use sdl2::render::{Texture, WindowCanvas};

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use crate::linux_frame_pacing::{FrameSelectionPolicy, LinuxFramePacer};
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use crate::linux_xinput::LinuxXInputController;
use crate::media::{CapturedInput, CapturedInputQueue, MediaStreamConfig, StreamShortcutBindings};
use crate::native_surface::NativeSurface;
#[cfg(target_os = "windows")]
use crate::windows_raw_input::WindowsRawInputController;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use opennow_streamer_platform_linux::DecodedVideoFrame as LinuxDecodedVideoFrame;
#[cfg(target_os = "windows")]
use opennow_streamer_platform_windows::{
    AudioFormat, BackendConfig, BackendEvent, Bounds, ExistingWindow, OwnedWindow, Subsystem,
    SurfaceTarget, VideoChromaFormat, VideoCodec, VideoFormat, VideoPixelFormat, WindowHandle,
    WindowsBackend, WindowsDecoderMode, WindowsGraphicsApi,
};

const AUDIO_SAMPLE_RATE: i32 = 48_000;
const AUDIO_CHANNELS: u8 = 2;
const AUDIO_BUFFER_FRAMES: u16 = 480;
const MAX_AUDIO_LATENCY_MS: usize = 120;

pub(crate) fn audio_devices() -> Result<Vec<PlaybackDevice>, String> {
    let sdl = sdl2::init().map_err(|error| format!("SDL initialization failed: {error}"))?;
    let audio = sdl
        .audio()
        .map_err(|error| format!("SDL audio initialization failed: {error}"))?;
    let devices = playback_devices(&audio)?;
    Ok(unique_playback_devices(devices))
}

fn unique_playback_devices(devices: Vec<PlaybackDevice>) -> Vec<PlaybackDevice> {
    let mut counts = HashMap::new();
    for device in &devices {
        *counts.entry(device.id.clone()).or_insert(0) += 1;
    }
    devices
        .into_iter()
        .filter(|device| counts[&device.id] == 1)
        .collect()
}

fn playback_devices(audio: &sdl2::AudioSubsystem) -> Result<Vec<PlaybackDevice>, String> {
    let count = audio
        .num_audio_playback_devices()
        .ok_or_else(|| format!("SDL audio device enumeration failed: {}", sdl2::get_error()))?;
    if count > 1024 {
        return Err("SDL returned more than 1024 audio playback devices".to_owned());
    }
    (0..count)
        .map(|index| {
            let name = audio
                .audio_playback_device_name(index)
                .map_err(|error| format!("SDL audio device enumeration failed: {error}"))?;
            AudioOutputDevice::new(name.clone())?;
            if name.is_empty() {
                return Err("SDL returned an empty audio playback device name".to_owned());
            }
            Ok(PlaybackDevice {
                id: name.clone(),
                name,
            })
        })
        .collect()
}

fn select_playback_device<'a>(
    selected: &'a AudioOutputDevice,
    devices: &[PlaybackDevice],
) -> Result<Option<&'a str>, String> {
    let Some(name) = selected.device_name() else {
        return Ok(None);
    };
    if devices.iter().filter(|device| device.id == name).count() != 1 {
        return Err("The selected audio output device is unavailable or ambiguous. Select another device or System default.".to_owned());
    }
    Ok(Some(name))
}

fn open_audio_playback(
    audio: &sdl2::AudioSubsystem,
    output: &Arc<OutputBuffers>,
    selected: &AudioOutputDevice,
) -> Result<AudioDevice<StreamAudioCallback>, String> {
    let devices = if selected.device_name().is_some() {
        playback_devices(audio)?
    } else {
        Vec::new()
    };
    let name = select_playback_device(selected, &devices)?;
    let desired = AudioSpecDesired {
        freq: Some(AUDIO_SAMPLE_RATE),
        channels: Some(AUDIO_CHANNELS),
        samples: Some(AUDIO_BUFFER_FRAMES),
    };
    let callback_output = Arc::clone(output);
    audio
        .open_playback(name, &desired, move |_| StreamAudioCallback {
            output: callback_output,
        })
        .map_err(|error| format!("native audio output creation failed: {error}"))
}
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
const LINUX_VIDEO_QUEUE_CAPACITY: usize = 6;

#[derive(Debug)]
pub(crate) struct DecodedVideoFrame {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgb: Vec<u8>,
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[derive(Debug)]
struct QueuedLinuxVideoFrame {
    frame: LinuxDecodedVideoFrame,
    arrived_at: Instant,
}

#[derive(Debug)]
pub(crate) struct OutputBuffers {
    video: Mutex<Option<DecodedVideoFrame>>,
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    linux_video: Mutex<VecDeque<QueuedLinuxVideoFrame>>,
    audio: Mutex<AudioPlayoutBuffer>,
    #[cfg(test)]
    pub(crate) audio_push_barrier: Mutex<Option<(SyncSender<()>, Receiver<()>)>>,
    pub(crate) audio_muted: Arc<AtomicBool>,
    captured_input: Arc<CapturedInputQueue>,
    microphone: Mutex<Option<std::sync::Weak<crate::microphone::MicrophoneShared>>>,
    microphone_clock: Mutex<Instant>,
}

#[cfg(target_os = "windows")]
pub(crate) struct WindowsBridge {
    backend: Mutex<Option<Arc<WindowsBackend>>>,
    software_fallback: AtomicBool,
    keyframe_required: AtomicBool,
    last_video_mid: Mutex<String>,
}

#[cfg(target_os = "windows")]
impl WindowsBridge {
    pub(crate) fn new() -> Self {
        Self {
            backend: Mutex::new(None),
            software_fallback: AtomicBool::new(false),
            keyframe_required: AtomicBool::new(true),
            last_video_mid: Mutex::new("video".to_owned()),
        }
    }

    pub(crate) fn backend(&self) -> Option<Arc<WindowsBackend>> {
        self.backend
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    fn replace_backend(&self, backend: Option<Arc<WindowsBackend>>) {
        *self
            .backend
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = backend;
    }

    pub(crate) fn use_software(&self) -> bool {
        self.software_fallback.load(Ordering::Acquire)
    }

    pub(crate) fn fall_back_to_software(&self) {
        self.software_fallback.store(true, Ordering::Release);
        self.keyframe_required.store(true, Ordering::Release);
        self.replace_backend(None);
    }

    pub(crate) fn reset(&self) {
        self.software_fallback.store(false, Ordering::Release);
        self.keyframe_required.store(true, Ordering::Release);
        self.replace_backend(None);
    }

    pub(crate) fn set_last_video_mid(&self, mid: &str) {
        *self
            .last_video_mid
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = mid.to_owned();
    }

    pub(crate) fn last_video_mid(&self) -> String {
        self.last_video_mid
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub(crate) fn keyframe_required(&self) -> bool {
        self.keyframe_required.load(Ordering::Acquire)
    }

    pub(crate) fn require_keyframe(&self) {
        self.keyframe_required.store(true, Ordering::Release);
    }

    pub(crate) fn accept_keyframe(&self) {
        self.keyframe_required.store(false, Ordering::Release);
    }
}

impl OutputBuffers {
    #[cfg(test)]
    pub(crate) fn audio_samples_pending(&self) -> bool {
        !self
            .audio
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty()
    }

    pub(crate) fn new() -> Self {
        Self::with_captured_input(Arc::new(CapturedInputQueue::default()))
    }

    pub(crate) fn with_captured_input(captured_input: Arc<CapturedInputQueue>) -> Self {
        Self {
            video: Mutex::new(None),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            linux_video: Mutex::new(VecDeque::with_capacity(LINUX_VIDEO_QUEUE_CAPACITY)),
            audio: Mutex::new(AudioPlayoutBuffer::new(
                AUDIO_SAMPLE_RATE as usize * AUDIO_CHANNELS as usize * MAX_AUDIO_LATENCY_MS / 1_000,
            )),
            #[cfg(test)]
            audio_push_barrier: Mutex::new(None),
            audio_muted: Arc::new(AtomicBool::new(false)),
            captured_input,
            microphone: Mutex::new(None),
            microphone_clock: Mutex::new(Instant::now()),
        }
    }

    pub(crate) fn captured_input(&self) -> Arc<CapturedInputQueue> {
        Arc::clone(&self.captured_input)
    }

    pub(crate) fn set_microphone(&self, shared: &Arc<crate::microphone::MicrophoneShared>) {
        let mut microphone = self
            .microphone
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(previous) = microphone.take().and_then(|previous| previous.upgrade()) {
            previous.close(None);
        }
        *microphone = Some(Arc::downgrade(shared));
    }

    pub(crate) fn microphone_clock(&self) -> Instant {
        *self
            .microphone_clock
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn reset_microphone_clock(&self) {
        *self
            .microphone_clock
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Instant::now();
    }

    pub(crate) fn stop_microphone(&self) {
        if let Some(microphone) = self
            .microphone
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
            .and_then(|microphone| microphone.upgrade())
        {
            microphone.close(None);
        }
    }

    pub(crate) fn replace_video(&self, frame: DecodedVideoFrame) -> bool {
        self.video
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .replace(frame)
            .is_some()
    }

    pub(crate) fn take_video(&self) -> Option<DecodedVideoFrame> {
        self.video
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    pub(crate) fn queue_linux_video(&self, frame: LinuxDecodedVideoFrame) -> bool {
        let mut queue = self
            .linux_video
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dropped = if queue.len() == LINUX_VIDEO_QUEUE_CAPACITY {
            queue.pop_front();
            true
        } else {
            false
        };
        queue.push_back(QueuedLinuxVideoFrame {
            frame,
            arrived_at: Instant::now(),
        });
        dropped
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn take_linux_video(&self) -> Option<QueuedLinuxVideoFrame> {
        self.linux_video
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop_front()
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn take_linux_video_for_presentation(
        &self,
        selection: FrameSelectionPolicy,
        target_queue_depth: usize,
    ) -> Option<QueuedLinuxVideoFrame> {
        let mut queue = self
            .linux_video
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if queue.len() <= target_queue_depth {
            return None;
        }
        match selection {
            FrameSelectionPolicy::OldestReady => queue.pop_front(),
            FrameSelectionPolicy::LatestReady => {
                let frame = queue.pop_back();
                queue.clear();
                frame
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn clear_linux_video(&self) {
        self.linux_video
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }

    pub(crate) fn push_audio(&self, samples: &[f32]) -> usize {
        #[cfg(test)]
        {
            let barrier = self
                .audio_push_barrier
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
            if let Some((arrived, release)) = barrier {
                arrived.send(()).unwrap();
                release.recv().unwrap();
            }
        }
        self.audio
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(samples)
    }

    pub(crate) fn clear(&self) {
        self.take_video();
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        self.clear_linux_video();
        self.audio
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clear();
    }

    fn fill_audio(&self, destination: &mut [f32]) {
        self.audio
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .fill(destination);
        if self.audio_muted.load(Ordering::Acquire) {
            destination.fill(0.0);
        }
    }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) struct HeadlessAudioOutput {
    device: AudioDevice<StreamAudioCallback>,
    output: Arc<OutputBuffers>,
    _sdl: sdl2::Sdl,
}

#[cfg(any(target_os = "windows", test))]
impl HeadlessAudioOutput {
    pub(crate) fn start(
        output: Arc<OutputBuffers>,
        audio_device: &AudioOutputDevice,
    ) -> Result<Self, String> {
        let sdl = sdl2::init().map_err(|error| format!("SDL initialization failed: {error}"))?;
        let audio_subsystem = sdl
            .audio()
            .map_err(|error| format!("SDL audio initialization failed: {error}"))?;
        let device = open_audio_playback(&audio_subsystem, &output, audio_device)?;
        device.resume();
        Ok(Self {
            device,
            output,
            _sdl: sdl,
        })
    }

    pub(crate) fn set_paused(&self, paused: bool) {
        if paused {
            self.device.pause();
            self.output.clear();
        } else {
            self.device.resume();
        }
    }
}

#[cfg(any(target_os = "windows", test))]
impl Drop for HeadlessAudioOutput {
    fn drop(&mut self) {
        self.device.pause();
        self.output.clear();
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub(crate) struct LinuxHardwareOutput {
    // These fields own resources derived from the SDL Wayland/X11 display.
    // Rust drops fields in declaration order, so keep the presenter and
    // window ahead of the SDL root to preserve their native lifetimes even
    // when normal stop handling is bypassed during unwinding.
    presenter: Option<opennow_streamer_platform_linux::VulkanPresenter>,
    native_surface: Result<NativeSurface, String>,
    input_capture: SdlInputCapture,
    raw_input: Option<LinuxXInputController>,
    window: sdl2::video::Window,
    video: sdl2::VideoSubsystem,
    // SDL allows one EventPump per process; release_event_pump hands it back so a fallback
    // output can create its own while this one is still alive.
    event_pump: Option<sdl2::EventPump>,
    audio: AudioDevice<StreamAudioCallback>,
    output: Arc<OutputBuffers>,
    external_renderer: bool,
    stream_size: (u32, u32),
    surface_size: Option<(u32, u32)>,
    stream_fps: u32,
    frame_pacer: LinuxFramePacer,
    visible: bool,
    paused: bool,
    _sdl: sdl2::Sdl,
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
impl LinuxHardwareOutput {
    fn initialize(
        output: Arc<OutputBuffers>,
        stream: MediaStreamConfig,
        audio_device: &AudioOutputDevice,
    ) -> Result<Self, String> {
        configure_linux_sdl_video_driver();
        let sdl = sdl2::init().map_err(|error| format!("SDL initialization failed: {error}"))?;
        let video = sdl
            .video()
            .map_err(|error| format!("SDL video initialization failed: {error}"))?;
        let audio_subsystem = sdl
            .audio()
            .map_err(|error| format!("SDL audio initialization failed: {error}"))?;
        let video_driver = video.current_video_driver();
        if !matches!(video_driver, "x11" | "wayland") {
            return Err(format!(
                "Linux Vulkan presentation requires X11 or Wayland, but SDL selected {video_driver}",
            ));
        }
        let external_renderer = external_renderer_enabled();
        if video_driver == "wayland" && !external_renderer {
            return Err(
                "Wayland presentation must use a compositor-managed top-level window".to_owned(),
            );
        }
        let mut window_builder = video.window("OpenNOW Stream", 1280, 720);
        window_builder
            .position_centered()
            .resizable()
            .allow_highdpi()
            .hidden()
            .vulkan();
        if !external_renderer {
            window_builder.borderless();
        }
        let window = window_builder
            .build()
            .map_err(|error| format!("native Vulkan window creation failed: {error}"))?;
        let display_refresh_hz = linux_display_refresh_hz(&video, &window);
        let frame_pacer = LinuxFramePacer::new(stream.fps, display_refresh_hz, stream.cloud_gsync);
        eprintln!(
            "Linux presentation pacing: stream={}fps display={} output={:.1}Hz mode={}",
            stream.fps,
            display_refresh_hz.map_or_else(|| "unknown".to_owned(), |value| format!("{value}Hz")),
            frame_pacer.presentation_hz(),
            if frame_pacer.vrr_enabled() {
                "cloud-gsync-vrr"
            } else if frame_pacer.fast_stream() {
                "nonblocking-fast-stream"
            } else {
                "adaptive-timestamp"
            },
        );
        let native_surface = if external_renderer {
            Err("external Linux output does not use child-window embedding".to_owned())
        } else {
            NativeSurface::new(&window)
        };
        let audio = open_audio_playback(&audio_subsystem, &output, audio_device)?;
        let event_pump = sdl
            .event_pump()
            .map_err(|error| format!("native window event pump creation failed: {error}"))?;
        let capture_input = external_renderer && native_input_capture_enabled();
        let raw_input = if capture_input && video_driver == "x11" {
            match LinuxXInputController::start(output.captured_input()) {
                Ok(controller) => Some(controller),
                Err(error) => {
                    eprintln!(
                        "Dedicated Linux XInput2 unavailable; retaining SDL raw motion: {error}"
                    );
                    None
                }
            }
        } else {
            None
        };
        let external_relative_motion = raw_input.is_some();
        // The XInput2 thread also delivers buttons and the wheel, but only while relative mouse
        // mode is on (see SdlInputCapture::external_mouse_buttons_active). If it failed to
        // start, SDL keeps every event.
        let external_mouse_buttons = raw_input.is_some();
        let mut input_capture = SdlInputCapture::new(
            capture_input,
            external_relative_motion,
            external_mouse_buttons,
            stream.shortcuts,
        );
        input_capture.enable_gamepads(&sdl);
        Ok(Self {
            presenter: None,
            native_surface,
            input_capture,
            raw_input,
            window,
            video,
            event_pump: Some(event_pump),
            audio,
            output,
            external_renderer,
            stream_size: (stream.width.max(1), stream.height.max(1)),
            surface_size: None,
            stream_fps: stream.fps.max(1),
            frame_pacer,
            visible: false,
            paused: false,
            _sdl: sdl,
        })
    }

    fn start(&mut self, surface: Option<&RenderSurface>) -> Result<(), String> {
        self.paused = false;
        self.frame_pacer.reset();
        self.output.clear();
        self.audio.resume();
        if let Some(surface) = surface {
            self.update_surface(surface)?;
        }
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.frame_pacer.reset();
        if paused {
            self.input_capture
                .set_input_paused(true, &self._sdl, &mut self.window);
            if let Some(raw_input) = self.raw_input.as_ref() {
                raw_input.set_enabled(false);
            }
            self.audio.pause();
            self.output.clear();
        } else {
            self.input_capture
                .set_input_paused(false, &self._sdl, &mut self.window);
            self.audio.resume();
        }
    }

    fn release_event_pump(&mut self) {
        self.event_pump = None;
    }

    fn stop(&mut self) {
        self.input_capture.release(&self._sdl, &mut self.window);
        if let Some(raw_input) = self.raw_input.as_ref() {
            raw_input.set_enabled(false);
        }
        self.output.clear();
        self.audio.pause();
        self.presenter = None;
        self.surface_size = None;
        if let Ok(surface) = self.native_surface.as_mut() {
            surface.hide();
        }
        if self.external_renderer {
            self.window.hide();
        }
        self.visible = false;
        self.paused = false;
        self.frame_pacer.reset();
    }

    fn update_surface(&mut self, surface: &RenderSurface) -> Result<(), String> {
        let Some(rect) = surface.rect.filter(|_| surface.visible) else {
            self.input_capture.release(&self._sdl, &mut self.window);
            if let Some(raw_input) = self.raw_input.as_ref() {
                raw_input.set_enabled(false);
            }
            if let Ok(native_surface) = self.native_surface.as_mut() {
                native_surface.hide();
            }
            if self.external_renderer {
                self.window.hide();
            }
            self.presenter = None;
            self.surface_size = None;
            self.visible = false;
            return Ok(());
        };
        if self.external_renderer {
            let bounds = surface.screen_rect.unwrap_or(rect);
            self.window.set_position(
                sdl2::video::WindowPos::Positioned(bounds.x),
                sdl2::video::WindowPos::Positioned(bounds.y),
            );
            self.window
                .set_size(bounds.width.max(2), bounds.height.max(2))
                .map_err(|error| format!("failed to resize external Vulkan surface: {error}"))?;
            self.window.show();
            if !self.visible {
                self.window.raise();
            }
        } else {
            let parent_handle = surface.window_handle.as_deref().ok_or_else(|| {
                "visible native surface is missing the shell window handle".to_owned()
            })?;
            self.native_surface
                .as_mut()
                .map_err(|error| error.clone())?
                .attach_and_show(
                    parent_handle,
                    rect,
                    surface.screen_rect,
                    surface.device_scale_factor,
                )?;
        }
        let display_refresh_hz = linux_display_refresh_hz(&self.video, &self.window);
        if self
            .frame_pacer
            .reconfigure(self.stream_fps, display_refresh_hz)
        {
            eprintln!(
                "Linux presentation pacing changed: stream={}fps display={} output={:.1}Hz mode={}",
                self.stream_fps,
                display_refresh_hz
                    .map_or_else(|| "unknown".to_owned(), |value| format!("{value}Hz")),
                self.frame_pacer.presentation_hz(),
                if self.frame_pacer.vrr_enabled() {
                    "cloud-gsync-vrr"
                } else if self.frame_pacer.fast_stream() {
                    "nonblocking-fast-stream"
                } else {
                    "adaptive-timestamp"
                },
            );
            self.output.clear_linux_video();
        }
        let size = if self.external_renderer {
            let (width, height) = self.window.vulkan_drawable_size();
            (width.max(2), height.max(2))
        } else {
            (rect.width.max(2), rect.height.max(2))
        };
        if self.presenter.is_some() && self.surface_size != Some(size) {
            if let Some(presenter) = self.presenter.as_mut() {
                presenter
                    .reconfigure(size.0, size.1)
                    .map_err(|error| error.to_string())?;
            }
        }
        self.surface_size = Some(size);
        self.visible = true;
        Ok(())
    }

    fn pump(&mut self) -> Result<bool, String> {
        if !self.external_renderer
            && let Ok(surface) = self.native_surface.as_mut()
        {
            surface.refresh_ordering()?;
        }
        let events = self
            .event_pump
            .as_mut()
            .map(|pump| pump.poll_iter().collect::<Vec<_>>())
            .unwrap_or_default();
        for event in events {
            if matches!(event, sdl2::event::Event::Quit { .. }) {
                self.input_capture.release(&self._sdl, &mut self.window);
                if let Ok(surface) = self.native_surface.as_mut() {
                    surface.hide();
                }
                if self.external_renderer {
                    self.window.hide();
                }
                self.presenter = None;
                self.visible = false;
            } else {
                self.input_capture.handle_event(
                    &self._sdl,
                    &mut self.window,
                    self.stream_size,
                    event,
                );
            }
        }
        if let Some(raw_input) = self.raw_input.as_ref() {
            raw_input.set_enabled(
                self.visible
                    && self.input_capture.focused
                    && self.input_capture.relative_mouse_enabled()
                    && self.input_capture.pressed_buttons.is_empty(),
            );
        }
        // NVST input must not sit behind Vulkan presentation. FIFO acquire can
        // legitimately report back-pressure, and queue_present may enter the
        // compositor, so publish every event while we are still ahead of WSI.
        // The runtime's normal post-pump drain remains as a fallback for input
        // generated by lifecycle operations outside this event batch.
        let captured_input = self.output.captured_input();
        for input in self.input_capture.take() {
            captured_input.push(input);
        }
        if self.paused || !self.visible {
            self.output.clear_linux_video();
            return Ok(false);
        }
        if self.external_renderer {
            let (width, height) = self.window.vulkan_drawable_size();
            let drawable_size = (width.max(2), height.max(2));
            if self.surface_size != Some(drawable_size) {
                if let Some(presenter) = self.presenter.as_mut() {
                    presenter
                        .reconfigure(drawable_size.0, drawable_size.1)
                        .map_err(|error| error.to_string())?;
                }
                self.surface_size = Some(drawable_size);
            }
        }
        let now = Instant::now();
        if !self.frame_pacer.is_due(now) {
            return Ok(false);
        }
        let decision = self.frame_pacer.decision(now);
        let frame = self
            .output
            .take_linux_video_for_presentation(decision.selection, decision.target_queue_depth);
        let Some(queued_frame) = frame else {
            return Ok(false);
        };
        self.frame_pacer
            .observe_frame(queued_frame.arrived_at, queued_frame.frame.timestamp_us);
        let frame = queued_frame.frame;
        self.stream_size = (frame.format.width.max(1), frame.format.height.max(1));
        if frame.vulkan.as_ref().is_some_and(|vulkan| {
            self.presenter
                .as_ref()
                .is_some_and(|presenter| !presenter.matches_vulkan_video_device(vulkan))
        }) {
            // Decoder recovery can replace the FFmpeg Vulkan device. Rebuild
            // the surface resources on the new device before touching it.
            self.presenter = None;
        }
        if self.presenter.is_none() {
            let size = self
                .surface_size
                .ok_or_else(|| "Linux Vulkan presenter has no visible surface extent".to_owned())?;
            self.presenter = Some(create_linux_presenter(
                &self.window,
                size.0,
                size.1,
                frame.vulkan.as_deref(),
            )?);
        }
        let presented = self
            .presenter
            .as_mut()
            .ok_or_else(|| {
                "Linux Vulkan presenter is not attached to a visible surface".to_owned()
            })?
            .present(&frame)
            .map_err(|error| error.to_string())?;
        if presented {
            self.frame_pacer.mark_presented(Instant::now());
        }
        Ok(presented)
    }

    fn take_captured_input(&mut self) -> Vec<CapturedInput> {
        self.input_capture.take()
    }

    fn update_cursor(&mut self, bytes: &[u8]) {
        if self.external_renderer {
            self.input_capture
                .apply_cursor(&self._sdl, &mut self.window, self.stream_size, bytes);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
impl Drop for LinuxHardwareOutput {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn create_linux_presenter(
    window: &sdl2::video::Window,
    width: u32,
    height: u32,
    vulkan_video: Option<&opennow_streamer_platform_linux::VulkanVideoFrame>,
) -> Result<opennow_streamer_platform_linux::VulkanPresenter, String> {
    use std::ffi::c_void;
    use std::num::NonZeroU64;
    use std::ptr::NonNull;

    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

    let display_handle = window
        .display_handle()
        .map_err(|error| format!("SDL display handle unavailable: {error}"))?;
    let window_handle = window
        .window_handle()
        .map_err(|error| format!("SDL window handle unavailable: {error}"))?;
    let surface = match (display_handle.as_raw(), window_handle.as_raw()) {
        (RawDisplayHandle::Xlib(display), RawWindowHandle::Xlib(window)) => {
            let screen = display.screen;
            let display = display
                .display
                .ok_or_else(|| "SDL X11 display pointer is null".to_owned())?;
            let window = NonZeroU64::new(window.window)
                .ok_or_else(|| "SDL returned an empty X11 window handle".to_owned())?;
            let display = NonNull::<c_void>::new(display.as_ptr().cast())
                .ok_or_else(|| "SDL X11 display pointer is null".to_owned())?;
            unsafe {
                opennow_streamer_platform_linux::NativeSurface::borrow_x11(display, window, screen)
            }
        }
        (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) => unsafe {
            opennow_streamer_platform_linux::NativeSurface::borrow_wayland(
                display.display,
                window.surface,
            )
        },
        _ => {
            return Err(
                "SDL returned mismatched or unsupported Linux handles for Vulkan presentation"
                    .to_owned(),
            );
        }
    };
    match vulkan_video {
        Some(frame) => opennow_streamer_platform_linux::VulkanPresenter::new_for_vulkan_video(
            &surface, width, height, frame,
        ),
        None => opennow_streamer_platform_linux::VulkanPresenter::new(&surface, width, height),
    }
    .map_err(|error| error.to_string())
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn configure_linux_sdl_video_driver() {
    let native_wayland = std::env::var("OPENNOW_LINUX_NATIVE_WAYLAND")
        .ok()
        .is_some_and(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        });
    let explicit_driver = std::env::var("SDL_VIDEODRIVER")
        .ok()
        .is_some_and(|value| !value.trim().is_empty());
    let xwayland_available = std::env::var("DISPLAY")
        .ok()
        .is_some_and(|value| !value.trim().is_empty());
    if !native_wayland && !explicit_driver && xwayland_available {
        // NVIDIA's native Linux client deliberately runs through X11/XWayland
        // and couples its xlib Vulkan surface to a dedicated XInput2 raw-input
        // worker. Match that path by default; native Wayland remains available
        // on systems without XWayland or through the explicit opt-in above.
        let _ = sdl2::hint::set("SDL_VIDEODRIVER", "x11");
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn linux_display_refresh_hz(
    video: &sdl2::VideoSubsystem,
    window: &sdl2::video::Window,
) -> Option<u32> {
    let display_index = window.display_index().ok()?;
    let refresh_rate = video.current_display_mode(display_index).ok()?.refresh_rate;
    u32::try_from(refresh_rate).ok().filter(|value| *value > 0)
}

struct StreamAudioCallback {
    output: Arc<OutputBuffers>,
}

impl AudioCallback for StreamAudioCallback {
    type Channel = f32;

    fn callback(&mut self, output: &mut [f32]) {
        self.output.fill_audio(output);
    }
}

pub(crate) struct SdlInputCapture {
    captured: Vec<CapturedInput>,
    pressed_keys: HashMap<sdl2::keyboard::Scancode, u16>,
    pressed_shortcuts: HashSet<sdl2::keyboard::Scancode>,
    pressed_buttons: HashSet<u8>,
    configured: bool,
    enabled: bool,
    focused: bool,
    relative_mouse: bool,
    external_relative_motion: bool,
    external_mouse_buttons: bool,
    cursor_state: RemoteCursorState,
    cursors: HashMap<(u8, u8), sdl2::mouse::Cursor>,
    game_controller: Option<sdl2::GameControllerSubsystem>,
    gamepads: HashMap<u32, (u8, sdl2::controller::GameController)>,
    gamepad_states: [GamepadState; 4],
    last_gamepad_keepalive: Instant,
    shortcuts: StreamShortcutBindings,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct GamepadState {
    connected: bool,
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    raw_left_stick_x: i16,
    raw_left_stick_y: i16,
    raw_right_stick_x: i16,
    raw_right_stick_y: i16,
    left_stick_x: i16,
    left_stick_y: i16,
    right_stick_x: i16,
    right_stick_y: i16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RemoteCursorState {
    Unknown,
    Hidden,
    Visible,
}

impl SdlInputCapture {
    pub(crate) fn new(
        enabled: bool,
        external_relative_motion: bool,
        external_mouse_buttons: bool,
        shortcuts: StreamShortcutBindings,
    ) -> Self {
        Self {
            captured: Vec::new(),
            pressed_keys: HashMap::new(),
            pressed_shortcuts: HashSet::new(),
            pressed_buttons: HashSet::new(),
            configured: enabled,
            enabled,
            focused: false,
            relative_mouse: false,
            external_relative_motion,
            external_mouse_buttons,
            // Do not infer hidden-cursor gameplay before the first server
            // update. GFN sends a distinct predefined cursor ID 0 when the
            // game actually wants locked relative input.
            cursor_state: RemoteCursorState::Unknown,
            cursors: HashMap::new(),
            game_controller: None,
            gamepads: HashMap::new(),
            gamepad_states: [GamepadState::default(); 4],
            last_gamepad_keepalive: Instant::now(),
            shortcuts,
        }
    }

    /// Whether the Linux XInput2 thread is capturing right now. It only runs in relative mouse
    /// mode, and not while SDL still owns a press: the click that switched to relative mode is
    /// forwarded by SDL, so the thread stays out until that button is released and each event
    /// has exactly one owner. See the `set_enabled` calls that use `pressed_buttons`.
    fn raw_thread_capturing(&self) -> bool {
        self.relative_mouse && self.pressed_buttons.is_empty()
    }

    /// Whether an external raw-input thread currently owns mouse buttons and the wheel, so SDL
    /// must not report them too. The Windows raw input controller always does. The Linux
    /// XInput2 thread only captures in relative mouse mode (see `raw_thread_capturing`), so SDL
    /// keeps ownership in absolute mode and whenever that thread did not start.
    fn external_mouse_buttons_active(&self) -> bool {
        self.external_mouse_buttons
            && (!cfg!(any(target_os = "linux", target_os = "freebsd"))
                || self.raw_thread_capturing())
    }

    /// Same ownership rule for relative motion.
    fn external_relative_motion_active(&self) -> bool {
        self.relative_mouse
            && self.external_relative_motion
            && (!cfg!(any(target_os = "linux", target_os = "freebsd"))
                || self.raw_thread_capturing())
    }

    pub(crate) fn enable_gamepads(&mut self, sdl: &sdl2::Sdl) {
        let Ok(subsystem) = sdl.game_controller() else {
            return;
        };
        let count = subsystem.num_joysticks().unwrap_or(0);
        self.game_controller = Some(subsystem);
        for index in 0..count {
            self.open_gamepad(index);
        }
    }

    fn open_gamepad(&mut self, joystick_index: u32) {
        let Some(subsystem) = self.game_controller.as_ref() else {
            return;
        };
        if !subsystem.is_game_controller(joystick_index) {
            return;
        }
        let Ok(controller) = subsystem.open(joystick_index) else {
            return;
        };
        let instance_id = controller.instance_id();
        if self.gamepads.contains_key(&instance_id) {
            return;
        }
        let Some(slot) =
            (0_u8..4).find(|slot| !self.gamepads.values().any(|(current, _)| current == slot))
        else {
            return;
        };
        self.gamepads.insert(instance_id, (slot, controller));
        self.gamepad_states[usize::from(slot)] = GamepadState {
            connected: true,
            ..GamepadState::default()
        };
        self.push_gamepad(slot);
    }

    fn close_gamepad(&mut self, instance_id: u32) {
        let Some((slot, _)) = self.gamepads.remove(&instance_id) else {
            return;
        };
        self.gamepad_states[usize::from(slot)] = GamepadState::default();
        self.push_gamepad(slot);
    }

    fn gamepad_bitmap(&self) -> u16 {
        self.gamepad_states
            .iter()
            .enumerate()
            .filter(|(_, state)| state.connected)
            .fold(0_u16, |bitmap, (slot, _)| {
                bitmap | (1 << slot) | (1 << (slot + 8))
            })
    }

    fn push_gamepad(&mut self, slot: u8) {
        let state = self.gamepad_states[usize::from(slot)];
        self.captured.push(CapturedInput::Gamepad {
            controller_id: slot,
            bitmap: self.gamepad_bitmap(),
            buttons: state.buttons,
            left_trigger: state.left_trigger,
            right_trigger: state.right_trigger,
            left_stick_x: state.left_stick_x,
            left_stick_y: state.left_stick_y,
            right_stick_x: state.right_stick_x,
            right_stick_y: state.right_stick_y,
        });
    }

    fn update_gamepad_button(
        &mut self,
        instance_id: u32,
        button: sdl2::controller::Button,
        pressed: bool,
    ) {
        let Some(slot) = self.gamepads.get(&instance_id).map(|(slot, _)| *slot) else {
            return;
        };
        if button == sdl2::controller::Button::Guide {
            if pressed {
                self.captured.push(CapturedInput::Guide);
            }
            return;
        }
        let Some(mask) = gamepad_button_mask(button) else {
            return;
        };
        let state = &mut self.gamepad_states[usize::from(slot)];
        if pressed {
            state.buttons |= mask;
        } else {
            state.buttons &= !mask;
        }
        self.push_gamepad(slot);
    }

    fn update_gamepad_axis(&mut self, instance_id: u32, axis: sdl2::controller::Axis, value: i16) {
        let Some(slot) = self.gamepads.get(&instance_id).map(|(slot, _)| *slot) else {
            return;
        };
        let state = &mut self.gamepad_states[usize::from(slot)];
        match axis {
            sdl2::controller::Axis::LeftX => state.raw_left_stick_x = value,
            sdl2::controller::Axis::LeftY => state.raw_left_stick_y = value,
            sdl2::controller::Axis::RightX => state.raw_right_stick_x = value,
            sdl2::controller::Axis::RightY => state.raw_right_stick_y = value,
            sdl2::controller::Axis::TriggerLeft => state.left_trigger = trigger_axis(value),
            sdl2::controller::Axis::TriggerRight => state.right_trigger = trigger_axis(value),
        }
        (state.left_stick_x, state.left_stick_y) =
            radial_deadzone(state.raw_left_stick_x, state.raw_left_stick_y);
        state.left_stick_y = state.left_stick_y.saturating_neg();
        (state.right_stick_x, state.right_stick_y) =
            radial_deadzone(state.raw_right_stick_x, state.raw_right_stick_y);
        state.right_stick_y = state.right_stick_y.saturating_neg();
        self.push_gamepad(slot);
    }

    pub(crate) fn set_input_paused(
        &mut self,
        paused: bool,
        sdl: &sdl2::Sdl,
        window: &mut sdl2::video::Window,
    ) {
        if paused {
            self.release(sdl, window);
            // Publish neutral states before capture is suspended so a remote
            // game cannot retain a held trigger, stick, or button while the
            // Qt shell owns input.
            for slot in 0_u8..4 {
                if self.gamepad_states[usize::from(slot)].connected {
                    self.gamepad_states[usize::from(slot)] = GamepadState {
                        connected: true,
                        ..GamepadState::default()
                    };
                    self.push_gamepad(slot);
                }
            }
            self.enabled = false;
        } else {
            self.enabled = self.configured;
            self.last_gamepad_keepalive = Instant::now();
            if self.enabled {
                let disconnected = self
                    .gamepads
                    .iter()
                    .filter_map(|(instance_id, (_, controller))| {
                        (!controller.attached()).then_some(*instance_id)
                    })
                    .collect::<Vec<_>>();
                for instance_id in disconnected {
                    self.close_gamepad(instance_id);
                }
                let count = self
                    .game_controller
                    .as_ref()
                    .and_then(|controller| controller.num_joysticks().ok())
                    .unwrap_or(0);
                for joystick_index in 0..count {
                    self.open_gamepad(joystick_index);
                }
            }
        }
    }

    pub(crate) fn handle_event(
        &mut self,
        sdl: &sdl2::Sdl,
        window: &mut sdl2::video::Window,
        stream_size: (u32, u32),
        event: sdl2::event::Event,
    ) {
        use sdl2::event::{Event, WindowEvent};

        if !self.enabled {
            return;
        }
        let window_size = window.size();
        match event {
            Event::ControllerDeviceAdded { which, .. } => self.open_gamepad(which),
            Event::ControllerDeviceRemoved { which, .. } => self.close_gamepad(which),
            Event::ControllerButtonDown { which, button, .. } => {
                self.update_gamepad_button(which, button, true)
            }
            Event::ControllerButtonUp { which, button, .. } => {
                self.update_gamepad_button(which, button, false)
            }
            Event::ControllerAxisMotion {
                which, axis, value, ..
            } => self.update_gamepad_axis(which, axis, value),
            Event::KeyDown {
                scancode: Some(scancode),
                keymod,
                repeat: false,
                ..
            } => {
                if is_native_guide_shortcut(scancode, keymod) {
                    // Match the GeForce NOW desktop client: Ctrl+G belongs to
                    // the local stream menu and must never reach the game.
                    // Tracking it as a pressed shortcut also consumes key-up
                    // even when Ctrl is released before G.
                    self.pressed_shortcuts.insert(scancode);
                    self.captured.push(CapturedInput::Guide);
                    return;
                }
                if let Some(virtual_key) = sdl_virtual_key(scancode)
                    && let Some(action) = self
                        .shortcuts
                        .action(virtual_key, sdl_modifiers(scancode, keymod))
                {
                    self.pressed_shortcuts.insert(scancode);
                    self.captured.push(CapturedInput::Shortcut(action));
                    return;
                }
                let Some(virtual_key) = sdl_virtual_key(scancode) else {
                    return;
                };
                if self.pressed_keys.insert(scancode, virtual_key).is_none() {
                    self.captured.push(CapturedInput::Key {
                        virtual_key,
                        modifiers: sdl_modifiers(scancode, keymod),
                        pressed: true,
                    });
                }
            }
            Event::KeyUp {
                scancode: Some(scancode),
                keymod,
                ..
            } => {
                if self.pressed_shortcuts.remove(&scancode) {
                    return;
                }
                if let Some(virtual_key) = self.pressed_keys.remove(&scancode) {
                    self.captured.push(CapturedInput::Key {
                        virtual_key,
                        modifiers: sdl_modifiers(scancode, keymod),
                        pressed: false,
                    });
                }
            }
            Event::MouseMotion { .. } if self.external_relative_motion_active() => {}
            Event::MouseMotion { xrel, yrel, .. } if self.relative_mouse => {
                push_mouse_motion(&mut self.captured, xrel, yrel);
            }
            Event::MouseMotion { x, y, .. } if self.cursor_state != RemoteCursorState::Hidden => {
                let absolute =
                    map_window_point_to_stream_viewport((x, y), stream_size, window_size);
                self.captured.push(CapturedInput::MouseAbsolute {
                    x: absolute.x,
                    y: absolute.y,
                    width: absolute.width,
                    height: absolute.height,
                });
            }
            Event::MouseButtonDown { mouse_btn, .. } => {
                // A button event proves this window owns foreground input even
                // if SDL delivered FocusGained later in the same pump batch.
                self.focused = true;
                // Decide ownership before this click can switch to relative mode: the activating
                // press is forwarded here (the raw thread is not capturing yet and drops it),
                // and the thread takes over only after the button is released.
                let raw_owns_buttons = self.external_mouse_buttons_active();
                if self.cursor_state == RemoteCursorState::Hidden {
                    self.enable_relative_mouse(sdl, window);
                }
                if !raw_owns_buttons
                    && let Some(button) = sdl_mouse_button(mouse_btn)
                    && self.pressed_buttons.insert(button)
                {
                    self.captured.push(CapturedInput::MouseButton {
                        button,
                        pressed: true,
                    });
                }
            }
            Event::MouseButtonUp { mouse_btn, .. } => {
                // A press SDL reported is always released by SDL, even if the external thread
                // took ownership while the button was held.
                if let Some(button) = sdl_mouse_button(mouse_btn)
                    && self.pressed_buttons.remove(&button)
                {
                    self.captured.push(CapturedInput::MouseButton {
                        button,
                        pressed: false,
                    });
                }
            }
            Event::MouseWheel {
                x, y, direction, ..
            } if !self.external_mouse_buttons_active() && (x != 0 || y != 0) => {
                let direction = if direction == sdl2::mouse::MouseWheelDirection::Flipped {
                    -1
                } else {
                    1
                };
                self.captured.push(CapturedInput::MouseWheel {
                    delta_x: clamp_i16(x.saturating_mul(120).saturating_mul(direction)),
                    delta_y: clamp_i16(y.saturating_mul(120).saturating_mul(direction)),
                });
            }
            Event::Window {
                win_event: WindowEvent::FocusGained,
                ..
            } => {
                self.focused = true;
                if self.cursor_state == RemoteCursorState::Hidden {
                    self.enable_relative_mouse(sdl, window);
                }
            }
            Event::Window {
                win_event: WindowEvent::FocusLost,
                ..
            } => {
                self.focused = false;
                self.release(sdl, window);
            }
            _ => {}
        }
    }

    fn enable_relative_mouse(&mut self, sdl: &sdl2::Sdl, window: &mut sdl2::video::Window) {
        if self.focused && !self.relative_mouse {
            window.set_mouse_grab(true);
            sdl.mouse().set_relative_mouse_mode(true);
            sdl.mouse().show_cursor(false);
            self.relative_mouse = true;
            eprintln!("External SDL mouse control mode: locked relative");
        }
    }

    fn disable_relative_mouse(&mut self, sdl: &sdl2::Sdl, window: &mut sdl2::video::Window) {
        if self.relative_mouse {
            sdl.mouse().set_relative_mouse_mode(false);
            window.set_mouse_grab(false);
            self.relative_mouse = false;
            eprintln!("External SDL mouse control mode: absolute cursor");
        }
    }

    pub(crate) fn toggle_pointer_lock(
        &mut self,
        sdl: &sdl2::Sdl,
        window: &mut sdl2::video::Window,
    ) {
        if self.relative_mouse {
            self.disable_relative_mouse(sdl, window);
            sdl.mouse().show_cursor(true);
        } else {
            self.enable_relative_mouse(sdl, window);
        }
    }

    pub(crate) fn apply_cursor(
        &mut self,
        sdl: &sdl2::Sdl,
        window: &mut sdl2::video::Window,
        stream_size: (u32, u32),
        bytes: &[u8],
    ) {
        let Some((&message_type, remainder)) = bytes.split_first() else {
            return;
        };
        if !matches!(message_type, 0 | 1) {
            return;
        }
        let Some(&cursor_id) = remainder.first() else {
            return;
        };
        let was_cursor_visible = self.cursor_state == RemoteCursorState::Visible;
        self.cursor_state = cursor_state_for_message(message_type, cursor_id);
        eprintln!(
            "GFN cursor applied: sourceType={message_type} cursorId={cursor_id} state={:?} bytes={}",
            self.cursor_state,
            bytes.len(),
        );
        if self.cursor_state == RemoteCursorState::Hidden {
            self.enable_relative_mouse(sdl, window);
            return;
        }
        self.disable_relative_mouse(sdl, window);
        if !native_cursor_overlay_enabled() {
            sdl.mouse().show_cursor(false);
            return;
        }
        let cursor_key = (message_type, cursor_id);
        if message_type == 1 {
            match custom_sdl_cursor(bytes) {
                Ok(cursor) => {
                    self.cursors.insert(cursor_key, cursor);
                }
                Err(error) => {
                    eprintln!("GFN custom cursor {cursor_id} could not be decoded: {error}");
                }
            }
        } else if let std::collections::hash_map::Entry::Vacant(entry) =
            self.cursors.entry(cursor_key)
        {
            let system_cursor = match cursor_id {
                2 => sdl2::mouse::SystemCursor::IBeam,
                3 => sdl2::mouse::SystemCursor::Wait,
                4 => sdl2::mouse::SystemCursor::Crosshair,
                5 => sdl2::mouse::SystemCursor::WaitArrow,
                6 => sdl2::mouse::SystemCursor::SizeNWSE,
                7 => sdl2::mouse::SystemCursor::SizeNESW,
                8 => sdl2::mouse::SystemCursor::SizeWE,
                9 => sdl2::mouse::SystemCursor::SizeNS,
                10 => sdl2::mouse::SystemCursor::SizeAll,
                12 => sdl2::mouse::SystemCursor::Hand,
                _ => sdl2::mouse::SystemCursor::Arrow,
            };
            if let Ok(cursor) = sdl2::mouse::Cursor::from_system(system_cursor) {
                entry.insert(cursor);
            }
        }
        if let Some(cursor) = self.cursors.get(&cursor_key) {
            cursor.set();
        } else if let Ok(cursor) =
            sdl2::mouse::Cursor::from_system(sdl2::mouse::SystemCursor::Arrow)
        {
            cursor.set();
            self.cursors.insert(cursor_key, cursor);
        }
        sdl.mouse().show_cursor(true);
        if !was_cursor_visible && let Some(position) = parse_cursor_position(bytes) {
            let viewport = aspect_fit(
                stream_size.0.max(1),
                stream_size.1.max(1),
                window.size().0.max(1),
                window.size().1.max(1),
            );
            let x = viewport.x() + normalized_cursor_coordinate(position.0, viewport.width());
            let y = viewport.y() + normalized_cursor_coordinate(position.1, viewport.height());
            sdl.mouse().warp_mouse_in_window(window, x, y);
        }
    }

    pub(crate) fn release(&mut self, sdl: &sdl2::Sdl, window: &mut sdl2::video::Window) {
        for (_, virtual_key) in self.pressed_keys.drain() {
            self.captured.push(CapturedInput::Key {
                virtual_key,
                modifiers: 0,
                pressed: false,
            });
        }
        self.pressed_shortcuts.clear();
        for button in self.pressed_buttons.drain() {
            self.captured.push(CapturedInput::MouseButton {
                button,
                pressed: false,
            });
        }
        self.disable_relative_mouse(sdl, window);
        window.set_mouse_grab(false);
        sdl.mouse().show_cursor(true);
    }

    pub(crate) fn take(&mut self) -> Vec<CapturedInput> {
        if self.enabled && self.last_gamepad_keepalive.elapsed().as_millis() >= 100 {
            for slot in 0_u8..4 {
                if self.gamepad_states[usize::from(slot)].connected {
                    self.push_gamepad(slot);
                }
            }
            self.last_gamepad_keepalive = Instant::now();
        }
        std::mem::take(&mut self.captured)
    }

    #[cfg(any(any(target_os = "linux", target_os = "freebsd"), target_os = "windows"))]
    pub(crate) const fn relative_mouse_enabled(&self) -> bool {
        self.relative_mouse
    }

    #[cfg(target_os = "windows")]
    pub(crate) const fn capture_enabled(&self) -> bool {
        self.enabled
    }
}

fn gamepad_button_mask(button: sdl2::controller::Button) -> Option<u16> {
    use sdl2::controller::Button;
    Some(match button {
        Button::A => 0x1000,
        Button::B => 0x2000,
        Button::X => 0x4000,
        Button::Y => 0x8000,
        Button::Back => 0x0020,
        Button::Start => 0x0010,
        Button::LeftStick => 0x0040,
        Button::RightStick => 0x0080,
        Button::LeftShoulder => 0x0100,
        Button::RightShoulder => 0x0200,
        Button::DPadUp => 0x0001,
        Button::DPadDown => 0x0002,
        Button::DPadLeft => 0x0004,
        Button::DPadRight => 0x0008,
        _ => return None,
    })
}

fn radial_deadzone(x: i16, y: i16) -> (i16, i16) {
    const DEADZONE: f32 = 0.15;
    let normalized_x = f32::from(x) / 32767.0;
    let normalized_y = f32::from(y) / 32767.0;
    let magnitude = normalized_x.hypot(normalized_y);
    if magnitude < DEADZONE {
        return (0, 0);
    }
    let scaled = ((magnitude - DEADZONE) / (1.0 - DEADZONE)).clamp(0.0, 1.0);
    let factor = scaled / magnitude;
    (
        (normalized_x * factor * 32767.0).round() as i16,
        (normalized_y * factor * 32767.0).round() as i16,
    )
}

fn trigger_axis(value: i16) -> u8 {
    let normalized = (f32::from(value) / 32767.0).clamp(0.0, 1.0);
    (normalized * 255.0).round() as u8
}

pub(crate) struct SoftwareOutput {
    // Texture and window-owned resources must be released before the SDL
    // renderer/window, and SDL itself must outlive every derived resource.
    texture: Option<Texture>,
    native_surface: Result<NativeSurface, String>,
    input_capture: SdlInputCapture,
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    raw_input: Option<LinuxXInputController>,
    canvas: WindowCanvas,
    texture_size: Option<(u32, u32)>,
    texture_format: Option<PixelFormatEnum>,
    event_pump: sdl2::EventPump,
    audio: AudioDevice<StreamAudioCallback>,
    output: Arc<OutputBuffers>,
    external_renderer: bool,
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    presented_linux_frame: bool,
    visible: bool,
    paused: bool,
    _sdl: sdl2::Sdl,
}

impl SoftwareOutput {
    fn initialize(
        output: Arc<OutputBuffers>,
        stream: MediaStreamConfig,
        audio_device: &AudioOutputDevice,
    ) -> Result<Self, String> {
        if crate::HARDWARE_ONLY {
            return Err(crate::HARDWARE_ONLY_ERROR.to_owned());
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        configure_linux_sdl_video_driver();
        let sdl = sdl2::init().map_err(|error| format!("SDL initialization failed: {error}"))?;
        let video = sdl
            .video()
            .map_err(|error| format!("SDL video initialization failed: {error}"))?;
        let audio_subsystem = sdl
            .audio()
            .map_err(|error| format!("SDL audio initialization failed: {error}"))?;
        let external_renderer = external_renderer_enabled();
        let mut window_builder = video.window("OpenNOW Stream", 1280, 720);
        window_builder
            .position_centered()
            .resizable()
            .hidden()
            .metal_view();
        if external_renderer && cfg!(any(target_os = "linux", target_os = "freebsd")) {
            window_builder.allow_highdpi();
        }
        if !external_renderer {
            window_builder.borderless();
        }
        let window = window_builder
            .build()
            .map_err(|error| format!("native video window creation failed: {error}"))?;
        let mut canvas = window
            .into_canvas()
            .build()
            .map_err(|error| format!("native video renderer creation failed: {error}"))?;
        canvas.set_draw_color(Color::BLACK);
        canvas.clear();
        canvas.present();

        let audio = open_audio_playback(&audio_subsystem, &output, audio_device)?;
        if audio.spec().freq != AUDIO_SAMPLE_RATE || audio.spec().channels != AUDIO_CHANNELS {
            return Err(format!(
                "native audio output returned unsupported format: {} Hz, {} channels",
                audio.spec().freq,
                audio.spec().channels
            ));
        }
        let event_pump = sdl
            .event_pump()
            .map_err(|error| format!("native window event pump creation failed: {error}"))?;
        let native_surface = if video.current_video_driver() == "dummy" {
            Err("dummy SDL video driver has no native presentation handle".to_owned())
        } else {
            NativeSurface::new(canvas.window())
        };
        let capture_input = cfg!(any(
            target_os = "windows",
            any(target_os = "linux", target_os = "freebsd")
        )) && external_renderer
            && native_input_capture_enabled();
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let raw_input = if capture_input && video.current_video_driver() == "x11" {
            match LinuxXInputController::start(output.captured_input()) {
                Ok(controller) => Some(controller),
                Err(error) => {
                    eprintln!(
                        "Dedicated Linux XInput2 unavailable; retaining SDL raw motion: {error}"
                    );
                    None
                }
            }
        } else {
            None
        };
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let external_relative_motion = raw_input.is_some();
        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        let external_relative_motion = false;
        let external_mouse_buttons = external_relative_motion;
        let mut input_capture = SdlInputCapture::new(
            capture_input,
            external_relative_motion,
            external_mouse_buttons,
            stream.shortcuts,
        );
        input_capture.enable_gamepads(&sdl);

        Ok(Self {
            texture: None,
            native_surface,
            input_capture,
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            raw_input,
            canvas,
            texture_size: None,
            texture_format: None,
            event_pump,
            audio,
            output,
            external_renderer,
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            presented_linux_frame: false,
            visible: false,
            paused: false,
            _sdl: sdl,
        })
    }

    fn start(&mut self, surface: Option<&RenderSurface>) -> Result<(), String> {
        self.paused = false;
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            self.presented_linux_frame = false;
        }
        self.output.clear();
        self.audio.resume();
        if let Some(surface) = surface {
            self.update_surface(surface)?;
        }
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.input_capture
                .set_input_paused(true, &self._sdl, self.canvas.window_mut());
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            if let Some(raw_input) = self.raw_input.as_ref() {
                raw_input.set_enabled(false);
            }
            self.audio.pause();
            self.output.clear();
        } else {
            self.input_capture
                .set_input_paused(false, &self._sdl, self.canvas.window_mut());
            self.audio.resume();
        }
    }

    fn stop(&mut self) {
        self.input_capture
            .release(&self._sdl, self.canvas.window_mut());
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(raw_input) = self.raw_input.as_ref() {
            raw_input.set_enabled(false);
        }
        self.flush_captured_input();
        self.audio.pause();
        self.output.clear();
        if let Ok(surface) = self.native_surface.as_mut() {
            surface.hide();
        }
        if self.external_renderer {
            self.canvas.window_mut().hide();
        }
        self.visible = false;
        self.paused = false;
        self.texture = None;
        self.texture_size = None;
        self.texture_format = None;
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            self.presented_linux_frame = false;
        }
    }

    fn update_surface(&mut self, surface: &RenderSurface) -> Result<(), String> {
        let Some(rect) = surface.rect.filter(|_| surface.visible) else {
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            if let Some(raw_input) = self.raw_input.as_ref() {
                raw_input.set_enabled(false);
            }
            if let Ok(native_surface) = self.native_surface.as_mut() {
                native_surface.hide();
            }
            if self.external_renderer {
                self.canvas.window_mut().hide();
            }
            self.visible = false;
            return Ok(());
        };
        if self.external_renderer {
            let bounds = surface.screen_rect.unwrap_or(rect);
            let window = self.canvas.window_mut();
            window.set_position(
                sdl2::video::WindowPos::Positioned(bounds.x),
                sdl2::video::WindowPos::Positioned(bounds.y),
            );
            window
                .set_size(bounds.width.max(2), bounds.height.max(2))
                .map_err(|error| format!("failed to resize external SDL video surface: {error}"))?;
            window.show();
            window.raise();
            self.visible = true;
            return Ok(());
        }
        let parent_handle = surface.window_handle.as_deref().ok_or_else(|| {
            "visible native surface is missing the shell window handle".to_owned()
        })?;
        self.native_surface
            .as_mut()
            .map_err(|error| error.clone())?
            .attach_and_show(
                parent_handle,
                rect,
                surface.screen_rect,
                surface.device_scale_factor,
            )?;
        self.visible = true;
        Ok(())
    }

    fn pump(&mut self) -> Result<bool, String> {
        if !self.external_renderer
            && let Ok(surface) = self.native_surface.as_mut()
        {
            surface.refresh_ordering()?;
        }
        let events = self.event_pump.poll_iter().collect::<Vec<_>>();
        for event in events {
            if matches!(event, sdl2::event::Event::Quit { .. }) {
                self.input_capture
                    .release(&self._sdl, self.canvas.window_mut());
                if let Ok(surface) = self.native_surface.as_mut() {
                    surface.hide();
                }
                if self.external_renderer {
                    self.canvas.window_mut().hide();
                }
                self.visible = false;
                continue;
            }
            let window_size = self.canvas.window().size();
            let stream_size = self.texture_size.unwrap_or(window_size);
            self.input_capture.handle_event(
                &self._sdl,
                self.canvas.window_mut(),
                stream_size,
                event,
            );
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(raw_input) = self.raw_input.as_ref() {
            raw_input.set_enabled(
                self.visible
                    && self.input_capture.focused
                    && self.input_capture.relative_mouse_enabled()
                    && self.input_capture.pressed_buttons.is_empty(),
            );
        }
        if self.paused || !self.visible {
            self.output.take_video();
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            self.output.clear_linux_video();
            return Ok(false);
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(frame) = self.output.take_linux_video() {
            return self.present_linux_frame(frame.frame);
        }
        let Some(frame) = self.output.take_video() else {
            return Ok(false);
        };
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            self.presented_linux_frame = false;
        }
        if self.texture_size != Some((frame.width, frame.height))
            || self.texture_format != Some(PixelFormatEnum::RGB24)
        {
            self.texture = Some(
                self.canvas
                    .texture_creator()
                    .create_texture_streaming(PixelFormatEnum::RGB24, frame.width, frame.height)
                    .map_err(|error| format!("video texture creation failed: {error}"))?,
            );
            self.texture_size = Some((frame.width, frame.height));
            self.texture_format = Some(PixelFormatEnum::RGB24);
        }
        let texture = self.texture.as_mut().expect("texture was just created");
        texture
            .update(None, &frame.rgb, frame.width as usize * 3)
            .map_err(|error| format!("video texture upload failed: {error}"))?;
        let (output_width, output_height) = self.canvas.output_size()?;
        let target = aspect_fit(frame.width, frame.height, output_width, output_height);
        self.canvas.set_draw_color(Color::BLACK);
        self.canvas.clear();
        self.canvas.copy(texture, None, target)?;
        self.canvas.present();
        Ok(true)
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn present_linux_frame(&mut self, frame: LinuxDecodedVideoFrame) -> Result<bool, String> {
        use opennow_streamer_platform_linux::PixelFormat;

        if frame.format.pixel_format != PixelFormat::Nv12 || frame.planes.len() != 2 {
            return Err(format!(
                "SDL Linux presentation requires NV12 with two planes, received {:?}",
                frame.format.pixel_format
            ));
        }
        let width = frame.format.width;
        let height = frame.format.height;
        if self.texture_size != Some((width, height))
            || self.texture_format != Some(PixelFormatEnum::NV12)
        {
            self.texture = Some(
                self.canvas
                    .texture_creator()
                    .create_texture_streaming(PixelFormatEnum::NV12, width, height)
                    .map_err(|error| format!("NV12 texture creation failed: {error}"))?,
            );
            self.texture_size = Some((width, height));
            self.texture_format = Some(PixelFormatEnum::NV12);
        }
        let y_plane = &frame.planes[0];
        let uv_plane = &frame.planes[1];
        self.texture
            .as_mut()
            .expect("NV12 texture was just created")
            .with_lock(None, |destination, pitch| {
                for row in 0..height as usize {
                    let source_start = row * y_plane.stride;
                    let destination_start = row * pitch;
                    destination[destination_start..destination_start + width as usize]
                        .copy_from_slice(
                            &y_plane.data[source_start..source_start + width as usize],
                        );
                }
                let uv_base = pitch * height as usize;
                for row in 0..height as usize / 2 {
                    let source_start = row * uv_plane.stride;
                    let destination_start = uv_base + row * pitch;
                    destination[destination_start..destination_start + width as usize]
                        .copy_from_slice(
                            &uv_plane.data[source_start..source_start + width as usize],
                        );
                }
            })
            .map_err(|error| format!("NV12 texture upload failed: {error}"))?;
        let (output_width, output_height) = self.canvas.output_size()?;
        let target = aspect_fit(width, height, output_width, output_height);
        self.canvas.set_draw_color(Color::BLACK);
        self.canvas.clear();
        self.canvas.copy(
            self.texture.as_ref().expect("NV12 texture exists"),
            None,
            target,
        )?;
        self.canvas.present();
        self.presented_linux_frame = true;
        Ok(true)
    }

    fn backend_label(&self) -> &'static str {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if self.presented_linux_frame {
            return "Linux decoder/SDL NV12";
        }
        "OpenH264/SDL"
    }

    fn take_captured_input(&mut self) -> Vec<CapturedInput> {
        self.input_capture.take()
    }

    fn update_cursor(&mut self, bytes: &[u8]) {
        if self.external_renderer {
            let stream_size = self
                .texture_size
                .unwrap_or_else(|| self.canvas.window().size());
            self.input_capture.apply_cursor(
                &self._sdl,
                self.canvas.window_mut(),
                stream_size,
                bytes,
            );
        }
    }

    fn flush_captured_input(&mut self) {
        let captured_input = self.output.captured_input();
        for input in self.take_captured_input() {
            captured_input.push(input);
        }
    }
}

impl Drop for SoftwareOutput {
    fn drop(&mut self) {
        self.stop();
    }
}

fn sdl_virtual_key(scancode: sdl2::keyboard::Scancode) -> Option<u16> {
    use sdl2::keyboard::Scancode;

    Some(match scancode {
        Scancode::A => 0x41,
        Scancode::B => 0x42,
        Scancode::C => 0x43,
        Scancode::D => 0x44,
        Scancode::E => 0x45,
        Scancode::F => 0x46,
        Scancode::G => 0x47,
        Scancode::H => 0x48,
        Scancode::I => 0x49,
        Scancode::J => 0x4a,
        Scancode::K => 0x4b,
        Scancode::L => 0x4c,
        Scancode::M => 0x4d,
        Scancode::N => 0x4e,
        Scancode::O => 0x4f,
        Scancode::P => 0x50,
        Scancode::Q => 0x51,
        Scancode::R => 0x52,
        Scancode::S => 0x53,
        Scancode::T => 0x54,
        Scancode::U => 0x55,
        Scancode::V => 0x56,
        Scancode::W => 0x57,
        Scancode::X => 0x58,
        Scancode::Y => 0x59,
        Scancode::Z => 0x5a,
        Scancode::Num0 => 0x30,
        Scancode::Num1 => 0x31,
        Scancode::Num2 => 0x32,
        Scancode::Num3 => 0x33,
        Scancode::Num4 => 0x34,
        Scancode::Num5 => 0x35,
        Scancode::Num6 => 0x36,
        Scancode::Num7 => 0x37,
        Scancode::Num8 => 0x38,
        Scancode::Num9 => 0x39,
        Scancode::Return | Scancode::KpEnter => 0x0d,
        Scancode::Escape => 0x1b,
        Scancode::Backspace => 0x08,
        Scancode::Tab => 0x09,
        Scancode::Space => 0x20,
        Scancode::Minus => 0xbd,
        Scancode::Equals | Scancode::KpEquals => 0xbb,
        Scancode::LeftBracket => 0xdb,
        Scancode::RightBracket => 0xdd,
        Scancode::Backslash => 0xdc,
        Scancode::NonUsBackslash => 0xe2,
        Scancode::Semicolon => 0xba,
        Scancode::Apostrophe => 0xde,
        Scancode::Grave => 0xc0,
        Scancode::Comma => 0xbc,
        Scancode::Period => 0xbe,
        Scancode::Slash => 0xbf,
        Scancode::F1 => 0x70,
        Scancode::F2 => 0x71,
        Scancode::F3 => 0x72,
        Scancode::F4 => 0x73,
        Scancode::F5 => 0x74,
        Scancode::F6 => 0x75,
        Scancode::F7 => 0x76,
        Scancode::F8 => 0x77,
        Scancode::F9 => 0x78,
        Scancode::F10 => 0x79,
        Scancode::F11 => 0x7a,
        Scancode::F12 => 0x7b,
        Scancode::F13 => 0x7c,
        Scancode::F14 => 0x7d,
        Scancode::F15 => 0x7e,
        Scancode::F16 => 0x7f,
        Scancode::F17 => 0x80,
        Scancode::F18 => 0x81,
        Scancode::F19 => 0x82,
        Scancode::F20 => 0x83,
        Scancode::F21 => 0x84,
        Scancode::F22 => 0x85,
        Scancode::F23 => 0x86,
        Scancode::F24 => 0x87,
        Scancode::Right => 0x27,
        Scancode::Left => 0x25,
        Scancode::Down => 0x28,
        Scancode::Up => 0x26,
        Scancode::LCtrl => 0xa2,
        Scancode::LShift => 0xa0,
        Scancode::LAlt => 0xa4,
        Scancode::LGui => 0x5b,
        Scancode::RCtrl => 0xa3,
        Scancode::RShift => 0xa1,
        Scancode::RAlt => 0xa5,
        Scancode::RGui => 0x5c,
        Scancode::CapsLock => 0x14,
        Scancode::NumLockClear => 0x90,
        Scancode::Insert => 0x2d,
        Scancode::Delete => 0x2e,
        Scancode::Home => 0x24,
        Scancode::End => 0x23,
        Scancode::PageUp => 0x21,
        Scancode::PageDown => 0x22,
        Scancode::PrintScreen => 0x2a,
        Scancode::ScrollLock => 0x91,
        Scancode::Pause => 0x13,
        Scancode::Application => 0x5d,
        Scancode::Kp0 => 0x60,
        Scancode::Kp1 => 0x61,
        Scancode::Kp2 => 0x62,
        Scancode::Kp3 => 0x63,
        Scancode::Kp4 => 0x64,
        Scancode::Kp5 => 0x65,
        Scancode::Kp6 => 0x66,
        Scancode::Kp7 => 0x67,
        Scancode::Kp8 => 0x68,
        Scancode::Kp9 => 0x69,
        Scancode::KpPlus => 0x6b,
        Scancode::KpMinus => 0x6d,
        Scancode::KpMultiply => 0x6a,
        Scancode::KpDivide => 0x6f,
        Scancode::KpPeriod => 0x6e,
        _ => return None,
    })
}

fn sdl_modifiers(scancode: sdl2::keyboard::Scancode, modifiers: sdl2::keyboard::Mod) -> u16 {
    use sdl2::keyboard::{Mod, Scancode};

    let mut flags = 0;
    if !matches!(scancode, Scancode::LShift | Scancode::RShift)
        && modifiers.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD)
    {
        flags |= 0x01;
    }
    if !matches!(scancode, Scancode::LCtrl | Scancode::RCtrl)
        && modifiers.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD)
    {
        flags |= 0x02;
    }
    if !matches!(scancode, Scancode::LAlt | Scancode::RAlt)
        && modifiers.intersects(Mod::LALTMOD | Mod::RALTMOD)
    {
        flags |= 0x04;
    }
    if !matches!(scancode, Scancode::LGui | Scancode::RGui)
        && modifiers.intersects(Mod::LGUIMOD | Mod::RGUIMOD)
    {
        flags |= 0x08;
    }
    flags
}

fn sdl_mouse_button(button: sdl2::mouse::MouseButton) -> Option<u8> {
    use sdl2::mouse::MouseButton;

    match button {
        MouseButton::Left => Some(1),
        MouseButton::Middle => Some(2),
        MouseButton::Right => Some(3),
        MouseButton::X1 => Some(4),
        MouseButton::X2 => Some(5),
        MouseButton::Unknown => None,
    }
}

fn push_mouse_motion(input: &mut Vec<CapturedInput>, delta_x: i32, delta_y: i32) {
    if delta_x == 0 && delta_y == 0 {
        return;
    }
    input.push(CapturedInput::MouseMove {
        delta_x: clamp_i16(delta_x),
        delta_y: clamp_i16(delta_y),
    });
}

fn clamp_i16(value: i32) -> i16 {
    value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

fn clamp_i32_u16(value: i32) -> u16 {
    value.clamp(0, i32::from(u16::MAX)) as u16
}

fn clamp_u32_u16(value: u32) -> u16 {
    value.min(u32::from(u16::MAX)) as u16
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AbsoluteMouseViewport {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
}

struct CustomCursorPayload<'a> {
    hotspot_x: u8,
    hotspot_y: u8,
    image_base64: &'a [u8],
    scale: f32,
}

fn cursor_state_for_message(message_type: u8, cursor_id: u8) -> RemoteCursorState {
    if message_type == 0 && cursor_id == 0 {
        RemoteCursorState::Hidden
    } else {
        // Custom cursor ID 0 is still a visible bitmap. Only predefined ID 0
        // is the protocol's hidden/raw-input cursor.
        RemoteCursorState::Visible
    }
}

fn parse_custom_cursor_payload(bytes: &[u8]) -> Result<CustomCursorPayload<'_>, String> {
    if bytes.first() != Some(&1) || bytes.len() < 7 {
        return Err("not a complete custom cursor message".to_owned());
    }
    let mime_length = usize::from(bytes[4]);
    let mime_end = 5_usize
        .checked_add(mime_length)
        .ok_or_else(|| "custom cursor MIME length overflow".to_owned())?;
    let image_length_bytes = bytes
        .get(mime_end..mime_end + 2)
        .ok_or_else(|| "custom cursor is missing its image length".to_owned())?;
    let image_length = usize::from(u16::from_le_bytes([
        image_length_bytes[0],
        image_length_bytes[1],
    ]));
    let image_start = mime_end + 2;
    let image_end = image_start
        .checked_add(image_length)
        .ok_or_else(|| "custom cursor image length overflow".to_owned())?;
    let image_base64 = bytes
        .get(image_start..image_end)
        .ok_or_else(|| "custom cursor image is truncated".to_owned())?;
    let position_end = image_end.saturating_add(4);
    let scale = bytes
        .get(position_end..position_end + 2)
        .map(|raw| f32::from(u16::from_le_bytes([raw[0], raw[1]])) / 100.0)
        .filter(|scale| scale.is_finite() && *scale > 0.0)
        .unwrap_or(1.0);
    Ok(CustomCursorPayload {
        hotspot_x: bytes[2],
        hotspot_y: bytes[3],
        image_base64,
        scale,
    })
}

fn custom_sdl_cursor(bytes: &[u8]) -> Result<sdl2::mouse::Cursor, String> {
    const MAX_CURSOR_EXTENT: u32 = 256;
    let payload = parse_custom_cursor_payload(bytes)?;
    let encoded = std::str::from_utf8(payload.image_base64)
        .map_err(|error| format!("cursor image base64 is not UTF-8: {error}"))?;
    let compressed = BASE64
        .decode(encoded)
        .map_err(|error| format!("cursor image base64 is invalid: {error}"))?;
    let image = ImageReader::new(IoCursor::new(compressed))
        .with_guessed_format()
        .map_err(|error| format!("cursor image format is unknown: {error}"))?
        .decode()
        .map_err(|error| format!("cursor image decode failed: {error}"))?
        .to_rgba8();
    let (source_width, source_height) = image.dimensions();
    if source_width == 0
        || source_height == 0
        || source_width > MAX_CURSOR_EXTENT
        || source_height > MAX_CURSOR_EXTENT
    {
        return Err(format!(
            "cursor image dimensions are outside 1..={MAX_CURSOR_EXTENT}: {source_width}x{source_height}"
        ));
    }
    let width = ((source_width as f32 / payload.scale).round() as u32).clamp(1, MAX_CURSOR_EXTENT);
    let height =
        ((source_height as f32 / payload.scale).round() as u32).clamp(1, MAX_CURSOR_EXTENT);
    let rgba = if (width, height) == (source_width, source_height) {
        image
    } else {
        image::imageops::resize(&image, width, height, image::imageops::FilterType::Triangle)
    };
    let row_bytes = width as usize * 4;
    let mut surface = sdl2::surface::Surface::new(width, height, PixelFormatEnum::RGBA32)?;
    let pitch = surface.pitch() as usize;
    surface.with_lock_mut(|destination| {
        for (source, destination) in rgba
            .as_raw()
            .chunks_exact(row_bytes)
            .zip(destination.chunks_mut(pitch))
        {
            destination[..row_bytes].copy_from_slice(source);
        }
    });
    let hotspot_x = ((f32::from(payload.hotspot_x) / payload.scale).round() as i32)
        .clamp(0, width.saturating_sub(1) as i32);
    let hotspot_y = ((f32::from(payload.hotspot_y) / payload.scale).round() as i32)
        .clamp(0, height.saturating_sub(1) as i32);
    sdl2::mouse::Cursor::from_surface(surface, hotspot_x, hotspot_y)
}

fn map_window_point_to_stream_viewport(
    point: (i32, i32),
    stream_size: (u32, u32),
    window_size: (u32, u32),
) -> AbsoluteMouseViewport {
    let viewport = aspect_fit(
        stream_size.0.max(1),
        stream_size.1.max(1),
        window_size.0.max(1),
        window_size.1.max(1),
    );
    let width = viewport.width().max(1);
    let height = viewport.height().max(1);
    AbsoluteMouseViewport {
        x: clamp_i32_u16((point.0 - viewport.x()).clamp(0, width.saturating_sub(1) as i32)),
        y: clamp_i32_u16((point.1 - viewport.y()).clamp(0, height.saturating_sub(1) as i32)),
        width: clamp_u32_u16(width),
        height: clamp_u32_u16(height),
    }
}

fn parse_cursor_position(bytes: &[u8]) -> Option<(u16, u16)> {
    if bytes.len() < 7 || !matches!(bytes[0], 0 | 1) {
        return None;
    }
    let mime_length = usize::from(bytes[4]);
    let image_length_offset = 5_usize.checked_add(mime_length)?;
    let image_length_bytes = bytes.get(image_length_offset..image_length_offset + 2)?;
    let image_length = usize::from(u16::from_le_bytes([
        image_length_bytes[0],
        image_length_bytes[1],
    ]));
    let position_offset = image_length_offset
        .checked_add(2)?
        .checked_add(image_length)?;
    let position = bytes.get(position_offset..position_offset + 4)?;
    Some((
        u16::from_le_bytes([position[0], position[1]]),
        u16::from_le_bytes([position[2], position[3]]),
    ))
}

fn normalized_cursor_coordinate(value: u16, viewport_extent: u32) -> i32 {
    let extent = viewport_extent.max(1);
    let coordinate = (u64::from(value) * u64::from(extent) / u64::from(u16::MAX)) as u32;
    coordinate.min(extent.saturating_sub(1)) as i32
}

fn is_native_guide_shortcut(
    scancode: sdl2::keyboard::Scancode,
    keymod: sdl2::keyboard::Mod,
) -> bool {
    scancode == sdl2::keyboard::Scancode::G && sdl_modifiers(scancode, keymod) == 0x02
}

pub(crate) fn native_input_capture_enabled() -> bool {
    native_input_capture_enabled_value(std::env::var("OPENNOW_NATIVE_INPUT_OWNER").ok().as_deref())
}

fn native_input_capture_enabled_value(owner: Option<&str>) -> bool {
    owner.is_some_and(|owner| owner.trim().eq_ignore_ascii_case("native"))
}

pub(crate) enum ActiveOutput {
    Software(Box<SoftwareOutput>),
    #[cfg(target_os = "windows")]
    Windows(Box<WindowsOutput>),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    LinuxHardware(Box<LinuxHardwareOutput>),
    #[cfg(target_os = "macos")]
    Mac(Box<crate::macos_backend::MacOutput>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputControl {
    PointerLock,
}

impl ActiveOutput {
    #[cfg(target_os = "macos")]
    pub(crate) fn is_macos_hardware(&self) -> bool {
        matches!(self, Self::Mac(_))
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    pub(crate) fn is_linux_hardware(&self) -> bool {
        matches!(self, Self::LinuxHardware(_))
    }

    /// Gives back the SDL event pump of an output that is about to be replaced. SDL allows only
    /// one per process, so a replacement created while this output is alive could not get its own.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    pub(crate) fn release_event_pump(&mut self) {
        if let Self::LinuxHardware(output) = self {
            output.release_event_pump();
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn is_windows_hardware(&self) -> bool {
        matches!(self, Self::Windows(output) if output.is_hardware())
    }

    pub(crate) fn initialize(
        output: Arc<OutputBuffers>,
        use_hardware: bool,
        config: crate::media::MediaSessionConfig<'_>,
        #[cfg(target_os = "windows")] windows_bridge: Arc<WindowsBridge>,
        use_linux_hardware: bool,
    ) -> Result<Self, String> {
        let crate::media::MediaSessionConfig {
            stream,
            audio_device,
        } = config;
        #[cfg(target_os = "macos")]
        if use_hardware {
            return crate::macos_backend::MacOutput::initialize(
                stream,
                audio_device,
                Arc::clone(&output.audio_muted),
            )
            .map(Box::new)
            .map(Self::Mac);
        }
        #[cfg(target_os = "windows")]
        if use_hardware || stream.codec != crate::media::MediaVideoCodec::H264 {
            if audio_device.device_name().is_some() {
                return Err("Fixed audio output selection requires the embedded Windows stream view or SDL software output".to_owned());
            }
            let decoder_mode = if use_hardware {
                WindowsDecoderMode::Hardware
            } else {
                WindowsDecoderMode::Software
            };
            return WindowsOutput::initialize(windows_bridge, output, stream, decoder_mode)
                .map(Box::new)
                .map(Self::Windows);
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if use_linux_hardware {
            return LinuxHardwareOutput::initialize(output, stream, audio_device)
                .map(Box::new)
                .map(Self::LinuxHardware);
        }
        let _ = use_hardware;
        let _ = use_linux_hardware;
        SoftwareOutput::initialize(output, stream, audio_device)
            .map(Box::new)
            .map(Self::Software)
    }

    pub(crate) fn start(&mut self, surface: Option<&RenderSurface>) -> Result<(), String> {
        match self {
            Self::Software(output) => output.start(surface),
            #[cfg(target_os = "windows")]
            Self::Windows(output) => output.start(surface),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Self::LinuxHardware(output) => output.start(surface),
            #[cfg(target_os = "macos")]
            Self::Mac(output) => output.start(surface),
        }
    }

    pub(crate) fn set_paused(&mut self, paused: bool) -> Result<(), String> {
        match self {
            Self::Software(output) => {
                output.set_paused(paused);
                Ok(())
            }
            #[cfg(target_os = "windows")]
            Self::Windows(output) => output.set_paused(paused),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Self::LinuxHardware(output) => {
                output.set_paused(paused);
                Ok(())
            }
            #[cfg(target_os = "macos")]
            Self::Mac(output) => output.set_paused(paused),
        }
    }

    pub(crate) fn stop(&mut self) {
        match self {
            Self::Software(output) => output.stop(),
            #[cfg(target_os = "windows")]
            Self::Windows(output) => output.stop(),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Self::LinuxHardware(output) => output.stop(),
            #[cfg(target_os = "macos")]
            Self::Mac(output) => output.stop(),
        }
    }

    pub(crate) fn update_surface(&mut self, surface: &RenderSurface) -> Result<(), String> {
        match self {
            Self::Software(output) => output.update_surface(surface),
            #[cfg(target_os = "windows")]
            Self::Windows(output) => output.update_surface(surface),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Self::LinuxHardware(output) => output.update_surface(surface),
            #[cfg(target_os = "macos")]
            Self::Mac(output) => output.update_surface(surface),
        }
    }

    pub(crate) fn pump(&mut self) -> Result<OutputEvent, String> {
        match self {
            Self::Software(output) => {
                let presented = output.pump()?;
                Ok(if presented {
                    OutputEvent::Presented(output.backend_label())
                } else {
                    OutputEvent::None
                })
            }
            #[cfg(target_os = "windows")]
            Self::Windows(output) => output.pump(),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Self::LinuxHardware(output) => output.pump().map(|presented| {
                if presented {
                    OutputEvent::Presented("Linux decoder/Vulkan")
                } else {
                    OutputEvent::None
                }
            }),
            #[cfg(target_os = "macos")]
            Self::Mac(output) => output.pump().map(|_| OutputEvent::None),
        }
    }

    pub(crate) fn take_captured_input(&mut self) -> Vec<CapturedInput> {
        match self {
            Self::Software(output) => output.take_captured_input(),
            #[cfg(target_os = "windows")]
            Self::Windows(output) => output.take_captured_input(),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Self::LinuxHardware(output) => output.take_captured_input(),
            #[cfg(target_os = "macos")]
            Self::Mac(output) => output.take_captured_input(),
        }
    }

    pub(crate) fn update_cursor(&mut self, bytes: &[u8]) {
        match self {
            Self::Software(output) => output.update_cursor(bytes),
            #[cfg(target_os = "windows")]
            Self::Windows(output) => output.update_cursor(bytes),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Self::LinuxHardware(output) => output.update_cursor(bytes),
            #[cfg(target_os = "macos")]
            Self::Mac(output) => output.update_cursor(bytes),
        }
    }

    pub(crate) fn control(&mut self, control: OutputControl) -> Result<(), String> {
        match self {
            Self::Software(output) => match control {
                OutputControl::PointerLock => {
                    output
                        .input_capture
                        .toggle_pointer_lock(&output._sdl, output.canvas.window_mut());
                    Ok(())
                }
            },
            #[cfg(target_os = "windows")]
            Self::Windows(output) => {
                let Some(surface) = output.external_surface.as_mut() else {
                    return Err("Runtime controls require the external stream window".to_owned());
                };
                match control {
                    OutputControl::PointerLock => {
                        surface
                            .input_capture
                            .toggle_pointer_lock(&surface.sdl, &mut surface.window);
                        surface.sync_raw_input();
                        Ok(())
                    }
                }
            }
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            Self::LinuxHardware(output) => match control {
                OutputControl::PointerLock => {
                    output
                        .input_capture
                        .toggle_pointer_lock(&output._sdl, &mut output.window);
                    Ok(())
                }
            },
            #[cfg(target_os = "macos")]
            Self::Mac(output) => output.control(control),
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn configure_macos_h264(
        &mut self,
        parameter_sets: opennow_streamer_platform_macos::H264ParameterSets,
    ) -> Result<opennow_streamer_platform_macos::StreamSink, String> {
        match self {
            Self::Mac(output) => output.configure_h264(parameter_sets),
            Self::Software(_) => Err("VideoToolbox is not the selected media backend".to_owned()),
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn configure_macos_h265(
        &mut self,
        parameter_sets: opennow_streamer_platform_macos::H265ParameterSets,
    ) -> Result<opennow_streamer_platform_macos::StreamSink, String> {
        match self {
            Self::Mac(output) => output.configure_h265(parameter_sets),
            Self::Software(_) => Err("VideoToolbox is not the selected media backend".to_owned()),
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn configure_macos_av1(
        &mut self,
        format: opennow_streamer_platform_macos::Av1Format,
    ) -> Result<opennow_streamer_platform_macos::StreamSink, String> {
        match self {
            Self::Mac(output) => output.configure_av1(format),
            Self::Software(_) => Err("VideoToolbox is not the selected media backend".to_owned()),
        }
    }
}

pub(crate) enum OutputEvent {
    None,
    Presented(&'static str),
    #[cfg(target_os = "windows")]
    RequestKeyframe,
    #[cfg(target_os = "windows")]
    DeviceLost {
        subsystem: &'static str,
        recovered: bool,
        message: Option<String>,
    },
    #[cfg(target_os = "windows")]
    QueueDropped(&'static str),
    #[cfg(target_os = "windows")]
    Fatal(String),
}

#[cfg(target_os = "windows")]
struct WindowsExternalSdlSurface {
    sdl: sdl2::Sdl,
    window: sdl2::video::Window,
    event_pump: sdl2::EventPump,
    native_surface: NativeSurface,
    input_capture: SdlInputCapture,
    raw_input: Option<WindowsRawInputController>,
    stream_size: (u32, u32),
    visible: bool,
    session_paused: bool,
    input_suspended: bool,
}

#[cfg(target_os = "windows")]
impl WindowsExternalSdlSurface {
    fn initialize(
        stream: MediaStreamConfig,
        captured_input: Arc<CapturedInputQueue>,
    ) -> Result<Self, String> {
        // Force the Windows RawInput path. Warp-relative motion is quantized by
        // cursor recentering and Windows pointer scaling, which is particularly
        // noticeable in 120 FPS first-person games.
        sdl2::hint::set("SDL_WINDOWS_DPI_AWARENESS", "permonitorv2");
        sdl2::hint::set("SDL_WINDOWS_DPI_SCALING", "1");
        sdl2::hint::set("SDL_MOUSE_RELATIVE_MODE_WARP", "0");
        sdl2::hint::set("SDL_MOUSE_RELATIVE_SCALING", "0");
        let sdl = sdl2::init().map_err(|error| format!("SDL initialization failed: {error}"))?;
        let video = sdl
            .video()
            .map_err(|error| format!("SDL video initialization failed: {error}"))?;
        let mut window_builder = video.window("OpenNOW Stream", 1280, 720);
        window_builder
            .position_centered()
            .resizable()
            .borderless()
            .hidden();
        let mut window = window_builder
            .build()
            .map_err(|error| format!("external SDL video window creation failed: {error}"))?;
        let native_surface = NativeSurface::new(&window)?;
        let event_pump = sdl
            .event_pump()
            .map_err(|error| format!("external SDL event pump creation failed: {error}"))?;
        let capture_input = native_input_capture_enabled();
        let raw_input = if capture_input {
            match WindowsRawInputController::start(native_surface.window_handle(), captured_input) {
                Ok(controller) => {
                    eprintln!("Dedicated Windows Raw Input mouse thread ready");
                    Some(controller)
                }
                Err(error) => {
                    eprintln!(
                        "Dedicated Windows Raw Input unavailable; retaining SDL motion: {error}"
                    );
                    None
                }
            }
        } else {
            None
        };
        eprintln!(
            "External SDL stream window ready (native keyboard/mouse capture: {capture_input})"
        );
        let external_relative_motion = raw_input.is_some();
        let mut input_capture = SdlInputCapture::new(
            capture_input,
            external_relative_motion,
            raw_input.is_some(),
            stream.shortcuts,
        );
        input_capture.enable_gamepads(&sdl);
        input_capture.set_input_paused(true, &sdl, &mut window);
        Ok(Self {
            sdl,
            window,
            event_pump,
            native_surface,
            input_capture,
            raw_input,
            stream_size: (stream.width, stream.height),
            visible: false,
            session_paused: false,
            input_suspended: true,
        })
    }

    fn target(&self) -> Result<SurfaceTarget, String> {
        let handle = WindowHandle::new(self.native_surface.window_handle())
            .ok_or_else(|| "external SDL window returned an empty HWND".to_owned())?;
        Ok(SurfaceTarget::Existing(ExistingWindow { hwnd: handle }))
    }

    fn update(&mut self, surface: &RenderSurface) -> Result<(), String> {
        let Some(rect) = surface.rect.filter(|_| surface.visible) else {
            self.visible = false;
            self.sync_input_ownership();
            self.native_surface.hide_checked()?;
            return Ok(());
        };
        let parent_handle = surface.window_handle.as_deref().ok_or_else(|| {
            "visible Windows stream surface is missing the Qt window handle".to_owned()
        })?;
        let foreground_owner = parse_windows_handle(parent_handle)?.get();
        self.native_surface.attach_and_show(
            parent_handle,
            rect,
            surface.screen_rect,
            surface.device_scale_factor,
        )?;
        if let Some(raw_input) = self.raw_input.as_ref() {
            raw_input.set_foreground_owner(foreground_owner);
        }
        self.visible = true;
        self.sync_input_ownership();
        Ok(())
    }

    fn pump(&mut self) {
        let stream_window_id = self.window.id();
        for event in self.event_pump.poll_iter().collect::<Vec<_>>() {
            if matches!(event, sdl2::event::Event::Quit { .. }) {
                if let Err(error) = self.release() {
                    eprintln!("{error}");
                }
                continue;
            }
            let focus_lost = matches!(
                event,
                sdl2::event::Event::Window {
                    window_id,
                    win_event: sdl2::event::WindowEvent::FocusLost,
                    ..
                } if window_id == stream_window_id
            );
            self.input_capture
                .handle_event(&self.sdl, &mut self.window, self.stream_size, event);
            if focus_lost {
                if let Some(raw_input) = self.raw_input.as_ref() {
                    raw_input.release_buttons();
                }
            }
        }
        self.sync_raw_input();
    }

    fn release(&mut self) -> Result<(), String> {
        self.visible = false;
        self.sync_input_ownership();
        self.native_surface.hide_checked()
    }

    fn set_paused(&mut self, paused: bool) {
        self.session_paused = paused;
        self.sync_input_ownership();
    }

    fn sync_input_ownership(&mut self) {
        let suspended = self.session_paused || !self.visible;
        if suspended == self.input_suspended {
            return;
        }
        self.input_capture
            .set_input_paused(suspended, &self.sdl, &mut self.window);
        self.input_suspended = suspended;
        self.sync_raw_input();
    }

    fn take_captured_input(&mut self) -> Vec<CapturedInput> {
        self.input_capture.take()
    }

    fn update_cursor(&mut self, bytes: &[u8]) {
        self.input_capture
            .apply_cursor(&self.sdl, &mut self.window, self.stream_size, bytes);
        // SDL changes its process-wide Raw Input registration when relative mode changes.
        // Reclaim it immediately so the first button after a server cursor transition cannot
        // fall into an ownership gap.
        self.sync_raw_input();
    }

    fn sync_raw_input(&self) {
        if let Some(raw_input) = self.raw_input.as_ref() {
            // Keep Raw Input registered for the whole visible session. It is the sole button
            // and wheel owner in both cursor modes; foreground validation still happens on the
            // Raw Input thread. Only motion switches between SDL absolute and raw relative.
            raw_input.set_capture(
                self.visible && self.input_capture.capture_enabled(),
                self.input_capture.relative_mouse_enabled(),
            );
        }
    }
}

#[cfg(target_os = "windows")]
pub(crate) struct WindowsOutput {
    backend: Arc<WindowsBackend>,
    graphics_api: WindowsGraphicsApi,
    decoder_mode: WindowsDecoderMode,
    bridge: Arc<WindowsBridge>,
    output: Arc<OutputBuffers>,
    external_surface: Option<WindowsExternalSdlSurface>,
    stopped: bool,
}

#[cfg(target_os = "windows")]
impl WindowsOutput {
    fn is_hardware(&self) -> bool {
        self.decoder_mode == WindowsDecoderMode::Hardware
    }

    fn initialize(
        bridge: Arc<WindowsBridge>,
        output: Arc<OutputBuffers>,
        stream: MediaStreamConfig,
        decoder_mode: WindowsDecoderMode,
    ) -> Result<Self, String> {
        bridge.reset();
        let external_renderer = external_renderer_enabled();
        let graphics_api = if decoder_mode == WindowsDecoderMode::Software {
            WindowsGraphicsApi::D3d11
        } else {
            selected_windows_graphics_api(stream.codec)
        };
        let external_surface = if external_renderer {
            Some(WindowsExternalSdlSurface::initialize(
                stream,
                output.captured_input(),
            )?)
        } else {
            None
        };
        let initial_surface = match external_surface.as_ref() {
            Some(surface) => surface.target()?,
            None => hidden_windows_surface(),
        };
        let backend = Arc::new(
            WindowsBackend::start_for_mode(
                graphics_api,
                decoder_mode,
                BackendConfig {
                    video: VideoFormat {
                        codec: match stream.codec {
                            crate::media::MediaVideoCodec::H264 => VideoCodec::H264,
                            crate::media::MediaVideoCodec::H265 => VideoCodec::H265,
                            crate::media::MediaVideoCodec::Av1 => VideoCodec::Av1,
                        },
                        width: stream.width,
                        height: stream.height,
                        frame_rate_numerator: std::num::NonZeroU32::new(stream.fps.max(1))
                            .expect("fps is clamped non-zero"),
                        frame_rate_denominator: std::num::NonZeroU32::new(1)
                            .expect("one is non-zero"),
                        average_bitrate: stream.bitrate_bps.max(1),
                        pixel_format: match (
                            stream.color_quality.bit_depth(),
                            stream.color_quality.is_444(),
                        ) {
                            (10, true) => VideoPixelFormat::Y410,
                            (10, false) => VideoPixelFormat::P010,
                            (_, true) => VideoPixelFormat::Ayuv,
                            _ => VideoPixelFormat::Nv12,
                        },
                        chroma_format: if stream.color_quality.is_444() {
                            VideoChromaFormat::Cs444
                        } else {
                            VideoChromaFormat::Cs420
                        },
                        // Official GFN SDR sessions report limited-range BT.709.
                        full_range: false,
                        chroma_siting: opennow_streamer_platform_windows::VideoChromaSiting::Left,
                        transfer_function:
                            opennow_streamer_platform_windows::VideoTransferFunction::Sdr,
                        color_primaries:
                            opennow_streamer_platform_windows::VideoColorPrimaries::Bt709,
                        color_matrix: opennow_streamer_platform_windows::VideoColorMatrix::Bt709,
                    },
                    audio: AudioFormat {
                        sample_rate: AUDIO_SAMPLE_RATE as u32,
                        channels: AUDIO_CHANNELS as u16,
                    },
                    surface: initial_surface,
                    video_queue_capacity:
                        opennow_streamer_platform_windows::ADAPTIVE_VIDEO_QUEUE_CAPACITY,
                    // 10 x 20 ms PCM packets matches the adaptive renderer's
                    // maximum jitter-buffer target without becoming unbounded.
                    audio_queue_capacity: 10,
                },
                Arc::clone(&output.audio_muted),
            )
            .map_err(|error| error.to_string())?,
        );
        bridge.replace_backend(Some(Arc::clone(&backend)));
        Ok(Self {
            backend,
            graphics_api,
            decoder_mode,
            bridge,
            output,
            external_surface,
            stopped: false,
        })
    }

    fn start(&mut self, surface: Option<&RenderSurface>) -> Result<(), String> {
        if let Some(surface) = surface {
            self.update_surface(surface)?;
        }
        Ok(())
    }

    fn set_paused(&mut self, paused: bool) -> Result<(), String> {
        if let Some(surface) = self.external_surface.as_mut() {
            surface.set_paused(paused);
        }
        self.backend
            .set_paused(paused)
            .map_err(|error| error.to_string())
    }

    fn update_surface(&mut self, surface: &RenderSurface) -> Result<(), String> {
        if let Some(external_surface) = self.external_surface.as_mut() {
            external_surface.update(surface)?;
            return self
                .backend
                .set_surface(external_surface.target()?)
                .map_err(|error| error.to_string());
        }
        self.backend
            .set_surface(windows_surface(surface)?)
            .map_err(|error| error.to_string())
    }

    fn pump(&mut self) -> Result<OutputEvent, String> {
        if let Some(surface) = self.external_surface.as_mut() {
            surface.pump();
        }
        let Some(event) = self.backend.try_event() else {
            return Ok(OutputEvent::None);
        };
        Ok(match event {
            BackendEvent::FirstFramePresented => {
                OutputEvent::Presented(match (self.graphics_api, self.decoder_mode) {
                    (WindowsGraphicsApi::D3d12, WindowsDecoderMode::Hardware) => {
                        "Media Foundation hardware/D3D11-on-12/D3D12/WASAPI"
                    }
                    (WindowsGraphicsApi::D3d11, WindowsDecoderMode::Hardware) => {
                        "Media Foundation hardware/D3D11/WASAPI"
                    }
                    (_, WindowsDecoderMode::Software) => "Media Foundation software/D3D11/WASAPI",
                })
            }
            BackendEvent::KeyFrameRequired => {
                self.bridge.require_keyframe();
                OutputEvent::RequestKeyframe
            }
            BackendEvent::DeviceLost { subsystem, message } => OutputEvent::DeviceLost {
                subsystem: subsystem_label(subsystem),
                recovered: false,
                message: Some(message),
            },
            BackendEvent::DeviceRecovered(subsystem) => OutputEvent::DeviceLost {
                subsystem: subsystem_label(subsystem),
                recovered: true,
                message: None,
            },
            BackendEvent::Fatal(error) => OutputEvent::Fatal(error.to_string()),
            BackendEvent::QueueOverflow(subsystem) => {
                if subsystem == Subsystem::VideoDecode {
                    self.bridge.require_keyframe();
                }
                OutputEvent::QueueDropped(subsystem_label(subsystem))
            }
            BackendEvent::StateChanged(_) | BackendEvent::VideoFormatChanged(_) => {
                OutputEvent::None
            }
        })
    }

    fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.bridge.replace_backend(None);
        if let Some(surface) = self.external_surface.as_mut() {
            if let Err(error) = surface.release() {
                eprintln!("{error}");
            }
            let captured_input = self.output.captured_input();
            for input in surface.take_captured_input() {
                captured_input.push(input);
            }
        }
        self.backend.stop();
        self.stopped = true;
    }

    fn take_captured_input(&mut self) -> Vec<CapturedInput> {
        self.external_surface
            .as_mut()
            .map(WindowsExternalSdlSurface::take_captured_input)
            .unwrap_or_default()
    }

    fn update_cursor(&mut self, bytes: &[u8]) {
        if let Some(surface) = self.external_surface.as_mut() {
            surface.update_cursor(bytes);
        }
    }
}

#[cfg(target_os = "windows")]
fn selected_windows_graphics_api(codec: crate::media::MediaVideoCodec) -> WindowsGraphicsApi {
    let d3d12_allowed = crate::runtime::backend_preference_allows("d3d12");
    let d3d11_allowed = crate::runtime::backend_preference_allows("d3d11");
    select_windows_graphics_api(
        codec,
        d3d12_allowed,
        d3d11_allowed,
        WindowsBackend::probe_for(WindowsGraphicsApi::D3d12, None).bundled_backend_available(),
    )
}

#[cfg(target_os = "windows")]
fn select_windows_graphics_api(
    codec: crate::media::MediaVideoCodec,
    d3d12_allowed: bool,
    d3d11_allowed: bool,
    d3d12_available: bool,
) -> WindowsGraphicsApi {
    // Media Foundation exposes AV1 decode surfaces through D3D11. Under Auto,
    // keep those surfaces on D3D11 instead of synchronizing and flushing them
    // through D3D11-on-12 for every 120 Hz frame. An explicit D3D12 selection
    // remains authoritative for diagnostics and user preference.
    if d3d12_allowed
        && (!d3d11_allowed || (codec != crate::media::MediaVideoCodec::Av1 && d3d12_available))
    {
        WindowsGraphicsApi::D3d12
    } else {
        WindowsGraphicsApi::D3d11
    }
}

#[cfg(target_os = "windows")]
impl Drop for WindowsOutput {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "windows")]
fn hidden_windows_surface() -> SurfaceTarget {
    SurfaceTarget::Owned(OwnedWindow {
        parent: None,
        bounds: Bounds {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        },
        visible: false,
    })
}

#[cfg(target_os = "windows")]
fn windows_surface(surface: &RenderSurface) -> Result<SurfaceTarget, String> {
    let Some(rect) = surface.rect.filter(|_| surface.visible) else {
        return Ok(hidden_windows_surface());
    };
    let parent = surface
        .window_handle
        .as_deref()
        .ok_or_else(|| "visible native surface is missing the shell window handle".to_owned())?;
    let parent = parse_windows_handle(parent)?;
    Ok(SurfaceTarget::Owned(OwnedWindow {
        parent: Some(parent),
        bounds: Bounds {
            x: rect.x,
            y: rect.y,
            width: rect.width.max(2),
            height: rect.height.max(2),
        },
        visible: true,
    }))
}

pub(crate) fn external_renderer_enabled() -> bool {
    external_renderer_enabled_value(
        std::env::var("OPENNOW_NATIVE_EXTERNAL_RENDERER")
            .ok()
            .as_deref(),
    )
}

fn native_cursor_overlay_enabled() -> bool {
    std::env::var("OPENNOW_NATIVE_CURSOR_OVERLAY")
        .ok()
        .as_deref()
        .is_none_or(|value| {
            !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "0" | "false" | "no" | "off"
            )
        })
}

fn external_renderer_enabled_value(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

#[cfg(target_os = "windows")]
fn parse_windows_handle(value: &str) -> Result<WindowHandle, String> {
    let trimmed = value.trim();
    let raw = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        isize::from_str_radix(hex, 16)
    } else {
        trimmed.parse::<isize>()
    }
    .map_err(|error| format!("invalid shell HWND {value:?}: {error}"))?;
    WindowHandle::new(raw).ok_or_else(|| "shell HWND must be non-zero".to_owned())
}

#[cfg(target_os = "windows")]
fn subsystem_label(subsystem: Subsystem) -> &'static str {
    match subsystem {
        Subsystem::VideoDecode => "video-decode",
        Subsystem::VideoPresentation => "video-presentation",
        Subsystem::Audio => "audio",
    }
}

fn aspect_fit(source_width: u32, source_height: u32, width: u32, height: u32) -> Rect {
    let scale = (width as f64 / source_width as f64).min(height as f64 / source_height as f64);
    let target_width = (source_width as f64 * scale).round() as u32;
    let target_height = (source_height as f64 * scale).round() as u32;
    Rect::new(
        ((width - target_width) / 2) as i32,
        ((height - target_height) / 2) as i32,
        target_width,
        target_height,
    )
}

#[cfg(test)]
mod tests {
    #[cfg(all(
        any(target_os = "linux", target_os = "freebsd"),
        feature = "hardware-only"
    ))]
    #[test]
    fn hardware_only_rejects_sdl_fallback_before_initialization() {
        let result = super::SoftwareOutput::initialize(
            std::sync::Arc::new(super::OutputBuffers::new()),
            crate::MediaStreamConfig::default(),
            &opennow_streamer_protocol::AudioOutputDevice::default(),
        );
        assert!(result.err().unwrap().contains("hardware-only"));
    }

    use super::*;

    #[test]
    fn audio_selection_requires_one_exact_device_match() {
        let devices = vec![PlaybackDevice {
            id: "USB Speakers".to_owned(),
            name: "USB Speakers".to_owned(),
        }];
        assert_eq!(
            select_playback_device(&AudioOutputDevice::default(), &[]).unwrap(),
            None
        );
        let selected = AudioOutputDevice::new("USB Speakers".to_owned()).unwrap();
        assert_eq!(
            select_playback_device(&selected, &devices).unwrap(),
            Some("USB Speakers")
        );
        assert!(select_playback_device(&selected, &[]).is_err());
        assert!(
            select_playback_device(&selected, &[devices[0].clone(), devices[0].clone()]).is_err()
        );
        let wrong_case = AudioOutputDevice::new("usb speakers".to_owned()).unwrap();
        assert!(select_playback_device(&wrong_case, &devices).is_err());
    }

    #[test]
    fn audio_enumeration_excludes_all_ambiguous_names() {
        let device = |name: &str| PlaybackDevice {
            id: name.to_owned(),
            name: name.to_owned(),
        };
        assert_eq!(
            unique_playback_devices(vec![device("A"), device("B"), device("A")]),
            vec![device("B")],
        );
    }

    #[test]
    #[ignore = "requires SDL_AUDIODRIVER=dummy in an isolated test process"]
    fn selected_sdl_output_survives_enumeration_and_missing_device_open() {
        let sdl = sdl2::init().expect("SDL");
        let audio = sdl.audio().expect("SDL audio");
        let output = Arc::new(OutputBuffers::new());
        let default = open_audio_playback(&audio, &output, &AudioOutputDevice::default())
            .expect("default output");
        drop(default);
        let devices = audio_devices().expect("devices");
        let selected =
            AudioOutputDevice::new(devices.first().expect("dummy output").id.clone()).unwrap();
        let playback = open_audio_playback(&audio, &output, &selected).expect("fixed output");
        playback.resume();
        assert_eq!(audio_devices().expect("enumeration while playing"), devices);
        let missing = AudioOutputDevice::new("opennow-test-missing-output".to_owned()).unwrap();
        assert!(open_audio_playback(&audio, &output, &missing).is_err());
        assert_eq!(playback.status(), sdl2::audio::AudioStatus::Playing);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn automatic_av1_uses_direct_d3d11_but_explicit_d3d12_is_preserved() {
        use crate::media::MediaVideoCodec;

        assert_eq!(
            select_windows_graphics_api(MediaVideoCodec::Av1, true, true, true),
            WindowsGraphicsApi::D3d11
        );
        assert_eq!(
            select_windows_graphics_api(MediaVideoCodec::Av1, true, false, true),
            WindowsGraphicsApi::D3d12
        );
        assert_eq!(
            select_windows_graphics_api(MediaVideoCodec::H265, true, true, true),
            WindowsGraphicsApi::D3d12
        );
    }

    #[test]
    fn playback_mute_drains_queued_audio_and_resumes_without_replay() {
        let output = Arc::new(OutputBuffers::new());
        let mut callback = StreamAudioCallback {
            output: Arc::clone(&output),
        };
        let mut samples = [1.0; 4];
        output.push_audio(&[0.25, -0.25, 0.5, -0.5]);
        output.audio_muted.store(true, Ordering::Release);
        callback.callback(&mut samples);
        assert_eq!(samples, [0.0; 4]);
        assert!(!output.audio_samples_pending());
        output.clear();
        assert!(output.audio_muted.load(Ordering::Acquire));
        output.push_audio(&[0.75, -0.75]);
        callback.callback(&mut samples);
        assert_eq!(samples, [0.0; 4]);
        output.audio_muted.store(false, Ordering::Release);
        output.push_audio(&[0.125, -0.125]);
        callback.callback(&mut samples);
        assert_eq!(samples, [0.125, -0.125, 0.0, 0.0]);
    }

    #[test]
    fn audio_buffer_drops_oldest_samples() {
        let output = OutputBuffers {
            video: Mutex::new(None),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            linux_video: Mutex::new(VecDeque::with_capacity(LINUX_VIDEO_QUEUE_CAPACITY)),
            audio: Mutex::new(AudioPlayoutBuffer::new(4)),
            audio_push_barrier: Mutex::new(None),
            audio_muted: Arc::new(AtomicBool::new(false)),
            captured_input: Arc::new(CapturedInputQueue::default()),
            microphone: Mutex::new(None),
            microphone_clock: Mutex::new(Instant::now()),
        };
        assert_eq!(output.push_audio(&[1.0, 2.0]), 0);
        assert_eq!(output.push_audio(&[3.0, 4.0, 5.0, 6.0]), 2);
        let mut values = [0.0; 4];
        output.fill_audio(&mut values);
        assert_eq!(values, [3.0, 4.0, 5.0, 6.0]);
    }

    #[test]
    fn video_slot_keeps_only_the_latest_frame() {
        let output = OutputBuffers::new();
        assert!(!output.replace_video(DecodedVideoFrame {
            width: 1,
            height: 1,
            rgb: vec![1, 2, 3],
        }));
        assert!(output.replace_video(DecodedVideoFrame {
            width: 2,
            height: 1,
            rgb: vec![4; 6],
        }));
        assert_eq!(output.take_video().expect("frame").width, 2);
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[test]
    fn linux_video_queue_smooths_bursts_and_bounds_recovery_latency() {
        use opennow_streamer_platform_linux::StreamFormat;

        let frame = |timestamp_us| LinuxDecodedVideoFrame {
            format: StreamFormat::video_default(2, 2).expect("format"),
            planes: Vec::new(),
            dmabuf: None,
            vulkan: None,
            timestamp_us,
        };
        let output = OutputBuffers::new();
        for timestamp_us in 0..LINUX_VIDEO_QUEUE_CAPACITY as u64 {
            assert!(!output.queue_linux_video(frame(timestamp_us)));
        }
        assert!(output.queue_linux_video(frame(LINUX_VIDEO_QUEUE_CAPACITY as u64)));
        assert_eq!(
            output
                .take_linux_video()
                .expect("oldest frame")
                .frame
                .timestamp_us,
            1
        );
        assert_eq!(
            output
                .take_linux_video()
                .expect("next frame")
                .frame
                .timestamp_us,
            2
        );

        let recovery = OutputBuffers::new();
        for timestamp_us in 10..12 {
            assert!(!recovery.queue_linux_video(frame(timestamp_us)));
        }
        assert_eq!(
            recovery
                .take_linux_video_for_presentation(FrameSelectionPolicy::LatestReady, 0)
                .expect("latest recovery frame")
                .frame
                .timestamp_us,
            11,
        );
        assert!(recovery.take_linux_video().is_none());
    }

    #[test]
    fn aspect_fit_letterboxes_without_stretching() {
        assert_eq!(
            aspect_fit(1920, 1080, 1000, 1000),
            Rect::new(0, 218, 1000, 563)
        );
    }

    #[test]
    fn absolute_mouse_coordinates_exclude_letterbox_bars() {
        assert_eq!(
            map_window_point_to_stream_viewport((500, 500), (1920, 1080), (1000, 1000)),
            AbsoluteMouseViewport {
                x: 500,
                y: 282,
                width: 1000,
                height: 563,
            }
        );
        assert_eq!(
            map_window_point_to_stream_viewport((500, 0), (1920, 1080), (1000, 1000)),
            AbsoluteMouseViewport {
                x: 500,
                y: 0,
                width: 1000,
                height: 563,
            }
        );
    }

    #[test]
    fn cursor_channel_position_uses_normalized_stream_coordinates() {
        let message = [0, 12, 0, 0, 0, 0, 0, 0x00, 0x80, 0xff, 0xff];
        assert_eq!(parse_cursor_position(&message), Some((32768, 65535)));
        assert_eq!(normalized_cursor_coordinate(32768, 2560), 1280);
        assert_eq!(normalized_cursor_coordinate(65535, 1440), 1439);
    }

    #[test]
    fn sdl_keys_map_to_windows_virtual_keys_and_gfn_modifiers() {
        use sdl2::keyboard::{Mod, Scancode};

        assert_eq!(sdl_virtual_key(Scancode::W), Some(0x57));
        assert_eq!(sdl_virtual_key(Scancode::Escape), Some(0x1b));
        assert_eq!(sdl_virtual_key(Scancode::LCtrl), Some(0xa2));
        assert_eq!(
            sdl_modifiers(Scancode::W, Mod::LSHIFTMOD | Mod::LCTRLMOD),
            0x03
        );
        assert_eq!(sdl_modifiers(Scancode::LShift, Mod::LSHIFTMOD), 0);
    }

    #[test]
    fn ctrl_g_is_reserved_for_the_shell_stream_menu() {
        use sdl2::keyboard::{Mod, Scancode};

        assert!(is_native_guide_shortcut(Scancode::G, Mod::LCTRLMOD));
        assert!(is_native_guide_shortcut(Scancode::G, Mod::RCTRLMOD));
        assert!(!is_native_guide_shortcut(Scancode::G, Mod::NOMOD));
        assert!(!is_native_guide_shortcut(
            Scancode::G,
            Mod::LCTRLMOD | Mod::LSHIFTMOD
        ));
        assert!(!is_native_guide_shortcut(Scancode::F1, Mod::LCTRLMOD));
    }

    #[test]
    fn adjacent_sdl_mouse_motion_is_preserved_and_clamped() {
        let mut input = Vec::new();
        push_mouse_motion(&mut input, 10, -20);
        push_mouse_motion(&mut input, i32::MAX, -30);

        assert_eq!(
            input,
            vec![
                CapturedInput::MouseMove {
                    delta_x: 10,
                    delta_y: -20,
                },
                CapturedInput::MouseMove {
                    delta_x: i16::MAX,
                    delta_y: -30,
                },
            ]
        );
    }

    #[test]
    fn native_input_capture_requires_explicit_ownership() {
        assert!(!native_input_capture_enabled_value(None));
        assert!(!native_input_capture_enabled_value(Some("electron")));
        assert!(native_input_capture_enabled_value(Some(" native ")));
    }

    #[test]
    fn gamepad_sticks_use_the_official_radial_deadzone() {
        assert_eq!(radial_deadzone(2_000, 2_000), (0, 0));
        let diagonal = radial_deadzone(16_384, 16_384);
        assert_eq!(diagonal.0, diagonal.1);
        assert!(diagonal.0 > 10_000);
        assert_eq!(radial_deadzone(i16::MAX, 0), (i16::MAX, 0));
    }

    #[test]
    fn native_input_capture_waits_for_the_first_server_cursor_mode() {
        let capture = SdlInputCapture::new(true, false, false, StreamShortcutBindings::default());
        assert!(!capture.focused);
        assert!(!capture.relative_mouse);
        assert_eq!(capture.cursor_state, RemoteCursorState::Unknown);
    }

    #[test]
    fn external_mouse_buttons_follow_the_raw_input_owner() {
        let mut capture = SdlInputCapture::new(true, true, true, StreamShortcutBindings::default());
        // Windows raw input always owns buttons; the Linux XInput2 thread only in relative mode.
        capture.relative_mouse = false;
        assert_eq!(
            capture.external_mouse_buttons_active(),
            !cfg!(any(target_os = "linux", target_os = "freebsd"))
        );
        capture.relative_mouse = true;
        assert!(capture.external_mouse_buttons_active());
        assert!(capture.external_relative_motion_active());
        // While SDL owns a press (the click that switched to relative mode) the Linux thread
        // stays out, so SDL keeps the buttons, the wheel and the motion until it is released.
        capture.pressed_buttons.insert(1);
        assert_eq!(
            capture.external_mouse_buttons_active(),
            !cfg!(any(target_os = "linux", target_os = "freebsd"))
        );
        assert_eq!(
            capture.external_relative_motion_active(),
            !cfg!(any(target_os = "linux", target_os = "freebsd"))
        );
        // Without an external owner SDL keeps the buttons in every mode.
        let mut capture =
            SdlInputCapture::new(true, false, false, StreamShortcutBindings::default());
        capture.relative_mouse = true;
        assert!(!capture.external_mouse_buttons_active());
    }

    #[test]
    fn only_predefined_cursor_zero_enters_relative_mouse_mode() {
        assert_eq!(cursor_state_for_message(0, 0), RemoteCursorState::Hidden);
        assert_eq!(cursor_state_for_message(0, 1), RemoteCursorState::Visible);
        assert_eq!(cursor_state_for_message(1, 0), RemoteCursorState::Visible);
    }

    #[test]
    fn custom_cursor_parser_preserves_bitmap_hotspot_and_scale() {
        let mime = b"image/png";
        let image = b"AAAA";
        let mut bytes = vec![1, 0, 3, 4, mime.len() as u8];
        bytes.extend_from_slice(mime);
        bytes.extend_from_slice(&(image.len() as u16).to_le_bytes());
        bytes.extend_from_slice(image);
        bytes.extend_from_slice(&10_u16.to_le_bytes());
        bytes.extend_from_slice(&20_u16.to_le_bytes());
        bytes.extend_from_slice(&150_u16.to_le_bytes());

        let cursor = parse_custom_cursor_payload(&bytes).expect("custom cursor");
        assert_eq!(cursor.hotspot_x, 3);
        assert_eq!(cursor.hotspot_y, 4);
        assert_eq!(cursor.image_base64, image);
        assert_eq!(cursor.scale, 1.5);
    }

    #[test]
    fn external_renderer_environment_values_are_explicit() {
        assert!(external_renderer_enabled_value(Some("1")));
        assert!(external_renderer_enabled_value(Some(" TRUE ")));
        assert!(!external_renderer_enabled_value(Some("0")));
        assert!(!external_renderer_enabled_value(None));
    }
}
