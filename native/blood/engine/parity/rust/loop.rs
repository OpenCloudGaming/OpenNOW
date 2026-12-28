//! Appended to a copy of the engine crate, so that it reaches the crate's private code.
use super::*;
use std::io::{BufRead, Write};

#[derive(Default)]
struct Seen { keyframes: u64, recoveries: u64, stops: u64, invalidations: u64, cuts: Vec<String>, acknowledged: Vec<Value>, cursors: Vec<Value>, recover_error: Option<String> }

struct Recorder(Mutex<Seen>);

impl NvstSessionResources for Recorder {
    fn request_keyframe(&self) { self.0.lock().unwrap().keyframes += 1; }
    fn cut_recording(&self, reason: RecordingCutReason) { self.0.lock().unwrap().cuts.push(json!(reason).as_str().unwrap().to_owned()); }
    fn acknowledge_video_frame(&self, frame_index: u32, bytes: u32) { self.0.lock().unwrap().acknowledged.push(json!([frame_index, bytes])); }
    fn invalidate_presentation(&self) { self.0.lock().unwrap().invalidations += 1; }
    fn send_captured_input(&self, _bytes: Vec<u8>) -> Result<(), TransportError> { Ok(()) }
    fn send_captured_text(&self, _text: opennow_streamer_protocol::text_input::UnicodeText, _timestamp_us: u64) -> Result<(), TransportError> { Ok(()) }
    fn apply_cursor(&self, start_id: String, bytes: Vec<u8>) { self.0.lock().unwrap().cursors.push(json!([start_id, bytes])); }
    fn recover(&self) -> Result<(), String> {
        let mut seen = self.0.lock().unwrap();
        seen.recoveries += 1;
        seen.recover_error.clone().map_or(Ok(()), Err)
    }
    fn stop(&self) { self.0.lock().unwrap().stops += 1; }
}

fn leak(v: &Value) -> &'static str { Box::leak(v.as_str().unwrap().to_owned().into_boxed_str()) }
fn text(v: &Value) -> String { v.as_str().unwrap().to_owned() }
fn n(v: &Value) -> u64 { v.as_u64().unwrap() }
fn small(v: &Value) -> Option<u32> { v.as_u64().map(|n| n as u32) }

fn dropped(v: &Value) -> NvstDropReason {
    use opennow_streamer_transport::{NvstUnsupportedFeature, RtpParseError};
    match v[0].as_str().unwrap() {
        "UnexpectedSource" => NvstDropReason::UnexpectedSource { expected: text(&v[1]).parse().unwrap(), actual: text(&v[2]).parse().unwrap() },
        "Paused" => NvstDropReason::Paused,
        "Stopped" => NvstDropReason::Stopped,
        "RecoveryRequired" => NvstDropReason::RecoveryRequired,
        "MalformedRtp" => NvstDropReason::MalformedRtp(match v[1].as_str().unwrap() {
            "TooShort" => RtpParseError::TooShort, "InvalidVersion" => RtpParseError::InvalidVersion, "InvalidCsrcLength" => RtpParseError::InvalidCsrcLength,
            "InvalidExtensionLength" => RtpParseError::InvalidExtensionLength, "MissingAuthenticationTag" => RtpParseError::MissingAuthenticationTag,
            "InvalidPadding" => RtpParseError::InvalidPadding, _ => RtpParseError::MissingNvVideoHeader,
        }),
        "AuthenticationFailed" => NvstDropReason::AuthenticationFailed,
        "ReplayRejected" => NvstDropReason::ReplayRejected,
        "UnexpectedPayloadType" => NvstDropReason::UnexpectedPayloadType { expected: n(&v[1]) as u8, actual: n(&v[2]) as u8 },
        "UnexpectedSsrc" => NvstDropReason::UnexpectedSsrc { expected: n(&v[1]) as u32, actual: n(&v[2]) as u32 },
        "StaleRtpPacket" => NvstDropReason::StaleRtpPacket { index: n(&v[1]) },
        "DuplicateRtpPacket" => NvstDropReason::DuplicateRtpPacket { index: n(&v[1]) },
        "Unsupported" => NvstDropReason::Unsupported(NvstUnsupportedFeature::FecRepair),
        "AwaitingStartOfFrame" => NvstDropReason::AwaitingStartOfFrame,
        "FrameDiscontinuity" => NvstDropReason::FrameDiscontinuity,
        "MalformedFrameHeader" => NvstDropReason::MalformedFrameHeader,
        "MissingAnnexBStartCode" => NvstDropReason::MissingAnnexBStartCode,
        "InvalidLastPacketPayloadLength" => NvstDropReason::InvalidLastPacketPayloadLength { reported: n(&v[1]) as usize, frame_header_size: n(&v[2]) as usize, available: n(&v[3]) as usize },
        "AccessUnitTooLarge" => NvstDropReason::AccessUnitTooLarge { limit: n(&v[1]) as usize },
        "MalformedRedAudio" => NvstDropReason::MalformedRedAudio,
        "MediaConsumerBackpressured" => NvstDropReason::MediaConsumerBackpressured,
        "MediaConsumerClosed" => NvstDropReason::MediaConsumerClosed,
        other => panic!("{other}"),
    }
}

