use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use decode_progress::{
    DecodeProgressEvent, DecodeProgressPolicy, DecodeProgressStage, DecodeProgressWatchdog,
};
use opennow_streamer_hid::HidRuntime;
use opennow_streamer_platform::{
    CapturedInput, CapturedInputQueue, CapturedInputSample, DecodeStageTimings,
    DecodeTimingsReport, EncodedFrame, ManualRecordingError, ManualRecordingSummary, MediaCodec,
    MediaColorQuality, MediaControl, MediaFeedback, MediaRuntime, MediaRuntimeControl,
    MediaSession, MediaSink, MediaStreamConfig, MediaVideoCodec, MouseSettings, PushOutcome,
    StreamShortcutAction, StreamShortcutBindings, record_matroska, record_replay_matroska,
    supports_audio_decode, supports_audio_output, video_backends,
};
use opennow_streamer_protocol::{
    Capabilities, Command, PROTOCOL_VERSION, RecordingCutReason, ReplayBufferConfig,
    SessionContext, error, event, response,
};
use opennow_streamer_transport::{
    FrameStageTimings, NvstControllerRumble, NvstDropReason, NvstReceiveEvent, NvstReceiverState,
    NvstRecovery, NvstUdpReceiverControl, NvstUdpReceiverSession, ReservedNvstBundle,
    SharedNvstFeedback, TransportError, parse_nvst_video_handoff, reserve_nvst_mjolnir_udp_socket,
    spawn_nvst_mjolnir_receiver, spawn_nvst_udp_receiver_with_socket,
};
use serde_json::{Value, json};

#[cfg(test)]
static LOG_SINK_TEST_LOCK: Mutex<()> = Mutex::new(());

mod decode_progress;
mod microphone;
mod nvst_rtsp;
mod queue_drops;
#[cfg(test)]
mod recording_tests;
mod signaling_io;
mod startup;
mod telemetry;
mod webrtc;

use microphone::MicrophoneController;

use nvst_rtsp::{ActiveNvstRtspSession, prepare_owned_nvst};
use queue_drops::QueueDropReports;
use telemetry::{MouseInputTimings, TELEMETRY_INTERVAL, media_telemetry};

pub use opennow_streamer_transport::presentation_timing;
pub use opennow_streamer_transport::{EncodedMediaFrame, MediaConsumer};
use presentation_timing::PresentationTimingState;
pub use startup::{EngineCancellation, StartupToken};

#[derive(Clone)]
pub struct EventSender {
    inner: EventSenderInner,
    start_id: Option<Arc<str>>,
}

#[derive(Clone)]
enum EventSenderInner {
    Unbounded(Sender<Value>),
    Bounded(SyncSender<Value>),
}

impl EventSender {
    fn unbounded(sender: Sender<Value>) -> Self {
        Self {
            inner: EventSenderInner::Unbounded(sender),
            start_id: None,
        }
    }

    pub fn bounded(sender: SyncSender<Value>) -> Self {
        Self {
            inner: EventSenderInner::Bounded(sender),
            start_id: None,
        }
    }

    fn for_session(&self, start_id: &str) -> Self {
        Self {
            inner: self.inner.clone(),
            start_id: Some(Arc::from(start_id)),
        }
    }

    fn scope_lifecycle(&self, mut value: Value) -> Value {
        if !matches!(value["type"].as_str(), Some("status" | "error"))
            || value.get("startId").is_some()
        {
            return value;
        }
        if let Some(start_id) = &self.start_id {
            value["startId"] = Value::String(start_id.to_string());
        }
        value
    }

    fn send(&self, value: Value) -> Result<(), ()> {
        let value = self.scope_lifecycle(value);
        match &self.inner {
            EventSenderInner::Unbounded(sender) => sender.send(value).map_err(|_| ()),
            EventSenderInner::Bounded(sender) => match sender.try_send(value) {
                Ok(()) => Ok(()),
                Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => Err(()),
            },
        }
    }

