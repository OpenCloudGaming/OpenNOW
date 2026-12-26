use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::audio::{
    AUDIO_WRITE_TIMEOUT, AudioSink, AudioWriteStatus, OpusDecoder, open_audio_fallback,
    open_audio_sink,
};
use crate::queue::{BoundedQueue, QueuePop, QueuePush};
use crate::timing::{DecodeTimingProbe, DecodeTimings};
use crate::video::{VideoDecoder, open_v4l2};
use crate::{
    AudioBackend, AudioConfig, AudioPacket, DecodedVideoFrame, EncodedVideoFrame, Error, Result,
    StreamFormat, Subsystem, VideoCodec,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecoderBackend {
    MediaCodec,
    Vulkan,
    Cuda,
    VaApi,
    V4l2,
    Ffmpeg,
}

impl DecoderBackend {
    pub fn embedded_presentation_error(self) -> Option<&'static str> {
        (self == Self::Vulkan).then_some(
            "embedded Vulkan requires a shared device with an isolated Qt graphics queue; an independent device cannot be presented by this stream view",
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecoderPreference {
    MediaCodecOnly,
    Automatic,
    HardwareOnly,
    VulkanOnly,
    CudaOnly,
    VaApiThenV4l2,
    V4l2ThenVaApi,
    VaApiOnly,
    V4l2Only,
    SoftwareOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleState {
    Starting,
    Running,
    Reconfiguring,
    Stopping,
    Stopped,
    Failed,
}

impl LifecycleState {
    fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Self::Starting,
                Self::Running | Self::Failed | Self::Stopping
            ) | (
                Self::Running,
                Self::Reconfiguring | Self::Stopping | Self::Failed
            ) | (
                Self::Reconfiguring,
                Self::Running | Self::Stopping | Self::Failed
            ) | (Self::Stopping, Self::Stopped | Self::Failed)
                | (Self::Failed, Self::Stopping)
        ) || self == next
    }
}

#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub codec: VideoCodec,
    pub stream_format: StreamFormat,
    pub decoder_preference: DecoderPreference,
    pub embedded_presentation: bool,
    pub vulkan_device: Option<Arc<crate::SharedVulkanDevice>>,
    pub v4l2_device: Option<PathBuf>,
    pub mediacodec_socket: Option<PathBuf>,
    pub encoded_queue_depth: usize,
    pub decoded_queue_depth: usize,
    pub audio: Option<AudioConfig>,
}

impl SessionConfig {
    pub fn new(stream_format: StreamFormat) -> Self {
        Self {
            codec: VideoCodec::H264,
            stream_format,
            decoder_preference: DecoderPreference::Automatic,
            embedded_presentation: false,
            vulkan_device: None,
            v4l2_device: None,
            mediacodec_socket: None,
            // Hardware decoders can briefly stop consuming while the driver
            // retires a large frame or reallocates surfaces. Four frames is
            // too small for a 120 Hz stream and turns a harmless burst into a
            // decoder reset. Keep this bounded, but absorb roughly two frame
            // batches before initiating keyframe recovery.
            encoded_queue_depth: 32,
            decoded_queue_depth: 3,
            audio: Some(AudioConfig::default()),
        }
    }

    fn validate(&self) -> Result<()> {
        if cfg!(feature = "hardware-only")
            && self.decoder_preference == DecoderPreference::SoftwareOnly
        {
            return Err(Error::unavailable(
                Subsystem::Session,
                "hardware-only build forbids software video decoding",
            ));
        }
        self.stream_format.validate()?;
        if self.encoded_queue_depth == 0 || self.encoded_queue_depth > 64 {
            return Err(Error::InvalidFormat(
                "encoded video queue depth must be between 1 and 64".to_owned(),
            ));
        }
        if self.decoded_queue_depth == 0 || self.decoded_queue_depth > 16 {
            return Err(Error::InvalidFormat(
                "decoded video queue depth must be between 1 and 16".to_owned(),
            ));
        }
        if let Some(audio) = &self.audio {
            audio.validate()?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Queued,
    DroppedOldest,
    Paused,
    AudioDisabled,
}

#[derive(Debug)]
pub enum BackendEvent {
    StateChanged(LifecycleState),
    DecoderSelected(DecoderBackend),
    DecoderChanged {
        from: DecoderBackend,
        to: DecoderBackend,
        reason: String,
    },
    AudioSelected(AudioBackend),
    AudioDecodeError {
        message: String,
        consecutive: u32,
    },
    AudioOutputError {
        backend: AudioBackend,
        message: String,
    },
    AudioOutputRecovered {
        from: AudioBackend,
        to: AudioBackend,
    },
    AudioUnavailable {
        backend: AudioBackend,
        reason: String,
        rejected: u64,
    },
    FormatChanged(StreamFormat),
    NeedKeyframe,
    QueueOverflow {
        media: &'static str,
        count: usize,
    },
    DeviceLost {
        subsystem: Subsystem,
        reason: String,
    },
    Error(String),
}

enum VideoCommand {
    Decode {
        frame: EncodedVideoFrame,
        generation: u64,
        reset: bool,
    },
    Reconfigure {
        format: StreamFormat,
        generation: u64,
    },
}

type EventQueue = Arc<BoundedQueue<BackendEvent>>;

struct VideoWorkerCompletion {
    startup: mpsc::SyncSender<Result<DecoderBackend>>,
    close_error: Arc<Mutex<Option<Error>>>,
}

pub struct LinuxSession {
    config: SessionConfig,
    state: Arc<Mutex<LifecycleState>>,
    video_commands: Arc<BoundedQueue<VideoCommand>>,
    decoded_frames: Arc<BoundedQueue<DecodedVideoFrame>>,
    audio_packets: Option<Arc<BoundedQueue<AudioPacket>>>,
    audio_unavailable: Arc<AtomicBool>,
    events: EventQueue,
    video_generation: AtomicU64,
    video_needs_keyframe: AtomicBool,
    paused: AtomicBool,
    video_submit: Mutex<()>,
    decode_timings: DecodeTimingProbe,
    video_worker: Option<JoinHandle<()>>,
    video_close_error: Arc<Mutex<Option<Error>>>,
    audio_worker: Option<JoinHandle<()>>,
}

const VIDEO_WORKER_STOP_TIMEOUT: Duration = Duration::from_secs(3);

/// Joins a video worker whose command queue is closed. One that is still busy after `limit` is stuck
/// in its decoder and left behind: it holds shares of all it uses, and ends by itself if the decoder
/// ever returns.
fn end_video_worker(worker: JoinHandle<()>, limit: Duration) -> Result<()> {
    let deadline = Instant::now() + limit;
    while !worker.is_finished() {
        if Instant::now() >= deadline {
            eprintln!("The Linux video decoder is stuck, so its thread is left behind");
            return Err(Error::backend(
                Subsystem::Session,
                "the video decoder did not stop in time",
            ));
        }
        thread::sleep(Duration::from_millis(1));
    }
    worker.join().map_err(|_| Error::WorkerPanic("video"))
}

impl LinuxSession {
    pub fn start(config: SessionConfig) -> Result<Self> {
        Self::start_inner(config, None)
    }

    pub fn start_with_output_notifications(
        config: SessionConfig,
    ) -> Result<(Self, mpsc::Receiver<()>)> {
        let (ready, output) = mpsc::sync_channel(1);
        Self::start_inner(config, Some(ready)).map(|session| (session, output))
    }

    fn start_inner(config: SessionConfig, ready: Option<mpsc::SyncSender<()>>) -> Result<Self> {
        config.validate()?;
        let state = Arc::new(Mutex::new(LifecycleState::Starting));
        let video_commands = Arc::new(BoundedQueue::new(config.encoded_queue_depth));
        let decoded_frames = Arc::new(BoundedQueue::with_output_notification(
            config.decoded_queue_depth,
            ready.clone(),
        ));
        let events = Arc::new(BoundedQueue::with_output_notification(64, ready));
        let (startup_tx, startup_rx) = mpsc::sync_channel(1);
        let decode_timings = DecodeTimingProbe::default();
        let video_close_error = Arc::new(Mutex::new(None));
        let video_worker = {
            let config = config.clone();
            let state = Arc::clone(&state);
            let commands = Arc::clone(&video_commands);
            let decoded = Arc::clone(&decoded_frames);
            let events = Arc::clone(&events);
            let decode_timings = decode_timings.clone();
            let close_error = Arc::clone(&video_close_error);
            thread::Builder::new()
                .name("opennow-linux-video".to_owned())
                .spawn(move || {
                    run_video_worker(
                        config,
                        state,
                        commands,
                        decoded,
                        events,
                        decode_timings,
                        VideoWorkerCompletion {
                            startup: startup_tx,
                            close_error,
                        },
                    )
                })
                .map_err(|error| Error::io(Subsystem::Session, error))?
        };
        match startup_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                video_commands.close();
                let _ = end_video_worker(video_worker, VIDEO_WORKER_STOP_TIMEOUT);
                return Err(error);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                video_commands.close();
                let _ = end_video_worker(video_worker, VIDEO_WORKER_STOP_TIMEOUT);
                return Err(Error::WorkerPanic("video startup"));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                video_commands.close();
                // It has had its time.
                let _ = end_video_worker(video_worker, Duration::ZERO);
                return Err(Error::backend(
                    Subsystem::Session,
                    "video worker startup timed out and was cancelled",
                ));
            }
        }

        let audio_unavailable = Arc::new(AtomicBool::new(false));
        let (audio_packets, audio_worker) = if let Some(audio_config) = config.audio.clone() {
            let queue = Arc::new(BoundedQueue::new(audio_config.queue_depth));
            let (audio_start_tx, audio_start_rx) = mpsc::sync_channel(1);
            let worker = {
                let queue = Arc::clone(&queue);
                let events = Arc::clone(&events);
                let unavailable = Arc::clone(&audio_unavailable);
                match thread::Builder::new()
                    .name("opennow-linux-audio".to_owned())
                    .spawn(move || {
                        run_audio_worker(
                            audio_config,
                            queue,
                            events,
                            unavailable,
                            audio_start_tx,
                            open_audio_sink,
                        )
                    }) {
                    Ok(worker) => worker,
                    Err(error) => {
                        video_commands.close();
                        let _ = end_video_worker(video_worker, VIDEO_WORKER_STOP_TIMEOUT);
                        return Err(Error::io(Subsystem::Session, error));
                    }
                }
            };
            match audio_start_rx.recv_timeout(Duration::from_secs(3)) {
                Ok(Ok(_)) => (Some(queue), Some(worker)),
                Ok(Err(error)) => {
                    queue.close();
                    let _ = worker.join();
                    video_commands.close();
                    let _ = end_video_worker(video_worker, VIDEO_WORKER_STOP_TIMEOUT);
                    return Err(error);
                }
                Err(_) => {
                    queue.close();
                    let _ = worker.join();
                    video_commands.close();
                    let _ = end_video_worker(video_worker, VIDEO_WORKER_STOP_TIMEOUT);
                    return Err(Error::backend(
                        Subsystem::Session,
                        "audio worker startup timed out",
                    ));
                }
            }
        } else {
            (None, None)
        };

        Ok(Self {
            config,
            state,
            video_commands,
            decoded_frames,
            audio_packets,
            audio_unavailable,
            events,
            video_generation: AtomicU64::new(0),
            video_needs_keyframe: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            video_submit: Mutex::new(()),
            decode_timings,
            video_worker: Some(video_worker),
            video_close_error,
            audio_worker,
        })
    }