fn cause(v: &Value) -> opennow_streamer_transport::NvstStopCause {
    use opennow_streamer_transport::NvstStopCause as C;
    match v[0].as_str().unwrap() {
        "requested" => C::Requested, "controller" => C::ControllerClosed, "gate" => C::UpstreamGateClosed, "media" => C::MediaConsumerClosed,
        "input" => C::InputDeliveryFailed, "hid" => C::HidOutputBlocked, "random" => C::RandomnessUnavailable,
        "socket" => {
            let code = v[2].as_i64().map(|n| n as i32);
            C::Socket { operation: leak(&v[1]), kind: std::io::Error::from_raw_os_error(code.unwrap_or(104)).kind(), os_code: code }
        }
        _ => C::WebRtc { operation: leak(&v[1]), error: leak(&v[2]) },
    }
}

fn received(v: &Value) -> NvstReceiveEvent {
    use opennow_streamer_transport::{NvstServerTermination, NvstSessionTimer};
    let idle = |v: &Value| Duration::from_nanos(n(v));
    match v[0].as_str().unwrap() {
        "ready" => NvstReceiveEvent::TransportReady(leak(&v[1])),
        "input" => NvstReceiveEvent::InputReady(n(&v[1]) as u16),
        "no-input" => NvstReceiveEvent::InputUnavailable(leak(&v[1])),
        "user" => NvstReceiveEvent::UserInput,
        "text" => NvstReceiveEvent::TextRejected(leak(&v[1])),
        "timer" => NvstReceiveEvent::SessionTimer(NvstSessionTimer { timer_type: n(&v[1]) as u8, seconds_left: n(&v[2]) as u32, active: v[3] == true }),
        "ended" => NvstReceiveEvent::ServerTermination(NvstServerTermination {
            wire_code: n(&v[1]) as u32, shutdown_reason: v[2].as_u64().map(|n| n as u16), reason: n(&v[3]) as u32, session_alive: v[4] == true, extended_code: n(&v[5]) as u32,
        }),
        "microphone" => NvstReceiveEvent::MicrophoneError(text(&v[1])),
        "cursor" => NvstReceiveEvent::Cursor(v[1].as_array().unwrap().iter().map(|b| n(b) as u8).collect()),
        "capture" => NvstReceiveEvent::CursorCapture(v[1] == true),
        "dropped" => NvstReceiveEvent::Dropped(dropped(&v[1])),
        "gap" => NvstReceiveEvent::RecoveryNeeded(NvstRecovery::PacketGap { first_missing_index: n(&v[1]), last_missing_index: n(&v[2]) }),
        "timeout" => NvstReceiveEvent::RecoveryNeeded(NvstRecovery::Timeout { idle_for: idle(&v[1]) }),
        "progress" => NvstReceiveEvent::RecoveryNeeded(NvstRecovery::FrameProgress { idle_for: idle(&v[1]), last_assembled_frame_index: small(&v[2]) }),
        "stall" => NvstReceiveEvent::FrameProgressStall { idle_for: idle(&v[1]), last_assembled_frame_index: small(&v[2]), recovery_required: v[3] == true },
        "resumed" => NvstReceiveEvent::FrameProgressResumed,
        "running" => NvstReceiveEvent::Lifecycle(NvstReceiverState::Running),
        "paused" => NvstReceiveEvent::Lifecycle(NvstReceiverState::Paused),
        "lost" => NvstReceiveEvent::Lifecycle(NvstReceiverState::RecoveryRequired),
        "stopped" => NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(cause(&v[1]))),
        other => panic!("{other}"),
    }
}

fn color(v: &Value) -> MediaColorQuality {
    match v.as_str().unwrap() { "8bit_420" => MediaColorQuality::EightBit420, "8bit_444" => MediaColorQuality::EightBit444, "10bit_420" => MediaColorQuality::TenBit420, _ => MediaColorQuality::TenBit444 }
}

fn stage(v: &Value) -> Option<DecodeStageTimings> { v.as_array().map(|s| DecodeStageTimings { p50_us: n(&s[0]), p95_us: n(&s[1]), max_us: n(&s[2]) }) }