    fn send_terminal(&self, value: Value) -> Result<(), ()> {
        let value = self.scope_lifecycle(value);
        match &self.inner {
            EventSenderInner::Unbounded(sender) => sender.send(value).map_err(|_| ()),
            EventSenderInner::Bounded(sender) => sender.send(value).map_err(|_| ()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Connected,
}

/// A repaired gap releases every frame held behind it at once: up to 52 ms of video plus the
/// repaired frame, 9 frames at 120 fps or 15 at 240, and more while gap waits run in series.
/// A frame that does not fit is dropped and costs a keyframe.
const ENCODED_MEDIA_QUEUE_CAPACITY: usize = 32;
const NVST_RECOVERY_ATTEMPT_LIMIT: usize = 1;
const NATIVE_INPUT_POLL_INTERVAL: Duration = Duration::from_micros(250);
const MAX_STREAM_FPS: u32 = 360;

trait NvstSessionResources {
    fn take_rumble(&self) -> ([Option<NvstControllerRumble>; 4], usize) {
        ([None; 4], 0)
    }
    fn ping_ms(&self) -> Option<f64> {
        None
    }
    fn network_metrics(&self) -> Option<(f64, f64)> {
        None
    }
    fn socket_receive_bytes(&self) -> Option<u64> {
        None
    }
    fn frame_stage_timings(&self) -> Option<FrameStageTimings> {
        None
    }
    fn decode_progress_policy(&self) -> DecodeProgressPolicy {
        DecodeProgressPolicy {
            stall: Duration::from_millis(nvst_rtsp::VIDEO_TIMEOUT_MS),
            keyframe_grace: Duration::from_millis(nvst_rtsp::VIDEO_TIMEOUT_MS),
            recovery_grace: Duration::from_millis(nvst_rtsp::VIDEO_TIMEOUT_MS),
        }
    }
    fn request_keyframe(&self);
    fn cut_recording(&self, reason: RecordingCutReason);
    fn acknowledge_video_frame(&self, frame_index: u32, bytes: u32);
    fn invalidate_presentation(&self) {}
    fn observe_video_admission(
        &self,
        _generation: u64,
        _frame: u32,
        _timestamp: u64,
        _clock_rate_hz: u32,
        _at: Instant,
    ) {
    }
    fn send_captured_input(&self, bytes: Vec<u8>) -> Result<(), TransportError>;
    fn send_captured_text(
        &self,
        text: opennow_streamer_protocol::text_input::UnicodeText,
        timestamp_us: u64,
    ) -> Result<(), TransportError>;
    fn apply_cursor(&self, start_id: String, bytes: Vec<u8>);
    fn recover(&self) -> Result<(), String>;
    fn stop(&self);
}

struct ActiveNvstResources {
    bundle: NvstUdpReceiverControl,
    mjolnir: Option<NvstUdpReceiverControl>,
    feedback: SharedNvstFeedback,
    media: Option<MediaControl>,
}

impl NvstSessionResources for ActiveNvstResources {
    fn take_rumble(&self) -> ([Option<NvstControllerRumble>; 4], usize) {
        self.feedback.haptics.take()
    }
    fn ping_ms(&self) -> Option<f64> {
        self.feedback.ping_ms(Instant::now())
    }
    fn network_metrics(&self) -> Option<(f64, f64)> {
        self.feedback.recent_network_metrics(Instant::now())
    }
    fn socket_receive_bytes(&self) -> Option<u64> {
        Some(self.feedback.socket_receive_bytes())
    }
    fn frame_stage_timings(&self) -> Option<FrameStageTimings> {
        let timings = self.feedback.frame_stage_timings();
        (!timings.is_empty()).then_some(timings)
    }
    fn request_keyframe(&self) {
        self.feedback.request_keyframe();
    }

    fn cut_recording(&self, reason: RecordingCutReason) {
        if let Some(media) = self.media.as_ref() {
            media.cut_recording(reason);
        }
    }

    fn acknowledge_video_frame(&self, frame_index: u32, bytes: u32) {
        self.feedback
            .publish_accepted_frame(frame_index, bytes, Instant::now());
    }

    fn invalidate_presentation(&self) {
        self.feedback.presentation().invalidate_scene();
    }

    fn observe_video_admission(
        &self,
        generation: u64,
        frame: u32,
        timestamp: u64,
        clock_rate_hz: u32,
        at: Instant,
    ) {
        self.feedback
            .presentation()
            .admit(generation, frame, timestamp, clock_rate_hz, at);
    }

    fn send_captured_input(&self, bytes: Vec<u8>) -> Result<(), TransportError> {
        self.bundle.queue_input(bytes, false)
    }

    fn send_captured_text(
        &self,
        text: opennow_streamer_protocol::text_input::UnicodeText,
        timestamp_us: u64,
    ) -> Result<(), TransportError> {
        self.bundle.queue_text(text, timestamp_us)
    }

    fn apply_cursor(&self, start_id: String, bytes: Vec<u8>) {
        if let Some(media) = self.media.as_ref() {
            media.update_cursor(start_id, bytes);
        }
    }

    fn recover(&self) -> Result<(), String> {
        self.feedback.presentation().invalidate_scene();
        self.bundle
            .recover()
            .map_err(|error| format!("bundle recovery failed: {error}"))?;
        if let Some(mjolnir) = self.mjolnir.as_ref() {
            mjolnir
                .recover()
                .map_err(|error| format!("Mjolnir recovery failed: {error}"))?;
        }
        Ok(())
    }

    fn stop(&self) {
        self.feedback.presentation().deactivate();
        let _ = self.bundle.stop();
        if let Some(mjolnir) = self.mjolnir.as_ref() {
            let _ = mjolnir.stop();
        }
        if let Some(media) = self.media.as_ref() {
            media.stop();
        }
    }
}

pub struct Engine {
    presentation: Arc<PresentationTimingState>,
    cancellation: EngineCancellation,
    lifecycle: Arc<Mutex<Lifecycle>>,
    webrtc_session: Option<webrtc::OwnedSession>,
    nvst_transport: Option<NvstUdpReceiverSession>,
    nvst_mjolnir_transport: Option<NvstUdpReceiverSession>,
    reserved_nvst_bundle: Option<ReservedNvstBundle>,
    nvst_hole_punch_socket: Option<UdpSocket>,
    nvst_rtsp: Option<ActiveNvstRtspSession>,
    events: EventSender,
    media_consumer: Option<MediaConsumer>,
    media_runtime: Option<MediaRuntime>,
    media_session: Option<MediaSession>,
    media_worker: Option<JoinHandle<()>>,
    media_feedback: Option<Receiver<MediaFeedback>>,
    feedback_worker: Option<JoinHandle<PendingMediaFeedback>>,
    recording_worker: Option<RecordingWorker>,
    recording_terminal: Option<Value>,
    clip_worker: Option<JoinHandle<()>>,
    clip_cancelled: Arc<AtomicBool>,
    replay_budget: Arc<AtomicUsize>,
    microphone: Option<MicrophoneController>,
    hid_runtime: Arc<HidRuntime>,
}

struct RecordingWorker {
    request_id: String,
    thread: JoinHandle<Result<ManualRecordingSummary, ManualRecordingError>>,
    completed: Arc<AtomicBool>,
}

fn recording_result(
    request_id: &str,
    result: &Result<ManualRecordingSummary, ManualRecordingError>,
) -> Value {
    match result {
        Ok(summary) => json!({
            "state":"saved", "requestId":request_id,
            "path":summary.media.path,
            "videoPackets":summary.media.video_packets,
            "audioPackets":summary.media.audio_packets,
            "completion":summary.completion,
        }),
        Err(failure) => json!({
            "state":"failed", "requestId":request_id,
            "message":failure.message, "completion":failure.completion,
        }),
    }
}

#[derive(Debug)]
struct Lifecycle {
    state: State,
    context: Option<SessionContext>,
    generation: u64,
}

impl Engine {
    pub fn new(events: Sender<Value>) -> Self {
        Self::with_event_sender(EventSender::unbounded(events))
    }

    pub fn with_event_sender(events: EventSender) -> Self {
        Self {
            presentation: Arc::new(PresentationTimingState::default()),
            cancellation: EngineCancellation::default(),
            lifecycle: Arc::new(Mutex::new(Lifecycle {
                state: State::Idle,
                context: None,
                generation: 0,
            })),
            nvst_transport: None,
            webrtc_session: None,
            nvst_mjolnir_transport: None,
            reserved_nvst_bundle: None,
            nvst_hole_punch_socket: None,
            nvst_rtsp: None,
            events,
            media_consumer: None,
            media_runtime: None,
            media_session: None,
            media_worker: None,
            media_feedback: None,
            feedback_worker: None,
            recording_worker: None,
            recording_terminal: None,
            clip_worker: None,
            clip_cancelled: Arc::new(AtomicBool::new(false)),
            replay_budget: Arc::new(AtomicUsize::new(0)),
            microphone: None,
            hid_runtime: Arc::new(HidRuntime::new()),
        }
    }

    pub fn embedded(events: EventSender) -> Self {
        Self::with_event_sender(events)
    }

    pub fn with_media_consumer(events: Sender<Value>, media_consumer: MediaConsumer) -> Self {
        Self::with_media_consumer_and_event_sender(EventSender::unbounded(events), media_consumer)
    }

    pub fn with_media_consumer_and_event_sender(
        events: EventSender,
        media_consumer: MediaConsumer,
    ) -> Self {
        Self {
            presentation: Arc::new(PresentationTimingState::default()),
            cancellation: EngineCancellation::default(),
            lifecycle: Arc::new(Mutex::new(Lifecycle {
                state: State::Idle,
                context: None,
                generation: 0,
            })),
            nvst_transport: None,
            webrtc_session: None,
            nvst_mjolnir_transport: None,
            reserved_nvst_bundle: None,
            nvst_hole_punch_socket: None,
            nvst_rtsp: None,
            events,
            media_consumer: Some(media_consumer),
            media_runtime: None,
            media_session: None,
            media_worker: None,
            media_feedback: None,
            feedback_worker: None,
            recording_worker: None,
            recording_terminal: None,
            clip_worker: None,
            clip_cancelled: Arc::new(AtomicBool::new(false)),
            replay_budget: Arc::new(AtomicUsize::new(0)),
            microphone: None,
            hid_runtime: Arc::new(HidRuntime::new()),
        }
    }

    pub fn with_media_runtime(events: Sender<Value>, media_runtime: MediaRuntime) -> Self {
        Self::with_media_runtime_and_event_sender(EventSender::unbounded(events), media_runtime)
    }

    pub fn with_media_runtime_and_event_sender(
        events: EventSender,
        media_runtime: MediaRuntime,
    ) -> Self {
        Self {
            presentation: Arc::new(PresentationTimingState::default()),
            cancellation: EngineCancellation::default(),
            lifecycle: Arc::new(Mutex::new(Lifecycle {
                state: State::Idle,
                context: None,
                generation: 0,
            })),
            nvst_transport: None,
            webrtc_session: None,
            nvst_mjolnir_transport: None,
            reserved_nvst_bundle: None,
            nvst_hole_punch_socket: None,
            nvst_rtsp: None,
            events,
            media_consumer: None,
            media_runtime: Some(media_runtime),
            media_session: None,
            media_worker: None,
            media_feedback: None,
            feedback_worker: None,
            recording_worker: None,
            recording_terminal: None,
            clip_worker: None,
            clip_cancelled: Arc::new(AtomicBool::new(false)),
            replay_budget: Arc::new(AtomicUsize::new(0)),
            microphone: None,
            hid_runtime: Arc::new(HidRuntime::new()),
        }
    }

    pub fn with_embedded_media_runtime(events: EventSender, media_runtime: MediaRuntime) -> Self {
        Self::with_media_runtime_and_event_sender(events, media_runtime)
    }

    pub fn with_embedded_media_runtime_and_hid(
        events: EventSender,
        media_runtime: MediaRuntime,
        hid_runtime: Arc<HidRuntime>,
    ) -> Self {
        let mut engine = Self::with_media_runtime_and_event_sender(events, media_runtime);
        engine.hid_runtime = hid_runtime;
        engine
    }

    pub fn with_presentation_timing(mut self, presentation: Arc<PresentationTimingState>) -> Self {
        self.presentation = presentation;
        self
    }

    pub fn handle(&mut self, command: Command) -> (Vec<Value>, bool) {
        let token = self.cancellation.token();
        self.handle_with_startup_token(command, token)
    }

    pub fn set_cancellation(&mut self, cancellation: EngineCancellation) {
        self.cancellation = cancellation;
    }

    pub fn handle_with_startup_token(
        &mut self,
        command: Command,
        token: StartupToken,
    ) -> (Vec<Value>, bool) {
        let summary = opennow_streamer_protocol::log::message_summary(&json!({
            "id": &command.id, "type": &command.kind
        }));
        opennow_streamer_protocol::log::log_line(
            "INFO",
            "engine-command",
            &format!("begin {summary}"),
        );
        let mut stage = opennow_streamer_protocol::log::Stage::begin("engine.command");
        let id = command.id.clone();
        let result = match command.kind.as_str() {
            "hello" => self.hello(&command),
            "audioDevices" => self.audio_devices(&command),
            "setAudioMuted" => self.set_audio_muted(command),
            "mouse-tuning" => Self::set_mouse_tuning(command),
            "nvst-bind" => self.nvst_bind(command),
            "nvst-unbind" => self.nvst_unbind(command),
            "nvst-send" => self.nvst_send(command),
            "start" => self.start(command, token),
            "input-paused" => self.set_paused(command),
            "surface" => self.update_surface(command),
            "stats-toggle" => Ok(vec![
                response(id, "ok"),
                event(
                    "shortcut-action",
                    json!({"action":"toggle-stats", "source":"command"}),
                ),
            ]),
            "fullscreen-toggle" => Ok(vec![
                response(id, "ok"),
                event(
                    "shortcut-action",
                    json!({"action":"toggle-fullscreen", "source":"command"}),
                ),
            ]),
            "anti-afk-pulse" => self.anti_afk_pulse(command),
            "recording-start" => self.start_recording(command),
            "recording-stop" => self.stop_recording(command),
            "clip-save" => self.save_clip(command),
            "replay-stop" => {
                self.stop_replay();
                Ok(vec![response(id, "replay-stopped")])
            }
            "microphone-set" | "microphone-toggle" => self.set_microphone(command),
            "bitrate" | "update-shortcuts" => Err(error(
                Some(&id),
                "unsupported-command",
                format!("Native streamer cannot apply the {} command", command.kind),
            )),
            "stop" => {
                if command.recovery
                    && let Some(session) = self.media_session.as_ref()
                {
                    session
                        .control()
                        .cut_recording(RecordingCutReason::Interrupted);
                }
                let recording = self.stop(command.reason.as_deref().unwrap_or("stopped"));
                Ok(vec![json!({"id":id, "type":"ok", "recording":recording})])
            }
            "shutdown" => {
                self.stop(command.reason.as_deref().unwrap_or("shutdown"));
                stage.complete();
                return (vec![response(id, "ok")], false);
            }
            other => Err(error(
                Some(&id),
                "unknown-command",
                format!("Unknown command: {other}"),
            )),
        };

        if result.is_ok() {
            stage.complete();
        }
        opennow_streamer_protocol::log::log_line(
            "INFO",
            "engine-command",
            &format!("end {summary} success={}", result.is_ok()),
        );
        match result {
            Ok(values) => (values, true),
            Err(value) => (vec![value], true),
        }
    }

    fn hello(&self, command: &Command) -> Result<Vec<Value>, Value> {
        if command.protocol_version != Some(PROTOCOL_VERSION) {
            return Err(error(
                Some(&command.id),
                "protocol-version-mismatch",
                format!("Native streamer requires protocol {PROTOCOL_VERSION}"),
            ));
        }
        let backends = self
            .media_runtime
            .as_ref()
            .map(MediaRuntime::video_backends)
            .unwrap_or_else(video_backends);
        let graphics_adapters = self
            .media_runtime
            .as_ref()
            .map(MediaRuntime::graphics_adapters)
            .unwrap_or_default();
        let media_ready = self.media_runtime.is_some();
        let video_ready = media_ready && backends.iter().any(|backend| backend.available);
        opennow_streamer_protocol::log::log_line(
            "INFO",
            "handshake",
            &format!(
                "protocol={PROTOCOL_VERSION} media_runtime={media_ready} video_available={video_ready} backend_count={} graphics_adapters={}",
                backends.len(),
                graphics_adapters.len()
            ),
        );
        let capabilities = Capabilities {
            protocol_version: PROTOCOL_VERSION,
            backend: "native",
            supports_input: media_ready,
            supports_video_decode: video_ready,
            supports_video_present: video_ready,
            supports_audio_decode: media_ready && supports_audio_decode(),
            supports_audio_output: media_ready && supports_audio_output(),
            supports_microphone: media_ready,
            supports_owned_nvst_negotiation: media_ready,
            video_backends: backends,
            graphics_adapters,
        };
        let ready = json!({
            "id": command.id,
            "type": "ready",
            "processId": std::process::id(),
            "capabilities": capabilities,
        });
        Ok(vec![ready])
    }

    fn nvst_bind(&mut self, command: Command) -> Result<Vec<Value>, Value> {
        if self.reserved_nvst_bundle.is_none() {
            let bundle = ReservedNvstBundle::reserve().map_err(|bind_error| {
                error(
                    Some(&command.id),
                    "nvst-bind-failed",
                    format!("failed to reserve NVST UDP socket: {bind_error}"),
                )
            })?;
            eprintln!(
                "NVST reserved video UDP socket on {} (Mjolnir on {})",
                bundle
                    .local_addr()
                    .map(|addr| addr.to_string())
                    .unwrap_or_else(|_| "unknown".to_owned()),
                bundle
                    .mjolnir_local_addr()
                    .map(|addr| addr.to_string())
                    .unwrap_or_else(|_| "unknown".to_owned()),
            );
            self.reserved_nvst_bundle = Some(bundle);
        }
        let bundle = self.reserved_nvst_bundle.as_mut().ok_or_else(|| {
            error(
                Some(&command.id),
                "nvst-bind-failed",
                "reserved NVST UDP socket has no local port",
            )
        })?;
        let local_addr = bundle.local_addr().map_err(|_| {
            error(
                Some(&command.id),
                "nvst-bind-failed",
                "reserved NVST UDP socket has no local port",
            )
        })?;
        let mjolnir_addr = bundle.mjolnir_local_addr().map_err(|_| {
            error(
                Some(&command.id),
                "nvst-bind-failed",
                "reserved NVST Mjolnir UDP socket has no local port",
            )
        })?;
        let port = local_addr.port();
        let local_address = bundle.advertised_local_address();
        let identity = bundle.identity();
        Ok(vec![json!({
            "id": command.id,
            "type": "nvst-bound",
            "port": port,
            "mjolnirPort": mjolnir_addr.port(),
            "localAddress": local_address,
            "iceUsernameFragment": identity.ice_username_fragment,
            "icePassword": identity.ice_password,
            "dtlsFingerprint": identity.dtls_fingerprint,
        })])
    }

    fn nvst_send(&mut self, command: Command) -> Result<Vec<Value>, Value> {
        let host = command.host.ok_or_else(|| {
            error(
                Some(&command.id),
                "nvst-send-failed",
                "nvst-send requires host",
            )
        })?;
        let port = command.port.ok_or_else(|| {
            error(
                Some(&command.id),
                "nvst-send-failed",
                "nvst-send requires port",
            )
        })?;
        let payload = BASE64
            .decode(command.payload_base64.unwrap_or_default())
            .map_err(|decode_error| {
                error(
                    Some(&command.id),
                    "nvst-send-failed",
                    format!("nvst-send payload is not valid base64: {decode_error}"),
                )
            })?;
        let send_result = if let Some(bundle) = self.reserved_nvst_bundle.as_ref() {
            bundle.send_to(&payload, host.as_str(), port)
        } else if let Some(socket) = self.nvst_hole_punch_socket.as_ref() {
            socket.send_to(&payload, (host.as_str(), port))
        } else {
            return Err(error(
                Some(&command.id),
                "nvst-send-failed",
                "NVST UDP socket has not been reserved",
            ));
        };
        send_result.map_err(|send_error| {
            error(
                Some(&command.id),
                "nvst-send-failed",
                format!("failed to send NVST UDP datagram: {send_error}"),
            )
        })?;
        Ok(vec![response(command.id, "ok")])
    }

    fn nvst_unbind(&mut self, command: Command) -> Result<Vec<Value>, Value> {
        let lifecycle = lock_lifecycle(&self.lifecycle);
        if lifecycle.state != State::Idle
            || self.nvst_transport.is_some()
            || self.nvst_mjolnir_transport.is_some()
        {
            return Err(error(
                Some(&command.id),
                "nvst-unbind-in-use",
                "Cannot release an NVST UDP reservation after session start",
            ));
        }
        drop(lifecycle);
        self.reserved_nvst_bundle = None;
        self.nvst_hole_punch_socket = None;
        Ok(vec![response(command.id, "ok")])
    }

    fn audio_devices(&self, command: &Command) -> Result<Vec<Value>, Value> {
        let runtime = self.media_runtime.as_ref().ok_or_else(|| {
            error(
                Some(&command.id),
                "audio-devices-unavailable",
                "Native media runtime is unavailable",
            )
        })?;
        let devices = runtime
            .audio_devices()
            .map_err(|message| error(Some(&command.id), "audio-devices-unavailable", message))?;
        let response = json!({"type": "audioDevices", "id": command.id, "devices": devices});
        if serde_json::to_vec(&response)
            .map_err(|error_value| {
                error(
                    Some(&command.id),
                    "audio-devices-unavailable",
                    error_value.to_string(),
                )
            })?
            .len()
            > 512 * 1024
        {
            return Err(error(
                Some(&command.id),
                "audio-devices-unavailable",
                "Audio device list exceeds the response size limit",
            ));
        }
        Ok(vec![response])
    }

    fn start(&mut self, command: Command, token: StartupToken) -> Result<Vec<Value>, Value> {
        if token.is_cancelled() {
            return Err(error(
                Some(&command.id),
                "nvst-start-aborted",
                "Session startup was cancelled before dispatch",
            ));
        }
        let mut context = parse_context(command.context, &command.id)?;
        validate_context(&context, &command.id)?;
        let audio_device =
            opennow_streamer_protocol::AudioOutputDevice::from_settings(&context.settings)
                .map_err(|message| error(Some(&command.id), "invalid-context", message))?;
        opennow_streamer_protocol::log::log_line(
            "INFO",
            "session",
            "context validated; checking media backend",
        );
        if let Some(runtime) = &self.media_runtime {
            runtime
                .validate_backend(
                    context
                        .settings
                        .get("nativeVideoBackend")
                        .and_then(Value::as_str)
                        .unwrap_or("auto"),
                )
                .map_err(|message| {
                    error(Some(&command.id), "media-backend-unavailable", message)
                })?;
        }
        {
            let lifecycle = lock_lifecycle(&self.lifecycle);
            if lifecycle.state != State::Idle {
                return Err(invalid_state(&command.id, "start", lifecycle.state, "Idle"));
            }
        }
        if let Some(session) = self.webrtc_session.take() {
            session.stop();
        }
        self.events = self.events.for_session(&command.id);
        if context
            .settings
            .get("transportMode")
            .and_then(Value::as_str)
            == Some("webrtc")
        {
            return self.start_webrtc(command.id, context, audio_device);
        }
        let wants_owned_nvst = context
            .settings
            .get("transportMode")
            .and_then(Value::as_str)
            .is_some_and(|mode| mode.eq_ignore_ascii_case("nvst"))
            && context.nvst_video.is_none();
        let mut prepared_nvst = if wants_owned_nvst {
            if self.reserved_nvst_bundle.is_none() {
                self.reserved_nvst_bundle =
                    Some(ReservedNvstBundle::reserve().map_err(|error_value| {
                        error(
                            Some(&command.id),
                            "nvst-bind-failed",
                            format!(
                                "Native streamer could not reserve its NVST sockets: {error_value}"
                            ),
                        )
                    })?);
            }
            let prepared_result = {
                let mut stage = opennow_streamer_protocol::log::Stage::begin("nvst.negotiate");
                let bundle = self
                    .reserved_nvst_bundle
                    .as_mut()
                    .expect("NVST reservation created above");
                let result = prepare_owned_nvst(&context, bundle, token.clone());
                if result.is_ok() {
                    stage.complete();
                }
                result
            };
            let prepared = match prepared_result {
                Ok(prepared) => prepared,
                Err(negotiation_error) => {
                    self.reserved_nvst_bundle = None;
                    return Err(error(
                        Some(&command.id),
                        negotiation_error.code,
                        negotiation_error.message,
                    ));
                }
            };
            context.nvst_video = Some(prepared.handoff.clone());
            Some(prepared)
        } else {
            None
        };
        let transport_context = serde_json::to_value(&context).map_err(|context_error| {
            error(
                Some(&command.id),
                "invalid-context",
                format!("Session context is not serializable: {context_error}"),
            )
        })?;
        let nvst_config = match parse_nvst_video_handoff(&transport_context) {
            Ok(Some(config)) => Some(config),
            Ok(None) => {
                return Err(error(
                    Some(&command.id),
                    "nvst-handoff-required",
                    "Native streaming requires an NVST handoff",
                ));
            }
            Err(reason) => {
                return Err(error(
                    Some(&command.id),
                    "invalid-nvst-handoff",
                    format!("NVST transport is invalid: {reason}"),
                ));
            }
        };
        let nvst_bundle_available = nvst_config
            .as_ref()
            .is_some_and(|config| config.remote_dtls_fingerprint().is_some());
        let nvst_audio_negotiated = nvst_config
            .as_ref()
            .is_some_and(|config| config.audio_track().is_some());
        let microphone_requested =
            context.settings["microphoneMode"].as_str() == Some("voice-activity");
        let microphone_available = self.media_runtime.is_some()
            && nvst_config
                .as_ref()
                .is_some_and(|config| config.microphone_available());
        let microphone_device = context.settings["microphoneDeviceId"]
            .as_str()
            .unwrap_or("")
            .to_owned();

        self.microphone = None;
        if let Some(transport) = self.nvst_transport.take() {
            transport.stop();
        }
        if let Some(transport) = self.nvst_mjolnir_transport.take() {
            transport.stop();
        }
        if let Some(mut rtsp) = self.nvst_rtsp.take() {
            rtsp.shutdown();
        }
        self.stop_media_resources();
        if let Some(runtime) = self.media_runtime.clone() {
            let (feedback_sender, feedback_receiver) = std::sync::mpsc::channel();
            let stream_config = prepared_nvst
                .as_ref()
                .map(|prepared| prepared.media_config)
                .unwrap_or_else(|| media_stream_config(&context));
            opennow_streamer_protocol::log::log_line(
                "INFO",
                "media-config",
                &format!(
                    "codec={:?} color={:?} width={} height={} fps={} bitrate_bps={} audio_negotiated={} dtls_bundle={}",
                    stream_config.codec,
                    stream_config.color_quality,
                    stream_config.width,
                    stream_config.height,
                    stream_config.fps,
                    stream_config.bitrate_bps,
                    nvst_audio_negotiated,
                    nvst_bundle_available
                ),
            );
            let session = runtime
                .start_with_audio_device(
                    feedback_sender,
                    stream_config,
                    context
                        .settings
                        .get("nativeVideoBackend")
                        .and_then(Value::as_str)
                        .unwrap_or("auto"),
                    audio_device,
                )
                .map_err(|message| error(Some(&command.id), "media-output-unavailable", message))?;
            session.control().start_replay(
                ReplayBufferConfig::from_settings(&context.settings),
                Arc::clone(&self.replay_budget),
            );
            let sink = session.sink();
            let (media_consumer, media_receiver) =
                std::sync::mpsc::sync_channel(ENCODED_MEDIA_QUEUE_CAPACITY);
            let output = self.events.clone();
            let presentation = Arc::clone(&self.presentation);
            let generation = lock_lifecycle(&self.lifecycle).generation.wrapping_add(1);
            let media_worker = match thread::Builder::new()
                .name("opennow-media-consumer".to_owned())
                .spawn(move || {
                    consume_encoded_media(&output, media_receiver, sink, presentation, generation)
                }) {
                Ok(worker) => worker,
                Err(spawn_error) => {
                    session.stop();
                    return Err(error(
                        Some(&command.id),
                        "media-worker-failed",
                        spawn_error.to_string(),
                    ));
                }
            };
            self.media_consumer = Some(media_consumer);
            self.media_session = Some(session);
            self.media_worker = Some(media_worker);
            self.media_feedback = Some(feedback_receiver);
        }

        if let Some(prepared) = prepared_nvst.as_mut()
            && let Err(negotiation_error) = prepared.announce()
        {
            self.stop_media_resources();
            self.reserved_nvst_bundle = None;
            return Err(error(
                Some(&command.id),
                negotiation_error.code,
                negotiation_error.message,
            ));
        }

        let mut nvst_events = None;
        let mut nvst_resources = None;
        let mut nvst_upstream_ready = None;
        let mut nvst_authenticated_ready = None;
        if let Some(config) = nvst_config {
            let Some(media_consumer) = self.media_consumer.clone() else {
                self.stop_media_resources();
                return Err(error(
                    Some(&command.id),
                    "media-consumer-unavailable",
                    "NVST video requires an in-process encoded media consumer",
                ));
            };
            let (event_sender, event_receiver) = std::sync::mpsc::channel();
            let (reserved_socket, reserved_rtc, reserved_mjolnir) =
                match self.reserved_nvst_bundle.take() {
                    Some(bundle) => {
                        self.nvst_hole_punch_socket = bundle.try_clone_socket().ok();
                        let (socket, rtc, mjolnir_socket) = bundle.into_parts();
                        (Some(socket), Some(rtc), Some(mjolnir_socket))
                    }
                    None => (None, None, None),
                };
            let mjolnir_udp_port = config.mjolnir_udp_port();
            let feedback = config.feedback();
            config.bind_presentation(Arc::clone(&self.presentation));
            nvst_authenticated_ready = Some(feedback.clone());
            let (upstream_ready, upstream_waiter) = if prepared_nvst.is_some() {
                let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                (Some(sender), Some(receiver))
            } else {
                (None, None)
            };
            let transport = match spawn_nvst_udp_receiver_with_socket(
                config.clone(),
                media_consumer.clone(),
                event_sender.clone(),
                reserved_socket,
                reserved_rtc,
                Arc::clone(&self.hid_runtime),
                upstream_waiter,
            ) {
                Ok(transport) => transport,
                Err(transport_error) => {
                    drop(media_consumer);
                    self.stop_media_resources();
                    return Err(error(
                        Some(&command.id),
                        "nvst-start-failed",
                        transport_error.to_string(),
                    ));
                }
            };
            let bundle_control = transport.control();
            self.nvst_transport = Some(transport);
            let mut mjolnir_control = None;
            if let Some(expected_port) = mjolnir_udp_port {
                // Official two-socket model: video RTP/SRTP arrives on the
                // dedicated NATT-only Mjolnir socket, not on the ICE/DTLS bundle.
                let mjolnir_socket = match reserved_mjolnir {
                    Some(socket) => {
                        let actual_port = socket.local_addr().map(|addr| addr.port()).unwrap_or(0);
                        if actual_port != expected_port {
                            eprintln!(
                                "NVST Mjolnir socket port mismatch: reserved {actual_port}, handoff expects {expected_port}; NATT keepalive determines routing"
                            );
                        }
                        socket
                    }
                    None => {
                        eprintln!(
                            "NVST Mjolnir reservation missing at start; binding a fresh video UDP socket"
                        );
                        reserve_nvst_mjolnir_udp_socket().map_err(|bind_error| {
                            if let Some(transport) = self.nvst_transport.take() {
                                transport.stop();
                            }
                            self.stop_media_resources();
                            error(
                                Some(&command.id),
                                "nvst-start-failed",
                                format!("failed to reserve NVST Mjolnir UDP socket: {bind_error}"),
                            )
                        })?
                    }
                };
                let mjolnir = spawn_nvst_mjolnir_receiver(
                    mjolnir_socket,
                    config,
                    media_consumer,
                    event_sender,
                )
                .map_err(|mjolnir_error| {
                    if let Some(transport) = self.nvst_transport.take() {
                        transport.stop();
                    }
                    self.stop_media_resources();
                    error(
                        Some(&command.id),
                        "nvst-start-failed",
                        mjolnir_error.to_string(),
                    )
                })?;
                mjolnir_control = Some(mjolnir.control());
                self.nvst_mjolnir_transport = Some(mjolnir);
            }
            nvst_resources = Some(ActiveNvstResources {
                bundle: bundle_control,
                mjolnir: mjolnir_control,
                feedback,
                media: self.media_session.as_ref().map(MediaSession::control),
            });
            nvst_events = Some(event_receiver);
            nvst_upstream_ready = upstream_ready;
        } else {
            self.reserved_nvst_bundle = None;
            self.nvst_hole_punch_socket = None;
        }

        let replay_enabled = self.media_session.is_some()
            && ReplayBufferConfig::from_settings(&context.settings).enabled;
        let stream_presentation = media_stream_config(&context);
        let generation = {
            let mut lifecycle = lock_lifecycle(&self.lifecycle);
            lifecycle.generation = lifecycle.generation.wrapping_add(1);
            lifecycle.context = Some(context);
            lifecycle.state = State::Connected;
            lifecycle.generation
        };
        if self.hid_runtime.bind_session(generation).is_none() {
            self.stop("NVST association exited before the session start was accepted");
            return Err(error(
                Some(&command.id),
                "nvst-start-failed",
                "NVST association exited before the session start was accepted",
            ));
        }
        if let Some(nvst_events) = nvst_events {
            if let Some(resources) = nvst_resources.as_ref() {
                resources.feedback.activate_presentation(
                    generation,
                    stream_presentation.fps,
                    stream_presentation.cloud_gsync,
                    cfg!(target_os = "windows"),
                );
            }
            let output = self.events.clone();
            let lifecycle = self.lifecycle.clone();
            let media_feedback = self.media_feedback.take();
            let captured_input = self
                .media_session
                .as_ref()
                .map(MediaSession::captured_input);
            let shortcut_runtime = self.media_runtime.clone();
            let start_id = command.id.clone();
            let nvst_resources = nvst_resources.expect("NVST events require active resources");
            self.feedback_worker = thread::Builder::new()
                .name("opennow-nvst-events".to_owned())
                .spawn(move || {
                    forward_nvst_session_events(
                        &output,
                        &lifecycle,
                        generation,
                        NvstSessionEventResources {
                            start_id,
                            nvst_events,
                            media_feedback,
                            captured_input,
                            shortcut_runtime,
                            transport: nvst_resources,
                        },
                    )
                })
                .ok();
            if self.feedback_worker.is_none() {
                self.presentation.deactivate();
                if let Some(transport) = self.nvst_transport.take() {
                    transport.stop();
                }
                if let Some(transport) = self.nvst_mjolnir_transport.take() {
                    transport.stop();
                }
                self.stop_media_resources();
                let mut lifecycle = lock_lifecycle(&self.lifecycle);
                if lifecycle.generation == generation {
                    lifecycle.context = None;
                    lifecycle.state = State::Idle;
                }
                drop(lifecycle);
                self.hid_runtime.unbind_session(generation);
                return Err(error(
                    Some(&command.id),
                    "media-worker-failed",
                    "Failed to start NVST lifecycle worker",
                ));
            }
        }
        if let Some(prepared) = prepared_nvst {
            let readiness = nvst_rtsp::wait_authenticated_transport(
                || {
                    prepared.check_startup()?;
                    let lifecycle = lock_lifecycle(&self.lifecycle);
                    if lifecycle.generation != generation || lifecycle.state != State::Connected {
                        return Err(nvst_rtsp::NvstRtspError {
                            code: "nvst-start-aborted",
                            message:
                                "NVST session stopped while waiting for authenticated transport"
                                    .to_owned(),
                        });
                    }
                    Ok(nvst_authenticated_ready
                        .as_ref()
                        .is_some_and(|feedback| feedback.authenticated_transport_ready()))
                },
                Duration::from_secs(20),
            );
            if let Err(readiness_error) = readiness {
                self.stop("NVST authenticated transport readiness failed");
                return Err(error(
                    Some(&command.id),
                    readiness_error.code,
                    readiness_error.message,
                ));
            }
            match prepared.finish() {
                Ok(active) => {
                    self.nvst_rtsp = Some(active);
                    if token.is_cancelled() {
                        self.stop("NVST startup was cancelled");
                        return Err(error(
                            Some(&command.id),
                            "nvst-start-aborted",
                            "NVST startup was cancelled",
                        ));
                    }
                    if nvst_upstream_ready
                        .take()
                        .is_some_and(|ready| ready.try_send(()).is_err())
                    {
                        self.stop("NVST bundle exited before PLAY completed");
                        return Err(error(
                            Some(&command.id),
                            "nvst-start-failed",
                            "NVST bundle exited before PLAY completed",
                        ));
                    }
                }
                Err(negotiation_error) => {
                    self.stop("Native-owned NVST negotiation failed");
                    return Err(error(
                        Some(&command.id),
                        negotiation_error.code,
                        negotiation_error.message,
                    ));
                }
            }
        }
        if microphone_available {
            let mut microphone = MicrophoneController::new(
                self.media_runtime
                    .as_ref()
                    .expect("microphone requires media runtime")
                    .clone(),
                self.nvst_transport
                    .as_ref()
                    .expect("microphone requires bundle")
                    .control(),
                microphone_device,
                self.events.clone(),
                self.lifecycle.clone(),
                generation,
            );
            let _ =
                microphone.set_enabled(command.microphone_enabled.unwrap_or(microphone_requested));
            self.microphone = Some(microphone);
        } else {
            let _ = self.events.send(event("microphone-state", json!({
                "state":if microphone_requested { "unavailable" } else { "disabled" },
                "enabled":false,
                "message":if microphone_requested { Some("The server did not offer microphone audio on the native bundle") } else { None }
            })));
        }
        let _ = self.events.send(event(
            "status",
            json!({
                "status": "ready",
                "message": "NVST authenticated media path initialized"
            }),
        ));
        let mut start_response = response(command.id, "ok");
        start_response["replayEnabled"] = json!(replay_enabled);
        start_response["transport"] = Value::String("nvst".to_owned());
        start_response["capabilities"] = json!({
            "supportsInput": nvst_bundle_available,
            "supportsAudioDecode": nvst_audio_negotiated && supports_audio_decode(),
            "supportsAudioOutput": nvst_audio_negotiated && supports_audio_output(),
            "supportsMicrophone": microphone_available,
        });
        Ok(vec![start_response])
    }

    fn set_microphone(&mut self, command: Command) -> Result<Vec<Value>, Value> {
        let state = lock_lifecycle(&self.lifecycle).state;
        if state != State::Connected {
            return Err(invalid_state(
                &command.id,
                &command.kind,
                state,
                "Connected",
            ));
        }
        let microphone = self.microphone.as_mut().ok_or_else(|| {
            error(
                Some(&command.id),
                "microphone-unavailable",
                "Microphone audio was not enabled and negotiated for this session",
            )
        })?;
        let enabled = if command.kind == "microphone-toggle" {
            !microphone.enabled()
        } else {
            command.enabled.ok_or_else(|| {
                error(
                    Some(&command.id),
                    "invalid-command",
                    "microphone-set requires a boolean enabled value",
                )
            })?
        };
        microphone
            .set_enabled(enabled)
            .map_err(|message| error(Some(&command.id), "microphone-failed", message))?;
        Ok(vec![response(command.id, "ok")])
    }

    fn set_audio_muted(&self, command: Command) -> Result<Vec<Value>, Value> {
        let muted = command.muted.ok_or_else(|| {
            error(
                Some(&command.id),
                "missing-muted",
                "Audio mute command requires muted state",
            )
        })?;
        let runtime = self.media_runtime.as_ref().ok_or_else(|| {
            error(
                Some(&command.id),
                "unsupported-command",
                "Native streamer has no audio playback runtime",
            )
        })?;
        runtime.set_audio_muted(muted);
        Ok(vec![response(command.id, "ok")])
    }

    /// Applies at once and stays for later sessions in this process.
    fn set_mouse_tuning(command: Command) -> Result<Vec<Value>, Value> {
        let (Some(sensitivity), Some(acceleration)) =
            (command.mouse_sensitivity, command.mouse_acceleration)
        else {
            return Err(error(
                Some(&command.id),
                "missing-mouse-tuning",
                "Mouse tuning requires sensitivity and acceleration",
            ));
        };
        *mouse_tuner() = MouseTuner::new(InputTuning::new(sensitivity, acceleration));
        Ok(vec![response(command.id, "ok")])
    }

    fn set_paused(&self, command: Command) -> Result<Vec<Value>, Value> {
        if let Some(session) = self.webrtc_session.as_ref() {
            let paused = command.paused.ok_or_else(|| {
                error(
                    Some(&command.id),
                    "missing-paused",
                    "Pause command does not include paused state",
                )
            })?;
            session
                .set_paused(paused)
                .map_err(|message| error(Some(&command.id), "webrtc-input-unavailable", message))?;
            return Ok(vec![response(command.id, "ok")]);
        }
        let Some(runtime) = self.media_runtime.as_ref() else {
            return Err(error(
                Some(&command.id),
                "unsupported-command",
                "Native streamer has no media runtime for input-paused",
            ));
        };
        let paused = command.paused.ok_or_else(|| {
            error(
                Some(&command.id),
                "missing-paused",
                "Pause command does not include paused state",
            )
        })?;
        runtime
            .set_paused(paused)
            .map_err(|message| error(Some(&command.id), "media-host-unavailable", message))?;
        if let Some(media) = self.media_session.as_ref() {
            media.set_paused(paused);
        }
        if let Some(transport) = self.nvst_transport.as_ref() {
            let result = if paused {
                transport.pause()
            } else {
                transport.resume()
            };
            result.map_err(|transport_error| {
                error(
                    Some(&command.id),
                    "nvst-control-failed",
                    transport_error.to_string(),
                )
            })?;
        }
        if let Some(transport) = self.nvst_mjolnir_transport.as_ref() {
            let result = if paused {
                transport.pause()
            } else {
                transport.resume()
            };
            result.map_err(|transport_error| {
                error(
                    Some(&command.id),
                    "nvst-control-failed",
                    transport_error.to_string(),
                )
            })?;
        }
        Ok(vec![response(command.id, "ok")])
    }

    fn update_surface(&self, command: Command) -> Result<Vec<Value>, Value> {
        let Some(runtime) = self.media_runtime.as_ref() else {
            return Err(error(
                Some(&command.id),
                "unsupported-command",
                "Native streamer has no media runtime for surface",
            ));
        };
        let surface = command.surface.ok_or_else(|| {
            error(
                Some(&command.id),
                "missing-surface",
                "Surface command does not include a render surface",
            )
        })?;
        runtime
            .update_surface(surface)
            .map_err(|message| error(Some(&command.id), "media-host-unavailable", message))?;
        Ok(vec![response(command.id, "ok")])
    }

    fn stop(&mut self, reason: &str) -> Value {
        self.presentation.deactivate();
        self.clip_cancelled.store(true, Ordering::Release);
        if let Some(session) = self.media_session.as_ref() {
            session.control().unsubscribe_recording();
        }
        if let Some(generation) = self.hid_runtime.session_generation() {
            self.hid_runtime.unbind_session(generation);
        }
        let was_active = {
            let mut lifecycle = lock_lifecycle(&self.lifecycle);
            let was_active = lifecycle.state != State::Idle;
            lifecycle.generation = lifecycle.generation.wrapping_add(1);
            lifecycle.context = None;
            lifecycle.state = State::Idle;
            was_active
        };
        if let Some(session) = self.webrtc_session.take() {
            session.stop();
        }
        if let Some(transport) = self.nvst_transport.take() {
            transport.stop();
        }
        if let Some(transport) = self.nvst_mjolnir_transport.take() {
            transport.stop();
        }
        if let Some(mut rtsp) = self.nvst_rtsp.take() {
            rtsp.shutdown();
        }
        self.reserved_nvst_bundle = None;
        self.nvst_hole_punch_socket = None;
        let _ = self.stop_recording_inner();
        let recording = self.recording_terminal.clone().unwrap_or(Value::Null);
        self.stop_media_resources();
        if was_active {
            let _ = self.events.send(event(
                "microphone-state",
                json!({"state":"disabled", "enabled":false}),
            ));
            let _ = self.events.send(event(
                "status",
                json!({ "status": "stopped", "message": reason }),
            ));
        }
        recording
    }

    fn stop_media_resources(&mut self) {
        self.stop_replay();
        self.microphone = None;
        if let Some(session) = self.media_session.as_ref() {
            session
                .control()
                .cut_recording(RecordingCutReason::Interrupted);
        }
        let _ = self.stop_recording_inner();
        if self.media_runtime.is_some() {
            self.media_consumer = None;
            if let Some(session) = self.media_session.take() {
                session.stop();
            }
            if let Some(worker) = self.media_worker.take() {
                let _ = worker.join();
            }
            self.media_feedback = None;
        }
        if let Some(worker) = self.feedback_worker.take()
            && let Ok(mut pending) = worker.join()
        {
            if let Some(feedback) = pending.receiver {
                for feedback in feedback.try_iter() {
                    if let MediaFeedback::QueueDropped { media, count } = feedback {
                        pending.reports.record(media, count);
                    }
                }
            }
            pending.reports.flush(&self.events, Instant::now(), true);
        }
    }

    fn stop_replay(&mut self) {
        {
            let _lifecycle = lock_lifecycle(&self.lifecycle);
            self.clip_cancelled.store(true, Ordering::Release);
        }
        if let Some(session) = self.media_session.as_ref() {
            session.control().stop_replay();
        }
    }

    fn save_clip(&mut self, command: Command) -> Result<Vec<Value>, Value> {
        if self
            .clip_worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
        {
            return Err(error(
                Some(&command.id),
                "clip-already-saving",
                "A clip export is already in progress",
            ));
        }
        if let Some(worker) = self.clip_worker.take() {
            let _ = worker.join();
        }
        let path = command
            .output_path
            .as_deref()
            .map(std::path::PathBuf::from)
            .filter(|path| {
                path.is_absolute()
                    && path.extension().and_then(|value| value.to_str()) == Some("mkv")
            })
            .ok_or_else(|| {
                error(
                    Some(&command.id),
                    "invalid-clip-output",
                    "Clips require an absolute .mkv output path",
                )
            })?;
        let control = self
            .media_session
            .as_ref()
            .map(MediaSession::control)
            .ok_or_else(|| {
                error(
                    Some(&command.id),
                    "replay-not-enabled",
                    "Replay requires an enabled active session",
                )
            })?;
        let (stream, snapshot) = control.replay_snapshot().map_err(|code| {
            let message = match code {
                "replay-not-enabled" => {
                    "Enable replay buffering before starting a session to save clips"
                }
                "replay-not-ready" => {
                    "Waiting for a source video keyframe; previous replay history may have expired"
                }
                "clip-already-saving" => "Another clip export is already in progress",
                _ => "Replay capture is unavailable",
            };
            error(Some(&command.id), code, message)
        })?;
        let cancelled = Arc::new(AtomicBool::new(false));
        self.clip_cancelled = Arc::clone(&cancelled);
        let events = self.events.clone();
        let lifecycle = Arc::clone(&self.lifecycle);
        let generation = lock_lifecycle(&lifecycle).generation;
        let request_id = command.id.clone();
        let worker_path = path.clone();
        let worker = thread::Builder::new().name("opennow-replay-export".to_owned()).spawn(move || {
            let result = record_replay_matroska(&worker_path, stream, snapshot, &cancelled);
            let saved = result.is_ok();
            let payload = match result {
                Ok(summary) => json!({"state":"saved", "path":summary.path, "message":"Clip saved", "requestId":request_id, "videoPackets":summary.video_packets, "audioPackets":summary.audio_packets}),
                Err(message) => json!({"state":"failed", "path":worker_path, "message":message, "requestId":request_id}),
            };
            let completion = event("clip-state", payload);
            loop {
                let current = lock_lifecycle(&lifecycle);
                if current.generation != generation || current.state != State::Connected || cancelled.load(Ordering::Acquire) {
                    drop(current);
                    if saved {
                        let _ = std::fs::remove_file(&worker_path);
                    }
                    return;
                }
                if events.send(completion.clone()).is_ok() {
                    return;
                }
                drop(current);
                thread::sleep(Duration::from_millis(10));
            }
        }).map_err(|err| error(Some(&command.id), "clip-worker-failed", err.to_string()))?;
        self.clip_worker = Some(worker);
        Ok(vec![
            json!({"id":command.id, "type":"clip-saving", "path":path}),
        ])
    }

    fn start_recording(&mut self, command: Command) -> Result<Vec<Value>, Value> {
        if self.recording_worker.as_ref().is_some_and(|worker| {
            worker.completed.load(Ordering::Acquire) || worker.thread.is_finished()
        }) {
            let _ = self.stop_recording_inner();
        }
        if self.recording_worker.is_some() {
            return Err(error(
                Some(&command.id),
                "recording-already-active",
                "A native stream recording is already active",
            ));
        }
        let output_path = command
            .output_path
            .filter(|path| !path.is_empty())
            .ok_or_else(|| {
                error(
                    Some(&command.id),
                    "invalid-recording-output",
                    "Native recording requires an absolute .mkv output path",
                )
            })?;
        let path = std::path::PathBuf::from(&output_path);
        if !path.is_absolute() || path.extension().and_then(|value| value.to_str()) != Some("mkv") {
            return Err(error(
                Some(&command.id),
                "invalid-recording-output",
                "Native recording requires an absolute .mkv output path",
            ));
        }
        let control = self
            .media_session
            .as_ref()
            .map(MediaSession::control)
            .ok_or_else(|| {
                error(
                    Some(&command.id),
                    "media-output-unavailable",
                    "Native recording requires an active media session",
                )
            })?;
        let (stream, receiver) = control
            .subscribe_recording()
            .map_err(|message| error(Some(&command.id), "recording-start-failed", message))?;
        let events = self.events.clone();
        let worker_path = path.clone();
        let request_id = command.id.clone();
        let completed = Arc::new(AtomicBool::new(false));
        let worker_completed = Arc::clone(&completed);
        let worker = thread::Builder::new()
            .name("opennow-matroska-recording".to_owned())
            .spawn(move || {
                let result = record_matroska(&worker_path, stream, receiver);
                worker_completed.store(true, Ordering::Release);
                let payload = recording_result(&request_id, &result);
                let _ = events.send(event("recording-state", payload));
                result
            })
            .map_err(|spawn_error| {
                control.unsubscribe_recording();
                error(
                    Some(&command.id),
                    "recording-worker-failed",
                    spawn_error.to_string(),
                )
            })?;
        self.recording_terminal = None;
        self.recording_worker = Some(RecordingWorker {
            request_id: command.id.clone(),
            thread: worker,
            completed,
        });
        Ok(vec![json!({
            "id":command.id,
            "type":"recording-started",
            "path":path,
        })])
    }

    fn stop_recording(&mut self, command: Command) -> Result<Vec<Value>, Value> {
        match self.stop_recording_inner() {
            Some(mut result) => {
                result["id"] = json!(command.id);
                if result["state"] == "failed" {
                    result["type"] = json!("error");
                    result["code"] = json!("recording-failed");
                    Err(result)
                } else {
                    result["type"] = json!("recording-stopped");
                    Ok(vec![result])
                }
            }
            None => Ok(vec![response(command.id, "recording-not-active")]),
        }
    }

    fn anti_afk_pulse(&self, command: Command) -> Result<Vec<Value>, Value> {
        let state = lock_lifecycle(&self.lifecycle).state;
        if state != State::Connected {
            return Err(invalid_state(
                &command.id,
                "anti-afk-pulse",
                state,
                "Connected with an initialized input channel",
            ));
        }
        if let Some(session) = self.webrtc_session.as_ref() {
            session
                .anti_afk()
                .map_err(|message| error(Some(&command.id), "webrtc-input-unavailable", message))?;
            return Ok(vec![response(command.id, "ok")]);
        }
        let send = |input| {
            let bytes = captured_input_packet(input, 0);
            if let Some(transport) = self.nvst_transport.as_ref() {
                transport.send_input(bytes, false)
            } else {
                Err(opennow_streamer_transport::TransportError::Closed)
            }
        };
        send(CapturedInput::Key {
            virtual_key: 0x7c,
            modifiers: 0,
            pressed: true,
        })
        .and_then(|_| {
            send(CapturedInput::Key {
                virtual_key: 0x7c,
                modifiers: 0,
                pressed: false,
            })
        })
        .map_err(|transport_error| {
            error(
                Some(&command.id),
                transport_error.code(),
                transport_error.to_string(),
            )
        })?;
        Ok(vec![response(command.id, "ok")])
    }

    fn stop_recording_inner(&mut self) -> Option<Value> {
        let worker = self.recording_worker.take()?;
        if let Some(session) = self.media_session.as_ref() {
            session.control().unsubscribe_recording();
        }
        let result = worker
            .thread
            .join()
            .unwrap_or_else(|_| Err("native recording worker panicked".to_owned().into()));
        let terminal = recording_result(&worker.request_id, &result);
        self.recording_terminal = Some(terminal.clone());
        Some(terminal)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop("process closed");
        if let Some(worker) = self.clip_worker.take() {
            let _ = worker.join();
        }
    }
}

fn parse_context(context: Option<Value>, id: &str) -> Result<SessionContext, Value> {
    let context = context.ok_or_else(|| {
        error(
            Some(id),
            "missing-context",
            "Command requires session context",
        )
    })?;
    serde_json::from_value(context).map_err(|context_error| {
        error(
            Some(id),
            "invalid-context",
            format!("Invalid session context: {context_error}"),
        )
    })
}

fn validate_context(context: &SessionContext, id: &str) -> Result<(), Value> {
    opennow_streamer_protocol::AudioOutputDevice::from_settings(&context.settings)
        .map_err(|message| error(Some(id), "invalid-context", message))?;
    if context.session.session_id.trim().is_empty() {
        return Err(error(
            Some(id),
            "invalid-context",
            "Session context requires a non-empty sessionId",
        ));
    }
    if context.session.server_ip.trim().is_empty() {
        return Err(error(
            Some(id),
            "invalid-context",
            "Session context requires a non-empty serverIp endpoint",
        ));
    }
    if !context.settings.is_object() || !context.shortcuts.is_object() {
        return Err(error(
            Some(id),
            "invalid-context",
            "Session context settings and shortcuts must be objects",
        ));
    }
    if let Some(profile) = context.session.extra.get("negotiatedStreamProfile") {
        let color_reported = ["bitDepthSource", "chromaFormatSource"].iter().any(|key| {
            matches!(
                profile[*key].as_str(),
                Some("request" | "finalized" | "server")
            )
        });
        if (color_reported && profile["colorQuality"].as_str().is_none())
            || (profile["enableHdrSource"] == "server" && profile["enableHdr"].as_bool().is_none())
        {
            return Err(error(
                Some(id),
                "invalid-context",
                "The accepted color or HDR profile is incomplete or unsupported",
            ));
        }
        let codec = profile["codec"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        let color = profile["colorQuality"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if (codec == "H264" && matches!(color.as_str(), "8bit_444" | "10bit_420" | "10bit_444"))
            || (codec == "AV1" && matches!(color.as_str(), "8bit_444" | "10bit_444"))
        {
            return Err(error(
                Some(id),
                "invalid-context",
                "The accepted codec and color profile cannot be preserved by the streamer",
            ));
        }
    }
    // HDR acceptance comes from the negotiated profile, but the codec is
    // client-selected (the official client never sends it to CloudMatch), so
    // validate the effective stream config rather than the raw profile: a
    // session without a server-reported codec must not fail when the client
    // selected HEVC/AV1 with 10-bit color.
    let stream = media_stream_config(context);
    if stream.hdr
        && !matches!(
            (stream.codec, stream.color_quality),
            (
                MediaVideoCodec::H265,
                MediaColorQuality::TenBit420 | MediaColorQuality::TenBit444
            ) | (MediaVideoCodec::Av1, MediaColorQuality::TenBit420)
        )
    {
        return Err(error(
            Some(id),
            "invalid-context",
            "HDR requires an accepted HEVC/AV1 10-bit profile with supported chroma",
        ));
    }
    if let Some(endpoint) = &context.session.media_connection_info {
        if endpoint.ip.trim().is_empty() || endpoint.port == 0 || endpoint.port > u16::MAX.into() {
            return Err(error(
                Some(id),
                "invalid-context",
                "mediaConnectionInfo requires a hostname and a port in 1..=65535",
            ));
        }
    }
    serde_json::to_value(context).map_err(|context_error| {
        error(
            Some(id),
            "invalid-context",
            format!("Session context is not serializable: {context_error}"),
        )
    })?;
    Ok(())
}

fn invalid_state(id: &str, command: &str, state: State, required: &str) -> Value {
    error(
        Some(id),
        "invalid-state",
        format!("Cannot apply {command} while lifecycle is {state:?}; required state: {required}"),
    )
}

fn lock_lifecycle(lifecycle: &Mutex<Lifecycle>) -> MutexGuard<'_, Lifecycle> {
    lifecycle
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn forward_shortcut_action(
    output: &EventSender,
    runtime: Option<&MediaRuntime>,
    action: StreamShortcutAction,
) {
    if action == StreamShortcutAction::TogglePointerLock
        && runtime.is_some_and(MediaRuntime::is_embedded)
    {
        let _ = output.send(event(
            "shortcut-action",
            json!({"action":action.protocol_name(), "source":"keyboard"}),
        ));
        return;
    }
    let control = match action {
        StreamShortcutAction::ToggleStats => None,
        StreamShortcutAction::ToggleFullscreen => None,
        StreamShortcutAction::TogglePointerLock => Some(MediaRuntimeControl::PointerLock),
        _ => None,
    };
    if let Some(control) = control {
        let result = runtime
            .ok_or_else(|| "native media runtime is unavailable".to_owned())
            .and_then(|runtime| runtime.control(control));
        if let Err(message) = result {
            let _ = output.send(event(
                "log",
                json!({"level":"warn", "message":format!("Shortcut {} failed: {message}", action.protocol_name())}),
            ));
        }
        return;
    }
    let _ = output.send(event(
        "shortcut-action",
        json!({"action":action.protocol_name(), "source":"keyboard"}),
    ));
}

struct NvstSessionEventResources<R> {
    start_id: String,
    nvst_events: Receiver<NvstReceiveEvent>,
    media_feedback: Option<Receiver<MediaFeedback>>,
    captured_input: Option<Arc<CapturedInputQueue>>,
    shortcut_runtime: Option<MediaRuntime>,
    transport: R,
}

struct PendingMediaFeedback {
    receiver: Option<Receiver<MediaFeedback>>,
    reports: QueueDropReports,
}

fn forward_nvst_session_events<R: NvstSessionResources>(
    output: &EventSender,
    lifecycle: &Mutex<Lifecycle>,
    generation: u64,
    event_resources: NvstSessionEventResources<R>,
) -> PendingMediaFeedback {
    let NvstSessionEventResources {
        start_id,
        nvst_events,
        media_feedback,
        captured_input,
        shortcut_runtime,
        transport: resources,
    } = event_resources;
    let mut feedback_state = NvstMediaFeedbackState::new(false);
    feedback_state.previous_socket_receive_bytes = resources.socket_receive_bytes().unwrap_or(0);
    feedback_state.start_id = start_id.clone();
    if let Some(queue) = captured_input.as_ref() {
        queue.set_text_ready(generation, false);
    }
    let mut pending_rumble = [None; 4];
    let mut pending_input = None;
    let mut sent_mouse_settings = None;
    let mut pending_control_output = NvstControlOutput {
        start_id: start_id.clone(),
        pending: None,
        pending_timer: None,
        pending_text_error: None,
    };
    'session: loop {
        flush_control_output(output, lifecycle, generation, &mut pending_control_output);
        if let Some(feedback) = media_feedback.as_ref() {
            while let Ok(feedback) = feedback.try_recv() {
                forward_nvst_media_feedback(
                    output,
                    lifecycle,
                    generation,
                    &resources,
                    feedback,
                    &mut feedback_state,
                );
            }
        }
        feedback_state
            .drop_reports
            .flush(output, Instant::now(), false);
        if lock_lifecycle(lifecycle).generation != generation {
            break;
        }
        let (rumble, coalesced) = resources.take_rumble();
        feedback_state
            .drop_reports
            .record("controller-rumble-coalesced", coalesced);
        for command in rumble.into_iter().flatten() {
            if pending_rumble[usize::from(command.controller_id)]
                .replace(command)
                .is_some()
            {
                feedback_state
                    .drop_reports
                    .record("controller-rumble-coalesced", 1);
            }
        }
        for pending in &mut pending_rumble {
            if let Some(command) = *pending
                && forward_controller_rumble(output, lifecycle, generation, &start_id, command)
            {
                *pending = None;
            }
        }
        if let Some(captured_input) = captured_input.as_ref() {
            if !feedback_state.input_available {
                if pending_input.is_none() {
                    captured_input.clear();
                }
            } else if captured_input.take_overflowed() {
                let _ = emit_nvst_terminal(
                    output,
                    lifecycle,
                    generation,
                    &resources,
                    "native-input-capture-overflow",
                    "Native input capture queue overflowed; stopping to prevent stuck input"
                        .to_owned(),
                );
                break;
            } else {
                if let Some(settings) = captured_input.mouse_settings()
                    && sent_mouse_settings != Some(settings)
                {
                    match resources
                        .send_captured_input(mouse_settings_packet(settings, &feedback_state))
                    {
                        Ok(()) => sent_mouse_settings = Some(settings),
                        Err(TransportError::InputNotReady) => {}
                        Err(error) => {
                            let _ = emit_nvst_terminal(
                                output,
                                lifecycle,
                                generation,
                                &resources,
                                "native-input-capture-failed",
                                format!("Native window input capture failed: {error}"),
                            );
                            break 'session;
                        }
                    }
                }
                // Preserve high-polling-rate RawInput/SDL samples rather than
                // turning several reports into one uneven movement burst.
                for _ in 0..32 {
                    let Some(input) = pending_input
                        .take()
                        .or_else(|| captured_input.take_sample())
                    else {
                        break;
                    };
                    if matches!(input.input, CapturedInput::Guide) {
                        let _ = output.send(event("overlay-request", json!({"source":"gamepad"})));
                        continue;
                    }
                    if matches!(input.input, CapturedInput::Screenshot) {
                        let _ =
                            output.send(event("screenshot-request", json!({"source":"keyboard"})));
                        continue;
                    }
                    if matches!(input.input, CapturedInput::RecordingToggle) {
                        let _ = output.send(event(
                            "recording-toggle-request",
                            json!({"source":"keyboard"}),
                        ));
                        continue;
                    }
                    if let CapturedInput::Shortcut(action) = &input.input {
                        forward_shortcut_action(output, shortcut_runtime.as_ref(), *action);
                        continue;
                    }
                    if let Err(error) =
                        forward_nvst_captured_sample(&resources, &input, &mut feedback_state)
                    {
                        if matches!(error, TransportError::InputNotReady) {
                            pending_input = Some(input);
                            break;
                        }
                        let _ = emit_nvst_terminal(
                            output,
                            lifecycle,
                            generation,
                            &resources,
                            "native-input-capture-failed",
                            format!("Native window input capture failed: {error}"),
                        );
                        break 'session;
                    }
                }
            }
        }
        match nvst_events.recv_timeout(NATIVE_INPUT_POLL_INTERVAL) {
            Ok(nvst_event) => {
                match &nvst_event {
                    NvstReceiveEvent::InputReady(_) => {
                        feedback_state.input_available = true;
                        sent_mouse_settings = None;
                        if let Some(queue) = captured_input.as_ref() {
                            queue.set_text_ready(generation, true);
                        }
                    }
                    NvstReceiveEvent::InputUnavailable(_) => {
                        feedback_state.input_available = false;
                        if let Some(queue) = captured_input.as_ref() {
                            queue.set_text_ready(generation, false);
                        }
                    }
                    _ => {}
                }
                match nvst_event {
                    NvstReceiveEvent::FrameProgressStall { .. }
                    | NvstReceiveEvent::RecoveryNeeded(NvstRecovery::FrameProgress { .. }) => {
                        feedback_state.transport_frame_progress_stalled = true;
                    }
                    NvstReceiveEvent::FrameProgressResumed => {
                        feedback_state.transport_frame_progress_stalled = false;
                    }
                    _ => {}
                }
                let terminal = forward_nvst_event(
                    output,
                    lifecycle,
                    generation,
                    &resources,
                    &mut feedback_state.recovery_attempts,
                    &mut pending_control_output,
                    feedback_state.last_video_decoder_error.as_deref(),
                    nvst_event,
                );
                if terminal {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                let _ = emit_nvst_terminal(
                    output,
                    lifecycle,
                    generation,
                    &resources,
                    "nvst-event-channel-closed",
                    "NVST receiver event channel closed unexpectedly".to_owned(),
                );
                break;
            }
        }
        if let Some(timings) = feedback_state.decode_timings {
            let last_assembled_at = if timings.in_flight == 0 {
                resources
                    .frame_stage_timings()
                    .and_then(|stage| stage.last_assembled_at)
            } else {
                None
            };
            let policy = resources.decode_progress_policy();
            let decode_event = feedback_state.decode_progress.poll(
                &timings,
                feedback_state.transport_frame_progress_stalled,
                last_assembled_at,
                Instant::now(),
                policy,
            );
            if let Some(decode_event) = decode_event {
                match decode_event {
                    DecodeProgressEvent::KeyframeRequested {
                        idle_for,
                        in_flight,
                    } => {
                        resources.request_keyframe();
                        let _ = output.send(event(
                            "log",
                            json!({
                                "level": "warn",
                                "message": format!(
                                    "Decoder produced no frame for {idle_for:?} with {in_flight} frame(s) outstanding; requested a keyframe"
                                )
                            }),
                        ));
                    }
                    DecodeProgressEvent::RecoveryNeeded {
                        idle_for,
                        in_flight,
                    } => {
                        let reason = format!(
                            "decoder stall: no output for {idle_for:?} with {in_flight} frame(s) outstanding"
                        );
                        if attempt_nvst_recovery(
                            output,
                            lifecycle,
                            generation,
                            &resources,
                            &mut feedback_state.recovery_attempts,
                            reason,
                        ) {
                            break;
                        }
                        feedback_state.decode_recovery_deadline =
                            Some(Instant::now() + policy.recovery_grace);
                    }
                }
            }
            if feedback_state.decode_progress.stage() != DecodeProgressStage::RecoveryRequired {
                feedback_state.decode_recovery_deadline = None;
            }
            if feedback_state
                .decode_recovery_deadline
                .is_some_and(|deadline| Instant::now() >= deadline)
            {
                emit_nvst_terminal(
                    output,
                    lifecycle,
                    generation,
                    &resources,
                    "nvst-recovery-exhausted",
                    "Decoder did not resume output after NVST recovery".into(),
                );
                break;
            }
        }
        if feedback_state.telemetry_started
            || resources
                .socket_receive_bytes()
                .is_some_and(|bytes| bytes > feedback_state.previous_socket_receive_bytes)
        {
            feedback_state.telemetry_started = true;
            flush_nvst_telemetry(output, &resources, &mut feedback_state);
        }
    }
    if let Some(queue) = captured_input.as_ref() {
        queue.set_text_ready(generation, false);
    }
    feedback_state
        .drop_reports
        .flush(output, Instant::now(), true);
    PendingMediaFeedback {
        receiver: media_feedback,
        reports: feedback_state.drop_reports,
    }
}

fn forward_controller_rumble(
    output: &EventSender,
    lifecycle: &Mutex<Lifecycle>,
    generation: u64,
    start_id: &str,
    command: NvstControllerRumble,
) -> bool {
    let current = lock_lifecycle(lifecycle);
    if current.generation != generation || current.state != State::Connected {
        return true;
    }
    let mut payload = json!({
        "startId": start_id,
        "controllerId": command.controller_id,
        "lowFrequency": command.low_frequency,
        "highFrequency": command.high_frequency,
        "durationMs": command.duration_ms,
    });
    if let Some(incarnation) = command.source_incarnation
        && let Some(object) = payload.as_object_mut()
    {
        object.insert("sourceIncarnation".to_owned(), json!(incarnation));
    }
    output.send(event("controller-rumble", payload)).is_ok()
}

#[derive(Default)]
struct NvstControlOutput {
    start_id: String,
    pending: Option<bool>,
    pending_timer: Option<opennow_streamer_transport::NvstSessionTimer>,
    pending_text_error: Option<&'static str>,
}

fn flush_control_output(
    output: &EventSender,
    lifecycle: &Mutex<Lifecycle>,
    generation: u64,
    state: &mut NvstControlOutput,
) {
    if let Some(reason) = state.pending_text_error {
        let current = lock_lifecycle(lifecycle);
        if current.generation != generation
            || current.context.is_none()
            || output
                .send(event(
                    "text-input-error",
                    json!({"startId": state.start_id, "reason": reason}),
                ))
                .is_ok()
        {
            state.pending_text_error = None;
        }
    }
    if let Some(timer) = state.pending_timer {
        let current = lock_lifecycle(lifecycle);
        if current.generation != generation
            || current.context.is_none()
            || output
                .send(event(
                    "session-timer",
                    json!({
                        "startId": state.start_id,
                        "timerType": timer.timer_type,
                        "secondsLeft": timer.seconds_left,
                        "active": timer.active,
                    }),
                ))
                .is_ok()
        {
            state.pending_timer = None;
        }
    }
    let Some(composited) = state.pending else {
        return;
    };
    let current = lock_lifecycle(lifecycle);
    if current.generation != generation
        || current.context.is_none()
        || output
            .send(event(
                "cursor-capture",
                json!({ "startId": state.start_id, "composited": composited }),
            ))
            .is_ok()
    {
        state.pending = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn forward_nvst_event<R: NvstSessionResources>(
    output: &EventSender,
    lifecycle: &Mutex<Lifecycle>,
    generation: u64,
    resources: &R,
    recovery_attempts: &mut usize,
    pending_control_output: &mut NvstControlOutput,
    last_video_decoder_error: Option<&str>,
    nvst_event: NvstReceiveEvent,
) -> bool {
    if lock_lifecycle(lifecycle).generation != generation {
        return true;
    }

    match nvst_event {
        NvstReceiveEvent::MicrophoneError(message) => {
            opennow_streamer_protocol::log::log_line("WARN", "microphone", &message);
            false
        }
        NvstReceiveEvent::FrameProgressStall {
            idle_for,
            recovery_required: false,
            ..
        } => {
            let _ = output.send(event(
                "log",
                json!({
                    "level": "warn",
                    "message": format!(
                        "Produced-frame stall for {idle_for:?}; requested a fresh keyframe"
                    )
                }),
            ));
            false
        }
        NvstReceiveEvent::FrameProgressStall { .. } | NvstReceiveEvent::FrameProgressResumed => {
            false
        }
        NvstReceiveEvent::RecoveryNeeded(NvstRecovery::PacketGap {
            first_missing_index,
            last_missing_index,
        }) => {
            // The receiver owns gap recovery (reference invalidation or keyframe,
            // plus discontinuity marking); a keyframe request here would turn every
            // reference-invalidation recovery back into an IDR.
            let _ = output.send(event(
                "log",
                json!({
                    "level": "warn",
                    "message": format!(
                        "Recovering NVST packet gap: {first_missing_index}..={last_missing_index}"
                    )
                }),
            ));
            false
        }
        NvstReceiveEvent::RecoveryNeeded(recovery) => attempt_nvst_recovery(
            output,
            lifecycle,
            generation,
            resources,
            recovery_attempts,
            format!("{recovery:?}"),
        ),
        NvstReceiveEvent::Lifecycle(NvstReceiverState::RecoveryRequired) => attempt_nvst_recovery(
            output,
            lifecycle,
            generation,
            resources,
            recovery_attempts,
            "authenticated media timeout".to_owned(),
        ),
        NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(cause)) => emit_nvst_terminal(
            output,
            lifecycle,
            generation,
            resources,
            "nvst-transport-stopped",
            format!("NVST receiver stopped unexpectedly ({cause})"),
        ),
        NvstReceiveEvent::Dropped(NvstDropReason::MediaConsumerBackpressured) => {
            // A bounded decode queue protects latency. A momentary full queue
            // means this access unit is stale, not that the network session is
            // dead. Keep receiving and ask for a clean decoder reference.
            resources.request_keyframe();
            let _ = output.send(event(
                "log",
                json!({
                    "level": "warn",
                    "message": "Dropped a backpressured NVST video frame and requested a fresh keyframe"
                }),
            ));
            false
        }
        NvstReceiveEvent::Dropped(NvstDropReason::MediaConsumerClosed) => emit_nvst_terminal(
            output,
            lifecycle,
            generation,
            resources,
            "media-consumer-closed",
            match last_video_decoder_error {
                Some(error) => format!(
                    "NVST receiver stopped because the decoded media path closed after {error}"
                ),
                None => "NVST receiver stopped because the decoded media path closed".to_owned(),
            },
        ),
        NvstReceiveEvent::Lifecycle(NvstReceiverState::Running) => {
            lock_lifecycle(lifecycle).state = State::Connected;
            let _ = output.send(event(
                "status",
                json!({ "status": "streaming", "message": "NVST SRTP video receiver is running" }),
            ));
            false
        }
        NvstReceiveEvent::Lifecycle(NvstReceiverState::Paused) => {
            let _ = output.send(event(
                "status",
                json!({ "status": "paused", "message": "NVST SRTP video receiver is paused" }),
            ));
            false
        }
        NvstReceiveEvent::TransportReady(phase) => {
            let _ = output.send(event("nvst-transport-ready", json!({ "phase": phase })));
            false
        }
        NvstReceiveEvent::InputReady(protocol_version) => {
            let _ = output.send(event(
                "input-ready",
                json!({ "protocolVersion": protocol_version }),
            ));
            false
        }
        NvstReceiveEvent::InputUnavailable(reason) => {
            opennow_streamer_protocol::log::log_line(
                "WARN",
                "nvst-input",
                &format!("input-unavailable reason={reason}"),
            );
            let _ = output.send(event("input-unavailable", json!({ "reason": reason })));
            false
        }
        NvstReceiveEvent::UserInput => {
            pending_control_output.pending_timer =
                Some(opennow_streamer_transport::NvstSessionTimer {
                    timer_type: 4,
                    seconds_left: 0,
                    active: false,
                });
            flush_control_output(output, lifecycle, generation, pending_control_output);
            false
        }
        NvstReceiveEvent::TextRejected(reason) => {
            pending_control_output.pending_text_error = Some(reason);
            flush_control_output(output, lifecycle, generation, pending_control_output);
            false
        }
        NvstReceiveEvent::SessionTimer(timer) => {
            pending_control_output.pending_timer = Some(timer);
            flush_control_output(output, lifecycle, generation, pending_control_output);
            false
        }
        NvstReceiveEvent::ServerTermination(termination) => {
            let resumable = termination.resumable();
            let message = format!(
                "The server ended the streaming session (0x{:08x})",
                termination.extended_code,
            );
            let termination = json!({
                "source": "nvst-server",
                "startId": pending_control_output.start_id,
                "code": "server-terminated",
                "wireCode": termination.wire_code,
                "shutdownReason": termination.shutdown_reason,
                "reason": termination.reason,
                "sessionAlive": termination.session_alive,
                "extendedCode": termination.extended_code,
                "resumable": resumable,
                "disposition": termination.disposition(),
            });
            emit_nvst_terminal_with_termination(
                output,
                lifecycle,
                generation,
                resources,
                "server-terminated",
                message,
                termination,
            )
        }
        NvstReceiveEvent::Cursor(bytes) => {
            resources.apply_cursor(pending_control_output.start_id.clone(), bytes);
            false
        }
        NvstReceiveEvent::CursorCapture(composited) => {
            pending_control_output.pending = Some(composited);
            flush_control_output(output, lifecycle, generation, pending_control_output);
            false
        }
        NvstReceiveEvent::Dropped(
            NvstDropReason::AwaitingStartOfFrame
            | NvstDropReason::StaleRtpPacket { .. }
            | NvstDropReason::DuplicateRtpPacket { .. },
        ) => {
            // These are expected while a packet-gap recovery waits for the
            // requested keyframe. Logging every following datagram can flood
            // stdout and steal time from the receive/decode threads.
            false
        }
        NvstReceiveEvent::Dropped(reason) => {
            let _ = output.send(event(
                "log",
                json!({ "level": "debug", "message": format!("Dropped NVST datagram: {reason:?}") }),
            ));
            false
        }
        NvstReceiveEvent::Frame(_) => false,
    }
}

fn attempt_nvst_recovery<R: NvstSessionResources>(
    output: &EventSender,
    lifecycle: &Mutex<Lifecycle>,
    generation: u64,
    resources: &R,
    recovery_attempts: &mut usize,
    reason: String,
) -> bool {
    if *recovery_attempts >= NVST_RECOVERY_ATTEMPT_LIMIT {
        return emit_nvst_terminal(
            output,
            lifecycle,
            generation,
            resources,
            "nvst-recovery-exhausted",
            format!("NVST recovery failed after one attempt: {reason}"),
        );
    }

    *recovery_attempts += 1;
    resources.cut_recording(RecordingCutReason::Interrupted);
    resources.request_keyframe();
    if let Err(recovery_error) = resources.recover() {
        return emit_nvst_terminal(
            output,
            lifecycle,
            generation,
            resources,
            "nvst-recovery-failed",
            format!("NVST recovery could not be started: {recovery_error}"),
        );
    }
    let _ = output.send(event(
        "log",
        json!({
            "level": "warn",
            "message": format!("Attempting bounded NVST recovery with a fresh keyframe: {reason}")
        }),
    ));
    false
}

fn emit_nvst_terminal<R: NvstSessionResources>(
    output: &EventSender,
    lifecycle: &Mutex<Lifecycle>,
    generation: u64,
    resources: &R,
    code: &str,
    message: String,
) -> bool {
    emit_nvst_terminal_with_termination(
        output,
        lifecycle,
        generation,
        resources,
        code,
        message,
        json!({"source":"nvst-transport","code":code,"resumable":null}),
    )
}

fn emit_nvst_terminal_with_termination<R: NvstSessionResources>(
    output: &EventSender,
    lifecycle: &Mutex<Lifecycle>,
    generation: u64,
    resources: &R,
    code: &str,
    message: String,
    termination: Value,
) -> bool {
    {
        let mut lifecycle = lock_lifecycle(lifecycle);
        if lifecycle.generation != generation || lifecycle.context.is_none() {
            return true;
        }
        lifecycle.context = None;
        lifecycle.state = State::Idle;
    }
    resources.stop();
    opennow_streamer_protocol::log::log_line("WARN", "transport", &format!("{code}: {message}"));
    let _ = output.send_terminal(event(
        "error",
        json!({ "code": code, "message": &message, "termination": &termination }),
    ));
    let _ = output.send_terminal(event(
        "status",
        json!({ "status": "stopped", "message": message, "termination": termination }),
    ));
    true
}

fn frame_stage_timings_event(timings: Option<FrameStageTimings>) -> Value {
    let Some(timings) = timings else {
        return Value::Null;
    };
    let stage = |summary: Option<opennow_streamer_transport::StageSummary>| match summary {
        Some(summary) => json!({
            "p50": summary.p50_ms,
            "p95": summary.p95_ms,
            "max": summary.max_ms,
        }),
        None => Value::Null,
    };
    json!({
        "deliveryToAdmissionMs": stage(timings.delivery_to_admission),
        "admissionToControlQueueMs": stage(timings.admission_to_control_queue),
        "assembledToControlQueueMs": stage(timings.assembled_to_control_queue),
        "deliveryWindowSamples": timings.delivery_window_samples,
        "ackWindowSamples": timings.ack_window_samples,
        "assembledFramesTotal": timings.assembled_frames_total,
        "admittedFramesTotal": timings.admitted_frames_total,
        "queuedAckFramesTotal": timings.queued_ack_frames_total,
        "undeliveredFramesTotal": timings.undelivered_frames_total,
        "pendingDeliveries": timings.pending_deliveries,
        "unmatchedDeliveries": timings.unmatched_deliveries,
        "unmatchedAdmissions": timings.unmatched_admissions,
    })
}

fn decode_progress_stage_name(stage: DecodeProgressStage) -> &'static str {
    match stage {
        DecodeProgressStage::Tracking => "tracking",
        DecodeProgressStage::KeyframePending => "keyframe-pending",
        DecodeProgressStage::RecoveryRequired => "recovery-required",
    }
}

fn decode_timings_event(timings: Option<DecodeTimingsReport>) -> Value {
    let Some(timings) = timings else {
        return Value::Null;
    };
    let stage = |stage: Option<DecodeStageTimings>| match stage {
        Some(stage) => json!({
            "p50": stage.p50_us as f64 / 1_000.0,
            "p95": stage.p95_us as f64 / 1_000.0,
            "max": stage.max_us as f64 / 1_000.0,
        }),
        None => Value::Null,
    };
    json!({
        "call": stage(timings.call),
        "residence": stage(timings.residence),
        "callWindowSamples": timings.call_window_samples,
        "residenceWindowSamples": timings.residence_window_samples,
        "submissionsTotal": timings.submissions_total,
        "outputsTotal": timings.outputs_total,
        "outputCallsTotal": timings.output_calls_total,
        "inFlight": timings.in_flight,
        "epoch": timings.epoch,
        "unmatchedOutputs": timings.unmatched_outputs,
        "unmatchedSubmissions": timings.unmatched_submissions,
    })
}

struct NvstMediaFeedbackState {
    drop_reports: QueueDropReports,
    recovery_attempts: usize,
    input_origin: Instant,
    input_available: bool,
    mouse_input_timings: MouseInputTimings,
    telemetry_window_started: Instant,
    telemetry_frames: u64,
    telemetry_bytes: u64,
    telemetry_started: bool,
    previous_socket_receive_bytes: u64,
    peak_bitrate_mbps: f64,
    decode_timings: Option<DecodeTimingsReport>,
    decode_progress: DecodeProgressWatchdog,
    decode_recovery_deadline: Option<Instant>,
    transport_frame_progress_stalled: bool,
    last_video_decoder_error: Option<String>,
    start_id: String,
}

impl NvstMediaFeedbackState {
    fn new(input_available: bool) -> Self {
        Self {
            drop_reports: QueueDropReports::new(),
            recovery_attempts: 0,
            input_origin: Instant::now(),
            input_available,
            mouse_input_timings: MouseInputTimings::default(),
            telemetry_window_started: Instant::now(),
            telemetry_frames: 0,
            telemetry_bytes: 0,
            telemetry_started: false,
            previous_socket_receive_bytes: 0,
            peak_bitrate_mbps: 0.0,
            decode_timings: None,
            decode_progress: DecodeProgressWatchdog::default(),
            decode_recovery_deadline: None,
            transport_frame_progress_stalled: false,
            last_video_decoder_error: None,
            start_id: String::new(),
        }
    }
}

fn flush_nvst_telemetry<R: NvstSessionResources>(
    output: &EventSender,
    resources: &R,
    state: &mut NvstMediaFeedbackState,
) {
    let elapsed = state.telemetry_window_started.elapsed();
    if elapsed < TELEMETRY_INTERVAL {
        return;
    }
    if let Some(report) = state.mouse_input_timings.take_report() {
        opennow_streamer_protocol::log::log_async("INFO", "input-timing", &report.to_string());
    }
    let mut payload = media_telemetry(
        elapsed,
        state.telemetry_frames,
        state.telemetry_bytes,
        resources.socket_receive_bytes(),
        &mut state.previous_socket_receive_bytes,
        &mut state.peak_bitrate_mbps,
    );
    let network = resources.network_metrics();
    payload.as_object_mut().unwrap().extend(
        json!({
            "pingMs": resources.ping_ms(),
            "jitterMs": network.map(|metrics| metrics.0),
            "packetLossPercent": network.map(|metrics| metrics.1),
            "frameStageTimings": frame_stage_timings_event(resources.frame_stage_timings()),
            "decodeTimeMs": state.decode_timings.and_then(|timings| timings.call)
                .map(|stage| stage.p50_us as f64 / 1_000.0),
            "decoderResidenceMs": state.decode_timings.and_then(|timings| timings.residence)
                .map(|stage| stage.p50_us as f64 / 1_000.0),
            "decodeTimings": decode_timings_event(state.decode_timings),
            "decodeProgressStage": decode_progress_stage_name(state.decode_progress.stage()),
            "transportFrameProgressStalled": state.transport_frame_progress_stalled,
            "startId": state.start_id,
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let _ = output.send(event("telemetry", payload));
    state.telemetry_window_started = Instant::now();
    state.telemetry_frames = 0;
    state.telemetry_bytes = 0;
}

fn forward_nvst_media_feedback<R: NvstSessionResources>(
    output: &EventSender,
    lifecycle: &Mutex<Lifecycle>,
    generation: u64,
    resources: &R,
    feedback: MediaFeedback,
    state: &mut NvstMediaFeedbackState,
) {
    if let MediaFeedback::QueueDropped { media, count } = feedback {
        state.drop_reports.record(media, count);
        return;
    }
    if lock_lifecycle(lifecycle).generation != generation {
        return;
    }
    match feedback {
        MediaFeedback::VideoFrameAccepted {
            frame_index,
            timestamp,
            clock_rate_hz,
            accepted_at,
            bytes,
            keyframe,
            ..
        } => {
            state.transport_frame_progress_stalled = false;
            if let Some(frame_index) = frame_index {
                resources.observe_video_admission(
                    generation,
                    frame_index,
                    timestamp,
                    clock_rate_hz,
                    accepted_at,
                );
                resources.acknowledge_video_frame(frame_index, bytes);
            }
            if keyframe {
                state.recovery_attempts = 0;
            }
            state.telemetry_frames = state.telemetry_frames.saturating_add(1);
            state.telemetry_bytes = state.telemetry_bytes.saturating_add(u64::from(bytes));
            state.telemetry_started = true;
            flush_nvst_telemetry(output, resources, state);
        }
        MediaFeedback::PlaybackStarted { backend } => {
            let _ = output.send(event(
                "status",
                json!({
                    "event": "first-frame",
                    "backend": backend,
                    "status": "streaming",
                    "message": format!("{backend} presented the first NVST video frame")
                }),
            ));
        }
        MediaFeedback::BackendFallback { from, to, reason } => {
            let _ = output.send(event(
                "log",
                json!({
                    "event": "backend-fallback",
                    "fromBackend": from,
                    "toBackend": to,
                    "reason": reason,
                    "level": "warn",
                    "message": format!("{from} startup failed; using {to}: {reason}")
                }),
            ));
        }
        MediaFeedback::ColorFormatChanged { requested, actual } => {
            let lifecycle = lock_lifecycle(lifecycle);
            if lifecycle.generation != generation {
                return;
            }
            let Some(context) = &lifecycle.context else {
                return;
            };
            let session_id = context.session.session_id.clone();
            drop(lifecycle);
            let _ = output.send(event(
                "log",
                json!({
                    "event": "color-format-changed",
                    "requestedColorQuality": requested.protocol_name(),
                    "actualColorQuality": actual.protocol_name(),
                    "sessionId": session_id,
                    "source": "decoder",
                    "level": if requested == actual { "info" } else { "warn" },
                    "message": if requested == actual {
                        "The decoded video color format matches the requested format"
                    } else {
                        "The decoded video color format differs from the requested format"
                    }
                }),
            ));
        }
        MediaFeedback::RequestKeyframe { reason, .. } => {
            resources.invalidate_presentation();
            resources.request_keyframe();
            let _ = output.send(event(
                "log",
                json!({
                    "event": "keyframe-request",
                    "reason": reason,
                    "level": "info",
                    "message": format!("Requested an NVST video keyframe: {reason}")
                }),
            ));
        }
        MediaFeedback::DecoderError { codec, message } => {
            if codec != "opus" {
                resources.invalidate_presentation();
            }
            let message = format!("{codec} decoder error: {message}");
            state.last_video_decoder_error = Some(message.chars().take(240).collect());
            let _ = output.send(event(
                "error",
                json!({
                    "event": "decoder-error",
                    "codec": codec,
                    "code": "media-decode-error",
                    "message": message
                }),
            ));
        }
        MediaFeedback::AudioDecoderError {
            message,
            consecutive,
        } => {
            let _ = output.send(event(
                "log",
                json!({
                    "event": "decoder-error",
                    "codec": "opus",
                    "consecutive": consecutive,
                    "level": "warn",
                    "message": format!("Opus decoder error: {message}")
                }),
            ));
        }
        MediaFeedback::AudioUnavailable {
            backend,
            reason,
            rejected,
        } => {
            let message = format!("Audio is unavailable for the rest of this session: {reason}");
            opennow_streamer_protocol::log::log_line("WARN", "media-audio", &message);
            let _ = output.send(event(
                "log",
                json!({
                    "event": "audio-unavailable",
                    "backend": backend,
                    "rejectedPackets": rejected,
                    "level": "warn",
                    "message": message
                }),
            ));
        }
        MediaFeedback::OutputError { message } => {
            resources.invalidate_presentation();
            let _ = output.send(event(
                "error",
                json!({ "event": "output-error", "code": "media-output-error", "message": message }),
            ));
        }
        MediaFeedback::DeviceLost {
            subsystem,
            recovered,
            message,
        } => {
            resources.invalidate_presentation();
            let _ = output.send(event(
                "log",
                json!({
                    "event": "device-state",
                    "subsystem": subsystem,
                    "recovered": recovered,
                    "level": if recovered { "info" } else { "warn" },
                    "message": message.unwrap_or_else(|| format!(
                        "{subsystem} device {}",
                        if recovered { "recovered" } else { "was lost" }
                    ))
                }),
            ));
        }
        MediaFeedback::DecodeTimings(timings) => {
            if state
                .decode_timings
                .is_some_and(|previous| previous.epoch != timings.epoch)
            {
                resources.invalidate_presentation();
            }
            state.decode_timings = Some(timings);
            flush_nvst_telemetry(output, resources, state);
        }
        MediaFeedback::QueueDropped { .. } => unreachable!(),
    }
}

#[cfg(test)]
fn forward_nvst_captured_input<R: NvstSessionResources>(
    resources: &R,
    input: CapturedInput,
    state: &NvstMediaFeedbackState,
) -> Result<(), TransportError> {
    if matches!(
        input,
        CapturedInput::Guide
            | CapturedInput::Screenshot
            | CapturedInput::RecordingToggle
            | CapturedInput::Shortcut(_)
    ) {
        return Ok(());
    }
    let timestamp_us = u64::try_from(state.input_origin.elapsed().as_micros()).unwrap_or(u64::MAX);
    if let CapturedInput::Text(text) = input {
        return resources.send_captured_text(text, timestamp_us);
    }
    resources.send_captured_input(captured_input_packet(input, timestamp_us))
}

fn forward_nvst_captured_sample<R: NvstSessionResources>(
    resources: &R,
    sample: &CapturedInputSample,
    state: &mut NvstMediaFeedbackState,
) -> Result<(), TransportError> {
    if matches!(
        sample.input,
        CapturedInput::Guide
            | CapturedInput::Screenshot
            | CapturedInput::RecordingToggle
            | CapturedInput::Shortcut(_)
    ) {
        return Ok(());
    }
    // Bifrost timestamps native input at OS capture, before aggregation and
    // SCTP sending. Keeping that time prevents a delayed queue drain from
    // making a group of older reports look newly generated.
    let captured = sample
        .captured_at
        .checked_duration_since(state.input_origin)
        .unwrap_or_default();
    let timestamp_us = u64::try_from(captured.as_micros()).unwrap_or(u64::MAX);
    if let CapturedInput::Text(text) = &sample.input {
        return resources.send_captured_text(text.clone(), timestamp_us);
    }
    resources.send_captured_input(captured_input_packet(sample.input.clone(), timestamp_us))?;
    state.mouse_input_timings.record(sample, Instant::now());
    Ok(())
}

fn mouse_settings_packet(settings: MouseSettings, state: &NvstMediaFeedbackState) -> Vec<u8> {
    let timestamp_us = u64::try_from(state.input_origin.elapsed().as_micros()).unwrap_or(u64::MAX);
    let mut packet = Vec::with_capacity(20);
    packet.extend_from_slice(&25_u32.to_le_bytes());
    packet.extend_from_slice(&u32::from(settings.acceleration).to_be_bytes());
    packet.extend_from_slice(&settings.speed.to_be_bytes());
    packet.extend_from_slice(&timestamp_us.to_be_bytes());
    packet
}

fn captured_input_packet(input: CapturedInput, timestamp_us: u64) -> Vec<u8> {
    match input {
        CapturedInput::Text(_) => unreachable!("text uses typed transport submission"),
        CapturedInput::Key {
            virtual_key,
            modifiers,
            pressed,
        } => {
            let mut packet = Vec::with_capacity(18);
            packet.extend_from_slice(&(if pressed { 3_u32 } else { 4_u32 }).to_le_bytes());
            packet.extend_from_slice(&virtual_key.to_be_bytes());
            packet.extend_from_slice(&modifiers.to_be_bytes());
            packet.extend_from_slice(&0_u16.to_be_bytes());
            packet.extend_from_slice(&timestamp_us.to_be_bytes());
            packet
        }
        CapturedInput::MouseMove { delta_x, delta_y } => {
            let (delta_x, delta_y) = mouse_tuner().apply(delta_x, delta_y);
            let mut packet = Vec::with_capacity(22);
            packet.extend_from_slice(&7_u32.to_le_bytes());
            packet.extend_from_slice(&delta_x.to_be_bytes());
            packet.extend_from_slice(&delta_y.to_be_bytes());
            packet.extend_from_slice(&[0; 6]);
            packet.extend_from_slice(&timestamp_us.to_be_bytes());
            packet
        }
        CapturedInput::MouseAbsolute {
            x,
            y,
            width,
            height,
        } => {
            let mut packet = Vec::with_capacity(26);
            packet.extend_from_slice(&5_u32.to_le_bytes());
            packet.extend_from_slice(&x.to_be_bytes());
            packet.extend_from_slice(&y.to_be_bytes());
            packet.extend_from_slice(&0_u16.to_be_bytes());
            packet.extend_from_slice(&width.to_be_bytes());
            packet.extend_from_slice(&height.to_be_bytes());
            packet.extend_from_slice(&0_u32.to_be_bytes());
            packet.extend_from_slice(&timestamp_us.to_be_bytes());
            packet
        }
        CapturedInput::MouseButton { button, pressed } => {
            let mut packet = Vec::with_capacity(18);
            packet.extend_from_slice(&(if pressed { 8_u32 } else { 9_u32 }).to_le_bytes());
            packet.extend_from_slice(&[button, 0]);
            packet.extend_from_slice(&[0; 4]);
            packet.extend_from_slice(&timestamp_us.to_be_bytes());
            packet
        }
        CapturedInput::MouseWheel { delta_x, delta_y } => {
            let mut packet = Vec::with_capacity(22);
            packet.extend_from_slice(&10_u32.to_le_bytes());
            packet.extend_from_slice(&delta_x.to_be_bytes());
            packet.extend_from_slice(&delta_y.to_be_bytes());
            packet.extend_from_slice(&[0; 6]);
            packet.extend_from_slice(&timestamp_us.to_be_bytes());
            packet
        }
        CapturedInput::Gamepad {
            controller_id,
            bitmap,
            buttons,
            left_trigger,
            right_trigger,
            left_stick_x,
            left_stick_y,
            right_stick_x,
            right_stick_y,
        } => {
            let mut packet = Vec::with_capacity(38);
            packet.extend_from_slice(&12_u32.to_le_bytes());
            packet.extend_from_slice(&26_u16.to_le_bytes());
            packet.extend_from_slice(&u16::from(controller_id & 0x03).to_le_bytes());
            packet.extend_from_slice(&bitmap.to_le_bytes());
            packet.extend_from_slice(&20_u16.to_le_bytes());
            packet.extend_from_slice(&buttons.to_le_bytes());
            packet.extend_from_slice(
                &(u16::from(left_trigger) | (u16::from(right_trigger) << 8)).to_le_bytes(),
            );
            packet.extend_from_slice(&left_stick_x.to_le_bytes());
            packet.extend_from_slice(&left_stick_y.to_le_bytes());
            packet.extend_from_slice(&right_stick_x.to_le_bytes());
            packet.extend_from_slice(&right_stick_y.to_le_bytes());
            packet.extend_from_slice(&0_u16.to_le_bytes());
            packet.extend_from_slice(&85_u16.to_le_bytes());
            packet.extend_from_slice(&0_u16.to_le_bytes());
            packet.extend_from_slice(&timestamp_us.to_le_bytes());
            packet
        }
        CapturedInput::Guide
        | CapturedInput::Screenshot
        | CapturedInput::RecordingToggle
        | CapturedInput::Shortcut(_) => Vec::new(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct InputTuning {
    sensitivity: f64,
    acceleration_percent: f64,
}

impl InputTuning {
    fn new(sensitivity: f64, acceleration_percent: f64) -> Self {
        Self {
            sensitivity: sensitivity.clamp(0.1, 3.0),
            acceleration_percent: acceleration_percent.clamp(1.0, 150.0),
        }
    }

    fn from_environment() -> Self {
        let number = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .unwrap_or(1.0)
        };
        Self::new(
            number("OPENNOW_MOUSE_SENSITIVITY"),
            number("OPENNOW_MOUSE_ACCELERATION"),
        )
    }
}

/// Scales relative mouse motion and carries the fraction a whole-pixel packet cannot hold, so
/// slow movement keeps its speed at any sensitivity.
#[derive(Debug)]
struct MouseTuner {
    tuning: InputTuning,
    remainder: (f64, f64),
}

impl MouseTuner {
    fn new(tuning: InputTuning) -> Self {
        Self {
            tuning,
            remainder: (0.0, 0.0),
        }
    }

    fn apply(&mut self, delta_x: i16, delta_y: i16) -> (i16, i16) {
        let tuning = self.tuning;
        if tuning.sensitivity == 1.0 && tuning.acceleration_percent <= 1.0 {
            return (delta_x, delta_y);
        }
        let mut x = f64::from(delta_x) * tuning.sensitivity;
        let mut y = f64::from(delta_y) * tuning.sensitivity;
        if tuning.acceleration_percent > 1.0 {
            let speed = x.hypot(y);
            let strength = (tuning.acceleration_percent - 1.0) / 149.0;
            // Match the legacy client curve: preserve low-speed precision and cap
            // the maximum turn boost at 60% for the 150% setting.
            let factor = 1.0 + (0.6 * strength).min(speed / 50.0 * strength);
            x *= factor;
            y *= factor;
        }
        let whole = |value: f64, remainder: &mut f64| {
            let value = value + *remainder;
            let sent = value
                .trunc()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX));
            *remainder = (value - sent).clamp(-1.0, 1.0);
            sent as i16
        };
        (
            whole(x, &mut self.remainder.0),
            whole(y, &mut self.remainder.1),
        )
    }
}

fn mouse_tuner() -> MutexGuard<'static, MouseTuner> {
    static TUNER: OnceLock<Mutex<MouseTuner>> = OnceLock::new();
    TUNER
        .get_or_init(|| Mutex::new(MouseTuner::new(InputTuning::from_environment())))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn media_stream_config(context: &SessionContext) -> MediaStreamConfig {
    let codec_name = context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("codec"))
        .and_then(Value::as_str)
        .or_else(|| context.settings.get("codec").and_then(Value::as_str))
        .unwrap_or("H264");
    let codec = match codec_name.trim().to_ascii_uppercase().as_str() {
        "H265" | "HEVC" => MediaVideoCodec::H265,
        "AV1" => MediaVideoCodec::Av1,
        _ => MediaVideoCodec::H264,
    };
    let color_quality_name = context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("colorQuality"))
        .and_then(Value::as_str)
        .or_else(|| context.settings.get("colorQuality").and_then(Value::as_str))
        .unwrap_or("8bit_420");
    let color_quality = match color_quality_name.trim().to_ascii_lowercase().as_str() {
        "8bit_444" if codec == MediaVideoCodec::H265 => MediaColorQuality::EightBit444,
        "10bit_420" if codec != MediaVideoCodec::H264 => MediaColorQuality::TenBit420,
        "10bit_444" if codec == MediaVideoCodec::H265 => MediaColorQuality::TenBit444,
        "10bit_444" if codec == MediaVideoCodec::Av1 => MediaColorQuality::TenBit420,
        _ => MediaColorQuality::EightBit420,
    };
    let resolution = context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("resolution"))
        .and_then(Value::as_str)
        .or_else(|| context.settings.get("resolution").and_then(Value::as_str))
        .and_then(|value| {
            let lowercase = value.to_ascii_lowercase();
            let (width, height) = lowercase.split_once('x')?;
            Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?))
        })
        .filter(|(width, height)| (48..=4096).contains(width) && (48..=2304).contains(height))
        .unwrap_or((1920, 1080));
    let fps = context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("fps"))
        .or_else(|| context.settings.get("fps"))
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(60)
        .clamp(1, MAX_STREAM_FPS);
    let bitrate_mbps = context
        .settings
        .get("maxBitrateMbps")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .unwrap_or(75.0)
        .clamp(0.22, 200.0);
    let bitrate_bps = (bitrate_mbps * 1_000_000.0)
        .round()
        .clamp(1.0, f64::from(u32::MAX)) as u32;
    let requested_cloud_gsync = match context
        .settings
        .get("nativeCloudGsyncMode")
        .and_then(Value::as_str)
        .unwrap_or("auto")
    {
        "disabled" => false,
        "forced" => true,
        _ => context
            .settings
            .get("enableCloudGsync")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    // `enableCloudGsync` is the resolved client request, but CloudMatch may
    // explicitly reject it in the finalized profile. Never switch Linux into
    // unthrottled VRR pacing when the server negotiated the feature off.
    let negotiated_cloud_gsync = context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("enableCloudGsync"))
        .and_then(Value::as_bool);
    let cloud_gsync = requested_cloud_gsync && negotiated_cloud_gsync.unwrap_or(true);
    let hdr = context
        .session
        .extra
        .get("negotiatedStreamProfile")
        .and_then(|profile| profile.get("enableHdr"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    MediaStreamConfig {
        codec,
        color_quality,
        hdr,
        width: resolution.0,
        height: resolution.1,
        fps,
        bitrate_bps,
        cloud_gsync,
        shortcuts: StreamShortcutBindings::from_json(&context.shortcuts),
    }
}

fn consume_encoded_media(
    output: &EventSender,
    receiver: Receiver<EncodedMediaFrame>,
    sink: MediaSink,
    presentation: Arc<PresentationTimingState>,
    generation: u64,
) {
    let mut video = 0_u64;
    let mut audio = 0_u64;
    let mut keyframes = 0_u64;
    let mut dropped = 0_u64;
    let mut paused = 0_u64;
    let origin = Instant::now();
    let mut last_report = origin;
    opennow_streamer_protocol::log::log_line(
        "INFO",
        "media-ingress",
        "consumer started; awaiting assembled media",
    );
    loop {
        if last_report.elapsed() >= Duration::from_secs(10) {
            opennow_streamer_protocol::log::log_async(
                "INFO",
                "media-ingress",
                &format!(
                    "elapsed_ms={} video={video} audio={audio} keyframes={keyframes} dropped={dropped} paused={paused}",
                    origin.elapsed().as_millis()
                ),
            );
            last_report = Instant::now();
        }
        let frame = match receiver.recv_timeout(Duration::from_millis(250)) {
            Ok(frame) => frame,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if frame.codec.eq_ignore_ascii_case("opus") {
            audio += 1;
        } else {
            video += 1;
        }
        if frame.keyframe {
            keyframes += 1;
        }
        if video == 1 && !frame.codec.eq_ignore_ascii_case("opus") {
            opennow_streamer_protocol::log::log_line(
                "INFO",
                "media-ingress",
                &format!(
                    "first assembled video bytes={} keyframe={} contiguous={} elapsed_ms={}",
                    frame.payload.len(),
                    frame.keyframe,
                    frame.contiguous,
                    origin.elapsed().as_millis()
                ),
            );
        }
        let codec = if frame.codec.eq_ignore_ascii_case("h264") {
            MediaCodec::H264
        } else if frame.codec.eq_ignore_ascii_case("h265")
            || frame.codec.eq_ignore_ascii_case("hevc")
        {
            MediaCodec::H265
        } else if frame.codec.eq_ignore_ascii_case("av1") {
            MediaCodec::Av1
        } else if frame.codec.eq_ignore_ascii_case("opus") {
            MediaCodec::Opus {
                channels: frame.channels.unwrap_or(2).clamp(1, 2),
            }
        } else {
            MediaCodec::Unsupported(frame.codec)
        };
        let video_frame = matches!(codec, MediaCodec::H264 | MediaCodec::H265 | MediaCodec::Av1);
        if video_frame {
            if !frame.contiguous {
                presentation.invalidate_generation(generation);
            }
            presentation.register_source(
                generation,
                frame.frame_index,
                frame.rtp_timestamp,
                frame.clock_rate_hz,
                frame.sender_timing,
                Instant::now(),
            );
        }
        match sink.push(EncodedFrame {
            mid: frame.mid,
            codec,
            data: frame.payload,
            frame_index: frame.frame_index,
            timestamp: frame.rtp_timestamp,
            clock_rate_hz: frame.clock_rate_hz,
            keyframe: frame.keyframe,
            contiguous: frame.contiguous,
            ssrc: frame.ssrc,
        }) {
            PushOutcome::Unsupported => {
                dropped += 1;
                let _ = output.send(event(
                    "log",
                    json!({
                        "level": "warn",
                        "message": "Dropping a frame for a codec not built into native streamer v2"
                    }),
                ));
            }
            PushOutcome::Closed => {
                if video_frame {
                    presentation.invalidate_generation(generation);
                }
                break;
            }
            PushOutcome::DroppedOldest => {
                if video_frame {
                    presentation.invalidate_generation(generation);
                }
                dropped += 1;
            }
            PushOutcome::Paused => {
                if video_frame {
                    presentation.invalidate_generation(generation);
                }
                paused += 1;
            }
            PushOutcome::Queued => {}
        }
    }
    opennow_streamer_protocol::log::log_line(
        "INFO",
        "media-ingress",
        &format!(
            "consumer stopped elapsed_ms={} video={video} audio={audio} keyframes={keyframes} dropped={dropped} paused={paused}",
            origin.elapsed().as_millis()
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;

    fn command(value: Value) -> Command {
        serde_json::from_value(value).expect("command")
    }

    #[test]
    fn media_consumer_registers_sender_timing_only_for_identified_video_sources() {
        use presentation_timing::{PresentationTimestampPrecision, SenderFrameTiming};
        for (codec, frame_index, raw, recognized) in [
            ("opus", Some(99), Some(SenderFrameTiming::default()), false),
            ("h264", None, None, false),
            ("h264", Some(99), None, false),
            ("h264", Some(99), Some(SenderFrameTiming::default()), true),
        ] {
            let (host, runtime) = opennow_streamer_platform::create_test_runtime();
            let (feedback, _feedback_receiver) = mpsc::channel();
            let session = runtime
                .start(feedback, MediaStreamConfig::default())
                .unwrap();
            let (events, _events_receiver) = mpsc::channel();
            let (sender, receiver) = mpsc::sync_channel(1);
            let presentation = Arc::new(PresentationTimingState::default());
            presentation.activate(7, 120, false, 0, false);
            sender
                .send(EncodedMediaFrame {
                    mid: "fixture".to_owned(),
                    codec: codec.to_owned(),
                    payload: Arc::from([0_u8; 4]),
                    frame_index,
                    sender_timing: raw,
                    rtp_timestamp: 90_000,
                    clock_rate_hz: 90_000,
                    channels: Some(2),
                    received_at_us: 0,
                    keyframe: true,
                    contiguous: true,
                    ssrc: Some(1),
                })
                .unwrap();
            drop(sender);
            consume_encoded_media(
                &EventSender::unbounded(events),
                receiver,
                session.sink(),
                Arc::clone(&presentation),
                7,
            );
            let config = presentation.config();
            let source = presentation.lookup_source(
                7,
                config.scene_epoch,
                1_000_000_000,
                PresentationTimestampPrecision::Linux,
                Instant::now(),
            );
            assert_eq!(
                source.is_some(),
                recognized,
                "{codec} {frame_index:?} {raw:?}"
            );
            if let Some(source) = source {
                assert_eq!(source.frame_index, 99);
                assert_eq!(source.timing.capture_time_us, 0);
                assert_eq!(config.sender_pacing, 1);
            }
            if codec == "opus" {
                assert_eq!(config.sender_pacing, 0);
            }
            session.stop();
            runtime.shutdown();
            drop(host);
        }
    }

    #[test]
    fn lifecycle_events_keep_the_session_that_created_the_sender() {
        let (sender, receiver) = mpsc::channel();
        let base = EventSender::unbounded(sender);
        let old = base.for_session("old-start");
        let current = old.for_session("new-start");
        old.send(event("status", json!({"status":"streaming"})))
            .unwrap();
        current
            .send(event("status", json!({"status":"streaming"})))
            .unwrap();
        old.send_terminal(event("error", json!({"message":"old session ended"})))
            .unwrap();
        current
            .send(event(
                "status",
                json!({"status":"paused","startId":"sender-authored"}),
            ))
            .unwrap();
        current
            .send(event("telemetry", json!({"videoFramesReceived":1})))
            .unwrap();
        assert_eq!(receiver.recv().unwrap()["startId"], "old-start");
        assert_eq!(receiver.recv().unwrap()["startId"], "new-start");
        assert_eq!(receiver.recv().unwrap()["startId"], "old-start");
        assert_eq!(receiver.recv().unwrap()["startId"], "sender-authored");
        assert!(receiver.recv().unwrap().get("startId").is_none());
    }

    #[test]
    fn bounded_lifecycle_sender_scopes_normal_and_terminal_delivery() {
        let (sender, receiver) = mpsc::sync_channel(2);
        let sender = EventSender::bounded(sender).for_session("bounded-start");
        sender
            .send(event("status", json!({"status":"streaming"})))
            .unwrap();
        sender
            .send_terminal(event("status", json!({"status":"stopped"})))
            .unwrap();
        assert_eq!(receiver.recv().unwrap()["startId"], "bounded-start");
        assert_eq!(receiver.recv().unwrap()["startId"], "bounded-start");
    }

    #[test]
    fn replay_clip_commands_complete_asynchronously_with_correlated_success_and_failure() {
        let (host, runtime) = opennow_streamer_platform::create_test_runtime();
        let (events, received) = std::sync::mpsc::channel();
        let mut engine = Engine::with_media_runtime(events, runtime.clone());
        let (feedback, _feedback_receiver) = std::sync::mpsc::channel();
        let session = runtime
            .start(feedback, MediaStreamConfig::default())
            .unwrap();
        session.control().start_replay(
            ReplayBufferConfig::from_settings(&json!({"replayBufferEnabled":true})),
            Arc::clone(&engine.replay_budget),
        );
        let sink = session.sink();
        engine.media_session = Some(session);
        lock_lifecycle(&engine.lifecycle).state = State::Connected;
        let directory = std::env::temp_dir().join(format!(
            "opennow-engine-clip-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        for (id, timestamp, data, expected_state) in [
            (
                "saved",
                90_000,
                vec![
                    0, 0, 0, 1, 0x67, 0x64, 0x00, 0x28, 0xde, 0xad, 0, 0, 0, 1, 0x68, 0xee, 0x3c,
                    0x80, 0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00, 0x10,
                ],
                "saved",
            ),
            ("failed", 180_000, vec![0, 0, 0, 1, 0x65], "failed"),
        ] {
            sink.push(EncodedFrame {
                mid: "video".to_owned(),
                codec: MediaCodec::H264,
                data: Arc::from(data),
                frame_index: Some(1),
                timestamp,
                clock_rate_hz: 90_000,
                keyframe: true,
                contiguous: true,
                ssrc: None,
            });
            let path = directory.join(format!("{id}.mkv"));
            let (responses, _) = engine.handle(command(
                json!({"id":id,"type":"clip-save","outputPath":path}),
            ));
            assert_eq!(responses[0]["type"], "clip-saving");
            assert_eq!(responses[0]["path"], json!(path));
            let completion = received.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(completion["type"], "clip-state");
            assert_eq!(completion["requestId"], id);
            assert_eq!(completion["state"], expected_state);
            assert_eq!(completion["path"], json!(path));
            assert!(completion["message"].is_string());
            assert_eq!(path.exists(), expected_state == "saved");
            engine.clip_worker.take().unwrap().join().unwrap();
        }
        engine.stop("test complete");
        runtime.shutdown();
        host.join().unwrap();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn replay_commands_fail_closed_and_stop_cancels_without_waiting_for_export() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let path = std::env::temp_dir().join("opennow-command-test.mkv");
        let (responses, _) = engine.handle(command(
            json!({"id":"disabled","type":"clip-save","outputPath":path}),
        ));
        assert_eq!(responses[0]["code"], "replay-not-enabled");
        let (responses, _) = engine.handle(command(
            json!({"id":"invalid","type":"clip-save","outputPath":"relative.mkv"}),
        ));
        assert_eq!(responses[0]["code"], "invalid-clip-output");
        let (release, blocked) = std::sync::mpsc::channel();
        engine.clip_worker = Some(thread::spawn(move || {
            let _ = blocked.recv();
        }));
        engine.clip_cancelled.store(false, Ordering::Release);
        let (responses, _) = engine.handle(command(
            json!({"id":"busy","type":"clip-save","outputPath":path}),
        ));
        assert_eq!(responses[0]["code"], "clip-already-saving");
        let (responses, _) = engine.handle(command(json!({"id":"stop","type":"replay-stop"})));
        assert_eq!(responses[0]["type"], "replay-stopped");
        assert!(engine.clip_cancelled.load(Ordering::Acquire));
        assert!(!engine.clip_worker.as_ref().unwrap().is_finished());
        assert!(receiver.try_recv().is_err());
        release.send(()).unwrap();
        engine.clip_worker.take().unwrap().join().unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        forward_shortcut_action(
            &EventSender::unbounded(sender),
            None,
            StreamShortcutAction::SaveClip,
        );
        let action = receiver.recv().unwrap();
        assert_eq!(action["type"], "shortcut-action");
        assert_eq!(action["action"], "save-clip");
    }

    fn synthetic_context(session_id: &str, ice_servers: Value) -> Value {
        json!({
            "session": {
                "sessionId": session_id,
                "serverIp": "127-0-0-1.synthetic.invalid",
                "iceServers": ice_servers,
                "mediaConnectionInfo": {
                    "ip": "127-0-0-1.media.synthetic.invalid",
                    "port": 18_784,
                    "usage": 17
                },
                "syntheticExtension": "preserved"
            },
            "settings": { "codec": "H264", "fps": 60 },
            "shortcuts": { "stopStream": "Ctrl+Shift+Q" },
            "syntheticContextExtension": true
        })
    }

    fn lifecycle_state(engine: &Engine) -> State {
        lock_lifecycle(&engine.lifecycle).state
    }

    #[test]
    fn audio_mute_without_playback_runtime_fails_without_changing_lifecycle() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let (responses, keep_running) = engine.handle(command(json!({
            "type": "setAudioMuted", "id": "mute", "muted": true
        })));
        assert!(keep_running);
        assert_eq!(responses[0]["type"], "error");
        assert_eq!(responses[0]["id"], "mute");
        assert_eq!(responses[0]["code"], "unsupported-command");
        assert_eq!(lifecycle_state(&engine), State::Idle);
    }

    #[test]
    fn audio_devices_without_runtime_returns_correlated_error() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let (responses, keep_running) =
            engine.handle(command(json!({"type": "audioDevices", "id": "audio"})));
        assert!(keep_running);
        assert_eq!(responses[0]["type"], "error");
        assert_eq!(responses[0]["id"], "audio");
        assert_eq!(responses[0]["code"], "audio-devices-unavailable");
        assert_eq!(lifecycle_state(&engine), State::Idle);
    }

    #[test]
    fn start_rejects_invalid_audio_output_before_changing_state() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        for value in [json!(1), json!(null), json!("a\0b"), json!("é".repeat(513))] {
            let mut context = synthetic_context("audio-test", json!([]));
            context["settings"]["audioOutputDevice"] = value;
            let (responses, _) = engine.handle(command(
                json!({"type": "start", "id": "audio", "context": context}),
            ));
            assert_eq!(responses[0]["code"], "invalid-context");
            assert_eq!(lifecycle_state(&engine), State::Idle);
        }
    }

    #[test]
    fn irrelevant_cloudmatch_connections_do_not_reject_a_valid_media_endpoint() {
        let mut context = synthetic_context("seat", json!([]));
        context["session"]["connectionInfo"] = json!([
            {"usage":15,"ip":"unused.example","port":0},
            {"usage":14,"ip":"signaling.example","port":322}
        ]);
        context["session"]["mediaConnectionInfo"] =
            json!({"ip":"203.0.113.20","port":5004,"usage":17});
        let context: SessionContext = serde_json::from_value(context).unwrap();
        assert!(validate_context(&context, "start").is_ok());

        let mut invalid_media = context;
        invalid_media
            .session
            .media_connection_info
            .as_mut()
            .unwrap()
            .port = 0;
        assert_eq!(
            validate_context(&invalid_media, "start").unwrap_err()["code"],
            "invalid-context"
        );
    }

    #[test]
    fn shell_shortcuts_emit_typed_actions() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        forward_shortcut_action(&sender, None, StreamShortcutAction::ToggleStats);
        let action = receiver.recv().expect("stats shortcut action");
        assert_eq!(action["type"], "shortcut-action");
        assert_eq!(action["action"], "toggle-stats");

        forward_shortcut_action(&sender, None, StreamShortcutAction::ToggleFullscreen);
        let action = receiver.recv().expect("fullscreen shortcut action");
        assert_eq!(action["type"], "shortcut-action");
        assert_eq!(action["action"], "toggle-fullscreen");
    }

    #[test]
    fn legacy_stats_toggle_routes_to_the_shell_without_native_rendering() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let (responses, keep_running) = engine.handle(command(json!({
            "id": "stats",
            "type": "stats-toggle"
        })));

        assert!(keep_running);
        assert_eq!(responses[0]["type"], "ok");
        assert_eq!(responses[1]["type"], "shortcut-action");
        assert_eq!(responses[1]["action"], "toggle-stats");
        assert_eq!(responses[1]["source"], "command");
    }

    #[test]
    fn legacy_fullscreen_toggle_routes_to_the_shell_without_native_mutation() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let (responses, keep_running) = engine.handle(command(json!({
            "id": "fullscreen",
            "type": "fullscreen-toggle"
        })));

        assert!(keep_running);
        assert_eq!(responses[0]["type"], "ok");
        assert_eq!(responses[1]["type"], "shortcut-action");
        assert_eq!(responses[1]["action"], "toggle-fullscreen");
        assert_eq!(responses[1]["source"], "command");
    }

    fn unused_udp_port() -> u16 {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("ephemeral UDP port");
        let port = socket.local_addr().expect("socket address").port();
        drop(socket);
        port
    }

    #[derive(Default)]
    struct TestNvstResources {
        rumble: Arc<Mutex<[Option<NvstControllerRumble>; 4]>>,
        ping_ms: Option<f64>,
        socket_bytes: Option<Arc<AtomicU64>>,
        frame_stage_timings: Option<FrameStageTimings>,
        decode_progress_policy: Option<DecodeProgressPolicy>,
        keyframe_requests: Arc<AtomicUsize>,
        recording_cuts: Mutex<Vec<RecordingCutReason>>,
        acknowledged_frames: AtomicUsize,
        acknowledged_frame_data: Mutex<Vec<(u32, u32)>>,
        recoveries: Arc<AtomicUsize>,
        stops: AtomicUsize,
        captured_inputs: Mutex<Vec<Vec<u8>>>,
        input_not_ready: Arc<AtomicUsize>,
        input_closed: bool,
        input_sent: Option<Sender<Vec<u8>>>,
    }

    impl NvstSessionResources for TestNvstResources {
        fn take_rumble(&self) -> ([Option<NvstControllerRumble>; 4], usize) {
            (std::mem::take(&mut *self.rumble.lock().unwrap()), 0)
        }
        fn ping_ms(&self) -> Option<f64> {
            self.ping_ms
        }

        fn socket_receive_bytes(&self) -> Option<u64> {
            self.socket_bytes
                .as_ref()
                .map(|bytes| bytes.load(Ordering::Relaxed))
        }

        fn frame_stage_timings(&self) -> Option<FrameStageTimings> {
            self.frame_stage_timings
        }

        fn decode_progress_policy(&self) -> DecodeProgressPolicy {
            self.decode_progress_policy
                .unwrap_or_else(|| DecodeProgressPolicy {
                    stall: Duration::from_millis(nvst_rtsp::VIDEO_TIMEOUT_MS),
                    keyframe_grace: Duration::from_millis(nvst_rtsp::VIDEO_TIMEOUT_MS),
                    recovery_grace: Duration::from_millis(nvst_rtsp::VIDEO_TIMEOUT_MS),
                })
        }

        fn request_keyframe(&self) {
            self.keyframe_requests.fetch_add(1, Ordering::Relaxed);
        }

        fn cut_recording(&self, reason: RecordingCutReason) {
            self.recording_cuts.lock().unwrap().push(reason);
        }

        fn acknowledge_video_frame(&self, frame_index: u32, bytes: u32) {
            self.acknowledged_frames.fetch_add(1, Ordering::Relaxed);
            self.acknowledged_frame_data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((frame_index, bytes));
        }

        fn send_captured_input(&self, bytes: Vec<u8>) -> Result<(), TransportError> {
            if self.input_closed {
                return Err(TransportError::Closed);
            }
            let mut remaining = self.input_not_ready.load(Ordering::Acquire);
            while remaining != 0 {
                match self.input_not_ready.compare_exchange_weak(
                    remaining,
                    remaining - 1,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => return Err(TransportError::InputNotReady),
                    Err(current) => remaining = current,
                }
            }
            if let Some(sent) = &self.input_sent {
                let _ = sent.send(bytes.clone());
            }
            self.captured_inputs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(bytes);
            Ok(())
        }

        fn apply_cursor(&self, _start_id: String, _bytes: Vec<u8>) {}

        fn send_captured_text(
            &self,
            text: opennow_streamer_protocol::text_input::UnicodeText,
            _timestamp_us: u64,
        ) -> Result<(), TransportError> {
            self.captured_inputs
                .lock()
                .unwrap()
                .push(text.as_str().as_bytes().to_vec());
            Ok(())
        }

        fn recover(&self) -> Result<(), String> {
            self.recoveries.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }

        fn stop(&self) {
            self.stops.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn connected_lifecycle() -> Mutex<Lifecycle> {
        Mutex::new(Lifecycle {
            state: State::Connected,
            context: Some(
                serde_json::from_value(synthetic_context("nvst-recovery", json!([])))
                    .expect("session context"),
            ),
            generation: 7,
        })
    }

    mod server_control_tests {
        include!("nvst_server_control_tests.rs");
    }

    #[test]
    fn decoder_keyframe_feedback_routes_to_nvst_pli_handle() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);

        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::RequestKeyframe {
                mid: "nvst-video-0".to_owned(),
                reason: "decoder reference loss".to_owned(),
            },
            &mut state,
        );

        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 1);
        let message = receiver.recv().expect("keyframe log");
        assert_eq!(message["type"], "log");
        assert!(
            message["message"]
                .as_str()
                .is_some_and(|message| message.contains("decoder reference loss"))
        );
    }