    pub fn state(&self) -> LifecycleState {
        *self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn decode_timings(&self) -> DecodeTimings {
        self.decode_timings.snapshot()
    }

    pub fn submit_video(&self, frame: EncodedVideoFrame) -> Result<PushOutcome> {
        frame.validate()?;
        if self.state() != LifecycleState::Running {
            return Err(Error::NotRunning);
        }
        if self.paused.load(Ordering::Acquire) {
            return Ok(PushOutcome::Paused);
        }
        let _submission = self
            .video_submit
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        queue_video_command(
            &self.video_commands,
            &self.events,
            &self.video_generation,
            &self.video_needs_keyframe,
            frame,
        )
    }

    pub fn submit_audio(&self, packet: AudioPacket) -> Result<PushOutcome> {
        packet.validate()?;
        if self.state() != LifecycleState::Running {
            return Err(Error::NotRunning);
        }
        if self.audio_unavailable.load(Ordering::Acquire) {
            return Ok(PushOutcome::AudioDisabled);
        }
        if self.paused.load(Ordering::Acquire) {
            return Ok(PushOutcome::Paused);
        }
        let queue = self.audio_packets.as_ref().ok_or_else(|| {
            Error::unavailable(Subsystem::Session, "audio is disabled for this session")
        })?;
        submit_audio_packet(queue, &self.audio_unavailable, &self.events, packet)
    }

    pub fn reconfigure(&self, format: StreamFormat) -> Result<()> {
        format.validate()?;
        if self.state() != LifecycleState::Running {
            return Err(Error::NotRunning);
        }
        let _submission = self
            .video_submit
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        self.video_needs_keyframe.store(true, Ordering::Release);
        let generation = self.video_generation.fetch_add(1, Ordering::AcqRel) + 1;
        match self
            .video_commands
            .replace(VideoCommand::Reconfigure { format, generation })
        {
            QueuePush::Added | QueuePush::DroppedOldest => Ok(()),
            QueuePush::Full => unreachable!(),
            QueuePush::Closed => Err(Error::QueueClosed),
        }
    }

    pub fn set_paused(&self, paused: bool) -> Result<()> {
        if self.state() != LifecycleState::Running {
            return Err(Error::NotRunning);
        }
        let was_paused = self.paused.swap(paused, Ordering::AcqRel);
        if was_paused == paused {
            return Ok(());
        }
        self.video_commands.clear();
        self.decoded_frames.clear();
        if let Some(audio) = &self.audio_packets {
            audio.clear();
        }
        if !paused {
            self.reconfigure(self.config.stream_format)?;
        }
        Ok(())
    }

    pub fn try_recv_frame(&self) -> Option<DecodedVideoFrame> {
        self.decoded_frames.try_pop()
    }

    pub fn try_recv_latest_frame(&self) -> Option<(DecodedVideoFrame, usize)> {
        self.decoded_frames.try_pop_latest()
    }

    pub fn recv_frame_timeout(&self, timeout: Duration) -> Option<DecodedVideoFrame> {
        self.decoded_frames.pop_timeout(timeout)
    }

    pub fn try_recv_event(&self) -> Option<BackendEvent> {
        self.events.try_pop()
    }

    pub fn notify_output(&self) {
        self.decoded_frames.notify_output();
    }

    pub fn stop(&mut self) -> Result<()> {
        let current = self.state();
        if matches!(current, LifecycleState::Stopped) {
            return Ok(());
        }
        transition_state(&self.state, LifecycleState::Stopping, &self.events);
        self.video_commands.close();
        if let Some(queue) = &self.audio_packets {
            queue.close();
        }
        let mut failure = None;
        if let Some(worker) = self.video_worker.take() {
            failure = end_video_worker(worker, VIDEO_WORKER_STOP_TIMEOUT).err();
        }
        if let Some(error) = self
            .video_close_error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            if failure.is_none() {
                failure = Some(error);
            }
        }
        if let Some(worker) = self.audio_worker.take() {
            if worker.join().is_err() && failure.is_none() {
                failure = Some(Error::WorkerPanic("audio"));
            }
        }
        self.decoded_frames.close();
        if self.state() == LifecycleState::Failed {
            transition_state(&self.state, LifecycleState::Stopping, &self.events);
        }
        transition_state(&self.state, LifecycleState::Stopped, &self.events);
        failure.map_or(Ok(()), Err)
    }

    pub fn config(&self) -> &SessionConfig {
        &self.config
    }
}

impl Drop for LinuxSession {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn queue_video_command(
    commands: &BoundedQueue<VideoCommand>,
    events: &EventQueue,
    generation: &AtomicU64,
    needs_keyframe: &AtomicBool,
    frame: EncodedVideoFrame,
) -> Result<PushOutcome> {
    // Once an access unit has been dropped, later inter-frames are no longer
    // decodable. Do not let them fill the queue or evict the recovery IDR.
    // The first keyframe atomically replaces only decode work (never control
    // commands) and starts a fresh decoder generation.
    if needs_keyframe.load(Ordering::Acquire) {
        if !frame.keyframe {
            return Ok(PushOutcome::DroppedOldest);
        }
        let generation = generation.fetch_add(1, Ordering::AcqRel) + 1;
        return match commands.replace_where(
            VideoCommand::Decode {
                frame,
                generation,
                reset: true,
            },
            |queued| matches!(queued, VideoCommand::Decode { .. }),
        ) {
            QueuePush::Added => {
                needs_keyframe.store(false, Ordering::Release);
                Ok(PushOutcome::Queued)
            }
            // Replacing stale decode work is the point of the recovery: the
            // keyframe itself is queued, and the caller must see that so it can
            // clear its keyframe-request latch.
            QueuePush::DroppedOldest => {
                needs_keyframe.store(false, Ordering::Release);
                Ok(PushOutcome::Queued)
            }
            QueuePush::Full => Ok(PushOutcome::DroppedOldest),
            QueuePush::Closed => Err(Error::QueueClosed),
        };
    }

    let active_generation = generation.load(Ordering::Acquire);
    match commands.push(VideoCommand::Decode {
        frame: frame.clone(),
        generation: active_generation,
        reset: false,
    }) {
        QueuePush::Added => Ok(PushOutcome::Queued),
        QueuePush::Full => {
            emit(
                events,
                BackendEvent::QueueOverflow {
                    media: "video",
                    count: 1,
                },
            );
            needs_keyframe.store(true, Ordering::Release);

            // A keyframe that happens to arrive at the overflow boundary can
            // recover immediately. Non-keyframes are deliberately discarded;
            // preserving the already queued contiguous frames is preferable to
            // repeatedly reopening the decoder with an undecodable P-frame.
            if frame.keyframe {
                let recovery_generation = generation.fetch_add(1, Ordering::AcqRel) + 1;
                match commands.replace_where(
                    VideoCommand::Decode {
                        frame,
                        generation: recovery_generation,
                        reset: true,
                    },
                    |queued| matches!(queued, VideoCommand::Decode { .. }),
                ) {
                    QueuePush::Closed => return Err(Error::QueueClosed),
                    QueuePush::Added | QueuePush::DroppedOldest => {
                        needs_keyframe.store(false, Ordering::Release);
                        return Ok(PushOutcome::Queued);
                    }
                    QueuePush::Full => {}
                }
            } else {
                emit(events, BackendEvent::NeedKeyframe);
            }
            Ok(PushOutcome::DroppedOldest)
        }
        QueuePush::DroppedOldest => unreachable!(),
        QueuePush::Closed => Err(Error::QueueClosed),
    }
}

#[derive(Default)]
struct ReferenceRecovery {
    attempts_without_output: u8,
}

impl ReferenceRecovery {
    fn try_recover(&mut self) -> bool {
        if self.attempts_without_output >= 3 {
            return false;
        }
        self.attempts_without_output += 1;
        true
    }

    fn decoded_output(&mut self) {
        self.attempts_without_output = 0;
    }
}

fn publish_video_readiness(
    state: &Mutex<LifecycleState>,
    events: &EventQueue,
    backend: DecoderBackend,
    startup: &mpsc::SyncSender<Result<DecoderBackend>>,
) -> bool {
    emit(events, BackendEvent::DecoderSelected(backend));
    transition_state(state, LifecycleState::Running, events);
    startup.send(Ok(backend)).is_ok()
}

fn run_video_worker(
    config: SessionConfig,
    state: Arc<Mutex<LifecycleState>>,
    commands: Arc<BoundedQueue<VideoCommand>>,
    decoded: Arc<BoundedQueue<DecodedVideoFrame>>,
    events: EventQueue,
    decode_timings: DecodeTimingProbe,
    completion: VideoWorkerCompletion,
) {
    let VideoWorkerCompletion {
        startup,
        close_error,
    } = completion;
    let (mut backend, mut decoder) = match open_preferred_decoder(&config, config.stream_format) {
        Ok(opened) => opened,
        Err(error) => {
            let _ = startup.send(Err(error));
            transition_state(&state, LifecycleState::Failed, &events);
            return;
        }
    };
    if !publish_video_readiness(&state, &events, backend, &startup) {
        finish_video_close(&mut decoder, &close_error, &state, &events);
        return;
    }
    // Never feed a fresh hardware decoder an inter-frame packet. In
    // particular, an AV1 stream can deliver its sequence header separately;
    // treating the following delta frame as startup input caused an avoidable
    // backend fallback and a large visible hitch.
    let mut need_keyframe = true;
    let mut reference_recovery = ReferenceRecovery::default();
    emit(&events, BackendEvent::NeedKeyframe);

    let mut active_format = config.stream_format;
    let mut active_generation = 0;
    let mut backlog_since: Option<Instant> = None;
    loop {
        // Every recovery ends in a wait for a keyframe; a backlog is measured
        // from that keyframe, not from before the recovery.
        if need_keyframe {
            backlog_since = None;
        }
        let poll_output = decoder_needs_poll(backend, config.codec);
        let command =
            match commands.wait_pop(Duration::from_millis(if poll_output { 5 } else { 100 })) {
                QueuePop::Item(command) => Some(command),
                QueuePop::TimedOut if poll_output => None,
                QueuePop::TimedOut => continue,
                QueuePop::Closed => break,
            };
        let frame = match command {
            Some(VideoCommand::Reconfigure { format, generation }) => {
                if generation < active_generation {
                    continue;
                }
                transition_state(&state, LifecycleState::Reconfiguring, &events);
                finish_decoder_drain(
                    flush_decoder(&mut decoder),
                    &decoded,
                    &events,
                    &decode_timings,
                    "reconfigure",
                );
                decoded.clear();
                decode_timings.clear();
                if backend == DecoderBackend::MediaCodec {
                    if let Err(error) = close_decoder(&mut decoder) {
                        report_video_close_error(error, &close_error, &state, &events);
                        return;
                    }
                    drop(decoder);
                }
                match open_preferred_decoder(&config, format) {
                    Ok((new_backend, new_decoder)) => {
                        if new_backend != backend {
                            emit(
                                &events,
                                BackendEvent::DecoderChanged {
                                    from: backend,
                                    to: new_backend,
                                    reason: "stream format changed".to_owned(),
                                },
                            );
                        }
                        backend = new_backend;
                        decoder = new_decoder;
                        active_format = format;
                        active_generation = generation;
                        need_keyframe = true;
                        emit(&events, BackendEvent::FormatChanged(format));
                        emit(&events, BackendEvent::NeedKeyframe);
                        transition_state(&state, LifecycleState::Running, &events);
                    }
                    Err(error) => {
                        report_worker_error(&state, &events, error);
                        return;
                    }
                }
                continue;
            }
            Some(VideoCommand::Decode {
                frame,
                generation,
                reset,
            }) => {
                if generation < active_generation {
                    continue;
                }
                if (reset || generation > active_generation)
                    && !(backend == DecoderBackend::MediaCodec && need_keyframe)
                {
                    decoded.clear();
                    decode_timings.clear();
                    // Reopening a hardware decoder takes long enough (V4L2
                    // stream off/on, buffer allocation) for the encoded queue
                    // to overflow again, so one overflow turned into seconds of
                    // back-to-back recoveries. Decoders that can drop their
                    // state in place (FFmpeg: avcodec_flush_buffers) do that.
                    if !decoder.reset_in_place() {
                        if backend == DecoderBackend::MediaCodec {
                            if let Err(error) = close_decoder(&mut decoder) {
                                report_video_close_error(error, &close_error, &state, &events);
                                return;
                            }
                            drop(decoder);
                        }
                        match open_preferred_decoder(&config, active_format) {
                            Ok((new_backend, new_decoder)) => {
                                if new_backend != backend {
                                    emit(
                                        &events,
                                        BackendEvent::DecoderChanged {
                                            from: backend,
                                            to: new_backend,
                                            reason: "encoded queue discontinuity".to_owned(),
                                        },
                                    );
                                }
                                backend = new_backend;
                                decoder = new_decoder;
                            }
                            Err(error) => {
                                report_worker_error(&state, &events, error);
                                return;
                            }
                        }
                    }
                    need_keyframe = true;
                }
                active_generation = generation;
                if need_keyframe && !frame.keyframe {
                    continue;
                }
                Some(frame)
            }
            None => None,
        };
        if let Some(frame) = frame.as_ref() {
            decode_timings.record_submission(frame.timestamp_us);
        }
        let call_started = Instant::now();
        let result = if let Some(frame) = frame.as_ref() {
            decode_frame(&mut decoder, frame)
        } else {
            poll_decoder(&mut decoder)
        };
        let call_duration = call_started.elapsed();
        match result {
            Ok(frames) => {
                // Only a submitted frame ends the wait for a keyframe: the gate
                // already let it through. Polled output can be left over from
                // before a stale backlog was dropped, and says nothing about
                // the deltas that follow.
                if frame.is_some() {
                    need_keyframe = false;
                }
                if !frames.is_empty() {
                    reference_recovery.decoded_output();
                }
                if let Some(format) = decoder.take_format_change() {
                    active_format = format;
                    emit(&events, BackendEvent::FormatChanged(format));
                }
                record_decoded_outputs(&decode_timings, &frames);
                decode_timings.record_call(call_duration, !frames.is_empty());
                enqueue_frames(&decoded, &events, frames);
                // A short stall leaves a backlog that a decoder running just
                // under the frame interval drains only slowly, keeping the
                // picture late for seconds. Drop it instead and restart from
                // a keyframe, as a queue overflow would.
                if frame.is_some() && commands.len() >= BACKLOG_FRAMES {
                    let now = Instant::now();
                    let since = *backlog_since.get_or_insert(now);
                    if now.duration_since(since) >= STALE_BACKLOG {
                        backlog_since = None;
                        let backlog = drop_stale_backlog(&commands, active_generation);
                        emit(
                            &events,
                            BackendEvent::QueueOverflow {
                                media: "video",
                                count: backlog.dropped,
                            },
                        );
                        if !backlog.recovery_queued {
                            need_keyframe = true;
                            emit(&events, BackendEvent::NeedKeyframe);
                        }
                    }
                } else {
                    backlog_since = None;
                }
            }
            Err(error @ Error::ReferenceLost { .. }) => {
                decoded.clear();
                if !reference_recovery.try_recover() {
                    finish_video_close(&mut decoder, &close_error, &state, &events);
                    report_worker_error(&state, &events, error);
                    return;
                }
                if let Err(error) = close_decoder(&mut decoder) {
                    report_video_close_error(error, &close_error, &state, &events);
                    return;
                }
                drop(decoder);
                match open_decoder(&config, active_format, backend) {
                    Ok(new_decoder) => decoder = new_decoder,
                    Err(error) => {
                        report_worker_error(&state, &events, error);
                        return;
                    }
                }
                decode_timings.clear();
                need_keyframe = true;
                emit(&events, BackendEvent::NeedKeyframe);
            }
            Err(error) => match open_fallback_decoder(&config, active_format, backend) {
                Ok((new_backend, mut new_decoder)) => {
                    let reason = error.to_string();
                    emit(
                        &events,
                        BackendEvent::DecoderChanged {
                            from: backend,
                            to: new_backend,
                            reason,
                        },
                    );
                    backend = new_backend;
                    decode_timings.clear();
                    if let Some(frame) = frame.as_ref().filter(|frame| frame.keyframe) {
                        decode_timings.record_submission(frame.timestamp_us);
                        let retry_started = Instant::now();
                        match decode_frame(&mut new_decoder, frame) {
                            Ok(frames) => {
                                if let Some(format) = new_decoder.take_format_change() {
                                    active_format = format;
                                    emit(&events, BackendEvent::FormatChanged(format));
                                }
                                record_decoded_outputs(&decode_timings, &frames);
                                decode_timings
                                    .record_call(retry_started.elapsed(), !frames.is_empty());
                                enqueue_frames(&decoded, &events, frames);
                            }
                            Err(fallback_error) => {
                                report_worker_error(&state, &events, fallback_error);
                                return;
                            }
                        }
                        need_keyframe = false;
                    } else {
                        need_keyframe = true;
                        emit(&events, BackendEvent::NeedKeyframe);
                    }
                    decoder = new_decoder;
                }
                Err(_) => {
                    finish_video_close(&mut decoder, &close_error, &state, &events);
                    report_worker_error(&state, &events, error);
                    return;
                }
            },
        }
    }
    finish_decoder_drain(
        flush_decoder(&mut decoder),
        &decoded,
        &events,
        &decode_timings,
        "shutdown",
    );
    finish_video_close(&mut decoder, &close_error, &state, &events);
}

fn finish_video_close(
    decoder: &mut Box<dyn VideoDecoder>,
    close_error: &Mutex<Option<Error>>,
    state: &Mutex<LifecycleState>,
    events: &EventQueue,
) {
    if let Err(error) = close_decoder(decoder) {
        report_video_close_error(error, close_error, state, events);
    }
}

fn report_video_close_error(
    error: Error,
    close_error: &Mutex<Option<Error>>,
    state: &Mutex<LifecycleState>,
    events: &EventQueue,
) {
    let message = error.to_string();
    *close_error
        .lock()
        .unwrap_or_else(|poison| poison.into_inner()) = Some(error);
    report_worker_error(state, events, Error::backend(Subsystem::Session, message));
}

fn decoder_needs_poll(backend: DecoderBackend, codec: VideoCodec) -> bool {
    backend == DecoderBackend::MediaCodec
        || (backend == DecoderBackend::V4l2 && codec == VideoCodec::H264)
}

/// Encoded frames still queued after a decode. A backlog this deep that does
/// not drain (the decoder keeps pace but no longer catches up) only adds
/// latency; past `STALE_BACKLOG` it is dropped and a keyframe requested.
const BACKLOG_FRAMES: usize = 12;
const STALE_BACKLOG: Duration = Duration::from_millis(250);

struct StaleBacklog {
    dropped: usize,
    /// A newer generation's keyframe is queued, so the recovery it starts is
    /// already on its way and no other keyframe has to be requested.
    recovery_queued: bool,
}

/// Drops the frames of the generation being decoded. A queue overflow can have
/// put a newer generation behind them, and that one is the recovery itself.
fn drop_stale_backlog(commands: &BoundedQueue<VideoCommand>, generation: u64) -> StaleBacklog {
    let mut recovery_queued = false;
    let dropped = commands.remove_where(|queued| match queued {
        VideoCommand::Decode {
            frame,
            generation: queued,
            ..
        } if *queued > generation => {
            recovery_queued |= frame.keyframe;
            false
        }
        VideoCommand::Decode { .. } => true,
        VideoCommand::Reconfigure { .. } => false,
    });
    StaleBacklog {
        dropped,
        recovery_queued,
    }
}

const AUDIO_DECODE_STRIKES_BEFORE_RESET: u32 = 8;
const AUDIO_DECODER_RESET_LIMIT: u32 = 2;

struct AudioRecovery {
    consecutive_rejections: u32,
    rejections: u64,
    resets: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioRecoveryAction {
    Skip,
    ResetDecoder,
    GiveUp,
}

impl AudioRecovery {
    fn record_decoded(&mut self) {
        self.consecutive_rejections = 0;
    }