fn timings(v: &Value) -> DecodeTimingsReport {
    DecodeTimingsReport {
        call: stage(&v[0]), residence: stage(&v[1]), call_window_samples: n(&v[2]) as usize, residence_window_samples: n(&v[3]) as usize,
        submissions_total: n(&v[4]), outputs_total: n(&v[5]), output_calls_total: n(&v[6]), last_submission_at: None, last_output_at: None,
        in_flight: n(&v[7]) as usize, oldest_in_flight_at: None, epoch: n(&v[8]), epoch_started_at: None, unmatched_outputs: n(&v[9]), unmatched_submissions: n(&v[10]),
    }
}

fn reported(v: &Value) -> MediaFeedback {
    match v[0].as_str().unwrap() {
        "accepted" => MediaFeedback::VideoFrameAccepted { frame_index: small(&v[1]), timestamp: 0, clock_rate_hz: 90_000, accepted_at: Instant::now(), bytes: n(&v[2]) as u32, keyframe: v[3] == true },
        "playback" => MediaFeedback::PlaybackStarted { backend: leak(&v[1]) },
        "fallback" => MediaFeedback::BackendFallback { from: leak(&v[1]), to: leak(&v[2]), reason: text(&v[3]) },
        "color" => MediaFeedback::ColorFormatChanged { requested: color(&v[1]), actual: color(&v[2]) },
        "keyframe" => MediaFeedback::RequestKeyframe { mid: "video".to_owned(), reason: text(&v[1]) },
        "decoder" => MediaFeedback::DecoderError { codec: leak(&v[1]), message: text(&v[2]) },
        "audio" => MediaFeedback::AudioDecoderError { message: text(&v[1]), consecutive: n(&v[2]) as u32 },
        "no-audio" => MediaFeedback::AudioUnavailable { backend: leak(&v[1]), reason: text(&v[2]), rejected: n(&v[3]) },
        "output" => MediaFeedback::OutputError { message: text(&v[1]) },
        "device" => MediaFeedback::DeviceLost { subsystem: leak(&v[1]), recovered: v[2] == true, message: v[3].as_str().map(str::to_owned) },
        "timings" => MediaFeedback::DecodeTimings(timings(&v[1])),
        other => panic!("{other}"),
    }
}

const CONTEXT: &str = r#"{"session":{"sessionId":"seat","serverIp":"host"},"settings":{},"shortcuts":{}}"#;

fn session(c: &Value) -> Value {
    let (sender, receiver) = std::sync::mpsc::channel();
    let mut output = EventSender::unbounded(sender);
    if let Some(id) = c[1].as_str() { output = output.for_session(id); }
    let lifecycle = Mutex::new(Lifecycle { state: State::Connected, context: Some(serde_json::from_str(CONTEXT).unwrap()), generation: 7 });
    let seen = Recorder(Mutex::new(Seen { recover_error: c[2].as_str().map(str::to_owned), ..Seen::default() }));
    let mut state = NvstMediaFeedbackState::new(true);
    let mut control = NvstControlOutput { start_id: "loop".to_owned(), ..NvstControlOutput::default() };
    let mut ended = Vec::new();
    for step in c[3].as_array().unwrap() {
        match step[0].as_str().unwrap() {
            "event" => ended.push(forward_nvst_event(&output, &lifecycle, 7, &seen, &mut state.recovery_attempts, &mut control, state.last_video_decoder_error.as_deref(), received(&step[1]))),
            "replace" => lifecycle.lock().unwrap().generation += 1,
            _ => forward_nvst_media_feedback(&output, &lifecycle, 7, &seen, reported(&step[1]), &mut state),
        }
    }
    let s = seen.0.into_inner().unwrap();
    json!({
        "events": receiver.try_iter().collect::<Vec<_>>(), "ended": ended, "connected": lifecycle.into_inner().unwrap().state == State::Connected,
        "asked": [s.keyframes, s.recoveries, s.stops, s.invalidations], "cuts": s.cuts, "acknowledged": s.acknowledged, "cursors": s.cursors,
    })
}

fn hex(bytes: &[u8]) -> Value { json!(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()) }

fn input(v: &Value) -> CapturedInput {
    let i = |k: usize| v[k].as_i64().unwrap() as i16;
    let u = |k: usize| n(&v[k]) as u16;
    match v[0].as_str().unwrap() {
        "key" => CapturedInput::Key { virtual_key: u(1), modifiers: u(2), pressed: v[3] == true },
        "move" => CapturedInput::MouseMove { delta_x: i(1), delta_y: i(2) },
        "absolute" => CapturedInput::MouseAbsolute { x: u(1), y: u(2), width: u(3), height: u(4) },
        "button" => CapturedInput::MouseButton { button: u(1) as u8, pressed: v[2] == true },
        "wheel" => CapturedInput::MouseWheel { delta_x: i(1), delta_y: i(2) },
        _ => CapturedInput::Gamepad { controller_id: u(1) as u8, bitmap: u(2), buttons: u(3), left_trigger: u(4) as u8, right_trigger: u(5) as u8, left_stick_x: i(6), left_stick_y: i(7), right_stick_x: i(8), right_stick_y: i(9) },
    }
}

