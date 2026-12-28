//! A child of the shipped `nvst` module. `../harness.blood` does the same with the Blood port and
//! prints the same text.

use super::*;

#[path = "live.rs"]
pub mod live;
#[path = "upload.rs"]
pub mod upload;

use std::fmt::Write as _;
use std::hint::black_box;
use std::io::Write as _;

pub const DATAGRAM: u8 = 0;
pub const POLL_RECOVERY: u8 = 1;
pub const CONTROL: u8 = 2;
pub const WATCHDOG: u8 = 3;
pub const RECEIVER_REPORT: u8 = 4;
pub const LIFECYCLE: u8 = 5;
pub const PLAY: u8 = 6;

struct Record {
    op: u8,
    arg: u8,
    at: u64,
    bytes: std::ops::Range<usize>,
}

struct Trace {
    handoff: Value,
    records: Vec<Record>,
}

fn u32_at(bytes: &[u8], at: &mut usize) -> usize {
    let value = u32::from_le_bytes(bytes[*at..*at + 4].try_into().unwrap());
    *at += 4;
    value as usize
}

fn read_trace(bytes: &[u8], at: &mut usize) -> Trace {
    let len = u32_at(bytes, at);
    let handoff = serde_json::from_slice(&bytes[*at..*at + len]).expect("generated JSON");
    *at += len;
    let records = (0..u32_at(bytes, at))
        .map(|_| {
            let (op, arg) = (bytes[*at], bytes[*at + 1]);
            let time = u64::from_le_bytes(bytes[*at + 2..*at + 10].try_into().unwrap());
            *at += 10;
            let len = u32_at(bytes, at);
            *at += len;
            Record { op, arg, at: time, bytes: *at - len..*at }
        })
        .collect();
    Trace { handoff, records }
}