    fn record_rejection(&mut self) -> AudioRecoveryAction {
        self.consecutive_rejections += 1;
        self.rejections += 1;
        if self.consecutive_rejections < AUDIO_DECODE_STRIKES_BEFORE_RESET {
            return AudioRecoveryAction::Skip;
        }
        if self.resets >= AUDIO_DECODER_RESET_LIMIT {
            return AudioRecoveryAction::GiveUp;
        }
        AudioRecoveryAction::ResetDecoder
    }

    fn record_reset(&mut self) {
        self.consecutive_rejections = 0;
        self.resets += 1;
    }
}

fn audio_unavailable(
    packets: &BoundedQueue<AudioPacket>,
    events: &EventQueue,
    unavailable: &AtomicBool,
    backend: AudioBackend,
    recovery: &AudioRecovery,
    reason: String,
) {
    unavailable.store(true, Ordering::Release);
    packets.close();
    emit(
        events,
        BackendEvent::AudioUnavailable {
            backend,
            reason,
            rejected: recovery.rejections,
        },
    );
}

fn submit_audio_packet(
    queue: &BoundedQueue<AudioPacket>,
    unavailable: &AtomicBool,
    events: &EventQueue,
    packet: AudioPacket,
) -> Result<PushOutcome> {
    if unavailable.load(Ordering::Acquire) {
        return Ok(PushOutcome::AudioDisabled);
    }
    match queue.push_latest(packet) {
        QueuePush::Added => Ok(PushOutcome::Queued),
        QueuePush::DroppedOldest => {
            emit(
                events,
                BackendEvent::QueueOverflow {
                    media: "audio",
                    count: 1,
                },
            );
            Ok(PushOutcome::DroppedOldest)
        }
        QueuePush::Full => unreachable!(),
        QueuePush::Closed => {
            if unavailable.load(Ordering::Acquire) {
                Ok(PushOutcome::AudioDisabled)
            } else {
                Err(Error::QueueClosed)
            }
        }
    }
}

fn run_audio_worker(
    config: AudioConfig,
    packets: Arc<BoundedQueue<AudioPacket>>,
    events: EventQueue,
    unavailable: Arc<AtomicBool>,
    startup: mpsc::SyncSender<Result<AudioBackend>>,
    open_sink: impl Fn(&AudioConfig) -> Result<Box<dyn AudioSink + Send>>,
) {
    let mut opus = match OpusDecoder::open(&config) {
        Ok(decoder) => decoder,
        Err(error) => {
            let _ = startup.send(Err(error));
            return;
        }
    };
    let open = || open_sink(&config);
    let sink = match open() {
        Ok(sink) => sink,
        Err(error) => {
            let _ = startup.send(Err(error));
            return;
        }
    };
    let mut output = AudioOutput::new(sink);
    let _ = startup.send(Ok(output.backend));
    emit(&events, BackendEvent::AudioSelected(output.backend));
    let mut recovery = AudioRecovery {
        consecutive_rejections: 0,
        rejections: 0,
        resets: 0,
    };
    let mut rebuild_decoder = false;
    loop {
        if rebuild_decoder {
            rebuild_decoder = false;
            match OpusDecoder::open(&config) {
                Ok(decoder) => {
                    opus = decoder;
                    recovery.record_reset();
                }
                Err(error) => {
                    audio_unavailable(
                        &packets,
                        &events,
                        &unavailable,
                        output.backend,
                        &recovery,
                        format!("the Opus decoder could not be rebuilt: {error}"),
                    );
                    return;
                }
            }
        }
        let packet = match packets.wait_pop(Duration::from_millis(100)) {
            QueuePop::Item(packet) => packet,
            QueuePop::TimedOut => continue,
            QueuePop::Closed => break,
        };
        let concealed = match opus.conceal_before(&packet) {
            Ok(pcm) => pcm,
            Err(error) => {
                opus.record_dropped_packet(&packet);
                match record_audio_decode_failure(&events, &mut recovery, error.to_string()) {
                    AudioRecoveryAction::Skip => {}
                    AudioRecoveryAction::ResetDecoder => rebuild_decoder = true,
                    AudioRecoveryAction::GiveUp => {
                        audio_unavailable(
                            &packets,
                            &events,
                            &unavailable,
                            output.backend,
                            &recovery,
                            format!("the audio decoder rejected {} packets", recovery.rejections),
                        );
                        return;
                    }
                }
                continue;
            }
        };
        if !concealed.is_empty() {
            match output.write_or_reopen(&config, &events, &packets, concealed, &open) {
                Ok(false) => {}
                Ok(true) => continue,
                Err(AudioWriteError::Closed) => return,
                Err(AudioWriteError::Failed {
                    backend, reason, ..
                }) => {
                    audio_unavailable(
                        &packets,
                        &events,
                        &unavailable,
                        backend,
                        &recovery,
                        format!("audio output was lost and could not be replaced: {reason}"),
                    );
                    return;
                }
            }
        }
        let pcm = match opus.decode(&packet) {
            Ok(pcm) => {
                recovery.record_decoded();
                pcm
            }
            Err(error) => {
                opus.record_dropped_packet(&packet);
                match record_audio_decode_failure(&events, &mut recovery, error.to_string()) {
                    AudioRecoveryAction::Skip => {}
                    AudioRecoveryAction::ResetDecoder => rebuild_decoder = true,
                    AudioRecoveryAction::GiveUp => {
                        audio_unavailable(
                            &packets,
                            &events,
                            &unavailable,
                            output.backend,
                            &recovery,
                            format!("the audio decoder rejected {} packets", recovery.rejections),
                        );
                        return;
                    }
                }
                continue;
            }
        };
        match output.write_or_reopen(&config, &events, &packets, pcm, &open) {
            Ok(_) => {}
            Err(AudioWriteError::Closed) => return,
            Err(AudioWriteError::Failed {
                backend, reason, ..
            }) => {
                audio_unavailable(
                    &packets,
                    &events,
                    &unavailable,
                    backend,
                    &recovery,
                    format!("audio output was lost and could not be replaced: {reason}"),
                );
                return;
            }
        }
    }
}

fn record_audio_decode_failure(
    events: &EventQueue,
    recovery: &mut AudioRecovery,
    message: String,
) -> AudioRecoveryAction {
    let action = recovery.record_rejection();
    emit(
        events,
        BackendEvent::AudioDecodeError {
            message,
            consecutive: recovery.consecutive_rejections,
        },
    );
    action
}

enum AudioWriteError {
    Closed,
    Failed {
        backend: AudioBackend,
        reason: String,
        stalled: bool,
    },
}

const AUDIO_REOPEN_LIMIT: u32 = 6;
const AUDIO_REOPEN_HEALTHY_AFTER: Duration = Duration::from_secs(10);

#[derive(Default)]
struct AudioOutputRetry {
    attempts: u32,
    accepted: Option<(Instant, Instant)>,
}

impl AudioOutputRetry {
    fn next_delay(&mut self) -> Option<Duration> {
        self.accepted = None;
        if self.attempts == AUDIO_REOPEN_LIMIT {
            return None;
        }
        let delay = Duration::from_millis(500 << self.attempts.min(3));
        self.attempts += 1;
        Some(delay)
    }

    fn record_accepted(&mut self, now: Instant) {
        if self.attempts == 0 {
            return;
        }
        let (first, last) = self.accepted.get_or_insert((now, now));
        if now.duration_since(*last) >= AUDIO_WRITE_TIMEOUT {
            *first = now;
        }
        *last = now;
        if now.duration_since(*first) >= AUDIO_REOPEN_HEALTHY_AFTER {
            *self = Self::default();
        }
    }
}

struct AudioOutput {
    sink: Option<Box<dyn AudioSink + Send>>,
    backend: AudioBackend,
    recovery_from: Option<AudioBackend>,
    retry: AudioOutputRetry,
}

impl AudioOutput {
    fn new(sink: Box<dyn AudioSink + Send>) -> Self {
        Self {
            backend: sink.backend(),
            sink: Some(sink),
            recovery_from: None,
            retry: AudioOutputRetry::default(),
        }
    }

    fn write_or_reopen(
        &mut self,
        config: &AudioConfig,
        events: &EventQueue,
        packets: &BoundedQueue<AudioPacket>,
        pcm: &[f32],
        open: &impl Fn() -> Result<Box<dyn AudioSink + Send>>,
    ) -> std::result::Result<bool, AudioWriteError> {
        if pcm.is_empty() {
            return Ok(false);
        }
        match self.write(config, events, pcm, &|| packets.is_closed()) {
            Ok(status) => {
                if status == AudioWriteStatus::Accepted {
                    self.retry.record_accepted(Instant::now());
                } else {
                    self.retry.accepted = None;
                }
                Ok(false)
            }
            Err(AudioWriteError::Failed {
                backend,
                reason,
                stalled: true,
            }) => {
                self.reopen(events, packets, open, backend, reason)?;
                Ok(true)
            }
            Err(error) => Err(error),
        }
    }