fn frame_stages(v: &Value) -> Value {
    let s = |v: &Value| v.as_array().map(|s| opennow_streamer_transport::StageSummary { p50_ms: s[0].as_f64().unwrap(), p95_ms: s[1].as_f64().unwrap(), max_ms: s[2].as_f64().unwrap() });
    frame_stage_timings_event(Some(FrameStageTimings {
        delivery_to_admission: s(&v[0]), admission_to_control_queue: s(&v[1]), assembled_to_control_queue: s(&v[2]), delivery_window_samples: n(&v[3]) as usize,
        ack_window_samples: n(&v[4]) as usize, assembled_frames_total: n(&v[5]), admitted_frames_total: n(&v[6]), queued_ack_frames_total: n(&v[7]),
        undelivered_frames_total: n(&v[8]), pending_deliveries: n(&v[9]) as usize, unmatched_deliveries: n(&v[10]), unmatched_admissions: n(&v[11]), ..FrameStageTimings::default()
    }))
}

fn context(v: &Value) -> Value {
    let checked = parse_context(Some(v.clone()), "start").and_then(|c| validate_context(&c, "start").map(|()| c));
    match checked {
        // The words of a JSON error are the library's own.
        Err(mut e) if e["message"].as_str().unwrap().starts_with("Invalid session context: ") => { e["message"] = json!("Invalid session context: "); e }
        Err(e) => e,
        Ok(c) => {
            let s = media_stream_config(&c);
            json!([format!("{:?}", s.codec).to_lowercase(), s.color_quality.protocol_name(), s.hdr, s.width, s.height, s.fps, s.bitrate_bps, s.cloud_gsync])
        }
    }
}

fn commands(c: &Value) -> Value {
    let (sender, receiver) = std::sync::mpsc::channel();
    let runtime = (c[1] == true).then(opennow_streamer_platform::create_test_runtime);
    let mut engine = match &runtime { Some((_, runtime)) => Engine::with_media_runtime(sender, runtime.clone()), None => Engine::new(sender) };
    if c[2] == true { engine.lifecycle.lock().unwrap().state = State::Connected; }
    let mut out = Vec::new();
    for text in c[3].as_array().unwrap() {
        let Ok(command) = serde_json::from_str::<Command>(text.as_str().unwrap()) else { out.push(json!("unreadable")); continue };
        let (replies, running) = engine.handle(command);
        out.extend(replies.into_iter().map(plain));
        out.push(json!(running));
    }
    drop(engine);
    if let Some((host, runtime)) = runtime { runtime.shutdown(); host.join().unwrap(); }
    out.extend(receiver.try_iter());
    json!(out)
}

/// Leaves out the process id, and the words of a parser's error, which are the library's own.
fn plain(mut reply: Value) -> Value {
    let message = reply["message"].as_str().unwrap_or_default().to_owned();
    for start in ["Invalid session context: ", "nvst-send payload is not valid base64: "] { if message.starts_with(start) { reply["message"] = json!(start); } }
    // This build has no FFmpeg, so only the rest of the greeting can match.
    if reply.get("capabilities").is_some() { reply["processId"] = json!(0); reply["capabilities"]["videoBackends"] = Value::Null; reply["capabilities"]["graphicsAdapters"] = Value::Null; }
    reply
}

fn answer(c: &Value) -> Value {
    match c[0].as_str().unwrap() {
        "commands" => commands(c),
        "session" => session(c),
        "context" => context(&c[1]),
        "packet" => hex(&captured_input_packet(input(&c[1]), n(&c[2]))),
        "tune" => {
            let (x, y) = tune_relative_mouse(c[1].as_i64().unwrap() as i16, c[2].as_i64().unwrap() as i16, InputTuning { sensitivity: c[3].as_f64().unwrap(), acceleration_percent: c[4].as_f64().unwrap() });
            json!([x, y])
        }
        "speed" => hex(&mouse_settings_packet(MouseSettings { speed: n(&c[1]) as u32, acceleration: c[2] == true }, &NvstMediaFeedbackState::new(true))[..12]),
        "stages" => frame_stages(&c[1]),
        "timings" => decode_timings_event(Some(timings(&c[1]))),
        other => panic!("{other}"),
    }
}

pub fn run() {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    for line in std::io::stdin().lock().lines() {
        writeln!(out, "{}", answer(&serde_json::from_str(&line.unwrap()).unwrap())).unwrap();
    }
}