/// Seals a plaintext packet the way the server does. A packet the receiver cannot parse gets a tag of
/// zeros.
pub fn seal(handoff: &Value, packets: &mut [(u64, Vec<u8>)]) {
    let config = NvstVideoConfig::from_legacy_handoff(handoff, None).expect("a valid handoff");
    let crypto = SrtpReceiver::from_material(&config.srtp);
    for (index, packet) in packets {
        let roc = (*index >> 16) as u32;
        let Ok(header) = RtpHeader::parse(packet) else {
            packet.extend([0; 8]);
            continue;
        };
        let offset = header.payload_offset;
        let packet_index = (u64::from(roc) << 16) | u64::from(header.sequence_number);
        let gcm = |packet: &mut Vec<u8>, key: &[u8], salt: &[u8; 12], tag_len: usize| {
            let iv = srtp_gcm_iv(*salt, header.ssrc, roc, header.sequence_number);
            protect_aes_gcm(packet, offset, key, &iv, tag_len);
        };
        let sign = |packet: &mut Vec<u8>, key: &[u8; 20], tag_len: usize| {
            let mut mac = HmacSha1::new_from_slice(key).unwrap();
            mac.update(packet);
            mac.update(&roc.to_be_bytes());
            packet.extend_from_slice(&mac.finalize().into_bytes()[..tag_len]);
        };
        match &crypto.cipher {
            SrtpCipher::AeadAes128Gcm { encryption_key, session_salt, authentication_tag_len } => {
                gcm(packet, encryption_key, session_salt, *authentication_tag_len);
            }
            SrtpCipher::AeadAes256Gcm { encryption_key, session_salt, authentication_tag_len } => {
                gcm(packet, encryption_key, session_salt, *authentication_tag_len);
            }
            SrtpCipher::AesCm128HmacSha1 { encryption_key, authentication_key, session_salt, authentication_tag_len } => {
                let iv = srtp_aes_cm_iv(session_salt, header.ssrc, packet_index);
                Aes128Ctr::new(encryption_key.into(), (&iv).into()).apply_keystream(&mut packet[offset..]);
                sign(packet, authentication_key, *authentication_tag_len);
            }
            SrtpCipher::AesCm256HmacSha1 { encryption_key, authentication_key, session_salt, authentication_tag_len } => {
                let iv = srtp_aes_cm_iv(session_salt, header.ssrc, packet_index);
                Aes256Ctr::new(encryption_key.into(), (&iv).into()).apply_keystream(&mut packet[offset..]);
                sign(packet, authentication_key, *authentication_tag_len);
            }
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn describe_config(c: &NvstVideoConfig, out: &mut String) {
    let (key, salt) = match &c.srtp {
        NvstSrtpMaterial::AeadAes128Gcm { master_key, master_salt, .. } => (hex(master_key), hex(master_salt)),
        NvstSrtpMaterial::AeadAes256Gcm { master_key, master_salt, .. } => (hex(master_key), hex(master_salt)),
        NvstSrtpMaterial::AesCm128HmacSha1 { master_key, master_salt, .. } => (hex(master_key), hex(master_salt)),
        NvstSrtpMaterial::AesCm256HmacSha1 { master_key, master_salt, .. } => (hex(master_key), hex(master_salt)),
    };
    let r = &c.recovery_policy;
    let peer_ports = c.video_peer_ports();
    write!(
        out,
        "C {} {} {}-{} {} {:?} {key} {salt} ping={} {:?} natt={:?} dtls={:?} {} {} {} qos={} hid={} {:?} {} {:?} mic={} {:?} {:?} {} {} {:?} {:?} {}",
        c.client_udp_port,
        c.video_peer,
        peer_ports.start(),
        peer_ports.end(),
        c.bundle_peer(),
        c.srtp.profile(),
        hex(&c.ping_payload),
        c.ping_version,
        c.bundle_natt_remote_username.as_deref().map(|text| hex(text.as_bytes())),
        c.remote_dtls_fingerprint.as_deref().map(|text| hex(text.as_bytes())),
        c.rtcp_on_sctp,
        c.qos_timings_v5,
        c.frame_pacing_feedback,
        c.max_control_report_bytes,
        c.hid_device_mask,
        c.mjolnir_udp_port,
        c.unified_socket,
        c.codec,
        c.microphone_available,
        c.expected_payload_type,
        c.expected_ssrc,
        c.reorder_window_packets,
        c.max_access_unit_bytes,
        c.timeout.as_nanos(),
        c.startup_timeout.as_nanos(),
        c.video_packet_size,
    )
    .unwrap();
    if let Some(s) = &c.stun_credentials {
        let parts = [&s.local_username_fragment, &s.local_password, &s.remote_username_fragment, &s.remote_password];
        write!(out, " stun={}", parts.map(|part| hex(part.as_bytes())).join(":")).unwrap();
    }
    if let Some(t) = &c.audio_track {
        let mid = hex(t.mid.as_bytes());
        write!(out, " audio={} {} {} {mid} {:?}", t.payload_type, t.clock_rate_hz, t.channels, t.ssrc).unwrap();
    }
    write!(
        out,
        " policy={:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        r.ref_pic_invalidation,
        r.stream_recovery_type,
        r.frames_with_invalid_ref_threshold,
        r.enable_recovery_mode,
        r.recovery_mode_trigger_threshold_ms,
        r.enable_intra_refresh_in_recovery_mode,
        r.encoder_ltr_feature_setting,
    )
    .unwrap();
    if let Some(e) = &c.presentation_estimator {
        write!(
            out,
            " estimator={} {} {} {} {} {} {} {} {} {} {}",
            e.jitter_mode,
            e.jitter_n,
            e.jitter_stddevs_x1000,
            e.jitter_outlier_us,
            e.jitter_min_advance_us,
            e.jitter_max_advance_us,
            e.render_mode,
            e.render_n,
            e.render_stddevs_x1000,
            e.render_min_time_us,
            e.render_max_time_us,
        )
        .unwrap();
    }
    out.push('\n');
}

fn describe(event: &NvstReceiveEvent, out: &mut String) {
    match event {
        NvstReceiveEvent::Frame(unit) => writeln!(
            out,
            "F {:?} {} {} {} {:?} {:?} {:?} {:?} {} {} {} {:016x}",
            unit.codec,
            unit.timestamp,
            unit.frame_index,
            unit.first_stream_packet_index,
            unit.frame_type,
            unit.sender_timing.map(|timing| timing.capture_time_us),
            unit.sender_timing.and_then(|timing| timing.sender_paced),
            unit.sender_timing.and_then(|timing| timing.presentation_time_us),
            unit.keyframe,
            unit.contiguous,
            unit.bytes.len(),
            fnv1a(&unit.bytes),
        ),
        NvstReceiveEvent::Dropped(reason) => writeln!(out, "D {reason:?}"),
        NvstReceiveEvent::RecoveryNeeded(NvstRecovery::PacketGap { first_missing_index, last_missing_index }) => {
            writeln!(out, "G {first_missing_index} {last_missing_index}")
        }
        NvstReceiveEvent::RecoveryNeeded(NvstRecovery::Timeout { idle_for }) => {
            writeln!(out, "T {}", idle_for.as_nanos())
        }
        NvstReceiveEvent::FrameProgressResumed => writeln!(out, "R"),
        NvstReceiveEvent::Lifecycle(state) => writeln!(out, "L {}", state_name(*state)),
        other => unreachable!("{other:?} is not a receiver event"),
    }
    .unwrap();
}

fn state_name(state: NvstReceiverState) -> &'static str {
    match state {
        NvstReceiverState::Running => "Running",
        NvstReceiverState::Paused => "Paused",
        NvstReceiverState::RecoveryRequired => "RecoveryRequired",
        NvstReceiverState::Stopped(_) => "Stopped",
    }
}

fn metrics(name: &str, value: Option<(f64, f64)>, out: &mut String) {
    match value {
        Some((jitter, loss)) => writeln!(out, "{name} {:016x} {:016x}", jitter.to_bits(), loss.to_bits()).unwrap(),
        None => writeln!(out, "{name} none").unwrap(),
    }
}

/// What the control channel does between datagrams. The bits of `arg` choose which sends fail and
/// whether a round-trip time is known.
fn control(feedback: &NvstFeedbackState, arg: u8, at: u64, last_qos: &mut QosReport, out: &mut String) {
    let now = crate::trace_at(at);
    let send_fails = arg & 1 != 0;
    let rtt = [None, Some(0), Some(9_000_000), Some(40_000_000)][usize::from(arg >> 1 & 3)].map(Duration::from_nanos);
    while let Some((first, last)) = feedback.take_nack(now, rtt) {
        writeln!(out, "N {first} {last}").unwrap();
        if send_fails {
            feedback.mark_nack_send_failed(first, last);
            break;
        }
    }
    if let Some(range) = feedback.frame_invalidation.take() {
        writeln!(out, "I {} {}", range.0, range.1).unwrap();
        if send_fails {
            feedback.frame_invalidation.restore(range);
        } else {
            feedback.frame_invalidation.record_sent(now);
        }
    }
    while let Some(ack) = feedback.take_completed_frame() {
        writeln!(out, "A {}", hex(&ack.command(crate::trace_at(0)).encoded())).unwrap();
    }
    let report = feedback.qos_report_at(last_qos, Duration::from_nanos(at), now);
    writeln!(out, "Q {}", hex(&report.command().encoded())).unwrap();
    if !send_fails {
        *last_qos = report;
    }
    metrics("M", feedback.network_metrics(), out);
    metrics("m", feedback.recent_network_metrics(now), out);
    let routes = feedback.keyframe_request_routes(now, crate::trace_at(at.saturating_sub(150_000_000)), true, true);
    writeln!(out, "K {} {} {}", feedback.keyframe_request_pending(), routes.0, routes.1).unwrap();
}

const POLICY: NvstFrameProgressPolicy =
    NvstFrameProgressPolicy { stall: Duration::from_millis(80), keyframe_grace: Duration::from_millis(60) };

fn step(receiver: &mut NvstVideoReceiver, record: &Record, bytes: &[u8], last_qos: &mut QosReport, out: &mut String) {
    let now = crate::trace_at(record.at);
    crate::set_trace_now(record.at);
    let feedback = receiver.config.feedback();
    let events: Vec<NvstReceiveEvent> = match record.op {
        DATAGRAM => {
            let mut source = receiver.config.video_peer;
            source.set_port(source.port().wrapping_add(record.arg.into()));
            receiver.process_datagram(source, &bytes[record.bytes.clone()], now)
        }
        POLL_RECOVERY => receiver.poll_recovery(now),
        CONTROL => {
            control(&feedback, record.arg, record.at, last_qos, out);
            Vec::new()
        }
        WATCHDOG => {
            let timeout = receiver.poll_timeout(now);
            match receiver.poll_frame_progress(now, POLICY) {
                Some(NvstFrameProgressEvent::KeyframeRequested { idle_for, last_assembled_frame_index }) => {
                    writeln!(out, "W keyframe {} {last_assembled_frame_index:?}", idle_for.as_nanos()).unwrap();
                }
                Some(NvstFrameProgressEvent::RecoveryNeeded { idle_for, last_assembled_frame_index }) => {
                    writeln!(out, "W recovery {} {last_assembled_frame_index:?}", idle_for.as_nanos()).unwrap();
                }
                None => {}
            }
            let progress = receiver.frame_progress();
            writeln!(
                out,
                "P {} {} {} {:?} {:?}",
                state_name(receiver.state()),
                progress.authenticated_packets,
                progress.assembled_frames_total,
                progress.last_assembled_frame_index,
                progress.stage,
            )
            .unwrap();
            timeout.into_iter().collect()
        }
        RECEIVER_REPORT => {
            if let Some(packet) = receiver.poll_receiver_report(now) {
                writeln!(out, "S {}", hex(&packet)).unwrap();
            }
            Vec::new()
        }
        LIFECYCLE => match record.arg {
            0 => receiver.pause(),
            1 => receiver.resume(),
            2 => receiver.recover(),
            _ => receiver.stop(NvstStopCause::Requested),
        }
        .into_iter()
        .collect(),
        _ => {
            if record.arg == 0 {
                feedback.wait_for_play();
            } else {
                feedback.complete_play(now);
            }
            Vec::new()
        }
    };
    for event in &events {
        describe(event, out);
        if let NvstReceiveEvent::Frame(unit) = event {
            feedback.publish_assembled_frame(unit.frame_index, now);
            if unit.frame_index % 5 == 4 {
                feedback.retire_undelivered_frame(unit.frame_index);
            } else {
                feedback.publish_accepted_frame(unit.frame_index, unit.bytes.len() as u32, now);
            }
        }
    }
}

pub fn parity(bytes: &[u8]) {
    let mut out = String::new();
    let (mut at, mut case) = (0, 0);
    while at < bytes.len() {
        let trace = read_trace(bytes, &mut at);
        writeln!(out, "= {case}").unwrap();
        case += 1;
        crate::set_trace_now(0);
        let config = match NvstVideoConfig::from_legacy_handoff(&trace.handoff, None) {
            Ok(config) => config,
            Err(error) => {
                writeln!(out, "C refused {error}").unwrap();
                continue;
            }
        };
        describe_config(&config, &mut out);
        let mut receiver = NvstVideoReceiver::new(config);
        let mut last_qos = QosReport::default();
        for record in &trace.records {
            step(&mut receiver, record, bytes, &mut last_qos, &mut out);
        }
        writeln!(out, "E {}", receiver.stats_line(crate::trace_at(0))).unwrap();
    }
    std::io::stdout().write_all(out.as_bytes()).unwrap();
}

/// One pass of the video thread's work: datagrams in, frames out, frames acknowledged.
fn pass(trace: &Trace, bytes: &[u8]) -> (Duration, u64, u64, u64, u64, String) {
    let config = NvstVideoConfig::from_legacy_handoff(&trace.handoff, None).expect("a valid handoff");
    let mut receiver = NvstVideoReceiver::new(config);
    let feedback = receiver.config.feedback();
    let source = receiver.config.video_peer;
    let origin = crate::trace_at(0);
    let (mut frames, mut media, mut mix) = (0_u64, 0_u64, 0_u64);
    let before = allocations_if_counted();
    let start = Instant::now();
    for record in &trace.records {
        let now = origin + Duration::from_nanos(record.at);
        for event in receiver.process_datagram(source, &bytes[record.bytes.clone()], now) {
            if let NvstReceiveEvent::Frame(unit) = event {
                let unit = black_box(unit);
                frames += 1;
                media += unit.bytes.len() as u64;
                mix ^= u64::from(unit.bytes[unit.bytes.len() / 2]) << (frames % 56);
                feedback.publish_assembled_frame(unit.frame_index, now);
                feedback.publish_accepted_frame(unit.frame_index, unit.bytes.len() as u32, now);
                black_box(feedback.take_completed_frame());
            }
        }
    }
    let elapsed = start.elapsed();
    let after = allocations_if_counted();
    (elapsed, after.0 - before.0, after.1 - before.1, frames, media, format!("{} {mix}", receiver.fec_repaired_packets))
}

fn allocations_if_counted() -> (u64, u64) {
    if cfg!(feature = "count-allocations") { crate::allocations() } else { (0, 0) }
}

pub fn bench(bytes: &[u8], samples: usize) {
    let trace = read_trace(bytes, &mut 0);
    for _ in 0..samples {
        let (elapsed, _, _, frames, media, rest) = pass(&trace, bytes);
        println!("{} {frames} {media} {rest}", elapsed.as_nanos());
    }
}

pub fn count(bytes: &[u8]) {
    let trace = read_trace(bytes, &mut 0);
    let (_, calls, size, frames, ..) = pass(&trace, bytes);
    println!("{calls} {size} {} {frames}", trace.records.len());
}

/// Times SRTP alone, to tell the crypto library's share from the port's.
pub fn decrypt(bytes: &[u8], samples: usize) {
    let trace = read_trace(bytes, &mut 0);
    let config = NvstVideoConfig::from_legacy_handoff(&trace.handoff, None).expect("a valid handoff");
    for _ in 0..samples {
        let mut srtp = SrtpReceiver::from_material(&config.srtp);
        let mut opened = 0_u64;
        let start = Instant::now();
        for record in &trace.records {
            if let Ok(packet) = srtp.unprotect(&bytes[record.bytes.clone()]) {
                opened += black_box(packet).plaintext.len() as u64;
            }
        }
        println!("{} {opened}", start.elapsed().as_nanos());
    }
}