    #[test]
    fn audio_decode_feedback_stays_non_fatal_and_audio_scoped() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);

        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::AudioDecoderError {
                message: "corrupted stream".to_owned(),
                consecutive: 3,
            },
            &mut state,
        );

        let message = receiver.recv().expect("audio decode log");
        assert_eq!(message["type"], "log");
        assert_eq!(message["event"], "decoder-error");
        assert_eq!(message["codec"], "opus");
        assert_eq!(message["level"], "warn");
        assert_eq!(message["consecutive"], 3);
        assert!(
            message["message"]
                .as_str()
                .is_some_and(|message| message.contains("corrupted stream"))
        );

        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::AudioUnavailable {
                backend: "ALSA",
                reason: "audio output was lost".to_owned(),
                rejected: 0,
            },
            &mut state,
        );

        let message = receiver.recv().expect("audio unavailable log");
        assert_eq!(message["type"], "log");
        assert_eq!(message["event"], "audio-unavailable");
        assert_eq!(message["backend"], "ALSA");
        assert_eq!(message["rejectedPackets"], 0);
        assert_eq!(message["level"], "warn");
        assert_eq!(resources.stops.load(Ordering::Relaxed), 0);
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn audio_output_device_loss_feedback_stays_non_fatal() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);

        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::DeviceLost {
                subsystem: "ALSA",
                recovered: false,
                message: Some("Alsa device was lost: Broken pipe (os error 32)".to_owned()),
            },
            &mut state,
        );

        let message = receiver.recv().expect("device state log");
        assert_eq!(message["type"], "log");
        assert_eq!(message["event"], "device-state");
        assert_eq!(message["subsystem"], "ALSA");
        assert_eq!(message["recovered"], false);
        assert_eq!(message["level"], "warn");
        assert_eq!(resources.stops.load(Ordering::Relaxed), 0);
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn color_format_feedback_reports_actual_output_without_restarting_media() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        for generation in [6, 7] {
            forward_nvst_media_feedback(
                &sender,
                &lifecycle,
                generation,
                &resources,
                MediaFeedback::ColorFormatChanged {
                    requested: MediaColorQuality::TenBit444,
                    actual: MediaColorQuality::TenBit420,
                },
                &mut state,
            );
            if generation == 6 {
                assert!(receiver.try_recv().is_err());
            }
        }
        let message = receiver.try_recv().expect("color format notification");
        assert_eq!(message["type"], "log");
        assert_eq!(message["event"], "color-format-changed");
        assert_eq!(message["source"], "decoder");
        assert_eq!(
            message["sessionId"],
            lock_lifecycle(&lifecycle)
                .context
                .as_ref()
                .unwrap()
                .session
                .session_id
        );
        assert_eq!(message["requestedColorQuality"], "10bit_444");
        assert_eq!(message["actualColorQuality"], "10bit_420");
        assert_eq!(message["level"], "warn");
        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::ColorFormatChanged {
                requested: MediaColorQuality::TenBit444,
                actual: MediaColorQuality::TenBit444,
            },
            &mut state,
        );
        let restored = receiver.try_recv().expect("restored color format");
        assert_eq!(restored["actualColorQuality"], "10bit_444");
        assert_eq!(restored["level"], "info");
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 0);
        assert_eq!(resources.recoveries.load(Ordering::Relaxed), 0);
        assert_eq!(resources.stops.load(Ordering::Relaxed), 0);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn accepted_video_keyframe_routes_pacing_feedback_and_resets_recovery_budget() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        state.recovery_attempts = 1;

        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::VideoFrameAccepted {
                frame_index: Some(71),
                timestamp: 90_000,
                clock_rate_hz: 90_000,
                accepted_at: Instant::now(),
                bytes: 1_024,
                keyframe: true,
            },
            &mut state,
        );

        assert_eq!(resources.acknowledged_frames.load(Ordering::Relaxed), 1);
        assert_eq!(
            *resources
                .acknowledged_frame_data
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            [(71, 1_024)]
        );
        assert_eq!(state.recovery_attempts, 0);
    }

    #[test]
    fn accepted_video_frames_emit_bounded_shell_telemetry() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);

        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::VideoFrameAccepted {
                frame_index: Some(72),
                timestamp: 90_000,
                clock_rate_hz: 90_000,
                accepted_at: Instant::now(),
                bytes: 125_000,
                keyframe: false,
            },
            &mut state,
        );

        let telemetry = receiver.recv().expect("stream telemetry");
        assert_eq!(telemetry["type"], "telemetry");
        assert!(
            telemetry["framesPerSecond"]
                .as_f64()
                .is_some_and(|value| value > 0.0)
        );
        assert!(
            telemetry["bitrateMbps"]
                .as_f64()
                .is_some_and(|value| (0.9..=1.0).contains(&value))
        );
        assert_eq!(telemetry["peakBitrateMbps"], telemetry["bitrateMbps"]);
    }

    #[test]
    fn socket_receive_rate_tracks_cumulative_bytes_through_idle_and_reset() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let bytes = Arc::new(AtomicU64::new(50_000));
        let resources = TestNvstResources {
            socket_bytes: Some(Arc::clone(&bytes)),
            ..Default::default()
        };
        let mut state = NvstMediaFeedbackState::new(true);
        state.previous_socket_receive_bytes = resources.socket_receive_bytes().unwrap();
        bytes.store(300_000, Ordering::Relaxed);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(2);
        flush_nvst_telemetry(&sender, &resources, &mut state);
        let first = receiver.recv().unwrap();
        assert!((first["receiveBitrateMbps"].as_f64().unwrap() - 1.0).abs() < 0.01);
        assert_eq!(first["bitrateMbps"], json!(0.0));

        bytes.store(550_000, Ordering::Relaxed);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        flush_nvst_telemetry(&sender, &resources, &mut state);
        let second = receiver.recv().unwrap();
        assert!((second["receiveBitrateMbps"].as_f64().unwrap() - 2.0).abs() < 0.02);

        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        flush_nvst_telemetry(&sender, &resources, &mut state);
        assert_eq!(receiver.recv().unwrap()["receiveBitrateMbps"], json!(0.0));

        bytes.store(100, Ordering::Relaxed);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        flush_nvst_telemetry(&sender, &resources, &mut state);
        assert_eq!(receiver.recv().unwrap()["receiveBitrateMbps"], Value::Null);

        bytes.store(125_100, Ordering::Relaxed);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        flush_nvst_telemetry(&sender, &resources, &mut state);
        assert!(
            (receiver.recv().unwrap()["receiveBitrateMbps"]
                .as_f64()
                .unwrap()
                - 1.0)
                .abs()
                < 0.01
        );

        let mut next_session = NvstMediaFeedbackState::new(true);
        let new_resources = TestNvstResources {
            socket_bytes: Some(Arc::new(AtomicU64::new(0))),
            ..Default::default()
        };
        next_session.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        flush_nvst_telemetry(&sender, &new_resources, &mut next_session);
        assert_eq!(receiver.recv().unwrap()["receiveBitrateMbps"], json!(0.0));
    }

    #[test]
    fn accepted_video_telemetry_preserves_measured_and_unavailable_ping() {
        for ping_ms in [None, Some(0.0), Some(25.5)] {
            let (sender, receiver) = std::sync::mpsc::channel();
            let sender = EventSender::unbounded(sender);
            let resources = TestNvstResources {
                ping_ms,
                ..Default::default()
            };
            let mut state = NvstMediaFeedbackState::new(true);
            state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
            forward_nvst_media_feedback(
                &sender,
                &connected_lifecycle(),
                7,
                &resources,
                MediaFeedback::VideoFrameAccepted {
                    frame_index: Some(72),
                    timestamp: 90_000,
                    clock_rate_hz: 90_000,
                    accepted_at: Instant::now(),
                    bytes: 125_000,
                    keyframe: false,
                },
                &mut state,
            );
            let telemetry = receiver.recv().unwrap();
            assert_eq!(telemetry["type"], "telemetry");
            assert!(telemetry.get("pingMs").is_some());
            assert_eq!(telemetry["pingMs"], json!(ping_ms));
            assert_eq!(telemetry["frameStageTimings"], json!(null));
        }
    }

    #[test]
    fn sanitized_progress_distinguishes_assembly_submission_output_and_restart() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let mut state = NvstMediaFeedbackState::new(true);
        state.start_id = "private-start-id".to_owned();
        for (assembled, submissions, outputs, in_flight, epoch) in [
            (100, 98, 97, 1, 2),
            (200, 98, 97, 1, 2),
            (300, 200, 97, 103, 2),
            (1, 1, 0, 1, 3),
        ] {
            let resources = TestNvstResources {
                frame_stage_timings: Some(FrameStageTimings {
                    assembled_frames_total: assembled,
                    ..Default::default()
                }),
                ..Default::default()
            };
            let now = Instant::now();
            state.telemetry_window_started = now;
            forward_nvst_media_feedback(
                &sender,
                &lifecycle,
                7,
                &resources,
                MediaFeedback::DecodeTimings(DecodeTimingsReport {
                    call: None,
                    residence: None,
                    call_window_samples: 0,
                    residence_window_samples: 0,
                    submissions_total: submissions,
                    outputs_total: outputs,
                    output_calls_total: outputs,
                    last_submission_at: Some(now),
                    last_output_at: (outputs > 0).then_some(now),
                    in_flight,
                    oldest_in_flight_at: Some(now),
                    epoch,
                    epoch_started_at: Some(now),
                    unmatched_outputs: 0,
                    unmatched_submissions: 0,
                }),
                &mut state,
            );
            assert!(receiver.try_recv().is_err());
            state.telemetry_window_started = now - Duration::from_secs(1);
            flush_nvst_telemetry(&sender, &resources, &mut state);
            let summary =
                opennow_streamer_protocol::log::message_summary(&receiver.try_recv().unwrap());
            for field in [
                format!("frameStageTimings.assembledFramesTotal={assembled}"),
                format!("decodeTimings.submissionsTotal={submissions}"),
                format!("decodeTimings.outputsTotal={outputs}"),
                format!("decodeTimings.inFlight={in_flight}"),
                format!("decodeTimings.epoch={epoch}"),
            ] {
                assert!(summary.split(' ').any(|entry| entry == field), "{summary}");
            }
            assert!(!summary.contains("private-start-id"));
        }
    }

    #[test]
    fn sanitized_keyframe_feedback_preserves_only_known_recovery_codes() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        for (reason, expected) in [
            (
                "embedded Linux decoder queue overflow",
                "type=log event=keyframe-request reasonCode=decoder-queue-overflow",
            ),
            (
                "Linux decoder requires a fresh keyframe",
                "type=log event=keyframe-request reasonCode=decoder-reference-required",
            ),
            (
                "private session token https://private.example",
                "type=log event=keyframe-request",
            ),
        ] {
            forward_nvst_media_feedback(
                &sender,
                &lifecycle,
                7,
                &resources,
                MediaFeedback::RequestKeyframe {
                    mid: "private-media-id".to_owned(),
                    reason: reason.to_owned(),
                },
                &mut state,
            );
            assert_eq!(
                opennow_streamer_protocol::log::message_summary(&receiver.try_recv().unwrap()),
                expected
            );
        }
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn telemetry_reports_only_measured_frame_stage_timings() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let resources = TestNvstResources {
            frame_stage_timings: Some(FrameStageTimings {
                delivery_to_admission: Some(opennow_streamer_transport::StageSummary {
                    p50_ms: 3.5,
                    p95_ms: 8.25,
                    max_ms: 11.0,
                }),
                admission_to_control_queue: Some(opennow_streamer_transport::StageSummary {
                    p50_ms: 1.5,
                    p95_ms: 4.0,
                    max_ms: 6.0,
                }),
                assembled_to_control_queue: Some(opennow_streamer_transport::StageSummary {
                    p50_ms: 5.0,
                    p95_ms: 12.0,
                    max_ms: 17.0,
                }),
                delivery_window_samples: 42,
                ack_window_samples: 40,
                assembled_frames_total: 900,
                admitted_frames_total: 897,
                queued_ack_frames_total: 896,
                pending_deliveries: 2,
                unmatched_deliveries: 1,
                unmatched_admissions: 3,
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut state = NvstMediaFeedbackState::new(true);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        forward_nvst_media_feedback(
            &sender,
            &connected_lifecycle(),
            7,
            &resources,
            MediaFeedback::VideoFrameAccepted {
                frame_index: Some(73),
                timestamp: 90_000,
                clock_rate_hz: 90_000,
                accepted_at: Instant::now(),
                bytes: 125_000,
                keyframe: false,
            },
            &mut state,
        );
        let telemetry = receiver
            .try_recv()
            .expect("frame stage telemetry for the completed window");
        let timings = &telemetry["frameStageTimings"];
        assert_eq!(timings["deliveryToAdmissionMs"]["p50"], json!(3.5));
        assert_eq!(timings["deliveryToAdmissionMs"]["p95"], json!(8.25));
        assert_eq!(timings["admissionToControlQueueMs"]["max"], json!(6.0));
        assert_eq!(timings["assembledToControlQueueMs"]["p95"], json!(12.0));
        assert_eq!(timings["deliveryWindowSamples"], json!(42));
        assert_eq!(timings["ackWindowSamples"], json!(40));
        assert_eq!(timings["assembledFramesTotal"], json!(900));
        assert_eq!(timings["admittedFramesTotal"], json!(897));
        assert_eq!(timings["queuedAckFramesTotal"], json!(896));
        assert_eq!(timings["pendingDeliveries"], json!(2));
        assert_eq!(timings["unmatchedDeliveries"], json!(1));
        assert_eq!(timings["unmatchedAdmissions"], json!(3));
    }

    #[test]
    fn decode_timings_feedback_reaches_telemetry_with_totals_and_measured_stages() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        let submitted_at = Instant::now();
        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::DecodeTimings(DecodeTimingsReport {
                call: Some(DecodeStageTimings {
                    p50_us: 2_400,
                    p95_us: 5_000,
                    max_us: 7_500,
                }),
                residence: Some(DecodeStageTimings {
                    p50_us: 9_000,
                    p95_us: 14_000,
                    max_us: 21_000,
                }),
                call_window_samples: 256,
                residence_window_samples: 256,
                submissions_total: 4_096,
                outputs_total: 4_090,
                output_calls_total: 4_090,
                last_submission_at: Some(submitted_at),
                last_output_at: Some(submitted_at),
                in_flight: 0,
                oldest_in_flight_at: None,
                epoch: 0,
                epoch_started_at: None,
                unmatched_outputs: 1,
                unmatched_submissions: 2,
            }),
            &mut state,
        );
        assert!(
            receiver.try_recv().is_err(),
            "timings stay for the next telemetry window"
        );
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::VideoFrameAccepted {
                frame_index: Some(74),
                timestamp: 90_000,
                clock_rate_hz: 90_000,
                accepted_at: Instant::now(),
                bytes: 125_000,
                keyframe: false,
            },
            &mut state,
        );
        let telemetry = receiver
            .try_recv()
            .expect("decode timings telemetry for the completed window");
        assert_eq!(telemetry["decodeTimeMs"], json!(2.4));
        assert_eq!(telemetry["decoderResidenceMs"], json!(9.0));
        let timings = &telemetry["decodeTimings"];
        assert_eq!(timings["call"]["p50"], json!(2.4));
        assert_eq!(timings["call"]["p95"], json!(5.0));
        assert_eq!(timings["residence"]["max"], json!(21.0));
        assert_eq!(timings["callWindowSamples"], json!(256));
        assert_eq!(timings["residenceWindowSamples"], json!(256));
        assert_eq!(timings["submissionsTotal"], json!(4_096));
        assert_eq!(timings["outputsTotal"], json!(4_090));
        assert_eq!(timings["outputCallsTotal"], json!(4_090));
        assert_eq!(timings["unmatchedOutputs"], json!(1));
        assert_eq!(timings["unmatchedSubmissions"], json!(2));
        assert_eq!(timings["inFlight"], json!(0));
        assert_eq!(timings["epoch"], json!(0));
    }

    #[test]
    fn decode_timings_report_input_work_before_any_output() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        let submitted_at = Instant::now();
        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::DecodeTimings(DecodeTimingsReport {
                call: None,
                residence: None,
                call_window_samples: 0,
                residence_window_samples: 0,
                submissions_total: 1,
                outputs_total: 0,
                output_calls_total: 0,
                last_submission_at: Some(submitted_at),
                last_output_at: None,
                in_flight: 1,
                oldest_in_flight_at: Some(submitted_at),
                epoch: 2,
                epoch_started_at: Some(submitted_at),
                unmatched_outputs: 0,
                unmatched_submissions: 0,
            }),
            &mut state,
        );
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        forward_nvst_media_feedback(
            &sender,
            &lifecycle,
            7,
            &resources,
            MediaFeedback::VideoFrameAccepted {
                frame_index: Some(76),
                timestamp: 90_000,
                clock_rate_hz: 90_000,
                accepted_at: Instant::now(),
                bytes: 125_000,
                keyframe: false,
            },
            &mut state,
        );
        let telemetry = receiver
            .try_recv()
            .expect("decode telemetry for outstanding input");
        assert_eq!(telemetry["decodeTimeMs"], json!(null));
        assert_eq!(telemetry["decoderResidenceMs"], json!(null));
        let timings = &telemetry["decodeTimings"];
        assert_eq!(timings["call"], json!(null));
        assert_eq!(timings["residence"], json!(null));
        assert_eq!(timings["submissionsTotal"], json!(1));
        assert_eq!(timings["outputsTotal"], json!(0));
        assert_eq!(timings["inFlight"], json!(1));
        assert_eq!(timings["epoch"], json!(2));
    }

    #[test]
    fn telemetry_publishes_outstanding_decoder_input_without_a_new_accepted_frame() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        let submitted_at = Instant::now();
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        forward_nvst_media_feedback(
            &sender,
            &connected_lifecycle(),
            7,
            &resources,
            MediaFeedback::DecodeTimings(DecodeTimingsReport {
                call: None,
                residence: None,
                call_window_samples: 0,
                residence_window_samples: 0,
                submissions_total: 1,
                outputs_total: 0,
                output_calls_total: 0,
                last_submission_at: Some(submitted_at),
                last_output_at: None,
                in_flight: 1,
                oldest_in_flight_at: Some(submitted_at),
                epoch: 3,
                epoch_started_at: Some(submitted_at),
                unmatched_outputs: 0,
                unmatched_submissions: 0,
            }),
            &mut state,
        );
        let telemetry = receiver
            .try_recv()
            .expect("a decoder hung on its only submission still publishes telemetry");
        assert_eq!(telemetry["type"], json!("telemetry"));
        let timings = &telemetry["decodeTimings"];
        assert_eq!(timings["submissionsTotal"], json!(1));
        assert_eq!(timings["outputsTotal"], json!(0));
        assert_eq!(timings["inFlight"], json!(1));
        assert_eq!(timings["epoch"], json!(3));
        assert_eq!(
            telemetry["decodeTimeMs"],
            json!(null),
            "an unmeasured decode duration stays null instead of zero"
        );
        assert_eq!(telemetry["decoderResidenceMs"], json!(null));
        assert_eq!(
            telemetry["framesPerSecond"],
            json!(0.0),
            "the window truly contained no accepted frames"
        );
        assert_eq!(telemetry["bitrateMbps"], json!(0.0));
        assert_eq!(telemetry["peakBitrateMbps"], json!(0.0));
        forward_nvst_media_feedback(
            &sender,
            &connected_lifecycle(),
            7,
            &resources,
            MediaFeedback::DecodeTimings(DecodeTimingsReport {
                call: None,
                residence: None,
                call_window_samples: 0,
                residence_window_samples: 0,
                submissions_total: 1,
                outputs_total: 0,
                output_calls_total: 0,
                last_submission_at: Some(submitted_at),
                last_output_at: None,
                in_flight: 1,
                oldest_in_flight_at: Some(submitted_at),
                epoch: 3,
                epoch_started_at: Some(submitted_at),
                unmatched_outputs: 0,
                unmatched_submissions: 0,
            }),
            &mut state,
        );
        assert!(
            receiver.try_recv().is_err(),
            "a report inside the open window cannot repeat the previous rates"
        );
    }

    #[test]
    fn telemetry_rates_are_per_window_and_not_repeated_from_a_stale_window() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        forward_nvst_media_feedback(
            &sender,
            &connected_lifecycle(),
            7,
            &resources,
            MediaFeedback::VideoFrameAccepted {
                frame_index: Some(11),
                timestamp: 90_000,
                clock_rate_hz: 90_000,
                accepted_at: Instant::now(),
                bytes: 1_000_000,
                keyframe: false,
            },
            &mut state,
        );
        let measured = receiver.try_recv().expect("frame window telemetry");
        assert!(
            measured["framesPerSecond"].as_f64().expect("rate") > 0.0,
            "a window with an accepted frame reports a measured rate"
        );
        assert!(measured["bitrateMbps"].as_f64().expect("bitrate") > 0.0);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        forward_nvst_media_feedback(
            &sender,
            &connected_lifecycle(),
            7,
            &resources,
            MediaFeedback::DecodeTimings(DecodeTimingsReport {
                call: Some(DecodeStageTimings {
                    p50_us: 2_400,
                    p95_us: 5_000,
                    max_us: 7_500,
                }),
                residence: None,
                call_window_samples: 1,
                residence_window_samples: 0,
                submissions_total: 2,
                outputs_total: 1,
                output_calls_total: 1,
                last_submission_at: Some(Instant::now()),
                last_output_at: Some(Instant::now()),
                in_flight: 0,
                oldest_in_flight_at: None,
                epoch: 0,
                epoch_started_at: None,
                unmatched_outputs: 0,
                unmatched_submissions: 0,
            }),
            &mut state,
        );
        let stalled = receiver.try_recv().expect("decode window telemetry");
        assert_eq!(
            stalled["framesPerSecond"],
            json!(0.0),
            "the refreshed window reports its own frames, not the previous window's rate"
        );
        assert_eq!(stalled["bitrateMbps"], json!(0.0));
        assert_eq!(stalled["decodeTimeMs"], json!(2.4));
        assert_eq!(stalled["decoderResidenceMs"], json!(null));
    }

    #[test]
    fn decode_timings_stay_unavailable_until_the_decoder_reports() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        forward_nvst_media_feedback(
            &sender,
            &connected_lifecycle(),
            7,
            &resources,
            MediaFeedback::VideoFrameAccepted {
                frame_index: Some(75),
                timestamp: 90_000,
                clock_rate_hz: 90_000,
                accepted_at: Instant::now(),
                bytes: 125_000,
                keyframe: false,
            },
            &mut state,
        );
        let telemetry = receiver
            .try_recv()
            .expect("decode telemetry with unavailable stages");
        assert_eq!(telemetry["decodeTimeMs"], json!(null));
        assert_eq!(telemetry["decoderResidenceMs"], json!(null));
        assert_eq!(telemetry["decodeTimings"], json!(null));
        assert_eq!(decode_timings_event(None), json!(null));
    }

    #[test]
    fn frame_stage_timings_event_keeps_unmeasured_stages_null() {
        assert_eq!(frame_stage_timings_event(None), json!(null));
        let timings = frame_stage_timings_event(Some(FrameStageTimings {
            admission_to_control_queue: Some(opennow_streamer_transport::StageSummary {
                p50_ms: 2.0,
                p95_ms: 2.5,
                max_ms: 3.0,
            }),
            ack_window_samples: 1,
            ..Default::default()
        }));
        assert_eq!(timings["deliveryToAdmissionMs"], json!(null));
        assert_eq!(timings["assembledToControlQueueMs"], json!(null));
        assert_eq!(timings["admissionToControlQueueMs"]["p50"], json!(2.0));
        assert_eq!(timings["deliveryWindowSamples"], json!(0));
        assert_eq!(timings["assembledFramesTotal"], json!(0));
        assert_eq!(timings["pendingDeliveries"], json!(0));
    }

    #[test]
    fn active_video_telemetry_requires_a_network_ping_sample() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        let config = parse_nvst_video_handoff(&json!({
            "nvstVideo": {
                "clientUdpPort": socket.local_addr().unwrap().port(),
                "videoPeerIp": "127.0.0.1",
                "videoPeerPort": peer.local_addr().unwrap().port(),
                "srtpAesKeyHex": "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F",
                "srtpSaltHex": "00000000000000009ECA935E",
                "codec": "H264"
            }
        }))
        .unwrap()
        .unwrap();
        let feedback = config.feedback();
        let (media_sender, _media_receiver) = std::sync::mpsc::sync_channel(1);
        let (event_sender, _event_receiver) = std::sync::mpsc::channel();
        let transport = spawn_nvst_udp_receiver_with_socket(
            config,
            media_sender,
            event_sender,
            Some(socket),
            None,
            Arc::new(HidRuntime::new()),
            None,
        )
        .unwrap();
        let resources = ActiveNvstResources {
            bundle: transport.control(),
            mjolnir: None,
            feedback,
            media: None,
        };
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut state = NvstMediaFeedbackState::new(true);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        forward_nvst_media_feedback(
            &EventSender::unbounded(sender),
            &connected_lifecycle(),
            7,
            &resources,
            MediaFeedback::VideoFrameAccepted {
                frame_index: Some(72),
                timestamp: 90_000,
                clock_rate_hz: 90_000,
                accepted_at: Instant::now(),
                bytes: 125_000,
                keyframe: false,
            },
            &mut state,
        );
        let telemetry = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        transport.stop();
        assert_eq!(telemetry["type"], "telemetry");
        assert!(telemetry["framesPerSecond"].as_f64().unwrap() > 0.0);
        assert_eq!(telemetry.get("pingMs"), Some(&Value::Null));
    }

    #[test]
    fn captured_sdl_input_routes_through_the_nvst_input_codec_packet_shape() {
        let resources = TestNvstResources::default();
        let state = NvstMediaFeedbackState::new(true);

        assert!(
            forward_nvst_captured_input(
                &resources,
                CapturedInput::Key {
                    virtual_key: 0x57,
                    modifiers: 0x01,
                    pressed: true,
                },
                &state,
            )
            .is_ok()
        );
        assert!(
            forward_nvst_captured_input(
                &resources,
                CapturedInput::MouseMove {
                    delta_x: -12,
                    delta_y: 34,
                },
                &state,
            )
            .is_ok()
        );
        assert!(
            forward_nvst_captured_input(
                &resources,
                CapturedInput::MouseAbsolute {
                    x: 321,
                    y: 180,
                    width: 1280,
                    height: 720,
                },
                &state,
            )
            .is_ok()
        );

        let inputs = resources
            .captured_inputs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(inputs.len(), 3);
        assert_eq!(u32::from_le_bytes(inputs[0][0..4].try_into().unwrap()), 3);
        assert_eq!(
            u16::from_be_bytes(inputs[0][4..6].try_into().unwrap()),
            0x57
        );
        assert_eq!(
            u16::from_be_bytes(inputs[0][6..8].try_into().unwrap()),
            0x01
        );
        assert_eq!(inputs[0].len(), 18);
        assert_eq!(u32::from_le_bytes(inputs[1][0..4].try_into().unwrap()), 7);
        assert_eq!(i16::from_be_bytes(inputs[1][4..6].try_into().unwrap()), -12);
        assert_eq!(i16::from_be_bytes(inputs[1][6..8].try_into().unwrap()), 34);
        assert_eq!(inputs[1].len(), 22);
        assert_eq!(u32::from_le_bytes(inputs[2][0..4].try_into().unwrap()), 5);
        assert_eq!(u16::from_be_bytes(inputs[2][4..6].try_into().unwrap()), 321);
        assert_eq!(u16::from_be_bytes(inputs[2][6..8].try_into().unwrap()), 180);
        assert_eq!(
            u16::from_be_bytes(inputs[2][10..12].try_into().unwrap()),
            1280
        );
        assert_eq!(
            u16::from_be_bytes(inputs[2][12..14].try_into().unwrap()),
            720
        );
        assert_eq!(inputs[2].len(), 26);
    }

    #[test]
    fn captured_input_preserves_the_os_capture_timestamp() {
        let resources = TestNvstResources::default();
        let input_origin = Instant::now();
        let mut state = NvstMediaFeedbackState::new(true);
        state.input_origin = input_origin;
        forward_nvst_captured_sample(
            &resources,
            &CapturedInputSample {
                input: CapturedInput::MouseMove {
                    delta_x: 1,
                    delta_y: -1,
                },
                captured_at: input_origin + Duration::from_micros(4_242),
            },
            &mut state,
        )
        .expect("captured input");

        let inputs = resources
            .captured_inputs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(
            u64::from_be_bytes(inputs[0][14..22].try_into().unwrap()),
            4_242
        );
    }

    #[test]
    fn captured_input_readiness_races_preserve_order_and_release_without_stopping_media() {
        let (output, received) = mpsc::channel();
        let output = EventSender::unbounded(output);
        let lifecycle = Arc::new(connected_lifecycle());
        let worker_lifecycle = lifecycle.clone();
        let queue = Arc::new(CapturedInputQueue::default());
        let worker_queue = queue.clone();
        let (transport, nvst_events) = mpsc::channel();
        let (input_sent, inputs) = mpsc::channel();
        let input_not_ready = Arc::new(AtomicUsize::new(42));
        let remaining = input_not_ready.clone();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &output,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "input-readiness".to_owned(),
                    nvst_events,
                    media_feedback: None,
                    captured_input: Some(worker_queue),
                    shortcut_runtime: None,
                    transport: TestNvstResources {
                        input_not_ready,
                        input_sent: Some(input_sent),
                        ..TestNvstResources::default()
                    },
                },
            )
        });
        transport.send(NvstReceiveEvent::InputReady(2)).unwrap();
        let event = received.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(event["type"], "input-ready");
        let captured_at = Instant::now();
        for pressed in [true, false] {
            queue.push_sample(CapturedInputSample {
                input: CapturedInput::Key {
                    virtual_key: 0x41,
                    modifiers: 0,
                    pressed,
                },
                captured_at,
            });
        }
        let press = inputs.recv_timeout(Duration::from_secs(3)).unwrap();
        let release = inputs.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(u32::from_le_bytes(press[..4].try_into().unwrap()), 3);
        assert_eq!(u32::from_le_bytes(release[..4].try_into().unwrap()), 4);
        assert_eq!(press[10..18], release[10..18]);
        assert_eq!(remaining.load(Ordering::Acquire), 0);
        assert_eq!(lock_lifecycle(&lifecycle).state, State::Connected);
        lock_lifecycle(&lifecycle).generation += 1;
        worker.join().unwrap();
        assert!(inputs.try_recv().is_err());
        assert!(
            received
                .try_iter()
                .all(|event| event["type"] != "error" && event["type"] != "status")
        );
    }

    #[test]
    fn mouse_settings_send_on_change_and_again_after_input_ready() {
        let (output, _received) = mpsc::channel();
        let output = EventSender::unbounded(output);
        let lifecycle = Arc::new(connected_lifecycle());
        let worker_lifecycle = lifecycle.clone();
        let queue = Arc::new(CapturedInputQueue::default());
        let worker_queue = queue.clone();
        let (transport, nvst_events) = mpsc::channel();
        let (input_sent, inputs) = mpsc::channel();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &output,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "mouse-settings".to_owned(),
                    nvst_events,
                    media_feedback: None,
                    captured_input: Some(worker_queue),
                    shortcut_runtime: None,
                    transport: TestNvstResources {
                        input_sent: Some(input_sent),
                        ..TestNvstResources::default()
                    },
                },
            )
        });
        let settings = |packet: &[u8]| {
            assert_eq!(packet.len(), 20);
            assert_eq!(u32::from_le_bytes(packet[..4].try_into().unwrap()), 25);
            (
                u32::from_be_bytes(packet[4..8].try_into().unwrap()),
                u32::from_be_bytes(packet[8..12].try_into().unwrap()),
            )
        };
        queue.set_mouse_settings(MouseSettings::UNACCELERATED);
        transport.send(NvstReceiveEvent::InputReady(2)).unwrap();
        let first = inputs.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(settings(&first), (0, 10));

        queue.set_mouse_settings(MouseSettings::UNACCELERATED);
        queue.push(CapturedInput::MouseMove {
            delta_x: 1,
            delta_y: 0,
        });
        let motion = inputs.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(u32::from_le_bytes(motion[..4].try_into().unwrap()), 7);

        queue.set_mouse_settings(MouseSettings {
            acceleration: true,
            speed: 14,
        });
        let changed = inputs.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(settings(&changed), (1, 14));

        transport.send(NvstReceiveEvent::InputReady(2)).unwrap();
        let resent = inputs.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(settings(&resent), (1, 14));

        lock_lifecycle(&lifecycle).generation += 1;
        worker.join().unwrap();
        assert!(inputs.try_recv().is_err());
    }

    #[test]
    fn captured_input_closed_transport_still_stops_the_session() {
        let (output, received) = mpsc::channel();
        let output = EventSender::unbounded(output);
        let lifecycle = Arc::new(connected_lifecycle());
        let worker_lifecycle = lifecycle.clone();
        let queue = Arc::new(CapturedInputQueue::default());
        let worker_queue = queue.clone();
        let (transport, nvst_events) = mpsc::channel();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &output,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "input-closed".to_owned(),
                    nvst_events,
                    media_feedback: None,
                    captured_input: Some(worker_queue),
                    shortcut_runtime: None,
                    transport: TestNvstResources {
                        input_closed: true,
                        ..TestNvstResources::default()
                    },
                },
            )
        });
        transport.send(NvstReceiveEvent::InputReady(2)).unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_secs(3)).unwrap()["type"],
            "input-ready"
        );
        queue.push(CapturedInput::Key {
            virtual_key: 0x41,
            modifiers: 0,
            pressed: false,
        });
        let error = received.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(error["type"], "error");
        assert_eq!(error["code"], "native-input-capture-failed");
        worker.join().unwrap();
        assert_eq!(lock_lifecycle(&lifecycle).state, State::Idle);
    }

    #[test]
    fn captured_unicode_text_uses_typed_transport_without_key_expansion() {
        use opennow_streamer_protocol::text_input::TextInputSlot;
        let resources = TestNvstResources::default();
        let mut state = NvstMediaFeedbackState::new(true);
        let text = TextInputSlot::default()
            .submit("é世界🦫".as_bytes())
            .unwrap();
        forward_nvst_captured_sample(
            &resources,
            &CapturedInputSample {
                input: CapturedInput::Text(text),
                captured_at: state.input_origin,
            },
            &mut state,
        )
        .unwrap();
        assert_eq!(
            *resources.captured_inputs.lock().unwrap(),
            vec!["é世界🦫".as_bytes().to_vec()]
        );
    }

    #[test]
    fn captured_gamepad_matches_the_official_38_byte_packet() {
        let packet = captured_input_packet(
            CapturedInput::Gamepad {
                controller_id: 2,
                bitmap: 0x0404,
                buttons: 0x5101,
                left_trigger: 17,
                right_trigger: 231,
                left_stick_x: -12_345,
                left_stick_y: 23_456,
                right_stick_x: -30_000,
                right_stick_y: 30_001,
            },
            0x0102_0304_0506_0708,
        );

        assert_eq!(packet.len(), 38);
        assert_eq!(u32::from_le_bytes(packet[0..4].try_into().unwrap()), 12);
        assert_eq!(u16::from_le_bytes(packet[4..6].try_into().unwrap()), 26);
        assert_eq!(u16::from_le_bytes(packet[6..8].try_into().unwrap()), 2);
        assert_eq!(
            u16::from_le_bytes(packet[8..10].try_into().unwrap()),
            0x0404
        );
        assert_eq!(u16::from_le_bytes(packet[10..12].try_into().unwrap()), 20);
        assert_eq!(
            u16::from_le_bytes(packet[12..14].try_into().unwrap()),
            0x5101
        );
        assert_eq!(
            u16::from_le_bytes(packet[14..16].try_into().unwrap()),
            0xe711
        );
        assert_eq!(
            i16::from_le_bytes(packet[16..18].try_into().unwrap()),
            -12_345
        );
        assert_eq!(
            i16::from_le_bytes(packet[18..20].try_into().unwrap()),
            23_456
        );
        assert_eq!(
            i16::from_le_bytes(packet[20..22].try_into().unwrap()),
            -30_000
        );
        assert_eq!(
            i16::from_le_bytes(packet[22..24].try_into().unwrap()),
            30_001
        );
        assert_eq!(u16::from_le_bytes(packet[26..28].try_into().unwrap()), 85);
        assert_eq!(
            u64::from_le_bytes(packet[30..38].try_into().unwrap()),
            0x0102_0304_0506_0708
        );
        assert!(captured_input_packet(CapturedInput::Guide, 1).is_empty());
        assert!(captured_input_packet(CapturedInput::Screenshot, 1).is_empty());
        assert!(captured_input_packet(CapturedInput::RecordingToggle, 1).is_empty());
    }

    #[test]
    fn relative_mouse_tuning_matches_sensitivity_and_bounded_acceleration() {
        let tune = |sensitivity, acceleration, x, y| {
            MouseTuner::new(InputTuning::new(sensitivity, acceleration)).apply(x, y)
        };
        assert_eq!(tune(1.0, 1.0, 20, -10), (20, -10));
        assert_eq!(tune(0.5, 1.0, 20, -10), (10, -5));
        assert_eq!(tune(1.0, 150.0, 100, 0), (160, 0));
        assert_eq!(tune(3.0, 150.0, i16::MAX, i16::MIN), (i16::MAX, i16::MIN));
    }

    #[test]
    fn slow_mouse_motion_keeps_its_speed_at_fractional_sensitivity() {
        for (sensitivity, expected) in [(0.3, 30), (0.5, 50), (1.5, 150)] {
            let mut tuner = MouseTuner::new(InputTuning::new(sensitivity, 1.0));
            let (mut x, mut y) = (0_i32, 0_i32);
            for _ in 0..100 {
                let (dx, dy) = tuner.apply(1, -1);
                x += i32::from(dx);
                y += i32::from(dy);
            }
            assert!((x - expected).abs() <= 1, "{sensitivity}: {x}");
            assert!((y + expected).abs() <= 1, "{sensitivity}: {y}");
        }
    }

    #[test]
    fn mouse_tuning_command_applies_to_the_next_movement_without_a_session() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        for invalid in [json!({}), json!({"mouseSensitivity": 2.0})] {
            let mut message = json!({"type": "mouse-tuning", "id": "tune"});
            message
                .as_object_mut()
                .unwrap()
                .extend(invalid.as_object().unwrap().clone());
            let (responses, _) = engine.handle(command(message));
            assert_eq!(responses[0]["code"], "missing-mouse-tuning");
        }
        // Out-of-range values are bounded like the saved settings.
        assert_eq!(
            InputTuning::new(99.0, 0.0),
            InputTuning {
                sensitivity: 3.0,
                acceleration_percent: 1.0
            }
        );
        let delta = |engine: &mut Engine, sensitivity: f64| {
            let (responses, keep_running) = engine.handle(command(json!({
                "type": "mouse-tuning", "id": "tune",
                "mouseSensitivity": sensitivity, "mouseAcceleration": 1.0
            })));
            assert!(keep_running);
            assert_eq!(responses[0]["type"], "ok");
            assert_eq!(responses[0]["id"], "tune");
            mouse_tuner().apply(10, -20)
        };
        assert_eq!(delta(&mut engine, 2.0), (20, -40));
        assert_eq!(delta(&mut engine, 1.0), (10, -20));
        assert_eq!(lifecycle_state(&engine), State::Idle);
    }

    #[test]
    fn queue_drop_reports_do_not_mix_audio_samples_with_video_frames() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let mut reports = QueueDropReports::new();
        reports.record("audio-output", 96_000);
        reports.record("linux-present", 47);
        reports.flush(&sender, Instant::now(), true);
        let reports: std::collections::HashMap<_, _> = receiver
            .try_iter()
            .map(|value| (value["media"].as_str().unwrap().to_owned(), value))
            .collect();
        assert_eq!(reports["audio-output"]["count"], 96_000);
        assert_eq!(reports["audio-output"]["unit"], "samples");
        assert_eq!(reports["linux-present"]["count"], 47);
        assert_eq!(reports["linux-present"]["unit"], "frames");
    }

    #[test]
    fn queue_drop_feedback_flushes_periodically_without_another_drop() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = Arc::new(connected_lifecycle());
        let (feedback_sender, feedback) = std::sync::mpsc::channel();
        let (transport_sender, nvst_events) = std::sync::mpsc::channel();
        feedback_sender
            .send(MediaFeedback::QueueDropped {
                media: "video",
                count: 5,
            })
            .unwrap();
        let worker_lifecycle = lifecycle.clone();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &sender,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "test-session".to_owned(),
                    nvst_events,
                    media_feedback: Some(feedback),
                    captured_input: None,
                    shortcut_runtime: None,
                    transport: TestNvstResources::default(),
                },
            )
        });
        let report = receiver
            .recv_timeout(Duration::from_secs(3))
            .expect("idle periodic flush");
        assert_eq!(report["event"], "queue-dropped");
        assert_eq!(report["count"], 5);
        lock_lifecycle(&lifecycle).generation += 1;
        worker.join().unwrap();
        assert!(receiver.try_recv().is_err());
        drop(transport_sender);
    }

    #[test]
    fn decode_recovery_has_a_terminal_deadline_unless_output_resumes() {
        for resumes in [false, true] {
            let (sender, receiver) = std::sync::mpsc::channel();
            let sender = EventSender::unbounded(sender);
            let lifecycle = Arc::new(connected_lifecycle());
            let (feedback_sender, feedback) = std::sync::mpsc::channel();
            let (transport_sender, nvst_events) = std::sync::mpsc::channel();
            let resources = TestNvstResources {
                decode_progress_policy: Some(DecodeProgressPolicy {
                    stall: Duration::from_millis(200),
                    keyframe_grace: Duration::from_millis(50),
                    recovery_grace: Duration::from_millis(300),
                }),
                ..Default::default()
            };
            let recoveries = Arc::clone(&resources.recoveries);
            let keyframes = Arc::clone(&resources.keyframe_requests);
            let stalled_at = Instant::now() - Duration::from_secs(5);
            let mut report = DecodeTimingsReport {
                call: None,
                residence: None,
                call_window_samples: 0,
                residence_window_samples: 0,
                submissions_total: 1,
                outputs_total: 0,
                output_calls_total: 0,
                last_submission_at: Some(stalled_at),
                last_output_at: None,
                in_flight: 1,
                oldest_in_flight_at: Some(stalled_at),
                epoch: 1,
                epoch_started_at: Some(stalled_at),
                unmatched_outputs: 0,
                unmatched_submissions: 0,
            };
            feedback_sender
                .send(MediaFeedback::DecodeTimings(report))
                .unwrap();
            let worker_lifecycle = lifecycle.clone();
            let worker = thread::spawn(move || {
                forward_nvst_session_events(
                    &sender,
                    &worker_lifecycle,
                    7,
                    NvstSessionEventResources {
                        start_id: "decode-deadline".into(),
                        nvst_events,
                        media_feedback: Some(feedback),
                        captured_input: None,
                        shortcut_runtime: None,
                        transport: resources,
                    },
                )
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut messages = Vec::new();
            let mut resumed = false;
            while Instant::now() < deadline {
                if let Ok(message) = receiver.recv_timeout(Duration::from_millis(20)) {
                    let stopped = message["status"] == "stopped";
                    messages.push(message);
                    if stopped {
                        break;
                    }
                }
                if resumes && !resumed && recoveries.load(Ordering::Relaxed) == 1 {
                    report.last_output_at = Some(Instant::now());
                    report.outputs_total = 1;
                    report.in_flight = 0;
                    report.oldest_in_flight_at = None;
                    feedback_sender
                        .send(MediaFeedback::DecodeTimings(report))
                        .unwrap();
                    resumed = true;
                }
            }
            let final_state = lock_lifecycle(&lifecycle).state;
            lock_lifecycle(&lifecycle).generation += 1;
            worker.join().unwrap();
            drop(transport_sender);
            assert_eq!(recoveries.load(Ordering::Relaxed), 1);
            assert_eq!(keyframes.load(Ordering::Relaxed), 2);
            if resumes {
                assert!(resumed);
                assert_eq!(final_state, State::Connected);
                assert!(
                    !messages
                        .iter()
                        .any(|message| message["status"] == "stopped")
                );
            } else {
                assert_eq!(final_state, State::Idle);
                assert_eq!(
                    messages
                        .iter()
                        .filter(|message| message["type"] == "error"
                            && message["code"] == "nvst-recovery-exhausted")
                        .count(),
                    1
                );
                assert_eq!(
                    messages
                        .iter()
                        .filter(|message| message["status"] == "stopped")
                        .count(),
                    1
                );
            }
        }
    }

    #[test]
    fn decode_stall_escalates_from_keyframe_to_bounded_recovery() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = Arc::new(connected_lifecycle());
        let (feedback_sender, feedback) = std::sync::mpsc::channel();
        let (transport_sender, nvst_events) = std::sync::mpsc::channel();
        let stalled_at = Instant::now() - Duration::from_secs(5);
        let resources = TestNvstResources {
            decode_progress_policy: Some(DecodeProgressPolicy {
                stall: Duration::from_millis(200),
                keyframe_grace: Duration::from_millis(200),
                recovery_grace: Duration::from_secs(8),
            }),
            frame_stage_timings: Some(FrameStageTimings {
                last_assembled_at: Some(stalled_at),
                assembled_frames_total: 12,
                ..Default::default()
            }),
            ..Default::default()
        };
        let keyframe_requests = Arc::clone(&resources.keyframe_requests);
        let recoveries = Arc::clone(&resources.recoveries);
        let report = DecodeTimingsReport {
            call: None,
            residence: None,
            call_window_samples: 0,
            residence_window_samples: 0,
            submissions_total: 12,
            outputs_total: 11,
            output_calls_total: 11,
            last_submission_at: Some(stalled_at),
            last_output_at: Some(stalled_at),
            in_flight: 1,
            oldest_in_flight_at: Some(stalled_at),
            epoch: 3,
            epoch_started_at: Some(stalled_at),
            unmatched_outputs: 0,
            unmatched_submissions: 0,
        };
        feedback_sender
            .send(MediaFeedback::DecodeTimings(report))
            .unwrap();
        let feeder = thread::spawn(move || {
            for _ in 0..20 {
                thread::sleep(Duration::from_millis(200));
                if feedback_sender
                    .send(MediaFeedback::DecodeTimings(report))
                    .is_err()
                {
                    return;
                }
            }
        });
        let worker_lifecycle = lifecycle.clone();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &sender,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "decode-stall".to_owned(),
                    nvst_events,
                    media_feedback: Some(feedback),
                    captured_input: None,
                    shortcut_runtime: None,
                    transport: resources,
                },
            )
        });

        let deadline = Instant::now() + Duration::from_secs(6);
        let mut messages = Vec::new();
        let mut saw_stage = false;
        while Instant::now() < deadline {
            if let Ok(message) = receiver.recv_timeout(Duration::from_millis(200)) {
                if message["type"] == "telemetry"
                    && message["decodeProgressStage"] == "recovery-required"
                {
                    saw_stage = true;
                }
                messages.push(message);
                if recoveries.load(Ordering::Relaxed) > 0 && saw_stage {
                    break;
                }
            }
        }
        lock_lifecycle(&lifecycle).generation += 1;
        worker.join().unwrap();
        drop(transport_sender);
        let _ = feeder.join();

        assert_eq!(
            recoveries.load(Ordering::Relaxed),
            1,
            "the decode stall must reach the bounded same-session recovery"
        );
        assert_eq!(
            keyframe_requests.load(Ordering::Relaxed),
            2,
            "one keyframe from the stall stage and one from the recovery attempt"
        );
        assert!(
            messages.iter().any(|message| message["message"]
                .as_str()
                .is_some_and(|text| text.contains("Decoder produced no frame"))),
            "the stall stage must be observable: {messages:?}"
        );
        assert!(
            messages.iter().any(|message| message["message"]
                .as_str()
                .is_some_and(|text| text.contains("Attempting bounded NVST recovery"))),
            "the recovery stage must be observable: {messages:?}"
        );
        assert!(
            saw_stage,
            "telemetry must publish the recovery-required decode stage: {messages:?}"
        );
    }

    #[test]
    fn transport_frame_progress_stall_owns_escalation_over_the_decode_stage() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = Arc::new(connected_lifecycle());
        let (feedback_sender, feedback) = std::sync::mpsc::channel();
        let (transport_sender, nvst_events) = std::sync::mpsc::channel();
        let resources = TestNvstResources {
            decode_progress_policy: Some(DecodeProgressPolicy {
                stall: Duration::from_millis(200),
                keyframe_grace: Duration::from_millis(200),
                recovery_grace: Duration::from_secs(8),
            }),
            ..Default::default()
        };
        let keyframe_requests = Arc::clone(&resources.keyframe_requests);
        let recoveries = Arc::clone(&resources.recoveries);
        let stalled_at = Instant::now() - Duration::from_secs(5);
        let report = DecodeTimingsReport {
            call: None,
            residence: None,
            call_window_samples: 0,
            residence_window_samples: 0,
            submissions_total: 1,
            outputs_total: 0,
            output_calls_total: 0,
            last_submission_at: Some(stalled_at),
            last_output_at: None,
            in_flight: 1,
            oldest_in_flight_at: Some(stalled_at),
            epoch: 1,
            epoch_started_at: Some(stalled_at),
            unmatched_outputs: 0,
            unmatched_submissions: 0,
        };
        feedback_sender
            .send(MediaFeedback::DecodeTimings(report))
            .unwrap();
        let feeder = thread::spawn(move || {
            for _ in 0..20 {
                thread::sleep(Duration::from_millis(200));
                if feedback_sender
                    .send(MediaFeedback::DecodeTimings(report))
                    .is_err()
                {
                    return;
                }
            }
        });
        let worker_lifecycle = lifecycle.clone();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &sender,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "decode-owned".to_owned(),
                    nvst_events,
                    media_feedback: Some(feedback),
                    captured_input: None,
                    shortcut_runtime: None,
                    transport: resources,
                },
            )
        });

        transport_sender
            .send(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::FrameProgress {
                    idle_for: Duration::from_secs(8),
                    last_assembled_frame_index: None,
                },
            ))
            .unwrap();
        thread::sleep(Duration::from_millis(1200));
        assert_eq!(
            recoveries.load(Ordering::Relaxed),
            1,
            "the transport stall owns the single recovery attempt"
        );
        assert_eq!(
            keyframe_requests.load(Ordering::Relaxed),
            1,
            "only the transport recovery may request a keyframe, not the decode stage"
        );
        let mut messages = Vec::new();
        while let Ok(message) = receiver.try_recv() {
            messages.push(message);
        }
        assert!(
            !messages.iter().any(|message| message["message"]
                .as_str()
                .is_some_and(|text| text.contains("Decoder produced no frame"))),
            "downstream stall must stay silent while the transport owns it: {messages:?}"
        );
        lock_lifecycle(&lifecycle).generation += 1;
        let _ = transport_sender.send(NvstReceiveEvent::InputUnavailable(""));
        worker.join().unwrap();
        let _ = feeder.join();
    }

    #[test]
    fn transport_stall_ownership_reaches_telemetry_in_both_phases() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = Arc::new(connected_lifecycle());
        let (feedback_sender, feedback) = std::sync::mpsc::channel();
        let (transport_sender, nvst_events) = std::sync::mpsc::channel();
        let resources = TestNvstResources {
            decode_progress_policy: Some(DecodeProgressPolicy {
                stall: Duration::from_millis(200),
                keyframe_grace: Duration::from_millis(200),
                recovery_grace: Duration::from_secs(8),
            }),
            ..Default::default()
        };
        let worker_lifecycle = lifecycle.clone();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &sender,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "stall-ownership".to_owned(),
                    nvst_events,
                    media_feedback: Some(feedback),
                    captured_input: None,
                    shortcut_runtime: None,
                    transport: resources,
                },
            )
        });

        transport_sender
            .send(NvstReceiveEvent::FrameProgressStall {
                idle_for: Duration::from_millis(800),
                last_assembled_frame_index: Some(9),
                recovery_required: false,
            })
            .unwrap();
        let idle_at = Instant::now();
        let decode_report = DecodeTimingsReport {
            call: None,
            residence: None,
            call_window_samples: 0,
            residence_window_samples: 0,
            submissions_total: 9,
            outputs_total: 9,
            output_calls_total: 9,
            last_submission_at: Some(idle_at),
            last_output_at: Some(idle_at),
            in_flight: 0,
            oldest_in_flight_at: None,
            epoch: 1,
            epoch_started_at: Some(idle_at),
            unmatched_outputs: 0,
            unmatched_submissions: 0,
        };
        feedback_sender
            .send(MediaFeedback::DecodeTimings(decode_report))
            .unwrap();
        let feeder = thread::spawn(move || {
            for _ in 0..20 {
                thread::sleep(Duration::from_millis(200));
                if feedback_sender
                    .send(MediaFeedback::DecodeTimings(decode_report))
                    .is_err()
                {
                    return;
                }
            }
        });

        let deadline = Instant::now() + Duration::from_secs(6);
        let mut stalled = None;
        let mut logged_stall = false;
        while Instant::now() < deadline && stalled.is_none() {
            if let Ok(message) = receiver.recv_timeout(Duration::from_millis(200)) {
                if message["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("Produced-frame stall"))
                {
                    logged_stall = true;
                }
                if message["type"] == "telemetry"
                    && message["transportFrameProgressStalled"]
                        .as_bool()
                        .unwrap_or(false)
                {
                    stalled = Some(true);
                }
            }
        }
        assert!(
            logged_stall,
            "the keyframe-pending phase must be observable"
        );
        assert_eq!(
            stalled,
            Some(true),
            "the keyframe-pending phase must reach the consumer boundary"
        );

        transport_sender
            .send(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::FrameProgress {
                    idle_for: Duration::from_secs(2),
                    last_assembled_frame_index: Some(9),
                },
            ))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut recovery_owned = false;
        while Instant::now() < deadline && !recovery_owned {
            if let Ok(message) = receiver.recv_timeout(Duration::from_millis(200))
                && message["type"] == "telemetry"
                && message["transportFrameProgressStalled"]
                    .as_bool()
                    .unwrap_or(false)
            {
                recovery_owned = true;
            }
        }
        assert!(
            recovery_owned,
            "the recovery phase must keep ownership visible to the consumer"
        );

        lock_lifecycle(&lifecycle).generation += 1;
        worker.join().unwrap();
        let _ = feeder.join();
        drop(transport_sender);
    }

    #[test]
    fn assembly_resumption_returns_ownership_to_the_decode_stage() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = Arc::new(connected_lifecycle());
        let (feedback_sender, feedback) = std::sync::mpsc::channel();
        let (transport_sender, nvst_events) = std::sync::mpsc::channel();
        let resources = TestNvstResources {
            decode_progress_policy: Some(DecodeProgressPolicy {
                stall: Duration::from_millis(200),
                keyframe_grace: Duration::from_millis(200),
                recovery_grace: Duration::from_secs(8),
            }),
            ..Default::default()
        };
        let keyframe_requests = Arc::clone(&resources.keyframe_requests);
        let recoveries = Arc::clone(&resources.recoveries);
        let stalled_at = Instant::now() - Duration::from_secs(5);
        let report = DecodeTimingsReport {
            call: None,
            residence: None,
            call_window_samples: 0,
            residence_window_samples: 0,
            submissions_total: 7,
            outputs_total: 6,
            output_calls_total: 6,
            last_submission_at: Some(stalled_at),
            last_output_at: Some(stalled_at),
            in_flight: 1,
            oldest_in_flight_at: Some(stalled_at),
            epoch: 2,
            epoch_started_at: Some(stalled_at),
            unmatched_outputs: 0,
            unmatched_submissions: 0,
        };
        let worker_lifecycle = lifecycle.clone();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &sender,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "assembly-resumed".to_owned(),
                    nvst_events,
                    media_feedback: Some(feedback),
                    captured_input: None,
                    shortcut_runtime: None,
                    transport: resources,
                },
            )
        });

        transport_sender
            .send(NvstReceiveEvent::FrameProgressStall {
                idle_for: Duration::from_secs(8),
                last_assembled_frame_index: None,
                recovery_required: false,
            })
            .unwrap();
        thread::sleep(Duration::from_millis(300));
        assert_eq!(
            recoveries.load(Ordering::Relaxed),
            0,
            "the transport owns the stall while it is unresolved"
        );

        transport_sender
            .send(NvstReceiveEvent::FrameProgressResumed)
            .unwrap();
        feedback_sender
            .send(MediaFeedback::DecodeTimings(report))
            .unwrap();
        let feeder = thread::spawn(move || {
            for _ in 0..20 {
                thread::sleep(Duration::from_millis(200));
                if feedback_sender
                    .send(MediaFeedback::DecodeTimings(report))
                    .is_err()
                {
                    return;
                }
            }
        });

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && recoveries.load(Ordering::Relaxed) == 0 {
            let _ = receiver.recv_timeout(Duration::from_millis(100));
        }
        assert_eq!(
            recoveries.load(Ordering::Relaxed),
            1,
            "with assembly resumed and the decoder still outstanding, the decode stage \
             must regain ownership and recover"
        );
        assert!(
            keyframe_requests.load(Ordering::Relaxed) >= 1,
            "the decode stall must request a fresh keyframe"
        );

        lock_lifecycle(&lifecycle).generation += 1;
        worker.join().unwrap();
        let _ = feeder.join();
        drop(transport_sender);
    }

    #[test]
    fn idle_decoder_without_outstanding_work_never_escalates() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = Arc::new(connected_lifecycle());
        let (feedback_sender, feedback) = std::sync::mpsc::channel();
        let (transport_sender, nvst_events) = std::sync::mpsc::channel();
        let resources = TestNvstResources {
            decode_progress_policy: Some(DecodeProgressPolicy {
                stall: Duration::from_millis(100),
                keyframe_grace: Duration::from_millis(100),
                recovery_grace: Duration::from_secs(8),
            }),
            ..Default::default()
        };
        let keyframe_requests = Arc::clone(&resources.keyframe_requests);
        let recoveries = Arc::clone(&resources.recoveries);
        let idle_at = Instant::now() - Duration::from_secs(30);
        let report = DecodeTimingsReport {
            call: None,
            residence: None,
            call_window_samples: 0,
            residence_window_samples: 0,
            submissions_total: 4,
            outputs_total: 4,
            output_calls_total: 4,
            last_submission_at: Some(idle_at),
            last_output_at: Some(idle_at),
            in_flight: 0,
            oldest_in_flight_at: None,
            epoch: 1,
            epoch_started_at: Some(idle_at),
            unmatched_outputs: 0,
            unmatched_submissions: 0,
        };
        feedback_sender
            .send(MediaFeedback::DecodeTimings(report))
            .unwrap();
        let feeder = thread::spawn(move || {
            for _ in 0..20 {
                thread::sleep(Duration::from_millis(200));
                if feedback_sender
                    .send(MediaFeedback::DecodeTimings(report))
                    .is_err()
                {
                    return;
                }
            }
        });
        let worker_lifecycle = lifecycle.clone();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &sender,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "idle-decoder".to_owned(),
                    nvst_events,
                    media_feedback: Some(feedback),
                    captured_input: None,
                    shortcut_runtime: None,
                    transport: resources,
                },
            )
        });
        let mut saw_tracking = false;
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline && !saw_tracking {
            if let Ok(message) = receiver.recv_timeout(Duration::from_millis(200))
                && message["type"] == "telemetry"
            {
                assert_eq!(message["decodeProgressStage"], "tracking");
                saw_tracking = true;
            }
        }
        lock_lifecycle(&lifecycle).generation += 1;
        worker.join().unwrap();
        drop(transport_sender);
        let _ = feeder.join();
        assert_eq!(keyframe_requests.load(Ordering::Relaxed), 0);
        assert_eq!(recoveries.load(Ordering::Relaxed), 0);
        assert!(saw_tracking, "idle decoder must still publish its stage");
    }

    #[test]
    fn rumble_stop_is_retried_after_event_queue_backpressure() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        sender.send(json!({"type":"busy"})).unwrap();
        let output = EventSender::bounded(sender);
        let lifecycle = Arc::new(connected_lifecycle());
        let resources = TestNvstResources::default();
        resources.rumble.lock().unwrap()[2] = Some(NvstControllerRumble {
            controller_id: 2,
            low_frequency: 0,
            high_frequency: 0,
            duration_ms: 1000,
            source_incarnation: None,
        });
        let pending = resources.rumble.clone();
        let worker_lifecycle = lifecycle.clone();
        let (_sender, nvst_events) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            forward_nvst_session_events(
                &output,
                &worker_lifecycle,
                7,
                NvstSessionEventResources {
                    start_id: "start-7".to_owned(),
                    nvst_events,
                    media_feedback: None,
                    captured_input: None,
                    shortcut_runtime: None,
                    transport: resources,
                },
            )
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while pending.lock().unwrap()[2].is_some() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            receiver.recv_timeout(Duration::from_secs(3)).unwrap()["type"],
            "busy"
        );
        let stop = receiver.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(stop["type"], "controller-rumble");
        assert_eq!(stop["controllerId"], 2);
        assert_eq!(stop["lowFrequency"], 0);
        assert_eq!(stop["highFrequency"], 0);
        lock_lifecycle(&lifecycle).generation += 1;
        worker.join().unwrap();
    }

    #[test]
    fn rumble_events_are_typed_session_scoped_and_nonblocking() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let output = EventSender::bounded(sender);
        let lifecycle = connected_lifecycle();
        let command = opennow_streamer_transport::NvstControllerRumble {
            controller_id: 3,
            low_frequency: 65535,
            high_frequency: 12345,
            duration_ms: 65535,
            source_incarnation: None,
        };
        assert!(forward_controller_rumble(
            &output, &lifecycle, 7, "start-7", command
        ));
        assert!(!forward_controller_rumble(
            &output, &lifecycle, 7, "start-7", command
        ));
        assert_eq!(
            receiver.try_recv().unwrap(),
            json!({"type":"controller-rumble",
            "startId":"start-7", "controllerId":3, "lowFrequency":65535,
            "highFrequency":12345, "durationMs":65535})
        );
        assert!(forward_controller_rumble(
            &output,
            &lifecycle,
            6,
            "old-start",
            command
        ));
        lock_lifecycle(&lifecycle).state = State::Idle;
        assert!(forward_controller_rumble(
            &output, &lifecycle, 7, "start-7", command
        ));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn sony_rumble_carries_the_source_incarnation_and_stays_session_scoped() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let output = EventSender::bounded(sender);
        let lifecycle = connected_lifecycle();
        assert!(forward_controller_rumble(
            &output,
            &lifecycle,
            7,
            "start-7",
            opennow_streamer_transport::NvstControllerRumble {
                controller_id: 1,
                low_frequency: 0x4000,
                high_frequency: 0x8000,
                duration_ms: 0,
                source_incarnation: Some(91),
            }
        ));
        assert_eq!(
            receiver.try_recv().expect("sony rumble event"),
            json!({"type":"controller-rumble",
            "startId":"start-7", "controllerId":1, "lowFrequency":0x4000,
            "highFrequency":0x8000, "durationMs":0, "sourceIncarnation":91})
        );
    }

    #[test]
    fn queue_drop_shutdown_preserves_invalidated_and_late_producer_feedback() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let output = engine.events.clone();
        let lifecycle = engine.lifecycle.clone();
        let (feedback_sender, feedback) = std::sync::mpsc::channel();
        let (_transport_sender, nvst_events) = std::sync::mpsc::channel();
        let (finished, completion) = std::sync::mpsc::channel();
        feedback_sender
            .send(MediaFeedback::QueueDropped {
                media: "video",
                count: 3,
            })
            .unwrap();
        engine.feedback_worker = Some(thread::spawn(move || {
            let pending = forward_nvst_session_events(
                &output,
                &lifecycle,
                u64::MAX,
                NvstSessionEventResources {
                    start_id: "test-session".to_owned(),
                    nvst_events,
                    media_feedback: Some(feedback),
                    captured_input: None,
                    shortcut_runtime: None,
                    transport: TestNvstResources::default(),
                },
            );
            finished.send(()).unwrap();
            pending
        }));
        completion.recv_timeout(Duration::from_secs(3)).unwrap();
        feedback_sender
            .send(MediaFeedback::QueueDropped {
                media: "video",
                count: 9,
            })
            .unwrap();
        engine.stop("test shutdown");
        let reports: Vec<_> = receiver
            .try_iter()
            .filter(|value| value["event"] == "queue-dropped")
            .collect();
        assert_eq!(reports.len(), 2);
        assert_eq!(reports[0]["count"], 3);
        assert_eq!(reports[1]["count"], 9);
        engine.stop("repeated shutdown");
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn nvst_recovery_is_attempted_once_with_pli() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut recovery_attempts = 0;

        let terminal = forward_nvst_event(
            &sender,
            &lifecycle,
            7,
            &resources,
            &mut recovery_attempts,
            &mut NvstControlOutput::default(),
            None,
            NvstReceiveEvent::RecoveryNeeded(opennow_streamer_transport::NvstRecovery::Timeout {
                idle_for: Duration::from_secs(2),
            }),
        );

        assert!(!terminal);
        assert_eq!(recovery_attempts, 1);
        assert_eq!(resources.recoveries.load(Ordering::Relaxed), 1);
        assert_eq!(
            *resources.recording_cuts.lock().unwrap(),
            vec![RecordingCutReason::Interrupted]
        );
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 1);
        assert_eq!(resources.stops.load(Ordering::Relaxed), 0);
        assert_eq!(lock_lifecycle(&lifecycle).state, State::Connected);
        assert!(
            receiver
                .try_iter()
                .all(|message| message["type"] != "error")
        );
    }

    #[test]
    fn cursor_capture_output_survives_setup_before_running() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let sender = EventSender::bounded(sender);
        let lifecycle = connected_lifecycle();
        lock_lifecycle(&lifecycle).state = State::Idle;
        let mut state = NvstControlOutput {
            start_id: "cursor-setup".to_owned(),
            pending: Some(false),
            pending_timer: None,
            pending_text_error: None,
        };
        sender.send(json!({ "type": "log" })).unwrap();
        flush_control_output(&sender, &lifecycle, 7, &mut state);
        assert_eq!(state.pending, Some(false));
        receiver.try_recv().unwrap();
        flush_control_output(&sender, &lifecycle, 7, &mut state);
        assert_eq!(state.pending, None);
        assert_eq!(receiver.try_recv().unwrap()["composited"], false);
        lock_lifecycle(&lifecycle).state = State::Connected;
        flush_control_output(&sender, &lifecycle, 7, &mut state);
        assert!(receiver.try_recv().is_err());
        state.pending = Some(true);
        lock_lifecycle(&lifecycle).context = None;
        flush_control_output(&sender, &lifecycle, 7, &mut state);
        assert_eq!(state.pending, None);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn cursor_capture_output_retries_latest_state_after_backpressure() {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let sender = EventSender::bounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut recovery_attempts = 0;
        let mut state = NvstControlOutput {
            start_id: "cursor-session".to_owned(),
            pending: None,
            pending_timer: None,
            pending_text_error: None,
        };
        sender.send(json!({ "type": "log" })).unwrap();
        for composited in [true, false] {
            assert!(!forward_nvst_event(
                &sender,
                &lifecycle,
                7,
                &resources,
                &mut recovery_attempts,
                &mut state,
                None,
                NvstReceiveEvent::CursorCapture(composited),
            ));
            assert_eq!(state.pending, Some(composited));
        }
        assert_eq!(receiver.try_recv().unwrap()["type"], "log");
        flush_control_output(&sender, &lifecycle, 7, &mut state);
        assert_eq!(state.pending, None);
        let message = receiver.try_recv().unwrap();
        assert_eq!(message["type"], "cursor-capture");
        assert_eq!(message["startId"], "cursor-session");
        assert_eq!(message["composited"], false);
        flush_control_output(&sender, &lifecycle, 7, &mut state);
        assert!(receiver.try_recv().is_err());
        state.pending = Some(true);
        lock_lifecycle(&lifecycle).generation += 1;
        flush_control_output(&sender, &lifecycle, 7, &mut state);
        assert_eq!(state.pending, None);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn cursor_capture_events_preserve_composition_across_reactivation() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut recovery_attempts = 0;

        for composited in [true, false, true, false] {
            assert!(!forward_nvst_event(
                &sender,
                &lifecycle,
                7,
                &resources,
                &mut recovery_attempts,
                &mut NvstControlOutput::default(),
                None,
                NvstReceiveEvent::CursorCapture(composited),
            ));
            let message = receiver.try_recv().expect("cursor composition event");
            assert_eq!(message["type"], "cursor-capture");
            assert_eq!(message["composited"], composited);
        }
        assert_eq!(resources.stops.load(Ordering::Relaxed), 0);
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 0);
        assert_eq!(resources.recoveries.load(Ordering::Relaxed), 0);
        assert_eq!(lock_lifecycle(&lifecycle).state, State::Connected);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn repeated_packet_gaps_leave_recovery_to_the_receiver_without_stopping_the_session() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut recovery_attempts = 0;

        for first_missing_index in [100, 200] {
            assert!(!forward_nvst_event(
                &sender,
                &lifecycle,
                7,
                &resources,
                &mut recovery_attempts,
                &mut NvstControlOutput::default(),
                None,
                NvstReceiveEvent::RecoveryNeeded(NvstRecovery::PacketGap {
                    first_missing_index,
                    last_missing_index: first_missing_index + 31,
                }),
            ));
        }

        assert_eq!(recovery_attempts, 0);
        assert_eq!(resources.recoveries.load(Ordering::Relaxed), 0);
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 0);
        assert!(resources.recording_cuts.lock().unwrap().is_empty());
        assert_eq!(resources.stops.load(Ordering::Relaxed), 0);
        assert_eq!(lock_lifecycle(&lifecycle).state, State::Connected);
        assert!(
            receiver
                .try_iter()
                .all(|message| message["type"] != "error")
        );
    }

    #[test]
    fn transient_media_backpressure_requests_keyframe_without_stopping_session() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut recovery_attempts = 0;

        assert!(!forward_nvst_event(
            &sender,
            &lifecycle,
            7,
            &resources,
            &mut recovery_attempts,
            &mut NvstControlOutput::default(),
            None,
            NvstReceiveEvent::Dropped(NvstDropReason::MediaConsumerBackpressured),
        ));

        assert_eq!(recovery_attempts, 0);
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 1);
        assert_eq!(resources.stops.load(Ordering::Relaxed), 0);
        assert_eq!(lock_lifecycle(&lifecycle).state, State::Connected);
        assert!(
            receiver
                .try_iter()
                .all(|message| message["type"] != "error" && message["type"] != "status")
        );
    }

    #[test]
    fn exhausted_nvst_recovery_stops_every_leg_and_emits_terminal_status() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut recovery_attempts = 0;
        let recovery = || {
            NvstReceiveEvent::RecoveryNeeded(opennow_streamer_transport::NvstRecovery::Timeout {
                idle_for: Duration::from_secs(2),
            })
        };

        assert!(!forward_nvst_event(
            &sender,
            &lifecycle,
            7,
            &resources,
            &mut recovery_attempts,
            &mut NvstControlOutput::default(),
            None,
            recovery(),
        ));
        assert!(forward_nvst_event(
            &sender,
            &lifecycle,
            7,
            &resources,
            &mut recovery_attempts,
            &mut NvstControlOutput::default(),
            None,
            recovery(),
        ));

        assert_eq!(resources.recoveries.load(Ordering::Relaxed), 1);
        assert_eq!(resources.keyframe_requests.load(Ordering::Relaxed), 1);
        assert_eq!(resources.stops.load(Ordering::Relaxed), 1);
        let lifecycle = lock_lifecycle(&lifecycle);
        assert_eq!(lifecycle.state, State::Idle);
        assert!(lifecycle.context.is_none());
        drop(lifecycle);
        let events = receiver.try_iter().collect::<Vec<_>>();
        assert!(events.iter().any(|message| {
            message["type"] == "error" && message["code"] == "nvst-recovery-exhausted"
        }));
        for message in &events {
            if matches!(message["type"].as_str(), Some("error" | "status")) {
                assert_eq!(message["termination"]["source"], "nvst-transport");
                assert_eq!(message["termination"]["code"], "nvst-recovery-exhausted");
                assert!(message["termination"]["resumable"].is_null());
            }
        }
        assert!(
            events
                .iter()
                .any(|message| { message["type"] == "status" && message["status"] == "stopped" })
        );
    }

    #[test]
    fn unexpected_receiver_stop_reports_its_cause_under_the_stable_code() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();

        assert!(forward_nvst_event(
            &sender,
            &lifecycle,
            7,
            &resources,
            &mut 0,
            &mut NvstControlOutput::default(),
            None,
            NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(
                opennow_streamer_transport::NvstStopCause::InputDeliveryFailed
            )),
        ));

        assert_eq!(resources.stops.load(Ordering::Relaxed), 1);
        let error = receiver
            .try_iter()
            .find(|message| message["type"] == "error")
            .expect("terminal error");
        assert_eq!(error["code"], "nvst-transport-stopped");
        assert_eq!(error["termination"]["code"], "nvst-transport-stopped");
        assert_eq!(
            error["message"],
            "NVST receiver stopped unexpectedly (cause=input-delivery-failed)"
        );
    }

    #[test]
    fn captured_mouse_queue_delay_reaches_the_native_log() {
        let _sink = LOG_SINK_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path =
            std::env::temp_dir().join(format!("opennow-input-timing-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&path);
        opennow_streamer_protocol::log::set_log_file(path.to_str().unwrap()).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let resources = TestNvstResources {
            input_not_ready: Arc::new(AtomicUsize::new(1)),
            ..TestNvstResources::default()
        };
        let mut state = NvstMediaFeedbackState::new(true);
        let sample = CapturedInputSample {
            input: CapturedInput::MouseMove {
                delta_x: 123,
                delta_y: -456,
            },
            captured_at: Instant::now() - Duration::from_millis(20),
        };
        assert!(matches!(
            forward_nvst_captured_sample(&resources, &sample, &mut state),
            Err(TransportError::InputNotReady)
        ));
        forward_nvst_captured_sample(&resources, &sample, &mut state).unwrap();
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        flush_nvst_telemetry(&sender, &resources, &mut state);
        assert_eq!(receiver.recv().unwrap()["type"], "telemetry");
        let deadline = Instant::now() + Duration::from_secs(3);
        let log = loop {
            let log = std::fs::read_to_string(&path).unwrap();
            if log.contains("INFO input-timing ") || Instant::now() >= deadline {
                break log;
            }
            thread::sleep(Duration::from_millis(5));
        };
        let report: Value = serde_json::from_str(
            log.lines()
                .find_map(|line| {
                    line.split_once("INFO input-timing ")
                        .map(|(_, report)| report)
                })
                .expect("capture-to-transport-submission timing report"),
        )
        .unwrap();
        assert_eq!(report["relative"]["submitted"], 1);
        assert_eq!(report["relative"]["windowSamples"], 1);
        assert!(
            report["relative"]["captureToTransportSubmitMs"]["p50"]
                .as_f64()
                .unwrap()
                >= 20.0
        );
        assert_eq!(report["absolute"], Value::Null);
        assert_eq!(report.as_object().unwrap().len(), 2);
        assert_eq!(report["relative"].as_object().unwrap().len(), 3);
        state.telemetry_window_started = Instant::now() - Duration::from_secs(1);
        flush_nvst_telemetry(&sender, &resources, &mut state);
        assert!(state.mouse_input_timings.take_report().is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn input_unavailable_reason_reaches_the_native_log() {
        let _sink = LOG_SINK_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = std::env::temp_dir().join(format!(
            "opennow-input-unavailable-{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        opennow_streamer_protocol::log::set_log_file(path.to_str().unwrap()).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();

        assert!(!forward_nvst_event(
            &sender,
            &lifecycle,
            7,
            &TestNvstResources::default(),
            &mut 0,
            &mut NvstControlOutput::default(),
            None,
            NvstReceiveEvent::InputUnavailable("reliable input data channel closed"),
        ));

        assert_eq!(receiver.recv().unwrap()["type"], "input-unavailable");
        let log = std::fs::read_to_string(&path).unwrap();
        assert!(
            log.lines().any(|line| line.ends_with(
                "WARN nvst-input input-unavailable reason=reliable input data channel closed"
            )),
            "{log}"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn media_consumer_closure_reports_the_preceding_decoder_error() {
        let terminal_message = |decoder_error: Option<MediaFeedback>| {
            let (sender, receiver) = std::sync::mpsc::channel();
            let sender = EventSender::unbounded(sender);
            let lifecycle = connected_lifecycle();
            let resources = TestNvstResources::default();
            let mut state = NvstMediaFeedbackState::new(true);
            if let Some(feedback) = decoder_error {
                forward_nvst_media_feedback(
                    &sender, &lifecycle, 7, &resources, feedback, &mut state,
                );
            }
            assert!(forward_nvst_event(
                &sender,
                &lifecycle,
                7,
                &resources,
                &mut state.recovery_attempts,
                &mut NvstControlOutput::default(),
                state.last_video_decoder_error.as_deref(),
                NvstReceiveEvent::Dropped(NvstDropReason::MediaConsumerClosed),
            ));
            receiver
                .try_iter()
                .find(|message| message["code"] == "media-consumer-closed")
                .expect("terminal error")["message"]
                .clone()
        };

        assert_eq!(
            terminal_message(None),
            "NVST receiver stopped because the decoded media path closed"
        );
        assert_eq!(
            terminal_message(Some(MediaFeedback::DecoderError {
                codec: "H264",
                message: format!("V4L2 dequeue failed (os error 32){}", "x".repeat(400)),
            })),
            format!(
                "NVST receiver stopped because the decoded media path closed after H264 decoder error: V4L2 dequeue failed (os error 32){}",
                "x".repeat(240 - "H264 decoder error: V4L2 dequeue failed (os error 32)".len())
            )
        );
    }

    #[test]
    fn repeated_decode_stall_after_resumed_output_exhausts_session_recovery() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut recovery_attempts = 0;
        let mut watchdog = DecodeProgressWatchdog::default();
        let base = Instant::now();
        let policy = resources.decode_progress_policy();
        let mut report = DecodeTimingsReport {
            call: None,
            residence: None,
            call_window_samples: 0,
            residence_window_samples: 0,
            submissions_total: 1,
            outputs_total: 0,
            output_calls_total: 0,
            last_submission_at: Some(base),
            last_output_at: None,
            in_flight: 1,
            oldest_in_flight_at: Some(base),
            epoch: 1,
            epoch_started_at: Some(base),
            unmatched_outputs: 0,
            unmatched_submissions: 0,
        };

        let mut episode_started_at = base;
        for episode in 0..2 {
            let stalled_at = episode_started_at + policy.stall;
            assert!(matches!(
                watchdog.poll(&report, false, None, stalled_at, policy),
                Some(DecodeProgressEvent::KeyframeRequested { .. })
            ));
            resources.request_keyframe();
            let recovery_at = stalled_at + policy.keyframe_grace;
            assert!(matches!(
                watchdog.poll(&report, false, None, recovery_at, policy),
                Some(DecodeProgressEvent::RecoveryNeeded { .. })
            ));
            assert_eq!(
                attempt_nvst_recovery(
                    &sender,
                    &lifecycle,
                    7,
                    &resources,
                    &mut recovery_attempts,
                    "scripted decoder stall".to_owned(),
                ),
                episode == 1
            );
            if episode == 0 {
                episode_started_at = recovery_at + Duration::from_secs(1);
                report.last_output_at = Some(episode_started_at);
                report.outputs_total = 1;
                report.oldest_in_flight_at = Some(episode_started_at);
                assert_eq!(
                    watchdog.poll(&report, false, None, episode_started_at, policy),
                    None
                );
            }
        }

        assert_eq!(recovery_attempts, 1);
        assert_eq!(resources.recoveries.load(Ordering::Relaxed), 1);
        assert_eq!(resources.stops.load(Ordering::Relaxed), 1);
        assert_eq!(lock_lifecycle(&lifecycle).state, State::Idle);
        assert!(lock_lifecycle(&lifecycle).context.is_none());
        assert!(receiver.try_iter().any(|message| {
            message["type"] == "status"
                && message["status"] == "stopped"
                && message["termination"]["code"] == "nvst-recovery-exhausted"
        }));
    }

    #[test]
    fn assembled_keyframe_does_not_reset_recovery_episode_budget() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let sender = EventSender::unbounded(sender);
        let lifecycle = connected_lifecycle();
        let resources = TestNvstResources::default();
        let mut recovery_attempts = 1;

        assert!(!forward_nvst_event(
            &sender,
            &lifecycle,
            7,
            &resources,
            &mut recovery_attempts,
            &mut NvstControlOutput::default(),
            None,
            NvstReceiveEvent::Frame(opennow_streamer_transport::EncodedVideoAccessUnit {
                codec: opennow_streamer_transport::NvstVideoCodec::H264,
                timestamp: 1,
                frame_index: 1,
                first_stream_packet_index: 1,
                frame_type: None,
                sender_timing: None,
                keyframe: true,
                contiguous: true,
                bytes: vec![0, 0, 0, 1, 0x65],
            }),
        ));
        assert_eq!(recovery_attempts, 1);
    }

    #[test]
    fn hello_reports_honest_transport_only_capabilities() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let command = command(json!({
            "id": "hello",
            "type": "hello",
            "protocolVersion": PROTOCOL_VERSION,
        }));
        let (responses, _) = engine.handle(command);
        assert_eq!(responses[0]["type"], "ready");
        assert!(
            responses[0]["capabilities"]
                .get("supportsOfferAnswer")
                .is_none()
        );
        assert!(
            responses[0]["capabilities"]
                .get("supportsRemoteIce")
                .is_none()
        );
        assert_eq!(responses[0]["capabilities"]["supportsVideoPresent"], false);
    }

    #[test]
    fn accepted_color_profiles_are_not_silently_downgraded() {
        let mut value = synthetic_context("accepted-color-profile", json!([]));
        for (codec, color) in [
            ("H264", "8bit_444"),
            ("H264", "10bit_420"),
            ("H264", "10bit_444"),
            ("AV1", "8bit_444"),
            ("AV1", "10bit_444"),
            (" av1 ", " 10bit_444 "),
        ] {
            value["session"]["negotiatedStreamProfile"] = json!({
                "codec": codec, "colorQuality": color, "enableHdr": false
            });
            let context: SessionContext = serde_json::from_value(value.clone()).unwrap();
            assert!(
                validate_context(&context, "invalid-color").is_err(),
                "{codec} {color}"
            );
        }
        for (codec, color) in [
            ("H264", "8bit_420"),
            ("H265", "8bit_444"),
            ("H265", "10bit_444"),
            ("AV1", "10bit_420"),
        ] {
            value["session"]["negotiatedStreamProfile"] = json!({
                "codec": codec, "colorQuality": color, "enableHdr": false
            });
            let context: SessionContext = serde_json::from_value(value.clone()).unwrap();
            assert!(
                validate_context(&context, "valid-color").is_ok(),
                "{codec} {color}"
            );
        }
    }

    #[test]
    fn unknown_accepted_color_is_not_replaced_by_local_settings() {
        let mut value = synthetic_context("invalid-accepted-color", json!([]));
        value["settings"]["colorQuality"] = json!("10bit_444");
        value["session"]["negotiatedStreamProfile"] = json!({
            "codec":"H265", "colorQuality":null, "bitDepthSource":"finalized"
        });
        let context: SessionContext = serde_json::from_value(value).unwrap();
        assert!(validate_context(&context, "color").is_err());
    }

    #[test]
    fn accepted_color_maps_to_native_decode_depth_and_chroma() {
        for (color, expected) in [
            ("8bit_420", MediaColorQuality::EightBit420),
            ("10bit_420", MediaColorQuality::TenBit420),
            ("10bit_444", MediaColorQuality::TenBit444),
        ] {
            let mut value = synthetic_context("accepted-color", json!([]));
            value["settings"]["colorQuality"] = json!("8bit_420");
            value["session"]["negotiatedStreamProfile"] =
                json!({"codec":"H265","colorQuality":color});
            let context: SessionContext = serde_json::from_value(value).unwrap();
            assert!(validate_context(&context, "color").is_ok());
            assert_eq!(media_stream_config(&context).color_quality, expected);
        }
    }

    #[test]
    fn media_hdr_uses_only_accepted_profile_including_sdr_fallback() {
        let mut value = synthetic_context("hdr-media-config", json!([]));
        value["settings"] = json!({"enableHdr":true,"codec":"H264","colorQuality":"8bit_420"});
        value["session"]["negotiatedStreamProfile"] = json!({
            "codec":"H265","colorQuality":"10bit_420","enableHdr":true
        });
        let context: SessionContext = serde_json::from_value(value.clone()).unwrap();
        assert!(media_stream_config(&context).hdr);
        assert_eq!(
            media_stream_config(&context).color_quality,
            MediaColorQuality::TenBit420
        );
        assert!(validate_context(&context, "hdr").is_ok());
        value["settings"]["enableHdr"] = json!(false);
        let context: SessionContext = serde_json::from_value(value.clone()).unwrap();
        assert!(media_stream_config(&context).hdr);
        value["settings"]["enableHdr"] = json!(true);
        for accepted in [json!(false), Value::Null] {
            value["session"]["negotiatedStreamProfile"]["enableHdr"] = accepted;
            let context: SessionContext = serde_json::from_value(value.clone()).unwrap();
            assert!(!media_stream_config(&context).hdr);
        }
        value["session"]["negotiatedStreamProfile"]["enableHdr"] = json!(true);
        for (codec, color) in [
            ("H264", "10bit_420"),
            ("H265", "8bit_420"),
            ("AV1", "10bit_444"),
        ] {
            value["session"]["negotiatedStreamProfile"]["codec"] = json!(codec);
            value["session"]["negotiatedStreamProfile"]["colorQuality"] = json!(color);
            let context: SessionContext = serde_json::from_value(value.clone()).unwrap();
            assert!(validate_context(&context, "invalid-hdr").is_err());
        }
    }

    #[test]
    fn accepted_hevc_hdr_444_preserves_bit_depth_chroma_and_hdr() {
        for codec in ["H265", "HEVC"] {
            let mut value = synthetic_context("hdr-444-media-config", json!([]));
            value["settings"] = json!({"enableHdr": false, "colorQuality": "8bit_420"});
            value["session"]["negotiatedStreamProfile"] = json!({
                "codec": codec, "colorQuality": "10bit_444", "enableHdr": true
            });
            let context: SessionContext = serde_json::from_value(value).unwrap();
            assert!(validate_context(&context, "hdr-444").is_ok());
            let stream = media_stream_config(&context);
            assert_eq!(stream.codec, MediaVideoCodec::H265);
            assert_eq!(stream.color_quality, MediaColorQuality::TenBit444);
            assert!(stream.hdr);
        }
    }

    #[test]
    fn microphone_commands_require_an_active_negotiated_session() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        for kind in ["microphone-set", "microphone-toggle"] {
            let (responses, keep_running) = engine.handle(command(json!({
                "id":"mic", "type":kind, "enabled":true
            })));
            assert!(keep_running);
            assert_eq!(responses[0]["type"], "error");
            assert_eq!(lifecycle_state(&engine), State::Idle);
        }
        lock_lifecycle(&engine.lifecycle).state = State::Connected;
        let (responses, _) = engine.handle(command(json!({
            "id":"mic", "type":"microphone-set", "enabled":true
        })));
        assert_eq!(responses[0]["code"], "microphone-unavailable");
        assert_eq!(lifecycle_state(&engine), State::Connected);
    }

    #[test]
    fn microphone_capability_is_not_advertised_without_capture_runtime() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let (responses, _) = engine.handle(command(json!({
            "id":"hello", "type":"hello", "protocolVersion":PROTOCOL_VERSION
        })));
        assert_eq!(responses[0]["capabilities"]["supportsMicrophone"], false);
        assert!(
            serde_json::from_value::<Command>(json!({
                "id":"mic", "type":"microphone-set", "enabled":"true"
            }))
            .is_err()
        );
    }

    #[test]
    fn muted_start_retains_microphone_capability_without_starting_capture() {
        let (_host, runtime) = opennow_streamer_platform::create_test_runtime();
        let local_ip =
            opennow_streamer_transport::advertised_nvst_ipv4().expect("local IPv4 route");
        let peer = UdpSocket::bind((local_ip, 0)).unwrap();
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::with_media_runtime(sender, runtime);
        let mut context = synthetic_context("muted-mic", json!([]));
        context["settings"]["microphoneMode"] = json!("disabled");
        context["nvstVideo"] = json!({
            "clientUdpPort":unused_udp_port(), "videoPeerIp":local_ip.to_string(),
            "videoPeerPort":peer.local_addr().unwrap().port(),
            "srtpAesKeyHex":"000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F",
            "srtpSaltHex":"00000000000000009ECA935E", "codec":"H264",
            "microphoneOnBundle":true, "pingVersion":6,
            "localIceUsernameFragment":"loc1", "localIcePassword":"local-password-value-01",
            "remoteIceUsernameFragment":"remote01", "remoteIcePassword":"remote-password-value-01",
            "remoteDtlsFingerprint":format!("sha-256 {}AA", "AA:".repeat(31))
        });
        let (responses, _) = engine.handle(command(
            json!({"id":"start", "type":"start", "context":context}),
        ));
        assert_eq!(responses[0]["type"], "ok", "{responses:?}");
        assert_eq!(responses[0]["capabilities"]["supportsMicrophone"], true);
        assert!(!engine.microphone.as_ref().unwrap().enabled());
        let (responses, _) = engine.handle(command(
            json!({"id":"mic", "type":"microphone-set", "enabled":false}),
        ));
        assert_eq!(responses[0]["type"], "ok", "{responses:?}");
        engine.stop("test complete");
    }

    #[test]
    fn derives_bounded_windows_media_configuration_from_stream_settings() {
        let mut value = synthetic_context("media-config", json!([]));
        value["settings"] = json!({
            "codec": "H264",
            "resolution": "2560x1440",
            "fps": 120,
            "maxBitrateMbps": 75,
            "enableCloudGsync": true,
            "autoFullScreen": true
        });
        value["session"]["negotiatedStreamProfile"] = json!({
            "enableCloudGsync": true
        });
        let context: SessionContext = serde_json::from_value(value).expect("context");

        assert_eq!(
            media_stream_config(&context),
            MediaStreamConfig {
                codec: MediaVideoCodec::H264,
                color_quality: MediaColorQuality::EightBit420,
                hdr: false,
                width: 2560,
                height: 1440,
                fps: 120,
                bitrate_bps: 75_000_000,
                cloud_gsync: true,
                shortcuts: StreamShortcutBindings::default(),
            }
        );
        let mut low_rate = context.clone();
        low_rate.settings["maxBitrateMbps"] = json!(0.22);
        assert_eq!(media_stream_config(&low_rate).bitrate_bps, 220_000);

        let fallback: SessionContext =
            serde_json::from_value(synthetic_context("fallback-config", json!([])))
                .expect("context");
        assert_eq!(media_stream_config(&fallback), MediaStreamConfig::default());

        let mut high_fps = synthetic_context("high-fps-config", json!([]));
        high_fps["settings"] = json!({
            "codec": "H264",
            "resolution": "1920x1080",
            "fps": 360,
            "maxBitrateMbps": 100
        });
        high_fps["session"]["negotiatedStreamProfile"] = json!({
            "codec": "AV1",
            "fps": 400,
            "colorQuality": "10bit_444"
        });
        let high_fps: SessionContext = serde_json::from_value(high_fps).expect("context");
        assert_eq!(media_stream_config(&high_fps).codec, MediaVideoCodec::Av1);
        assert_eq!(media_stream_config(&high_fps).fps, 360);
        assert_eq!(
            media_stream_config(&high_fps).color_quality,
            MediaColorQuality::TenBit420
        );

        let mut top_tier = synthetic_context("top-tier-config", json!([]));
        top_tier["settings"] = json!({
            "codec": "H265",
            "resolution": "1920x1080",
            "fps": 360,
            "maxBitrateMbps": 100
        });
        top_tier["session"]["negotiatedStreamProfile"] = json!({"fps": 360});
        let top_tier: SessionContext = serde_json::from_value(top_tier).expect("context");
        assert_eq!(media_stream_config(&top_tier).fps, 360);

        let mut rejected_vrr = synthetic_context("rejected-vrr-config", json!([]));
        rejected_vrr["settings"] = json!({ "enableCloudGsync": true });
        rejected_vrr["session"]["negotiatedStreamProfile"] = json!({
            "enableCloudGsync": false
        });
        let rejected_vrr: SessionContext = serde_json::from_value(rejected_vrr).expect("context");
        assert!(!media_stream_config(&rejected_vrr).cloud_gsync);

        let mut forced_vrr = synthetic_context("forced-vrr-config", json!([]));
        forced_vrr["settings"] = json!({
            "enableCloudGsync": false,
            "nativeCloudGsyncMode": "forced",
            "showNativeStreamerStats": true,
            "statsOverlayPosition": "top-right"
        });
        forced_vrr["session"]["negotiatedStreamProfile"] = json!({
            "enableCloudGsync": true
        });
        let forced_vrr: SessionContext = serde_json::from_value(forced_vrr).expect("context");
        let forced_config = media_stream_config(&forced_vrr);
        assert!(forced_config.cloud_gsync);

        let mut legacy_overlay = synthetic_context("legacy-overlay-config", json!([]));
        legacy_overlay["settings"] = json!({
            "showNativeStreamerStats": true,
            "showStatsOnLaunch": true,
            "statsOverlayPosition": "bottom-left",
            "autoFullScreen": true
        });
        let legacy_overlay: SessionContext =
            serde_json::from_value(legacy_overlay).expect("context");
        assert_eq!(
            media_stream_config(&legacy_overlay),
            MediaStreamConfig::default()
        );
    }

    #[test]
    fn valid_nvst_handoff_starts_udp_video_and_rejects_removed_offer_command() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (media_sender, _media_receiver) = std::sync::mpsc::sync_channel(4);
        let mut engine = Engine::with_media_consumer(sender, media_sender);
        let mut context = synthetic_context("nvst-session", json!([]));
        context["settings"]["codec"] = json!("AV1");
        context["nvstVideo"] = json!({
            "clientUdpPort": unused_udp_port(),
            "videoPeerIp": "127.0.0.1",
            "videoPeerPort": 5004,
            "srtpAesKeyHex": "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F",
            "srtpSaltHex": "00000000000000009ECA935E",
            "codec": "H264"
        });
        let (responses, _) = engine.handle(command(json!({
            "id": "start",
            "type": "start",
            "context": context.clone(),
        })));

        assert_eq!(responses[0]["type"], "ok");
        assert_eq!(responses[0]["transport"], "nvst");
        assert!(
            responses[0]["capabilities"]
                .get("supportsOfferAnswer")
                .is_none()
        );
        assert!(
            responses[0]["capabilities"]
                .get("supportsRemoteIce")
                .is_none()
        );
        assert_eq!(responses[0]["capabilities"]["supportsInput"], false);
        assert_eq!(responses[0]["capabilities"]["supportsAudioDecode"], false);
        assert_eq!(lifecycle_state(&engine), State::Connected);
        assert!(engine.nvst_transport.is_some());
        assert!(receiver.try_iter().any(|message| {
            message["type"] == "status"
                && message["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("NVST"))
        }));

        let (responses, _) = engine.handle(command(json!({
            "id": "offer",
            "type": "offer",
            "context": context,
        })));
        assert_eq!(responses[0]["code"], "unknown-command");

        let (responses, _) = engine.handle(command(json!({
            "id": "stop",
            "type": "stop",
            "reason": "test complete",
        })));
        assert_eq!(responses[0]["type"], "ok");
        assert_eq!(lifecycle_state(&engine), State::Idle);
    }

    #[test]
    fn accepted_start_binds_the_hid_endpoint_and_termination_closes_it() {
        // Hold a live peer for the whole test. On Windows, sending to a closed
        // UDP port makes the next receive fail with WSAECONNRESET. That exits
        // the bundle thread, which unbinds HID before the assertion below can
        // observe the binding start() just installed.
        let peer = UdpSocket::bind("127.0.0.1:0").expect("HID test peer socket");
        let peer_port = peer.local_addr().expect("HID test peer address").port();
        let (sender, _receiver) = std::sync::mpsc::channel();
        let (media_sender, _media_receiver) = std::sync::mpsc::sync_channel(4);
        let mut engine = Engine::with_media_consumer(sender, media_sender);
        let mut context = synthetic_context("hid-endpoint-lifecycle", json!([]));
        context["settings"]["codec"] = json!("AV1");
        context["nvstVideo"] = json!({
            "clientUdpPort": unused_udp_port(),
            "videoPeerIp": "127.0.0.1",
            "videoPeerPort": peer_port,
            "srtpAesKeyHex": "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F",
            "srtpSaltHex": "00000000000000009ECA935E",
            "codec": "H264"
        });
        let (responses, _) = engine.handle(command(json!({
            "id": "start",
            "type": "start",
            "context": context,
        })));
        assert_eq!(responses[0]["type"], "ok");
        let generation = lock_lifecycle(&engine.lifecycle).generation;
        assert_eq!(engine.hid_runtime.session_generation(), Some(generation));
        assert!(
            engine
                .hid_runtime
                .bind_session(generation.wrapping_add(1))
                .is_some()
        );
        engine
            .hid_runtime
            .unbind_session(generation.wrapping_add(1));
        assert_eq!(engine.hid_runtime.session_generation(), None);

        if let Some(transport) = engine.nvst_transport.take() {
            transport.stop();
        }
        assert_eq!(
            engine.hid_runtime.session_generation(),
            None,
            "terminating the owned transport must close the HID endpoint"
        );
        assert!(
            engine.hid_runtime.bind_session(9_999).is_none(),
            "a closed endpoint must refuse late binding"
        );

        let (responses, _) = engine.handle(command(json!({
            "id": "stop",
            "type": "stop",
            "reason": "test complete",
        })));
        assert_eq!(responses[0]["type"], "ok");
        assert_eq!(lifecycle_state(&engine), State::Idle);
        assert!(engine.hid_runtime.bind_session(10_000).is_none());
    }

    #[test]
    fn explicit_invalid_nvst_handoff_fails_closed() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let mut context = synthetic_context("invalid-nvst-session", json!([]));
        context["nvstVideo"] = json!({
            "clientUdpPort": 0,
            "codec": "H264"
        });

        let (responses, _) = engine.handle(command(json!({
            "id": "start-invalid-nvst",
            "type": "start",
            "context": context,
        })));

        assert_eq!(responses[0]["code"], "invalid-nvst-handoff");
        assert_eq!(lifecycle_state(&engine), State::Idle);
        assert!(engine.nvst_transport.is_none());
        assert!(engine.hid_runtime.bind_session(1).is_none());
        assert_eq!(engine.hid_runtime.session_generation(), None);
    }

    #[test]
    fn explicit_nvst_mode_without_endpoint_fails_closed() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let mut context = synthetic_context("missing-nvst-session", json!([]));
        context["settings"]["transportMode"] = json!("nvst");

        let (responses, _) = engine.handle(command(json!({
            "id": "start-missing-nvst",
            "type": "start",
            "context": context,
        })));

        assert_eq!(responses[0]["code"], "missing-rtsps-endpoint");
        assert_eq!(lifecycle_state(&engine), State::Idle);
        assert!(engine.nvst_transport.is_none());
    }

    #[test]
    fn unused_nvst_reservation_can_be_released_idempotently() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);

        let (responses, _) = engine.handle(command(json!({
            "id": "bind",
            "type": "nvst-bind",
        })));
        assert_eq!(responses[0]["type"], "nvst-bound");
        assert!(engine.reserved_nvst_bundle.is_some());

        for id in ["unbind", "unbind-again"] {
            let (responses, _) = engine.handle(command(json!({
                "id": id,
                "type": "nvst-unbind",
            })));
            assert_eq!(responses[0]["type"], "ok");
            assert!(engine.reserved_nvst_bundle.is_none());
        }
    }

    #[test]
    fn start_rejects_invalid_contexts_and_missing_nvst_handoffs() {
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(sender);
        let invalid = command(json!({
            "id": "invalid",
            "type": "start",
            "context": {
                "session": { "sessionId": "", "serverIp": "host", "iceServers": [] },
                "settings": {},
                "shortcuts": {}
            }
        }));
        let (responses, _) = engine.handle(invalid);
        assert_eq!(responses[0]["code"], "invalid-context");
        assert_eq!(lifecycle_state(&engine), State::Idle);

        let (responses, _) = engine.handle(command(json!({
            "id": "missing-nvst",
            "type": "start",
            "context": synthetic_context("synthetic-session", json!([])),
        })));
        assert_eq!(responses[0]["code"], "nvst-handoff-required");
        assert_eq!(lifecycle_state(&engine), State::Idle);
    }

    #[test]
    fn derives_initial_media_dimensions_from_session_settings() {
        assert_eq!(
            media_stream_config(
                &serde_json::from_value(json!({
                    "session": {
                        "sessionId": "test",
                        "serverIp": "127.0.0.1",
                        "negotiatedStreamProfile": { "resolution": "3840x2160" }
                    },
                    "settings": { "resolution": "1920x1080" },
                    "shortcuts": {}
                }))
                .expect("context")
            ),
            MediaStreamConfig {
                width: 3840,
                height: 2160,
                ..MediaStreamConfig::default()
            }
        );
        assert_eq!(
            media_stream_config(
                &serde_json::from_value(json!({
                    "session": { "sessionId": "test", "serverIp": "127.0.0.1" },
                    "settings": { "resolution": "invalid" },
                    "shortcuts": {}
                }))
                .expect("context")
            ),
            MediaStreamConfig::default()
        );
    }
}