    fn reopen(
        &mut self,
        events: &EventQueue,
        packets: &BoundedQueue<AudioPacket>,
        open: &impl Fn() -> Result<Box<dyn AudioSink + Send>>,
        backend: AudioBackend,
        reason: String,
    ) -> std::result::Result<(), AudioWriteError> {
        drop(self.sink.take());
        while let Some(delay) = self.retry.next_delay() {
            if packets.wait_for_close(delay) {
                return Err(AudioWriteError::Closed);
            }
            let opened = open();
            if packets.is_closed() {
                return Err(AudioWriteError::Closed);
            }
            match opened {
                Ok(sink) => {
                    self.recovery_from.get_or_insert(self.backend);
                    if self.backend != sink.backend() {
                        self.backend = sink.backend();
                        emit(events, BackendEvent::AudioSelected(self.backend));
                    }
                    self.sink = Some(sink);
                    let count = packets.remove_where(|_| true);
                    if count > 0 {
                        emit(
                            events,
                            BackendEvent::QueueOverflow {
                                media: "audio",
                                count,
                            },
                        );
                    }
                    return Ok(());
                }
                Err(error) => emit(
                    events,
                    BackendEvent::AudioOutputError {
                        backend,
                        message: error.to_string(),
                    },
                ),
            }
        }
        if packets.is_closed() {
            return Err(AudioWriteError::Closed);
        }
        Err(AudioWriteError::Failed {
            backend,
            reason: format!("stalled output exhausted its reopen attempts: {reason}"),
            stalled: true,
        })
    }
    fn write(
        &mut self,
        config: &AudioConfig,
        events: &EventQueue,
        pcm: &[f32],
        cancelled: &dyn Fn() -> bool,
    ) -> std::result::Result<AudioWriteStatus, AudioWriteError> {
        let Self {
            sink,
            backend,
            recovery_from,
            ..
        } = self;
        let sink = sink.as_mut().expect("active audio output");
        if cancelled() {
            return Err(AudioWriteError::Closed);
        }
        let written = sink.write(pcm, cancelled);
        if cancelled() {
            return Err(AudioWriteError::Closed);
        }
        let error = match written {
            Ok(status) => return Ok(confirm_audio_write(events, recovery_from, *backend, status)),
            Err(error) => error,
        };
        let mut stalled = matches!(error, Error::OutputStalled { .. });
        let message = error.to_string();
        emit(
            events,
            BackendEvent::AudioOutputError {
                backend: *backend,
                message: message.clone(),
            },
        );
        let restarted = sink.restart().and_then(|restarted| {
            if restarted {
                sink.write(pcm, cancelled).map(Some)
            } else {
                Ok(None)
            }
        });
        if cancelled() {
            return Err(AudioWriteError::Closed);
        }
        match restarted {
            Ok(Some(status)) => {
                recovery_from.get_or_insert(*backend);
                return Ok(confirm_audio_write(events, recovery_from, *backend, status));
            }
            Ok(None) => {}
            Err(error) => {
                stalled |= matches!(error, Error::OutputStalled { .. });
                emit(
                    events,
                    BackendEvent::AudioOutputError {
                        backend: *backend,
                        message: error.to_string(),
                    },
                );
            }
        }
        match open_audio_fallback(config, *backend) {
            Ok(mut fallback) => {
                let fallback_backend = fallback.backend();
                let written = fallback.write(pcm, cancelled);
                if cancelled() {
                    return Err(AudioWriteError::Closed);
                }
                let status = written.map_err(|error| {
                    let reason = error.to_string();
                    emit(
                        events,
                        BackendEvent::AudioOutputError {
                            backend: fallback_backend,
                            message: reason.clone(),
                        },
                    );
                    AudioWriteError::Failed {
                        backend: fallback_backend,
                        reason,
                        stalled: stalled || matches!(error, Error::OutputStalled { .. }),
                    }
                })?;
                let lost_backend = *backend;
                *backend = fallback_backend;
                *sink = fallback;
                emit(events, BackendEvent::AudioSelected(*backend));
                recovery_from.get_or_insert(lost_backend);
                return Ok(confirm_audio_write(events, recovery_from, *backend, status));
            }
            Err(fallback_error) => {
                emit(
                    events,
                    BackendEvent::AudioOutputError {
                        backend: *backend,
                        message: fallback_error.to_string(),
                    },
                );
            }
        }
        Err(AudioWriteError::Failed {
            backend: *backend,
            reason: message,
            stalled,
        })
    }
}

fn confirm_audio_write(
    events: &EventQueue,
    recovery_from: &mut Option<AudioBackend>,
    to: AudioBackend,
    status: AudioWriteStatus,
) -> AudioWriteStatus {
    if status == AudioWriteStatus::Accepted
        && let Some(from) = recovery_from.take()
    {
        emit(events, BackendEvent::AudioOutputRecovered { from, to });
    }
    status
}

fn open_preferred_decoder(
    config: &SessionConfig,
    format: StreamFormat,
) -> Result<(DecoderBackend, Box<dyn VideoDecoder>)> {
    let order = decoder_order(config.decoder_preference);
    let mut failures = Vec::new();
    for backend in order {
        match open_decoder(config, format, *backend) {
            Ok(decoder) => return Ok((*backend, decoder)),
            Err(error) => failures.push(error.to_string()),
        }
    }
    Err(Error::unavailable(
        Subsystem::Session,
        format!(
            "no requested {} decoder opened: {}",
            config.codec.label(),
            failures.join("; ")
        ),
    ))
}

fn open_fallback_decoder(
    config: &SessionConfig,
    format: StreamFormat,
    current: DecoderBackend,
) -> Result<(DecoderBackend, Box<dyn VideoDecoder>)> {
    let order = decoder_order(config.decoder_preference);
    let Some(current_index) = order.iter().position(|backend| *backend == current) else {
        return Err(Error::unavailable(
            Subsystem::Session,
            "active decoder is outside the configured fallback order",
        ));
    };
    let mut failures = Vec::new();
    for backend in &order[current_index + 1..] {
        match open_decoder(config, format, *backend) {
            Ok(decoder) => return Ok((*backend, decoder)),
            Err(error) => failures.push(error.to_string()),
        }
    }
    Err(Error::unavailable(
        Subsystem::Session,
        format!("no fallback decoder opened: {}", failures.join("; ")),
    ))
}

fn decoder_order(preference: DecoderPreference) -> &'static [DecoderBackend] {
    if cfg!(feature = "hardware-only") {
        match preference {
            DecoderPreference::Automatic => return decoder_order(DecoderPreference::HardwareOnly),
            DecoderPreference::VaApiThenV4l2 => {
                return &[DecoderBackend::VaApi, DecoderBackend::V4l2];
            }
            DecoderPreference::V4l2ThenVaApi => {
                return &[DecoderBackend::V4l2, DecoderBackend::VaApi];
            }
            DecoderPreference::SoftwareOnly => return &[],
            _ => {}
        }
    }
    match preference {
        DecoderPreference::MediaCodecOnly => &[DecoderBackend::MediaCodec],
        DecoderPreference::Automatic => &[
            DecoderBackend::Vulkan,
            DecoderBackend::Cuda,
            DecoderBackend::VaApi,
            DecoderBackend::V4l2,
            DecoderBackend::Ffmpeg,
        ],
        DecoderPreference::HardwareOnly => &[
            DecoderBackend::Vulkan,
            DecoderBackend::Cuda,
            DecoderBackend::VaApi,
            DecoderBackend::V4l2,
        ],
        DecoderPreference::VulkanOnly => &[DecoderBackend::Vulkan],
        DecoderPreference::CudaOnly => &[DecoderBackend::Cuda],
        DecoderPreference::VaApiThenV4l2 => &[
            DecoderBackend::VaApi,
            DecoderBackend::V4l2,
            DecoderBackend::Ffmpeg,
        ],
        DecoderPreference::V4l2ThenVaApi => &[
            DecoderBackend::V4l2,
            DecoderBackend::VaApi,
            DecoderBackend::Ffmpeg,
        ],
        DecoderPreference::VaApiOnly => &[DecoderBackend::VaApi],
        DecoderPreference::V4l2Only => &[DecoderBackend::V4l2],
        DecoderPreference::SoftwareOnly => &[DecoderBackend::Ffmpeg],
    }
}

fn open_decoder(
    config: &SessionConfig,
    format: StreamFormat,
    backend: DecoderBackend,
) -> Result<Box<dyn VideoDecoder>> {
    if cfg!(feature = "hardware-only") && backend == DecoderBackend::Ffmpeg {
        return Err(Error::unavailable(
            Subsystem::Ffmpeg,
            "hardware-only build forbids software video decoding",
        ));
    }
    if config.embedded_presentation && config.vulkan_device.is_none() {
        validate_decoder_presentation(backend)?;
    }
    match backend {
        DecoderBackend::MediaCodec => crate::video::MediaCodecDecoder::open(
            config.codec,
            format,
            config.mediacodec_socket.as_deref(),
        )
        .map(|decoder| Box::new(decoder) as Box<dyn VideoDecoder>),
        #[cfg(all(feature = "ffmpeg", feature = "vulkan"))]
        DecoderBackend::Vulkan if config.embedded_presentation => {
            crate::video::FfmpegDecoder::open_shared(
                config.codec,
                format,
                Arc::clone(config.vulkan_device.as_ref().ok_or_else(|| {
                    Error::unavailable(
                        Subsystem::Vulkan,
                        "embedded Vulkan requires the shared device",
                    )
                })?),
            )
            .map(|decoder| Box::new(decoder) as Box<dyn VideoDecoder>)
        }
        DecoderBackend::Vulkan => open_ffmpeg_decoder(config.codec, format, backend),
        DecoderBackend::Cuda => open_ffmpeg_decoder(config.codec, format, backend),
        DecoderBackend::Ffmpeg => open_ffmpeg_decoder(config.codec, format, backend),
        DecoderBackend::V4l2 => open_v4l2_decoder(config, format),
        DecoderBackend::VaApi => {
            #[cfg(feature = "ffmpeg")]
            if config.codec != VideoCodec::H264
                || format.pixel_format == crate::PixelFormat::P010
                || format.color_transfer != crate::ColorTransfer::Sdr
            {
                return Ok(Box::new(crate::video::FfmpegDecoder::open(
                    config.codec,
                    format,
                    crate::video::FfmpegMode::Vaapi,
                )?));
            }
            if config.codec != VideoCodec::H264 {
                return Err(Error::unavailable(
                    Subsystem::VaApi,
                    format!(
                        "{} decode is not implemented by the native VA-API backend",
                        config.codec.label()
                    ),
                ));
            }
            #[cfg(feature = "vaapi")]
            {
                crate::video::open_vaapi(format)
            }
            #[cfg(not(feature = "vaapi"))]
            {
                let _ = format;
                Err(Error::unavailable(
                    Subsystem::VaApi,
                    "crate was built without the vaapi feature",
                ))
            }
        }
    }
}

fn open_v4l2_decoder(
    config: &SessionConfig,
    format: StreamFormat,
) -> Result<Box<dyn VideoDecoder>> {
    if config.codec != VideoCodec::H264 {
        return open_v4l2_request_decoder(config, format);
    }
    let stateful = match open_v4l2(format, config.v4l2_device.clone()) {
        Ok(decoder) => return Ok(decoder),
        Err(error) if config.v4l2_device.is_some() => return Err(error),
        Err(error) => error,
    };
    open_v4l2_request_decoder(config, format).map_err(|request| {
        Error::unavailable(
            Subsystem::V4l2,
            format!("stateful: {stateful}; request: {request}"),
        )
    })
}

fn open_v4l2_request_decoder(
    config: &SessionConfig,
    format: StreamFormat,
) -> Result<Box<dyn VideoDecoder>> {
    if !config.embedded_presentation || config.v4l2_device.is_some() {
        return Err(Error::unavailable(
            Subsystem::V4l2,
            "V4L2 request decode requires embedded Vulkan presentation and automatic media-device selection",
        ));
    }
    #[cfg(feature = "ffmpeg")]
    {
        crate::video::FfmpegDecoder::open(
            config.codec,
            format,
            crate::video::FfmpegMode::V4l2Request,
        )
        .map(|decoder| Box::new(decoder) as Box<dyn VideoDecoder>)
    }
    #[cfg(not(feature = "ffmpeg"))]
    {
        let _ = format;
        Err(Error::unavailable(
            Subsystem::V4l2,
            "crate was built without the ffmpeg feature",
        ))
    }
}

fn validate_decoder_presentation(backend: DecoderBackend) -> Result<()> {
    if let Some(reason) = backend.embedded_presentation_error() {
        return Err(Error::unavailable(Subsystem::Vulkan, reason));
    }
    Ok(())
}

fn open_ffmpeg_decoder(
    codec: VideoCodec,
    format: StreamFormat,
    backend: DecoderBackend,
) -> Result<Box<dyn VideoDecoder>> {
    #[cfg(feature = "ffmpeg")]
    {
        use crate::video::{FfmpegDecoder, FfmpegMode};

        let mode = match backend {
            DecoderBackend::Vulkan => FfmpegMode::Vulkan,
            DecoderBackend::Cuda => FfmpegMode::Cuda,
            DecoderBackend::Ffmpeg => FfmpegMode::Software,
            _ => unreachable!("non-FFmpeg backend passed to open_ffmpeg_decoder"),
        };
        FfmpegDecoder::open(codec, format, mode)
            .map(|decoder| Box::new(decoder) as Box<dyn VideoDecoder>)
    }
    #[cfg(not(feature = "ffmpeg"))]
    {
        let _ = (codec, format, backend);
        Err(Error::unavailable(
            Subsystem::Ffmpeg,
            "crate was built without the ffmpeg feature",
        ))
    }
}

fn enqueue_frames(
    queue: &BoundedQueue<DecodedVideoFrame>,
    events: &EventQueue,
    frames: Vec<DecodedVideoFrame>,
) {
    for frame in frames {
        if queue.push_latest(frame) == QueuePush::DroppedOldest {
            emit(
                events,
                BackendEvent::QueueOverflow {
                    media: "decoded-video",
                    count: 1,
                },
            );
        }
    }
}

fn record_decoded_outputs(probe: &DecodeTimingProbe, frames: &[DecodedVideoFrame]) {
    for frame in frames {
        probe.record_output(frame.timestamp_us);
    }
}

fn decode_frame(
    decoder: &mut Box<dyn VideoDecoder>,
    frame: &EncodedVideoFrame,
) -> Result<Vec<DecodedVideoFrame>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decoder.decode(frame))).unwrap_or_else(
        |panic| {
            Err(Error::backend(
                Subsystem::Session,
                format!("decoder panicked: {}", panic_message(panic)),
            ))
        },
    )
}

fn poll_decoder(decoder: &mut Box<dyn VideoDecoder>) -> Result<Vec<DecodedVideoFrame>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decoder.poll())).unwrap_or_else(
        |panic| {
            Err(Error::backend(
                Subsystem::Session,
                format!("decoder panicked while polling: {}", panic_message(panic)),
            ))
        },
    )
}

fn flush_decoder(decoder: &mut Box<dyn VideoDecoder>) -> Result<Vec<DecodedVideoFrame>> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decoder.flush())).unwrap_or_else(
        |panic| {
            Err(Error::backend(
                Subsystem::Session,
                format!("decoder panicked while flushing: {}", panic_message(panic)),
            ))
        },
    )
}

fn close_decoder(decoder: &mut Box<dyn VideoDecoder>) -> Result<()> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decoder.close())).unwrap_or_else(
        |panic| {
            Err(Error::backend(
                Subsystem::Session,
                format!("decoder panicked while closing: {}", panic_message(panic)),
            ))
        },
    )
}

fn finish_decoder_drain(
    result: Result<Vec<DecodedVideoFrame>>,
    decoded: &BoundedQueue<DecodedVideoFrame>,
    events: &EventQueue,
    decode_timings: &DecodeTimingProbe,
    phase: &str,
) {
    match result {
        Ok(frames) => {
            record_decoded_outputs(decode_timings, &frames);
            enqueue_frames(decoded, events, frames)
        }
        Err(error) => eprintln!("Linux decoder {phase} drain incomplete: {error}"),
    }
}

fn panic_message(panic: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = panic.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = panic.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

fn transition_state(state: &Mutex<LifecycleState>, next: LifecycleState, events: &EventQueue) {
    let mut current = state.lock().unwrap_or_else(|poison| poison.into_inner());
    if current.can_transition_to(next) && *current != next {
        *current = next;
        emit(events, BackendEvent::StateChanged(next));
    }
}

fn report_worker_error(state: &Mutex<LifecycleState>, events: &EventQueue, error: Error) {
    match error {
        Error::DeviceLost { subsystem, reason } => {
            emit(events, BackendEvent::DeviceLost { subsystem, reason });
        }
        other => {
            emit(events, BackendEvent::Error(other.to_string()));
        }
    }
    transition_state(state, LifecycleState::Failed, events);
}

fn emit(events: &EventQueue, event: BackendEvent) {
    events.push_latest(event);
}

#[cfg(test)]
mod tests {
    #[test]
    fn stop_leaves_a_stuck_video_decoder_behind() {
        let (release, stuck) = mpsc::channel::<()>();
        let config = SessionConfig::new(StreamFormat::video_default(64, 64).unwrap());
        let mut session = LinuxSession {
            state: Arc::new(Mutex::new(LifecycleState::Running)),
            video_commands: Arc::new(BoundedQueue::new(config.encoded_queue_depth)),
            decoded_frames: Arc::new(BoundedQueue::new(config.decoded_queue_depth)),
            audio_packets: None,
            audio_unavailable: Arc::new(AtomicBool::new(false)),
            events: Arc::new(BoundedQueue::new(64)),
            video_generation: AtomicU64::new(0),
            video_needs_keyframe: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            video_submit: Mutex::new(()),
            decode_timings: Default::default(),
            video_worker: Some(thread::spawn(move || {
                let _ = stuck.recv();
            })),
            video_close_error: Arc::new(Mutex::new(None)),
            audio_worker: None,
            config,
        };
        let (stopped, result) = mpsc::channel();
        thread::spawn(move || {
            let outcome = session.stop();
            let _ = stopped.send((outcome, session.state()));
        });
        let (outcome, state) = result
            .recv_timeout(Duration::from_secs(10))
            .expect("stop waited for the stuck decoder");
        assert!(outcome.is_err());
        assert_eq!(state, LifecycleState::Stopped);
        drop(release);
    }

    #[test]
    fn hardware_only_policy_controls_every_software_fallback_order() {
        use super::{DecoderBackend, DecoderPreference, SessionConfig, StreamFormat};
        for preference in [
            DecoderPreference::Automatic,
            DecoderPreference::VaApiThenV4l2,
            DecoderPreference::V4l2ThenVaApi,
            DecoderPreference::SoftwareOnly,
        ] {
            assert_eq!(
                super::decoder_order(preference).contains(&DecoderBackend::Ffmpeg),
                !cfg!(feature = "hardware-only"),
                "{preference:?}"
            );
        }
        let format = StreamFormat::video_default(64, 64).unwrap();
        let mut config = SessionConfig::new(format);
        config.decoder_preference = DecoderPreference::SoftwareOnly;
        assert_eq!(config.validate().is_err(), cfg!(feature = "hardware-only"));
        if cfg!(feature = "hardware-only") {
            let error = super::LinuxSession::start(config)
                .err()
                .expect("software must be rejected before starting workers");
            assert!(error.to_string().contains("hardware-only"));
            let error =
                super::open_decoder(&SessionConfig::new(format), format, DecoderBackend::Ffmpeg)
                    .err()
                    .expect("direct software backend must also be rejected");
            assert!(error.to_string().contains("hardware-only"));
        }
    }

    #[test]
    fn mediacodec_queued_keyframe_after_reconfigure_reuses_the_fresh_decoder() {
        use std::io::{Read, Write};
        use std::os::unix::net::UnixListener;

        let directory =
            std::env::temp_dir().join(format!("opennow-mc-reconfigure-{}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("codec.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let mut submissions = 0;
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                loop {
                    let mut header = [0u8; 16];
                    stream.read_exact(&mut header).unwrap();
                    let kind = u32::from_be_bytes(header[8..12].try_into().unwrap());
                    let mut request =
                        vec![0; u32::from_be_bytes(header[12..16].try_into().unwrap()) as usize];
                    stream.read_exact(&mut request).unwrap();
                    let (response_kind, payload) = match kind {
                        2 => {
                            let mut payload = Vec::new();
                            for value in [1u32, 0, 8] {
                                payload.extend_from_slice(&value.to_be_bytes());
                            }
                            payload.extend_from_slice(b"hardware");
                            (102, payload)
                        }
                        3 => {
                            submissions += 1;
                            let mut payload = Vec::new();
                            for value in [0u32, 1] {
                                payload.extend_from_slice(&value.to_be_bytes());
                            }
                            payload.extend_from_slice(&request[..8]);
                            payload.extend_from_slice(&4u32.to_be_bytes());
                            payload.extend_from_slice(&2u32.to_be_bytes());
                            payload.extend_from_slice(&[16, 16, 16, 16, 128, 128]);
                            (103, payload)
                        }
                        4 | 5 => {
                            let mut payload = u32::from(kind == 5).to_be_bytes().to_vec();
                            payload.extend_from_slice(&0u32.to_be_bytes());
                            (103, payload)
                        }
                        6 => (104, Vec::new()),
                        _ => panic!("unexpected request {kind}"),
                    };
                    let mut bytes = Vec::new();
                    for value in [0x44444d43u32, 1, response_kind, payload.len() as u32] {
                        bytes.extend_from_slice(&value.to_be_bytes());
                    }
                    bytes.extend_from_slice(&payload);
                    stream.write_all(&bytes).unwrap();
                    if kind == 6 {
                        break;
                    }
                }
            }
            assert_eq!(submissions, 1);
        });

        let format = super::StreamFormat::video_default(2, 2).unwrap();
        let mut config = super::SessionConfig::new(format);
        config.audio = None;
        config.decoder_preference = super::DecoderPreference::MediaCodecOnly;
        config.mediacodec_socket = Some(path.clone());
        let mut session = super::LinuxSession::start(config).unwrap();
        let state = session.state.lock().unwrap();
        session.video_needs_keyframe.store(true, Ordering::Release);
        let generation = session.video_generation.fetch_add(1, Ordering::AcqRel) + 1;
        assert_eq!(
            session
                .video_commands
                .replace(super::VideoCommand::Reconfigure { format, generation }),
            QueuePush::Added
        );
        assert_eq!(
            super::queue_video_command(
                &session.video_commands,
                &session.events,
                &session.video_generation,
                &session.video_needs_keyframe,
                super::EncodedVideoFrame::new(vec![0, 0, 0, 1, 0x65], 42, true).unwrap(),
            )
            .unwrap(),
            super::PushOutcome::Queued
        );
        drop(state);
        let frame = session
            .recv_frame_timeout(Duration::from_secs(3))
            .expect("queued recovery keyframe decoded without a third OPEN");
        assert_eq!(frame.timestamp_us, 42);
        session.stop().unwrap();
        server.join().unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn mediacodec_requires_explicit_selection_and_idle_polling() {
        assert_eq!(
            super::decoder_order(super::DecoderPreference::MediaCodecOnly),
            &[super::DecoderBackend::MediaCodec]
        );
        for preference in [
            super::DecoderPreference::Automatic,
            super::DecoderPreference::HardwareOnly,
        ] {
            assert!(!super::decoder_order(preference).contains(&super::DecoderBackend::MediaCodec));
        }
        assert!(super::decoder_needs_poll(
            super::DecoderBackend::MediaCodec,
            super::VideoCodec::H264
        ));
        assert!(super::validate_decoder_presentation(super::DecoderBackend::MediaCodec).is_ok());
        let format = super::StreamFormat::video_default(2, 2).unwrap();
        let mut config = super::SessionConfig::new(format);
        config.decoder_preference = super::DecoderPreference::MediaCodecOnly;
        assert!(
            super::open_fallback_decoder(&config, format, super::DecoderBackend::MediaCodec)
                .is_err()
        );
    }

    struct DelayedDecoder {
        frame: Option<super::DecodedVideoFrame>,
        reference_lost: bool,
    }

    impl super::VideoDecoder for DelayedDecoder {
        fn decode(
            &mut self,
            _: &super::EncodedVideoFrame,
        ) -> super::Result<Vec<super::DecodedVideoFrame>> {
            Ok(Vec::new())
        }

        fn poll(&mut self) -> super::Result<Vec<super::DecodedVideoFrame>> {
            if self.reference_lost {
                return Err(super::Error::ReferenceLost {
                    subsystem: super::Subsystem::V4l2,
                    reason: "delayed capture error".to_owned(),
                });
            }
            Ok(self.frame.take().into_iter().collect())
        }

        fn flush(&mut self) -> super::Result<Vec<super::DecodedVideoFrame>> {
            Ok(Vec::new())
        }

        fn take_format_change(&mut self) -> Option<super::StreamFormat> {
            None
        }
    }

    #[test]
    fn idle_poll_retrieves_delayed_output_and_preserves_reference_loss() {
        let format = super::StreamFormat::video_default(2, 2).unwrap();
        let mut decoder: Box<dyn super::VideoDecoder> = Box::new(DelayedDecoder {
            frame: Some(super::DecodedVideoFrame {
                format,
                timestamp_us: 1234,
                planes: Vec::new(),
                dmabuf: None,
                vulkan: None,
            }),
            reference_lost: false,
        });
        let input = super::EncodedVideoFrame::new(vec![1], 1234, true).unwrap();
        assert!(
            super::decode_frame(&mut decoder, &input)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            super::poll_decoder(&mut decoder).unwrap()[0].timestamp_us,
            1234
        );
        assert!(super::poll_decoder(&mut decoder).unwrap().is_empty());
        decoder = Box::new(DelayedDecoder {
            frame: None,
            reference_lost: true,
        });
        assert!(matches!(
            super::poll_decoder(&mut decoder),
            Err(super::Error::ReferenceLost { .. })
        ));
    }

    #[test]
    fn reference_loss_recovery_is_bounded_until_decoded_output() {
        let mut recovery = super::ReferenceRecovery::default();
        for _ in 0..3 {
            assert!(recovery.try_recover());
        }
        assert!(!recovery.try_recover());
        recovery.decoded_output();
        assert!(recovery.try_recover());
    }
    use super::*;

    #[test]
    fn incomplete_transition_drains_do_not_emit_fatal_events() {
        let decoded = BoundedQueue::new(2);
        let events = Arc::new(BoundedQueue::new(8));
        let decode_timings = DecodeTimingProbe::default();
        for phase in ["reconfigure", "shutdown"] {
            finish_decoder_drain(
                Err(Error::backend(Subsystem::V4l2, "decoder drain timed out")),
                &decoded,
                &events,
                &decode_timings,
                phase,
            );
            assert!(events.try_pop().is_none());
            assert!(decoded.try_pop().is_none());
            finish_decoder_drain(
                Ok(vec![DecodedVideoFrame {
                    format: StreamFormat::video_default(2, 2).unwrap(),
                    timestamp_us: 1234,
                    planes: Vec::new(),
                    dmabuf: None,
                    vulkan: None,
                }]),
                &decoded,
                &events,
                &decode_timings,
                phase,
            );
            assert_eq!(decoded.try_pop().unwrap().timestamp_us, 1234);
            assert!(events.try_pop().is_none());
        }
    }

    #[test]
    fn embedded_vulkan_rejection_preserves_configured_fallback_policy() {
        let format = StreamFormat::video_default(2, 2).unwrap();
        let mut config = SessionConfig::new(format);
        assert!(!config.embedded_presentation);
        config.embedded_presentation = true;
        config.decoder_preference = DecoderPreference::VulkanOnly;
        let error = open_preferred_decoder(&config, format)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("independent device"));
        assert!(open_fallback_decoder(&config, format, DecoderBackend::Vulkan).is_err());
        assert!(validate_decoder_presentation(DecoderBackend::Cuda).is_ok());
        assert!(validate_decoder_presentation(DecoderBackend::VaApi).is_ok());
        assert!(validate_decoder_presentation(DecoderBackend::Ffmpeg).is_ok());
        assert!(!decoder_order(DecoderPreference::HardwareOnly).contains(&DecoderBackend::Ffmpeg));
    }

    #[cfg(feature = "ffmpeg")]
    #[test]
    fn embedded_automatic_selection_can_open_software_after_incompatible_vulkan() {
        let format = StreamFormat::video_default(2, 2).unwrap();
        let mut config = SessionConfig::new(format);
        config.embedded_presentation = true;
        if cfg!(feature = "hardware-only") {
            if let Ok((backend, _)) = open_preferred_decoder(&config, format) {
                assert_ne!(backend, DecoderBackend::Ffmpeg);
                assert_ne!(backend, DecoderBackend::Vulkan);
            }
            return;
        }
        let (backend, _) = open_preferred_decoder(&config, format).unwrap();
        assert_ne!(backend, DecoderBackend::Vulkan);
    }

    #[test]
    fn lifecycle_allows_reconfigure_and_orderly_stop() {
        assert!(LifecycleState::Starting.can_transition_to(LifecycleState::Running));
        assert!(LifecycleState::Running.can_transition_to(LifecycleState::Reconfiguring));
        assert!(LifecycleState::Reconfiguring.can_transition_to(LifecycleState::Running));
        assert!(LifecycleState::Running.can_transition_to(LifecycleState::Stopping));
        assert!(LifecycleState::Stopping.can_transition_to(LifecycleState::Stopped));
    }

    #[test]
    fn lifecycle_rejects_restart_after_stop_or_failure() {
        assert!(!LifecycleState::Stopped.can_transition_to(LifecycleState::Running));
        assert!(!LifecycleState::Failed.can_transition_to(LifecycleState::Running));
        assert!(!LifecycleState::Running.can_transition_to(LifecycleState::Starting));
        assert!(LifecycleState::Failed.can_transition_to(LifecycleState::Stopping));
    }

    #[test]
    fn stop_can_recover_from_a_worker_failure_during_shutdown() {
        assert!(LifecycleState::Stopping.can_transition_to(LifecycleState::Failed));
        assert!(LifecycleState::Failed.can_transition_to(LifecycleState::Stopping));
        assert!(LifecycleState::Stopping.can_transition_to(LifecycleState::Stopped));
    }

    #[test]
    fn video_readiness_is_published_only_after_running() {
        let state = Arc::new(Mutex::new(LifecycleState::Starting));
        let events: EventQueue = Arc::new(BoundedQueue::new(8));
        let (startup_tx, startup_rx) = mpsc::sync_channel(1);
        let guard = state.lock().unwrap_or_else(|poison| poison.into_inner());
        let worker = {
            let state = Arc::clone(&state);
            let events = Arc::clone(&events);
            thread::spawn(move || {
                publish_video_readiness(&state, &events, DecoderBackend::Ffmpeg, &startup_tx)
            })
        };

        assert!(matches!(
            events.pop_timeout(Duration::from_secs(5)),
            Some(BackendEvent::DecoderSelected(DecoderBackend::Ffmpeg))
        ));
        assert_eq!(*guard, LifecycleState::Starting);
        assert!(matches!(
            startup_rx.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));

        drop(guard);
        assert!(worker.join().unwrap());
        assert_eq!(
            *state.lock().unwrap_or_else(|poison| poison.into_inner()),
            LifecycleState::Running
        );
        assert_eq!(
            startup_rx.try_recv().map(|result| result.unwrap()),
            Ok(DecoderBackend::Ffmpeg)
        );
    }

    #[cfg(feature = "ffmpeg")]
    #[test]
    fn successful_start_accepts_the_first_video_submission() {
        let format = StreamFormat::video_default(64, 64).unwrap();
        let mut config = SessionConfig::new(format);
        config.decoder_preference = DecoderPreference::SoftwareOnly;
        config.audio = None;

        if cfg!(feature = "hardware-only") {
            let error = LinuxSession::start(config)
                .err()
                .expect("software sessions are forbidden");
            assert!(error.to_string().contains("hardware-only"));
            return;
        }

        let mut session = LinuxSession::start(config).unwrap();
        assert_eq!(session.state(), LifecycleState::Running);

        let frame = EncodedVideoFrame::new(vec![0_u8; 32], 0, true).unwrap();
        assert_eq!(session.submit_video(frame).unwrap(), PushOutcome::Queued);

        assert!(session.stop().is_ok());
    }

    #[test]
    fn keyframe_at_the_overflow_boundary_reports_itself_queued() {
        let commands = BoundedQueue::new(1);
        let events = Arc::new(BoundedQueue::new(8));
        let generation = AtomicU64::new(0);
        let needs_keyframe = AtomicBool::new(false);
        let frame = |timestamp_us, keyframe| {
            EncodedVideoFrame::new(vec![timestamp_us as u8 + 1], timestamp_us, keyframe).unwrap()
        };
        queue_video_command(
            &commands,
            &events,
            &generation,
            &needs_keyframe,
            frame(0, false),
        )
        .unwrap();
        assert_eq!(
            queue_video_command(
                &commands,
                &events,
                &generation,
                &needs_keyframe,
                frame(1, true),
            )
            .unwrap(),
            PushOutcome::Queued
        );
        assert!(!needs_keyframe.load(Ordering::Acquire));
    }

    #[test]
    fn stale_backlog_drop_keeps_a_newer_generation_recovery() {
        let decode = |generation, keyframe| super::VideoCommand::Decode {
            frame: super::EncodedVideoFrame::new(vec![0, 0, 0, 1, 0x65], 42, keyframe).unwrap(),
            generation,
            reset: keyframe,
        };
        let commands = super::BoundedQueue::new(8);
        for command in [
            decode(1, false),
            decode(1, false),
            decode(2, true),
            decode(2, false),
        ] {
            assert!(matches!(commands.push(command), super::QueuePush::Added));
        }
        let backlog = super::drop_stale_backlog(&commands, 1);
        assert_eq!(backlog.dropped, 2);
        assert!(backlog.recovery_queued);
        assert_eq!(commands.len(), 2);
        assert!(matches!(
            commands.try_pop(),
            Some(super::VideoCommand::Decode {
                generation: 2,
                reset: true,
                ..
            })
        ));

        let commands = super::BoundedQueue::new(8);
        assert!(matches!(
            commands.push(decode(1, false)),
            super::QueuePush::Added
        ));
        let backlog = super::drop_stale_backlog(&commands, 1);
        assert_eq!(backlog.dropped, 1);
        assert!(!backlog.recovery_queued);
    }

    #[test]
    fn overflow_preserves_recovery_keyframe_and_rejects_inter_frames_until_it_arrives() {
        let commands = BoundedQueue::new(2);
        let events = Arc::new(BoundedQueue::new(8));
        let generation = AtomicU64::new(0);
        let needs_keyframe = AtomicBool::new(false);
        let frame = |timestamp_us, keyframe| {
            EncodedVideoFrame::new(vec![timestamp_us as u8 + 1], timestamp_us, keyframe).unwrap()
        };

        assert_eq!(
            queue_video_command(
                &commands,
                &events,
                &generation,
                &needs_keyframe,
                frame(0, false),
            )
            .unwrap(),
            PushOutcome::Queued
        );
        assert_eq!(
            queue_video_command(
                &commands,
                &events,
                &generation,
                &needs_keyframe,
                frame(1, false),
            )
            .unwrap(),
            PushOutcome::Queued
        );
        assert_eq!(
            queue_video_command(
                &commands,
                &events,
                &generation,
                &needs_keyframe,
                frame(2, false),
            )
            .unwrap(),
            PushOutcome::DroppedOldest
        );
        assert!(needs_keyframe.load(Ordering::Acquire));

        // This P-frame is discarded instead of evicting queued recovery work.
        assert_eq!(
            queue_video_command(
                &commands,
                &events,
                &generation,
                &needs_keyframe,
                frame(3, false),
            )
            .unwrap(),
            PushOutcome::DroppedOldest
        );
        assert_eq!(commands.len(), 2);

        // The IDR atomically replaces stale decode work. Its following P-frame
        // is queued behind it with the same generation.
        assert_eq!(
            queue_video_command(
                &commands,
                &events,
                &generation,
                &needs_keyframe,
                frame(4, true),
            )
            .unwrap(),
            PushOutcome::Queued
        );
        assert!(!needs_keyframe.load(Ordering::Acquire));
        assert_eq!(
            queue_video_command(
                &commands,
                &events,
                &generation,
                &needs_keyframe,
                frame(5, false),
            )
            .unwrap(),
            PushOutcome::Queued
        );

        let QueuePop::Item(VideoCommand::Decode {
            frame,
            generation: keyframe_generation,
            reset,
        }) = commands.wait_pop(Duration::ZERO)
        else {
            panic!("expected queued recovery keyframe");
        };
        assert!(frame.keyframe);
        assert!(reset);
        let QueuePop::Item(VideoCommand::Decode {
            frame,
            generation: inter_generation,
            reset,
        }) = commands.wait_pop(Duration::ZERO)
        else {
            panic!("expected inter-frame after recovery keyframe");
        };
        assert!(!frame.keyframe);
        assert!(!reset);
        assert_eq!(inter_generation, keyframe_generation);
    }

    const VALID_OPUS_PACKET: [u8; 1] = [0x08];
    const MALFORMED_OPUS_PACKET: [u8; 40] = [0xff; 40];

    fn audio_worker_config(
        alsa_device: &str,
        preference: crate::AudioBackendPreference,
    ) -> super::AudioConfig {
        super::AudioConfig {
            alsa_device: alsa_device.to_owned(),
            preference,
            ..super::AudioConfig::default()
        }
    }

    fn use_audio_failure_fixture() {
        unsafe {
            std::env::set_var(
                "ALSA_CONFIG_PATH",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/tests/fixtures/audio-failure.conf"
                ),
            )
        };
    }

    struct RejectingAudioSink {
        backend: crate::AudioBackend,
    }

    impl super::AudioSink for RejectingAudioSink {
        fn backend(&self) -> crate::AudioBackend {
            self.backend
        }

        fn write(
            &mut self,
            _: &[f32],
            _: &dyn Fn() -> bool,
        ) -> crate::Result<super::AudioWriteStatus> {
            Err(crate::Error::backend(
                crate::Subsystem::Alsa,
                "test sink rejected PCM",
            ))
        }
    }

    fn rejecting_output_sink(backend: crate::AudioBackend) -> Box<dyn super::AudioSink + Send> {
        Box::new(RejectingAudioSink { backend })
    }

    fn audio_packet(data: &[u8], rtp_timestamp: u32) -> super::AudioPacket {
        super::AudioPacket::new(Arc::<[u8]>::from(data.to_vec()), rtp_timestamp, 48_000, 7)
            .expect("valid audio packet input")
    }

    fn spawn_audio_worker(
        config: super::AudioConfig,
    ) -> (
        Arc<super::BoundedQueue<super::AudioPacket>>,
        Arc<AtomicBool>,
        super::EventQueue,
        thread::JoinHandle<()>,
    ) {
        use_audio_failure_fixture();
        spawn_audio_worker_with(config, super::open_audio_sink)
    }

    fn spawn_audio_worker_with(
        config: super::AudioConfig,
        open: impl Fn(&super::AudioConfig) -> crate::Result<Box<dyn super::AudioSink + Send>>
        + Send
        + 'static,
    ) -> (
        Arc<super::BoundedQueue<super::AudioPacket>>,
        Arc<AtomicBool>,
        super::EventQueue,
        thread::JoinHandle<()>,
    ) {
        let packets = Arc::new(super::BoundedQueue::new(64));
        let unavailable = Arc::new(AtomicBool::new(false));
        let events: super::EventQueue = Arc::new(super::BoundedQueue::new(512));
        let (startup_tx, startup_rx) = mpsc::sync_channel(1);
        let worker = {
            let packets = Arc::clone(&packets);
            let unavailable = Arc::clone(&unavailable);
            let events = Arc::clone(&events);
            thread::Builder::new()
                .name("opennow-test-audio-policy".to_owned())
                .spawn(move || {
                    super::run_audio_worker(config, packets, events, unavailable, startup_tx, open)
                })
                .expect("audio worker")
        };
        let startup = startup_rx.recv_timeout(Duration::from_secs(3));
        assert!(
            matches!(startup, Ok(Ok(_))),
            "audio worker startup: {startup:?}"
        );
        (packets, unavailable, events, worker)
    }

    fn collect_events(events: &super::EventQueue) -> Vec<super::BackendEvent> {
        let mut collected = Vec::new();
        while let Some(event) = events.try_pop() {
            collected.push(event);
        }
        collected
    }

    fn wait_for_event(
        events: &super::EventQueue,
        timeout: Duration,
        predicate: impl Fn(&super::BackendEvent) -> bool,
    ) -> Vec<super::BackendEvent> {
        let deadline = std::time::Instant::now() + timeout;
        let mut collected = Vec::new();
        loop {
            match events.wait_pop(Duration::from_millis(5)) {
                super::QueuePop::Item(event) => {
                    let matched = predicate(&event);
                    collected.push(event);
                    if matched {
                        break;
                    }
                }
                super::QueuePop::TimedOut => {
                    if std::time::Instant::now() >= deadline {
                        break;
                    }
                }
                super::QueuePop::Closed => break,
            }
        }
        collected.extend(collect_events(events));
        collected
    }

    #[test]
    fn terminal_audio_state_is_observed_across_queue_closure() {
        let events: super::EventQueue = Arc::new(super::BoundedQueue::new(8));
        let queue = super::BoundedQueue::new(4);
        let unavailable = AtomicBool::new(false);
        queue.close();
        unavailable.store(true, Ordering::Release);
        assert_eq!(
            super::submit_audio_packet(
                &queue,
                &unavailable,
                &events,
                audio_packet(&VALID_OPUS_PACKET, 0),
            )
            .expect("terminal audio state"),
            super::PushOutcome::AudioDisabled
        );
        assert!(collect_events(&events).is_empty());

        let queue = super::BoundedQueue::new(4);
        let unavailable = AtomicBool::new(false);
        queue.close();
        assert!(
            super::submit_audio_packet(
                &queue,
                &unavailable,
                &events,
                audio_packet(&VALID_OPUS_PACKET, 0),
            )
            .is_err(),
            "a closed queue without a terminal audio state stays an error"
        );

        let queue = super::BoundedQueue::new(4);
        let unavailable = AtomicBool::new(true);
        assert_eq!(
            super::submit_audio_packet(
                &queue,
                &unavailable,
                &events,
                audio_packet(&VALID_OPUS_PACKET, 0),
            )
            .expect("terminal audio state"),
            super::PushOutcome::AudioDisabled
        );
    }

    #[test]
    fn concurrent_audio_submission_never_reports_a_queue_error() {
        let queue = Arc::new(super::BoundedQueue::new(8));
        let unavailable = Arc::new(AtomicBool::new(false));
        let events: super::EventQueue = Arc::new(super::BoundedQueue::new(64));
        let publisher = {
            let queue = Arc::clone(&queue);
            let unavailable = Arc::clone(&unavailable);
            thread::spawn(move || {
                unavailable.store(true, Ordering::Release);
                queue.close();
            })
        };
        let mut outcomes = Vec::new();
        let mut attempts = 0_u32;
        while !queue.is_closed() && attempts < 100_000 {
            outcomes.push(super::submit_audio_packet(
                &queue,
                &unavailable,
                &events,
                audio_packet(&VALID_OPUS_PACKET, 0),
            ));
            attempts += 1;
        }
        publisher.join().expect("publisher thread");
        for _ in 0..8 {
            outcomes.push(super::submit_audio_packet(
                &queue,
                &unavailable,
                &events,
                audio_packet(&VALID_OPUS_PACKET, 0),
            ));
        }
        assert!(
            outcomes.iter().all(|outcome| outcome.is_ok()),
            "a submitter racing the terminal audio state must not see a queue error: {outcomes:?}"
        );
        assert!(
            outcomes
                .iter()
                .rev()
                .take(8)
                .all(|outcome| *outcome.as_ref().expect("terminal outcome")
                    == super::PushOutcome::AudioDisabled),
            "after the terminal audio state the submitter must report disabled: {outcomes:?}"
        );
    }

    #[test]
    fn audio_recovery_policy_bounds_decoder_rebuilds_and_gives_up() {
        let mut recovery = super::AudioRecovery {
            consecutive_rejections: 0,
            rejections: 0,
            resets: 0,
        };
        for expected_consecutive in 1..super::AUDIO_DECODE_STRIKES_BEFORE_RESET {
            assert_eq!(
                recovery.record_rejection(),
                super::AudioRecoveryAction::Skip
            );
            assert_eq!(recovery.consecutive_rejections, expected_consecutive);
        }
        assert_eq!(
            recovery.record_rejection(),
            super::AudioRecoveryAction::ResetDecoder
        );
        assert_eq!(recovery.rejections, 8);
        recovery.record_reset();
        assert_eq!(recovery.consecutive_rejections, 0);
        assert_eq!(recovery.resets, 1);

        recovery.record_decoded();
        assert_eq!(recovery.consecutive_rejections, 0);
        for _ in 1..super::AUDIO_DECODE_STRIKES_BEFORE_RESET {
            assert_eq!(
                recovery.record_rejection(),
                super::AudioRecoveryAction::Skip
            );
        }
        assert_eq!(
            recovery.record_rejection(),
            super::AudioRecoveryAction::ResetDecoder
        );
        recovery.record_reset();
        for _ in 1..super::AUDIO_DECODE_STRIKES_BEFORE_RESET {
            assert_eq!(
                recovery.record_rejection(),
                super::AudioRecoveryAction::Skip
            );
        }
        assert_eq!(
            recovery.record_rejection(),
            super::AudioRecoveryAction::GiveUp
        );
        assert_eq!(
            recovery.rejections,
            3 * u64::from(super::AUDIO_DECODE_STRIKES_BEFORE_RESET)
        );
        assert_eq!(recovery.resets, super::AUDIO_DECODER_RESET_LIMIT);
    }

    #[test]
    fn malformed_opus_does_not_fail_the_shared_session() {
        let (packets, unavailable, events, worker) = spawn_audio_worker(audio_worker_config(
            "opennow_test_output",
            crate::AudioBackendPreference::AlsaOnly,
        ));
        packets.push(audio_packet(&VALID_OPUS_PACKET, 0));
        packets.push(audio_packet(&[0x0c], 960));
        thread::sleep(Duration::from_millis(50));
        let startup = collect_events(&events);
        assert!(
            startup
                .iter()
                .all(|event| matches!(event, super::BackendEvent::AudioSelected(_))),
            "valid Opus packets must not raise errors, saw {startup:?}"
        );

        packets.push(audio_packet(&MALFORMED_OPUS_PACKET, 1920));
        let observed = wait_for_event(&events, Duration::from_secs(3), |event| {
            matches!(event, super::BackendEvent::AudioDecodeError { .. })
        });
        assert!(
            observed.iter().any(|event| matches!(
                event,
                super::BackendEvent::AudioDecodeError { message, consecutive }
                    if message.contains("corrupted stream") && *consecutive == 1
            )),
            "expected an Opus-scoped decode error, saw {observed:?}"
        );
        assert!(
            !observed
                .iter()
                .any(|event| matches!(event, super::BackendEvent::StateChanged(_))),
            "audio decode errors must not change the shared session state, saw {observed:?}"
        );
        assert!(!packets.is_closed(), "audio must keep running");
        assert!(!unavailable.load(Ordering::Acquire));

        packets.push(audio_packet(&VALID_OPUS_PACKET, 2880));
        thread::sleep(Duration::from_millis(50));
        assert!(
            collect_events(&events).is_empty(),
            "audio must decode normally after a rejected packet"
        );
        assert!(!packets.is_closed());

        packets.close();
        worker.join().expect("audio worker thread");
    }

    #[test]
    fn continuous_opus_rejections_disable_audio_only() {
        let (packets, unavailable, events, worker) = spawn_audio_worker(audio_worker_config(
            "opennow_test_output",
            crate::AudioBackendPreference::AlsaOnly,
        ));
        let rejections = 3 * super::AUDIO_DECODE_STRIKES_BEFORE_RESET;
        for index in 0..rejections {
            packets.push(audio_packet(&MALFORMED_OPUS_PACKET, index * 960));
        }
        let observed = wait_for_event(&events, Duration::from_secs(5), |event| {
            matches!(event, super::BackendEvent::AudioUnavailable { .. })
        });
        let decode_errors = observed
            .iter()
            .filter(|event| matches!(event, super::BackendEvent::AudioDecodeError { .. }))
            .count();
        assert_eq!(
            decode_errors, rejections as usize,
            "every rejected packet is reported, saw {observed:?}"
        );
        assert!(
            observed.iter().any(|event| matches!(
                event,
                super::BackendEvent::AudioUnavailable { backend, rejected, .. }
                    if *backend == crate::AudioBackend::Alsa
                        && *rejected == u64::from(rejections)
            )),
            "expected an audio-only escalation, saw {observed:?}"
        );
        assert!(
            !observed
                .iter()
                .any(|event| matches!(event, super::BackendEvent::StateChanged(_))),
            "audio escalation must not fail the shared session, saw {observed:?}"
        );
        assert!(packets.is_closed());
        assert!(unavailable.load(Ordering::Acquire));
        worker.join().expect("audio worker thread");
    }

    fn drive_until_audio_unavailable(
        packets: &Arc<super::BoundedQueue<super::AudioPacket>>,
        events: &super::EventQueue,
    ) -> Vec<super::BackendEvent> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut observed = Vec::new();
        let mut pushed = 0_u64;
        while std::time::Instant::now() < deadline {
            observed.extend(collect_events(events));
            if observed
                .iter()
                .any(|event| matches!(event, super::BackendEvent::AudioUnavailable { .. }))
            {
                break;
            }
            if pushed < 64 {
                packets.push(audio_packet(&VALID_OPUS_PACKET, (pushed as u32) * 960));
                pushed += 1;
            }
            thread::sleep(Duration::from_millis(2));
        }
        observed.extend(collect_events(events));
        observed
    }

    #[test]
    fn failing_audio_output_disables_audio_only() {
        let (packets, unavailable, events, worker) = spawn_audio_worker(audio_worker_config(
            "opennow_test_failing_output",
            crate::AudioBackendPreference::AlsaOnly,
        ));
        let observed = drive_until_audio_unavailable(&packets, &events);
        assert!(
            observed.iter().any(|event| matches!(
                event,
                super::BackendEvent::AudioOutputError { backend, message }
                    if *backend == crate::AudioBackend::Alsa
                        && message.contains("Input/output error")
            )),
            "expected an audio output error, saw {observed:?}"
        );
        assert!(
            observed.iter().any(|event| matches!(
                event,
                super::BackendEvent::AudioUnavailable { backend, .. }
                    if *backend == crate::AudioBackend::Alsa
            )),
            "expected audio to be disabled, saw {observed:?}"
        );
        assert!(
            !observed
                .iter()
                .any(|event| matches!(event, super::BackendEvent::StateChanged(_))),
            "an audio output failure must not fail the shared session, saw {observed:?}"
        );
        assert!(
            observed
                .iter()
                .all(|event| !matches!(event, super::BackendEvent::AudioOutputRecovered { .. })),
            "a terminal output failure must not report recovery, saw {observed:?}"
        );
        assert!(packets.is_closed());
        assert!(unavailable.load(Ordering::Acquire));
        worker.join().expect("audio worker thread");
    }

    #[test]
    fn fixed_audio_output_never_falls_back_and_stays_isolated() {
        let config = super::AudioConfig {
            output_device: "alsa:opennow_test_failing_output".to_owned(),
            ..audio_worker_config("unused", crate::AudioBackendPreference::AlsaOnly)
        };
        let (packets, unavailable, events, worker) = spawn_audio_worker(config);
        let observed = drive_until_audio_unavailable(&packets, &events);
        assert!(
            observed.iter().any(|event| matches!(
                event,
                super::BackendEvent::AudioOutputError { message, .. }
                    if message.contains("forbids fallback")
            )),
            "a fixed route must refuse fallback, saw {observed:?}"
        );
        assert_eq!(
            observed
                .iter()
                .filter(|event| matches!(event, super::BackendEvent::AudioSelected(_)))
                .count(),
            1,
            "a fixed route must never select another sink, saw {observed:?}"
        );
        assert!(
            !observed
                .iter()
                .any(|event| matches!(event, super::BackendEvent::StateChanged(_))),
            "a fixed output failure must not fail the shared session, saw {observed:?}"
        );
        assert!(packets.is_closed());
        assert!(unavailable.load(Ordering::Acquire));
        worker.join().expect("audio worker thread");
    }

    struct StalledAudioSink(mpsc::Sender<()>);

    impl super::AudioSink for StalledAudioSink {
        fn backend(&self) -> crate::AudioBackend {
            crate::AudioBackend::PipeWire
        }

        fn write(
            &mut self,
            _: &[f32],
            _: &dyn Fn() -> bool,
        ) -> crate::Result<super::AudioWriteStatus> {
            Err(crate::Error::OutputStalled {
                subsystem: crate::Subsystem::PipeWire,
                reason: "simulated output timeout",
            })
        }
    }

    impl Drop for StalledAudioSink {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    #[test]
    fn audio_worker_reopens_after_a_stall_without_confirming_trimmed_pcm() {
        struct ReopenedSink {
            accepts_pcm: Arc<AtomicBool>,
            writes: mpsc::Sender<super::AudioWriteStatus>,
        }

        impl super::AudioSink for ReopenedSink {
            fn backend(&self) -> crate::AudioBackend {
                crate::AudioBackend::PipeWire
            }

            fn write(
                &mut self,
                _: &[f32],
                _: &dyn Fn() -> bool,
            ) -> crate::Result<super::AudioWriteStatus> {
                let status = if self.accepts_pcm.load(Ordering::Acquire) {
                    super::AudioWriteStatus::Accepted
                } else {
                    super::AudioWriteStatus::Trimmed
                };
                self.writes.send(status).expect("observe PCM");
                Ok(status)
            }
        }

        let (dropped, was_dropped) = mpsc::channel();
        let (writes, written) = mpsc::channel();
        let accepts_pcm = Arc::new(AtomicBool::new(false));
        let attempts = std::sync::atomic::AtomicUsize::new(0);
        let accept = Arc::clone(&accepts_pcm);
        let (packets, unavailable, events, worker) = spawn_audio_worker_with(
            audio_worker_config("unused", crate::AudioBackendPreference::PipeWireOnly),
            move |_| match attempts.fetch_add(1, Ordering::Relaxed) {
                0 => Ok(Box::new(StalledAudioSink(dropped.clone()))),
                1 => {
                    was_dropped.try_recv().expect("close before reopening");
                    Err(crate::Error::unavailable(
                        crate::Subsystem::PipeWire,
                        "output temporarily unavailable",
                    ))
                }
                2 => Ok(Box::new(ReopenedSink {
                    accepts_pcm: Arc::clone(&accept),
                    writes: writes.clone(),
                })),
                _ => panic!("unexpected extra reopen"),
            },
        );

        let mut timestamp = 0;
        let mut wait_for_write = |expected| {
            let deadline = super::Instant::now() + Duration::from_secs(3);
            while super::Instant::now() < deadline {
                packets.push_latest(audio_packet(&VALID_OPUS_PACKET, timestamp));
                timestamp += 960;
                if written.recv_timeout(Duration::from_millis(10)) == Ok(expected) {
                    return;
                }
            }
            panic!(
                "worker did not resume output: {:?}",
                collect_events(&events)
            );
        };
        wait_for_write(super::AudioWriteStatus::Trimmed);
        wait_for_write(super::AudioWriteStatus::Trimmed);
        assert!(collect_events(&events).iter().all(|event| !matches!(
            event,
            super::BackendEvent::AudioOutputRecovered { .. }
                | super::BackendEvent::AudioUnavailable { .. }
        )));

        accepts_pcm.store(true, Ordering::Release);
        wait_for_write(super::AudioWriteStatus::Accepted);
        assert!(
            wait_for_event(&events, Duration::from_secs(1), |event| matches!(
                event,
                super::BackendEvent::AudioOutputRecovered { .. }
            ))
            .iter()
            .any(|event| matches!(
                event,
                super::BackendEvent::AudioOutputRecovered {
                    from: crate::AudioBackend::PipeWire,
                    to: crate::AudioBackend::PipeWire,
                }
            ))
        );
        assert!(!unavailable.load(Ordering::Acquire));
        packets.close();
        worker.join().expect("audio worker thread");
    }

    #[test]
    fn audio_worker_shutdown_cancels_stall_backoff_without_disabling_audio() {
        let (dropped, was_dropped) = mpsc::channel();
        let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let opens = Arc::clone(&attempts);
        let (packets, unavailable, events, worker) = spawn_audio_worker_with(
            audio_worker_config("unused", crate::AudioBackendPreference::PipeWireOnly),
            move |_| {
                opens.fetch_add(1, Ordering::Relaxed);
                Ok(Box::new(StalledAudioSink(dropped.clone())))
            },
        );
        packets.push(audio_packet(&VALID_OPUS_PACKET, 0));
        was_dropped
            .recv_timeout(Duration::from_secs(2))
            .expect("release stalled sink before backoff");
        packets.close();
        let deadline = super::Instant::now() + Duration::from_millis(250);
        while !worker.is_finished() && super::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(
            worker.is_finished(),
            "shutdown must not wait for the backoff"
        );
        worker.join().expect("audio worker thread");
        assert_eq!(attempts.load(Ordering::Relaxed), 1, "no reopen on shutdown");
        assert!(!unavailable.load(Ordering::Acquire));
        assert!(collect_events(&events).iter().all(|event| !matches!(
            event,
            super::BackendEvent::AudioOutputRecovered { .. }
                | super::BackendEvent::AudioUnavailable { .. }
        )));
    }

    #[test]
    fn audio_reopen_budget_requires_sustained_accepted_pcm_to_reset() {
        let mut retry = super::AudioOutputRetry::default();
        let start = super::Instant::now();
        let tick = Duration::from_millis(100);
        let mut now = start;
        for delay in [500, 1000, 2000, 4000, 4000, 4000] {
            assert_eq!(retry.next_delay(), Some(Duration::from_millis(delay)));
            now += Duration::from_millis(delay);
            for _ in 0..70 {
                retry.record_accepted(now);
                now += tick;
            }
            now += Duration::from_secs(30);
            retry.record_accepted(now);
        }
        assert_eq!(retry.next_delay(), None);
        for _ in 0..=100 {
            retry.record_accepted(now);
            now += tick;
        }
        assert_eq!(retry.next_delay(), Some(Duration::from_millis(500)));
    }

    #[test]
    fn audio_output_restart_is_bounded_and_reports_only_accepted_output() {
        struct RestartingSink {
            accepts_restarted_output: bool,
            restarts: Arc<std::sync::atomic::AtomicUsize>,
            writes: Arc<std::sync::atomic::AtomicUsize>,
        }

        impl super::AudioSink for RestartingSink {
            fn backend(&self) -> crate::AudioBackend {
                crate::AudioBackend::PipeWire
            }

            fn write(
                &mut self,
                _: &[f32],
                _: &dyn Fn() -> bool,
            ) -> crate::Result<super::AudioWriteStatus> {
                self.writes.fetch_add(1, Ordering::Relaxed);
                if self.accepts_restarted_output && self.restarts.load(Ordering::Relaxed) > 0 {
                    Ok(super::AudioWriteStatus::Accepted)
                } else {
                    Err(crate::Error::DeviceLost {
                        subsystem: crate::Subsystem::PipeWire,
                        reason: "stalled child".to_owned(),
                    })
                }
            }

            fn restart(&mut self) -> crate::Result<bool> {
                self.restarts.fetch_add(1, Ordering::Relaxed);
                Ok(true)
            }
        }

        for accepts_restarted_output in [true, false] {
            let events: super::EventQueue = Arc::new(super::BoundedQueue::new(32));
            let config = super::AudioConfig {
                output_device: "pipewire:fixed-output".to_owned(),
                ..super::AudioConfig::default()
            };
            let restarts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let mut output = super::AudioOutput::new(Box::new(RestartingSink {
                accepts_restarted_output,
                restarts: Arc::clone(&restarts),
                writes: Arc::clone(&writes),
            }));
            let result = output.write(&config, &events, &[0.0; 960], &|| false);
            assert_eq!(result.is_ok(), accepts_restarted_output);
            assert_eq!(restarts.load(Ordering::Relaxed), 1);
            assert_eq!(writes.load(Ordering::Relaxed), 2);
            let observed = collect_events(&events);
            assert_eq!(
                observed
                    .iter()
                    .filter(|event| matches!(
                        event,
                        super::BackendEvent::AudioOutputRecovered {
                            from: crate::AudioBackend::PipeWire,
                            to: crate::AudioBackend::PipeWire,
                        }
                    ))
                    .count(),
                usize::from(accepts_restarted_output),
                "recovery requires accepted PCM, saw {observed:?}"
            );
            assert!(
                !observed
                    .iter()
                    .any(|event| matches!(event, super::BackendEvent::StateChanged(_)))
            );
        }
    }

    #[test]
    fn audio_output_recovery_is_reported_once_the_replacement_sink_accepts_output() {
        use_audio_failure_fixture();
        let events: super::EventQueue = Arc::new(super::BoundedQueue::new(32));
        let config = super::AudioConfig {
            alsa_device: "opennow_test_output".to_owned(),
            preference: crate::AudioBackendPreference::PipeWireThenAlsa,
            ..super::AudioConfig::default()
        };
        let pcm = [0.0f32; 960 * 2];
        let mut output =
            super::AudioOutput::new(rejecting_output_sink(crate::AudioBackend::PipeWire));
        assert!(
            output.write(&config, &events, &pcm, &|| false).is_ok(),
            "the ALSA fallback must accept output"
        );
        assert_eq!(output.backend, crate::AudioBackend::Alsa);
        let observed = collect_events(&events);
        assert_eq!(
            observed
                .iter()
                .filter(|event| matches!(event, super::BackendEvent::AudioOutputRecovered { .. }))
                .count(),
            1,
            "one accepted replacement is one recovery observation, saw {observed:?}"
        );
        assert!(
            observed.iter().any(|event| matches!(
                event,
                super::BackendEvent::AudioOutputError { backend, message }
                    if *backend == crate::AudioBackend::PipeWire
                        && message.contains("test sink rejected PCM")
            )),
            "the lost sink is reported before recovery, saw {observed:?}"
        );
        assert!(
            observed.iter().any(|event| matches!(
                event,
                super::BackendEvent::AudioOutputRecovered { from, to }
                    if *from == crate::AudioBackend::PipeWire && *to == crate::AudioBackend::Alsa
            )),
            "the recovery pairs the lost sink with the accepting one, saw {observed:?}"
        );
        assert!(
            observed.iter().any(|event| matches!(
                event,
                super::BackendEvent::AudioSelected(backend)
                    if *backend == crate::AudioBackend::Alsa
            )),
            "the accepting sink becomes the selected sink, saw {observed:?}"
        );
    }

    #[test]
    fn repeated_audio_output_recoveries_report_each_accepted_replacement_once() {
        use_audio_failure_fixture();
        let events: super::EventQueue = Arc::new(super::BoundedQueue::new(64));
        let config = super::AudioConfig {
            alsa_device: "opennow_test_output".to_owned(),
            preference: crate::AudioBackendPreference::PipeWireThenAlsa,
            ..super::AudioConfig::default()
        };
        let pcm = [0.0f32; 960 * 2];
        for _ in 0..2 {
            let mut output =
                super::AudioOutput::new(rejecting_output_sink(crate::AudioBackend::PipeWire));
            assert!(
                output.write(&config, &events, &pcm, &|| false).is_ok(),
                "the ALSA fallback must accept output"
            );
            assert_eq!(output.backend, crate::AudioBackend::Alsa);
            assert!(
                output.write(&config, &events, &pcm, &|| false).is_ok(),
                "the selected sink must keep accepting output"
            );
            let accepted = collect_events(&events);
            assert_eq!(
                accepted
                    .iter()
                    .filter(|event| matches!(
                        event,
                        super::BackendEvent::AudioOutputRecovered { .. }
                    ))
                    .count(),
                1,
                "an accepted replacement reports recovery once, saw {accepted:?}"
            );
        }
        let observed = collect_events(&events);
        assert!(
            observed
                .iter()
                .all(|event| !matches!(event, super::BackendEvent::StateChanged(_))),
            "audio output recovery must not fail the shared session, saw {observed:?}"
        );
    }

    #[test]
    fn audio_output_loss_without_an_accepting_replacement_reports_no_recovery() {
        use_audio_failure_fixture();
        let pcm = [0.0f32; 960 * 2];
        for (scenario, config) in [
            (
                "a fixed output device refuses fallback",
                super::AudioConfig {
                    output_device: "alsa:opennow_test_output".to_owned(),
                    ..audio_worker_config(
                        "opennow_test_output",
                        crate::AudioBackendPreference::PipeWireThenAlsa,
                    )
                },
            ),
            (
                "the replacement sink does not open",
                super::AudioConfig {
                    alsa_device: "opennow_test_missing_output".to_owned(),
                    ..audio_worker_config("", crate::AudioBackendPreference::PipeWireThenAlsa)
                },
            ),
        ] {
            let events: super::EventQueue = Arc::new(super::BoundedQueue::new(32));
            let mut output =
                super::AudioOutput::new(rejecting_output_sink(crate::AudioBackend::PipeWire));
            assert!(
                output.write(&config, &events, &pcm, &|| false).is_err(),
                "{scenario} must not accept output"
            );
            assert_eq!(output.backend, crate::AudioBackend::PipeWire, "{scenario}");
            let observed = collect_events(&events);
            assert!(
                observed.iter().all(|event| !matches!(
                    event,
                    super::BackendEvent::AudioOutputRecovered { .. }
                )),
                "{scenario} must not report recovery, saw {observed:?}"
            );
            assert!(
                observed.iter().any(|event| matches!(
                    event,
                    super::BackendEvent::AudioOutputError { backend, .. }
                        if *backend == crate::AudioBackend::PipeWire
                )),
                "{scenario} must still report the loss, saw {observed:?}"
            );
        }
    }
}
