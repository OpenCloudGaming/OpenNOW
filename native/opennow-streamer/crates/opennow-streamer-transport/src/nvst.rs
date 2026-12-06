//! Independently authored NVST video receive transport.
//!
//! This module only implements the receive side of the classic NVST video handoff:
//! authenticated SRTP video datagrams from the negotiated peer become bounded H.264
//! Annex-B access units. Standard Opus RTP and the existing input data-channel contract
//! use the negotiated DTLS bundle. NVIDIA's systematic Reed-Solomon video FEC is repaired before
//! access-unit assembly so isolated UDP loss does not flush the hardware decoder reference chain.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::nvst_audio_jitter::{AudioJitterBuffer, AudioPacket};
use aes::cipher::{BlockEncrypt, KeyIvInit, StreamCipher};
use aes::{Aes128, Aes256};
use crc32fast::hash as crc32;
use ctr::{Ctr32BE, Ctr128BE};
use ghash::{GHash, universal_hash::UniversalHash};
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha1::Sha1;
use socket2::{Domain, Protocol, Socket, Type};
use subtle::ConstantTimeEq;
use thiserror::Error;

use super::nvst_microphone::{MICROPHONE_QUEUE_CAPACITY, MicrophoneQueue};
use super::nvst_network::is_vpn_interface;
use super::nvst_server_control::{
    ControlKeepaliveHealth, FramePacingFeedbackMode, NvstServerTermination, NvstSessionTimer,
    ServerControlDiagnostics, ServerControlMessage, server_control_messages,
};
use str0m::channel::ChannelId;
use str0m::config::Fingerprint;
use str0m::format::{Codec, FormatParams};
use str0m::media::{Frequency, MediaKind, Mid};
use str0m::net::{Protocol as RtcProtocol, Receive};
use str0m::rtp::{RtpHeader as BundleRtpHeader, Ssrc};
use str0m::stats::CandidatePairStats;
use str0m::{
    Candidate, Event, IceConnectionState, IceCreds, Input, Output, Rtc, RtcConfig, RtcError,
};

use super::frame_stage_timing::FrameStageTimingsAccumulator;
use super::nvst_bandwidth::{BandwidthEstimator, PacketBandwidthSample};
use super::nvst_control::{
    FRAME_ACK_PAYLOAD_LEN, MAX_NACK_PACKET_COUNT, QOS_REPORT_INTERVAL, QosPacketSnapshot,
    QosReport, frame_ack, frame_invalidation_range, frame_pacing_report, idr_request, nack_v2,
};
use super::nvst_cursor::{CursorCommand, NvstCursorCapture, valid_cursor_channel_message};
use super::nvst_haptics::NvstHaptics;
use super::nvst_input::{
    GenericHidMessage, NvstEncodedInput, NvstInputChannelState, NvstInputChannels, NvstInputCodec,
    NvstInputWrite, SonyDeviceControl, for_each_generic_hid_message, for_each_sony_output,
    generic_hid_command, native_input_type_is_motion, native_input_type_name, native_input_types,
    next_control_keepalive, server_cursor_messages, sony_device_change_command,
    sony_report_command,
};
use super::nvst_input_delivery::{NvstInputDelivery, NvstInputDeliveryError};
pub use super::nvst_invalidation::NvstFrameType;
use super::nvst_invalidation::{FrameInvalidation, FrameInvalidationFeedback};
use super::{
    EncodedMediaFrame, MediaConsumer, SenderFrameTiming, TransportError, deliver_media_frame,
    install_crypto,
};
use opennow_streamer_hid::generic::{GenericError, GenericOutbound, GenericSession};
use opennow_streamer_hid::generic_runtime::{GenericIngress, GenericRuntime};
use opennow_streamer_hid::{
    DRAIN_PER_ITERATION, EndpointToken, HidOutbound, HidRuntime, HidSession, IngressItem,
    SonyCapability,
};

const RTP_FIXED_HEADER_LEN: usize = 12;
pub const MAX_NVST_VIDEO_PEER_PORTS: u16 = 16;
const SRTP_AES_CM_HMAC_SHA1_80_TAG_LEN: usize = 10;
/// RFC 7714 `AEAD_AES_*_GCM` profiles carry a 16-byte authentication tag.
const SRTP_AEAD_AES_GCM_TAG_LEN: usize = 16;
/// NVIDIA's `SecureRtp` (libBifrost2) maps `sec_serv_conf_and_auth` + 256-bit keys
/// to `srtp_crypto_policy_set_aes_gcm_256_8_auth` — an 8-byte tag, not RFC 7714's 16.
const SRTP_AEAD_AES_GCM_8_TAG_LEN: usize = 8;

/// RFC 3711 / libsrtp SRTP labels. Hook captures of 0x03/0x05 were SRTCP (same
/// master key, separate session keys). Mjolnir video is RTP, so use 0x00/0x02.
const GFN_SRTP_KEY_LABEL: u8 = 0x00;
const GFN_SRTP_SALT_LABEL: u8 = 0x02;
/// RFC 3711 SRTCP KDF labels (same master key, separate session keys).
const GFN_SRTCP_KEY_LABEL: u8 = 0x03;
const GFN_SRTCP_SALT_LABEL: u8 = 0x05;
const SRTCP_ENCRYPTED_FLAG: u32 = 0x8000_0000;
const RTCP_SENDER_SSRC: u32 = 0x4f4e_4f57; // "ONOW"
const SRTCP_RR_INTERVAL: Duration = Duration::from_secs(1);
const RTCP_RECOVERY_INTERVAL: Duration = Duration::from_millis(4);
const NACK_RETRY_INTERVAL: Duration = Duration::from_millis(4);
// Gaps in separate FEC blocks need a report each; one per 4 ms tick would stagger them.
const MAX_NACK_REPORTS_PER_TICK: usize = 8;
const DEFAULT_NACK_RTT: Duration = Duration::from_millis(30);
const NACK_TRACKING_TIMEOUT: Duration = Duration::from_millis(52);
const MAX_NACK_ATTEMPTS: u8 = 3;
const RFI_BACKSTOP_TIMEOUT: Duration = Duration::from_millis(250);
const IDR_RETRY_INTERVAL: Duration = Duration::from_millis(100);
const MAX_PENDING_NACK_PACKETS: usize = 2048;
const MAX_PENDING_FRAME_ACKS: usize = 512;
pub const MAX_CONTROL_REPORT_BYTES: usize = 1_071;
pub const MIN_CONTROL_REPORT_BYTES: usize = 4 + FRAME_ACK_PAYLOAD_LEN;
const FRAME_ACK_RECORD_LEN: usize = 4 + FRAME_ACK_PAYLOAD_LEN;
const STREAM_PING_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_PENDING_STREAM_PINGS: usize = 64;

#[derive(Default)]
struct StreamPingTracker {
    pending: VecDeque<([u8; 12], Instant)>,
}

#[derive(Default)]
pub(crate) struct IceResponseTracker {
    requests: VecDeque<([u8; 12], bool)>,
}

impl IceResponseTracker {
    pub(crate) fn sent(&mut self, packet: &[u8]) {
        if !looks_like_stun(packet) || packet[..2] != STUN_BINDING_REQUEST.to_be_bytes() {
            return;
        }
        let transaction_id = packet[8..20].try_into().expect("STUN header checked");
        if self.requests.iter().any(|(id, _)| *id == transaction_id) {
            return;
        }
        if self.requests.len() == MAX_PENDING_STREAM_PINGS {
            self.requests.pop_front();
        }
        self.requests.push_back((transaction_id, false));
    }

    pub(crate) fn accept(&mut self, packet: &[u8], remote_password: &str) -> bool {
        if !looks_like_stun(packet)
            || packet[..2] != STUN_BINDING_SUCCESS_RESPONSE.to_be_bytes()
            || STUN_HEADER_LEN + usize::from(u16::from_be_bytes([packet[2], packet[3]]))
                != packet.len()
        {
            return true;
        }
        let Some((_, completed)) = self
            .requests
            .iter_mut()
            .find(|(id, _)| id.as_slice() == &packet[8..20])
        else {
            return true;
        };
        if !valid_stun_message_integrity(packet, remote_password.as_bytes())
            || (find_stun_attribute(packet, STUN_ATTR_FINGERPRINT).is_some()
                && !valid_stun_fingerprint(packet))
        {
            return true;
        }
        !std::mem::replace(completed, true)
    }
}

impl StreamPingTracker {
    fn sent(&mut self, transaction_id: [u8; 12], now: Instant) {
        self.pending
            .retain(|(_, sent)| now.saturating_duration_since(*sent) < STREAM_PING_TIMEOUT);
        if self.pending.len() == MAX_PENDING_STREAM_PINGS {
            self.pending.pop_front();
        }
        self.pending.push_back((transaction_id, now));
    }

    fn receive(
        &mut self,
        packet: &[u8],
        source: SocketAddr,
        credentials: &NvstStunCredentials,
        now: Instant,
    ) -> Option<Duration> {
        if packet.get(..2)? != STUN_BINDING_SUCCESS_RESPONSE.to_be_bytes() {
            return None;
        }
        let transaction_id = packet.get(8..20)?;
        let index = self
            .pending
            .iter()
            .position(|(id, _)| id == transaction_id)?;
        if !matches!(
            handle_stun_datagram(packet, source, credentials),
            StunDatagram::Handled(None)
        ) {
            return None;
        }
        let (_, sent) = self.pending.remove(index)?;
        let elapsed = now.checked_duration_since(sent)?;
        (elapsed < STREAM_PING_TIMEOUT).then_some(elapsed)
    }
}

fn verbose_diagnostics_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("OPENNOW_NVST_TRACE")
            .ok()
            .is_some_and(|value| matches!(value.trim(), "1" | "true" | "TRUE" | "yes" | "on"))
    })
}
const MAX_NACK_FCI_ENTRIES: usize = MAX_NACK_PACKET_COUNT.div_ceil(17);
// At 120 FPS several FEC blocks can arrive during a single retransmission round trip. Keep them
// ordered instead of throwing away the incomplete head block when its successor arrives.
const MAX_PENDING_FEC_BLOCKS: usize = 128;
const NV_VIDEO_PACKET_LEN: usize = 16;
// GameStream's Reed-Solomon shards cover packetSize plus room for the fixed RTP header and
// extension prefix. This is MAX_RTP_HEADER_SIZE in Moonlight's reference receive path.
const NVST_FEC_RTP_HEADER_ALLOWANCE: usize = 16;
const DEFAULT_NVST_VIDEO_PACKET_SIZE: usize = 1_280;
const MIN_NVST_VIDEO_PACKET_SIZE: usize = 256;
const MAX_NVST_VIDEO_PACKET_SIZE: usize = 65_519;
const UDP_HEADER_BYTES: usize = 8;
// Match the official client's bounded NACK/dejitter envelope: it keeps up to
// 1,024 RTP packets available for late or retransmitted packets and permits a
// 2,048-entry NACK queue. A 32-packet window is only a few milliseconds at
// 150 Mbps and turns recoverable reordering into visible keyframe hitches.
const DEFAULT_REORDER_WINDOW: usize = 1_024;
const MAX_REORDER_WINDOW: usize = 2_048;
// Cloud packet reordering plus RTCP-over-SCTP NACK round trips can exceed one or two frame times.
// Keep the wait exceptional and bounded, but long enough for a retransmission to beat an IDR
// reset. This adds latency only while a sequence gap is open; the normal path still drains at once.
const MJOLNIR_REORDER_DEQUEUE_TIMEOUT: Duration = Duration::from_millis(52);
/// Mjolnir answers a NACK 150-200 ms after the gap opens (measured over Starlink at a 27 ms
/// round trip). While a recovery frame can still be requested at the usual time, a gap is
/// held this long so the retransmission can fill it.
const RETRANSMISSION_WAIT: Duration = Duration::from_millis(220);
/// How long after its NACK a packet may still arrive as an unprotected retransmission.
const RETRANSMISSION_ACCEPT_WINDOW: Duration = Duration::from_millis(500);
const MAX_RETRANSMISSION_REQUESTS: usize = 4_096;
/// The core crate's media channel holds 8 frames (`ENCODED_MEDIA_QUEUE_CAPACITY`); a frame
/// that does not fit costs a keyframe.
const MAX_HELD_FRAMES: usize = 8;
// The replay filter must be at least as deep as the reorder/NACK window. The old 64-packet bitmap
// rejected valid retransmissions after roughly 10 ms on a high-bitrate stream, guaranteeing that
// every NACK eventually degraded into a keyframe reset.
const SRTP_REPLAY_WINDOW_PACKETS: usize = MAX_REORDER_WINDOW;
const SRTP_REPLAY_WINDOW_WORDS: usize = SRTP_REPLAY_WINDOW_PACKETS.div_ceil(u64::BITS as usize);
const NVST_UDP_RECEIVE_BUFFER_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_MAX_ACCESS_UNIT_BYTES: usize = 2 * 1024 * 1024;
const MAX_ACCESS_UNIT_BYTES: usize = 16 * 1024 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
const MIN_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_PING_BYTES: usize = 512;
const PING_INTERVAL_BEFORE_CONNECTION: Duration = Duration::from_millis(20);
const PING_INTERVAL_AFTER_CONNECTION: Duration = Duration::from_millis(100);
const UDP_RECEIVE_POLL_INTERVAL: Duration = Duration::from_millis(10);
// The WebRTC bundle owns the SCTP input channels. A 10 ms socket wait batches
// raw mouse reports and makes high-refresh streams feel closer to 100 Hz.
const CONTROL_RECEIVE_POLL_INTERVAL: Duration = Duration::from_millis(1);
const STUN_HEADER_LEN: usize = 20;
const STUN_MAGIC_COOKIE: u32 = 0x2112_a442;
const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_SUCCESS_RESPONSE: u16 = 0x0101;
const STUN_ATTR_USERNAME: u16 = 0x0006;
#[cfg(test)]
const STUN_ATTR_PRIORITY: u16 = 0x0024;
const STUN_ATTR_MESSAGE_INTEGRITY: u16 = 0x0008;
const STUN_ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;
const STUN_ATTR_FINGERPRINT: u16 = 0x8028;
const STUN_FINGERPRINT_XOR: u32 = 0x5354_554e;
const MAX_ICE_CREDENTIAL_BYTES: usize = 256;

/// The independently documented `NV_VIDEO_PACKET` flag values used by an earlier OpenNOW
/// implementation. This module does not borrow code or binaries from NVIDIA.
const FLAG_CONTAINS_PIC_DATA: u8 = 0x01;
const FLAG_EOF: u8 = 0x02;
const FLAG_SOF: u8 = 0x04;
const STREAM_PACKET_INDEX_MASK: u32 = 0x00ff_ffff;
/// Mjolnir video RTP packets carry the per-packet video metadata in a fixed
/// 16-byte RTP extension block with profile `0x4753` ("GS"), not in the payload.
const GS_VIDEO_EXTENSION_PROFILE: u16 = 0x4753;
const MAX_GS_FRAME_HEADER_BYTES: usize = 64;
const GS_SHORT_FRAME_HEADER_BYTES: usize = 8;
// GFN's current cloud NVST protocol uses a compact extended frame header. It
// is not the 44-byte extended header used by current consumer GameStream.
const GFN_EXTENDED_FRAME_HEADER_BYTES: usize = 20;
const GFN_RED_PAYLOAD_TYPE: u8 = 63;
const GFN_OPUS_PAYLOAD_TYPE: u8 = 111;
const MAX_REDUNDANT_AUDIO_BLOCKS: usize = 8;
const MAX_OPUS_PACKET_BYTES: usize = 1_275;

fn diagnostic_hex(bytes: &[u8], limit: usize) -> String {
    let mut value = bytes
        .iter()
        .take(limit)
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if bytes.len() > limit {
        value.push_str("...");
    }
    value
}

type Aes256Ctr = Ctr128BE<Aes256>;
type Aes128Ctr = Ctr128BE<Aes128>;
type HmacSha1 = Hmac<Sha1>;

/// The SRTP profile must come from negotiated metadata. The legacy `nvstVideo` handoff has no
/// profile field; Bifrost's Mjolnir video path hardcodes `aes_gcm_256_8_auth`, so the legacy
/// default selects the 8-byte-tag GCM variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvstSrtpProfile {
    AeadAes128Gcm,
    AeadAes256Gcm,
    AeadAes128Gcm8,
    AeadAes256Gcm8,
    AesCm128HmacSha1_32,
    AesCm128HmacSha1_80,
    AesCm256HmacSha1_32,
    AesCm256HmacSha1_80,
}

impl NvstSrtpProfile {
    fn parse(value: &str) -> Result<Self, NvstConfigError> {
        match value.trim().to_ascii_uppercase().as_str() {
            "AEAD_AES_128_GCM" | "SRTP_AEAD_AES_128_GCM" => Ok(Self::AeadAes128Gcm),
            "AEAD_AES_256_GCM" | "SRTP_AEAD_AES_256_GCM" => Ok(Self::AeadAes256Gcm),
            "AEAD_AES_128_GCM_8" | "SRTP_AEAD_AES_128_GCM_8" => Ok(Self::AeadAes128Gcm8),
            "AEAD_AES_256_GCM_8" | "SRTP_AEAD_AES_256_GCM_8" => Ok(Self::AeadAes256Gcm8),
            "AES_CM_128_HMAC_SHA1_32" | "SRTP_AES_CM_128_HMAC_SHA1_32" => {
                Ok(Self::AesCm128HmacSha1_32)
            }
            "AES_CM_128_HMAC_SHA1_80" | "SRTP_AES_CM_128_HMAC_SHA1_80" => {
                Ok(Self::AesCm128HmacSha1_80)
            }
            "AES_CM_256_HMAC_SHA1_32" | "SRTP_AES_CM_256_HMAC_SHA1_32" => {
                Ok(Self::AesCm256HmacSha1_32)
            }
            "AES_CM_256_HMAC_SHA1_80" | "SRTP_AES_CM_256_HMAC_SHA1_80" => {
                Ok(Self::AesCm256HmacSha1_80)
            }
            other => Err(NvstConfigError::UnsupportedSrtpProfile(other.to_owned())),
        }
    }
}

/// Video codecs accepted by the native NVST receive path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvstVideoCodec {
    H264,
    H265,
    Av1,
}

impl NvstVideoCodec {
    fn parse(value: &str) -> Result<Self, NvstConfigError> {
        match value.trim().to_ascii_uppercase().as_str() {
            "H264" | "AVC" => Ok(Self::H264),
            "H265" | "HEVC" => Ok(Self::H265),
            "AV1" => Ok(Self::Av1),
            other => Err(NvstConfigError::UnsupportedCodec(other.to_owned())),
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::H264 => "H264",
            Self::H265 => "H265",
            Self::Av1 => "AV1",
        }
    }
}

#[derive(Debug, Error)]
pub enum NvstConfigError {
    #[error("nvstVideo must be an object")]
    HandoffNotObject,
    #[error("nvstVideo is missing {0}")]
    MissingField(&'static str),
    #[error("nvstVideo.{field} must be a {expected}")]
    InvalidFieldType {
        field: &'static str,
        expected: &'static str,
    },
    #[error("nvstVideo.{field} is out of range")]
    OutOfRange { field: &'static str },
    #[error("nvstVideo.videoPeerIp is not a routable unicast IP address: {0}")]
    InvalidPeerIp(String),
    #[error("nvstVideo.srtpAesKeyHex is invalid for the selected SRTP profile")]
    InvalidAesKey,
    #[error("nvstVideo.srtpSaltHex is invalid for the selected SRTP profile")]
    InvalidSrtpSalt,
    #[error("nvstVideo.srtpProfile {0} is not implemented")]
    UnsupportedSrtpProfile(String),
    #[error("NVST video codec {0} is not implemented; supported codecs are H264, H265, and AV1")]
    UnsupportedCodec(String),
    #[error("nvstVideo.audioTrack must contain standard negotiated Opus RTP metadata")]
    InvalidAudioTrack,
    #[error("nvstTransport cannot be used without the required nvstVideo handoff")]
    MissingNvstVideoHandoff,
}

/// Explicitly records transport features that cannot be sent correctly from current wire data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvstUnsupportedFeature {
    FecRepair,
}

impl fmt::Display for NvstUnsupportedFeature {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::FecRepair => "FEC repair",
        };
        formatter.write_str(name)
    }
}

/// Feedback plane shared between the Mjolnir video receiver (which learns the
/// stream SSRC/sequence and detects unrecoverable loss) and the ICE/DTLS bundle
/// (which owns the `rtcp1` SCTP data channel used for RTCP feedback).
///
/// The official client sends RTCP Receiver Reports / PLI over an SCTP data
/// channel on the bundle ("RTCP over SCTP is a must for One SDK video to
/// function"). Without it the server stops video after a short provisional
/// window. This state lets the bundle build accurate reports for the stream the
/// Mjolnir receiver is actually seeing.
#[derive(Debug, Default)]
struct ReceptionTiming {
    first_arrival: Option<Instant>,
    first_rtp_timestamp: u32,
    last_rtp_timestamp: u32,
    latest_rtp_timestamp: Option<u32>,
    qos_packet_snapshot: Option<QosPacketSnapshot>,
    last_transit: i64,
    jitter: f64,
    bandwidth: BandwidthEstimator,
}

#[derive(Debug, Clone, Copy)]
struct RtcpReportBlock {
    media_ssrc: u32,
    fraction_lost: u8,
    cumulative_lost: i32,
    highest_sequence: u32,
    jitter: u32,
}

#[derive(Debug, Clone, Copy)]
struct CompletedFrameFeedback {
    frame_number: u32,
    bytes: u32,
    accepted_at: Instant,
    assembled_at: Option<Instant>,
    packet_timing: Option<FramePacketTiming>,
}

#[derive(Debug, Clone, Copy)]
struct FramePacketTiming {
    frame_number: u32,
    first_at: Instant,
    assembled: bool,
}

impl CompletedFrameFeedback {
    fn command(&self, origin: Instant) -> super::nvst_control::NvstControlCommand {
        let first_packet_time_ms = self.packet_timing.map(|timing| {
            timing
                .first_at
                .saturating_duration_since(origin)
                .as_secs_f64()
                * 1_000.0
        });
        frame_ack(self.frame_number, first_packet_time_ms, self.bytes)
    }
}

struct ControlReportBatch {
    max_bytes: usize,
    bytes: Vec<u8>,
    queued_at: Option<Instant>,
    frames: Vec<CompletedFrameFeedback>,
    qos: Option<QosReport>,
    last_qos_report: QosReport,
    last_qos_send: Instant,
    frame_acks_sent: u64,
    qos_reports_sent: u64,
    last_ack_frame: Option<u32>,
}

impl ControlReportBatch {
    fn new(now: Instant, max_bytes: usize) -> Self {
        Self {
            max_bytes,
            bytes: Vec::with_capacity(max_bytes),
            queued_at: None,
            frames: Vec::with_capacity(max_bytes / FRAME_ACK_RECORD_LEN),
            qos: None,
            last_qos_report: QosReport::default(),
            last_qos_send: now - QOS_REPORT_INTERVAL,
            frame_acks_sent: 0,
            qos_reports_sent: 0,
            last_ack_frame: None,
        }
    }

    fn fits(&self, record_len: usize) -> bool {
        self.bytes.len().saturating_add(record_len) <= self.max_bytes
    }

    fn append(&mut self, record: &[u8], now: Instant) {
        assert!(self.fits(record.len()));
        self.queued_at.get_or_insert(now);
        self.bytes.extend_from_slice(record);
    }

    fn append_ack(&mut self, frame: CompletedFrameFeedback, record: &[u8], now: Instant) {
        self.append(record, now);
        self.frames.push(frame);
    }

    fn append_qos(&mut self, report: QosReport, record: &[u8], now: Instant) {
        self.append(record, now);
        self.qos = Some(report);
    }

    fn flush_due(&self, now: Instant) -> bool {
        self.qos.is_some()
            || self.queued_at.is_some_and(|queued_at| {
                now.saturating_duration_since(queued_at) >= QOS_REPORT_INTERVAL
            })
    }

    fn flush(
        &mut self,
        now: Instant,
        feedback: &NvstFeedbackState,
        send: impl FnOnce(&[u8]) -> bool,
    ) -> bool {
        if self.bytes.is_empty() {
            return true;
        }
        if !send(&self.bytes) {
            return false;
        }
        for frame in self.frames.drain(..) {
            feedback
                .frame_stage_timings
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .record_ack_queued(frame.assembled_at, frame.accepted_at, now);
            self.frame_acks_sent = self.frame_acks_sent.saturating_add(1);
            self.last_ack_frame = Some(frame.frame_number);
        }
        if let Some(report) = self.qos.take() {
            self.last_qos_report = report;
            self.last_qos_send = now;
            self.qos_reports_sent = self.qos_reports_sent.saturating_add(1);
        }
        self.bytes.clear();
        self.queued_at = None;
        true
    }
}

#[derive(Debug, Clone, Copy)]
struct PendingNack {
    requested_at: Instant,
    last_sent_at: Option<Instant>,
    attempts: u8,
}

#[derive(Debug, Default, Clone, Copy)]
enum VideoStartup {
    #[default]
    Immediate,
    WaitingForPlay,
    PlayComplete(Instant),
}

const RECENT_NETWORK_MAX_SAMPLE_GAP: Duration = Duration::from_secs(3);
const RECENT_NETWORK_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NetworkCounters {
    ssrc: u32,
    base: u32,
    highest: u32,
    received: u32,
}

#[derive(Debug, Default)]
struct RecentNetworkMetrics {
    previous: Option<(Instant, NetworkCounters)>,
}

#[derive(Debug, Clone, Copy)]
enum StreamSocket {
    Bundle,
    Video,
}

impl RecentNetworkMetrics {
    fn sample(&mut self, now: Instant, counters: NetworkCounters) -> Option<f64> {
        if counters.ssrc == 0 || counters.base == u32::MAX || counters.highest < counters.base {
            self.previous = None;
            return None;
        }
        if let Some((sampled_at, previous)) = self.previous {
            if now < sampled_at {
                return None;
            }
            if counters.ssrc != previous.ssrc
                || counters.base != previous.base
                || counters.highest < previous.highest
                || counters.received < previous.received
            {
                self.previous = Some((now, counters));
                return None;
            } else if counters.received == previous.received {
                return None;
            } else if now.duration_since(sampled_at) > RECENT_NETWORK_MAX_SAMPLE_GAP {
                self.previous = Some((now, counters));
                return None;
            } else if now.duration_since(sampled_at) < RECENT_NETWORK_SAMPLE_INTERVAL {
                return None;
            }
            let expected = counters.highest - previous.highest;
            let received = counters.received - previous.received;
            self.previous = Some((now, counters));
            return (expected > 0).then(|| {
                f64::from(expected.saturating_sub(received)) * 100.0 / f64::from(expected)
            });
        }
        self.previous = Some((now, counters));
        None
    }
}

#[derive(Debug)]
pub struct NvstFeedbackState {
    pub(crate) idle_warning_active: AtomicBool,
    frame_pacing_enabled: AtomicBool,
    presentation: Mutex<Arc<crate::presentation_timing::PresentationTimingState>>,
    pub haptics: crate::NvstHaptics,
    /// Bound video stream SSRC (0 until the first packet is authenticated).
    video_ssrc: AtomicU32,
    /// Highest extended sequence number received on the video stream.
    highest_sequence: AtomicU32,
    base_sequence: AtomicU32,
    received_packets: AtomicU32,
    report_prior: Mutex<(u32, u32)>,
    recent_network_metrics: Mutex<RecentNetworkMetrics>,
    bundle_receive_bytes: AtomicU64,
    authenticated_transport_ready: AtomicBool,
    video_receive_bytes: AtomicU64,
    reception_timing: Mutex<ReceptionTiming>,
    ice_ping: Mutex<Option<(Instant, Duration)>>,
    video_ping: Mutex<Option<(Instant, Duration)>>,
    bundle_ping: Mutex<Option<(Instant, Duration)>>,
    /// Remains set through send attempts until assembly receives a fresh keyframe.
    keyframe_needed: AtomicBool,
    pub(crate) frame_invalidation: FrameInvalidationFeedback,
    pending_nacks: Mutex<BTreeMap<u64, PendingNack>>,
    nack_overflows: AtomicU64,
    /// Packets named in NACKs and when they were first requested. See
    /// `take_retransmission_request`.
    retransmission_requests: Mutex<BTreeMap<u64, Instant>>,
    last_sender_frame: AtomicU32,
    completed_frame_bytes: AtomicU64,
    pending_frame_acks: Mutex<VecDeque<CompletedFrameFeedback>>,
    frame_packet_timings: Mutex<VecDeque<FramePacketTiming>>,
    frame_stage_timings: Mutex<FrameStageTimingsAccumulator>,
    video_startup: Mutex<VideoStartup>,
}

impl Default for NvstFeedbackState {
    fn default() -> Self {
        Self {
            idle_warning_active: AtomicBool::new(false),
            frame_pacing_enabled: AtomicBool::new(true),
            presentation: Mutex::new(Arc::new(
                crate::presentation_timing::PresentationTimingState::default(),
            )),
            haptics: crate::NvstHaptics::default(),
            video_ssrc: AtomicU32::new(0),
            highest_sequence: AtomicU32::new(0),
            base_sequence: AtomicU32::new(u32::MAX),
            received_packets: AtomicU32::new(0),
            report_prior: Mutex::new((0, 0)),
            recent_network_metrics: Mutex::new(RecentNetworkMetrics::default()),
            bundle_receive_bytes: AtomicU64::new(0),
            authenticated_transport_ready: AtomicBool::new(false),
            video_receive_bytes: AtomicU64::new(0),
            reception_timing: Mutex::new(ReceptionTiming::default()),
            ice_ping: Mutex::new(None),
            video_ping: Mutex::new(None),
            bundle_ping: Mutex::new(None),
            keyframe_needed: AtomicBool::new(false),
            frame_invalidation: FrameInvalidationFeedback::default(),
            pending_nacks: Mutex::new(BTreeMap::new()),
            nack_overflows: AtomicU64::new(0),
            retransmission_requests: Mutex::new(BTreeMap::new()),
            last_sender_frame: AtomicU32::new(0),
            completed_frame_bytes: AtomicU64::new(0),
            pending_frame_acks: Mutex::new(VecDeque::new()),
            frame_packet_timings: Mutex::new(VecDeque::new()),
            frame_stage_timings: Mutex::new(FrameStageTimingsAccumulator::default()),
            video_startup: Mutex::new(VideoStartup::Immediate),
        }
    }
}

impl NvstFeedbackState {
    pub fn bind_presentation(
        &self,
        presentation: Arc<crate::presentation_timing::PresentationTimingState>,
    ) {
        *self.presentation.lock().unwrap_or_else(|e| e.into_inner()) = presentation;
    }

    pub fn presentation(&self) -> Arc<crate::presentation_timing::PresentationTimingState> {
        Arc::clone(&self.presentation.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn pacing_feedback_mode(&self) -> u32 {
        u32::from(self.frame_pacing_enabled.load(Ordering::Acquire))
    }

    pub fn activate_presentation(
        &self,
        generation: u64,
        fps: u32,
        cloud_gsync: bool,
        windows_pts: bool,
    ) {
        let presentation = self.presentation.lock().unwrap_or_else(|e| e.into_inner());
        presentation.activate(
            generation,
            fps,
            cloud_gsync,
            self.pacing_feedback_mode(),
            windows_pts,
        );
    }

    fn receive_server_control(
        &self,
        bytes: &[u8],
        diagnostics: &mut ServerControlDiagnostics,
        events: &Sender<NvstReceiveEvent>,
    ) -> bool {
        for message in server_control_messages(bytes) {
            match message {
                Ok(ServerControlMessage::Timer(timer)) => {
                    self.idle_warning_active
                        .store(timer.active, Ordering::Release);
                    let _ = events.send(NvstReceiveEvent::SessionTimer(timer));
                }
                Ok(ServerControlMessage::Termination { wire_code, extra }) => {
                    self.idle_warning_active.store(false, Ordering::Release);
                    let _ = events.send(NvstReceiveEvent::ServerTermination(
                        NvstServerTermination::from_wire(wire_code, extra),
                    ));
                    return true;
                }
                Ok(ServerControlMessage::FramePacingMode { stream_index, mode }) => {
                    if stream_index == 0 {
                        self.frame_pacing_enabled
                            .store(mode == FramePacingFeedbackMode::Interval, Ordering::Release);
                        self.presentation().set_feedback_mode(u32::from(
                            mode == FramePacingFeedbackMode::Interval,
                        ));
                    } else {
                        diagnostics.invalid_stream = diagnostics.invalid_stream.saturating_add(1);
                    }
                }
                Ok(ServerControlMessage::Unhandled) => {}
                Ok(ServerControlMessage::Unknown(code)) => {
                    diagnostics.unknown = diagnostics.unknown.saturating_add(1);
                    diagnostics.last_unknown = Some(code);
                }
                Err(_) => diagnostics.malformed = diagnostics.malformed.saturating_add(1),
            }
        }
        false
    }

    pub fn authenticated_transport_ready(&self) -> bool {
        self.authenticated_transport_ready.load(Ordering::Acquire)
            || self.socket_receive_bytes() > 0
    }

    fn wait_for_play(&self) {
        *self
            .video_startup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = VideoStartup::WaitingForPlay;
    }

    fn complete_play(&self, now: Instant) {
        let mut startup = self
            .video_startup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if matches!(*startup, VideoStartup::WaitingForPlay) {
            *startup = VideoStartup::PlayComplete(now);
        }
    }

    fn video_timeout_origin(&self, default: Instant) -> Option<Instant> {
        match *self
            .video_startup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            VideoStartup::Immediate => Some(default),
            VideoStartup::WaitingForPlay => None,
            VideoStartup::PlayComplete(at) => Some(at.max(default)),
        }
    }

    fn record_socket_receive(
        &self,
        socket: StreamSocket,
        peer_matches: bool,
        authenticated: bool,
        length: usize,
    ) {
        if !peer_matches || !authenticated {
            return;
        }
        let counter = match socket {
            StreamSocket::Bundle => &self.bundle_receive_bytes,
            StreamSocket::Video => &self.video_receive_bytes,
        };
        let mut bytes = counter.load(Ordering::Relaxed);
        loop {
            let next = bytes.saturating_add(length as u64);
            match counter.compare_exchange_weak(bytes, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break,
                Err(current) => bytes = current,
            }
        }
    }

    pub fn socket_receive_bytes(&self) -> u64 {
        self.bundle_receive_bytes
            .load(Ordering::Relaxed)
            .saturating_add(self.video_receive_bytes.load(Ordering::Relaxed))
    }

    fn update_ice_ping(
        &self,
        pair: Option<&CandidatePairStats>,
        previous_responses: &mut u64,
        now: Instant,
    ) {
        let mut sample = self
            .ice_ping
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(pair) = pair else {
            *previous_responses = 0;
            *sample = None;
            return;
        };
        if pair.responses_received != *previous_responses {
            *previous_responses = pair.responses_received;
            *sample = pair.current_round_trip_time.map(|elapsed| (now, elapsed));
        }
    }

    fn publish_ping(&self, video: bool, now: Instant, elapsed: Duration) {
        let sample = if video {
            &self.video_ping
        } else {
            &self.bundle_ping
        };
        *sample
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((now, elapsed));
    }

    pub fn ping_ms(&self, now: Instant) -> Option<f64> {
        self.ping(now).map(|elapsed| elapsed.as_secs_f64() * 1000.0)
    }

    fn ping(&self, now: Instant) -> Option<Duration> {
        [&self.ice_ping, &self.video_ping, &self.bundle_ping]
            .into_iter()
            .find_map(|sample| {
                sample
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .filter(|(received, _)| {
                        now.saturating_duration_since(*received) < STREAM_PING_TIMEOUT
                    })
                    .map(|(_, elapsed)| elapsed)
            })
    }

    #[cfg(test)]
    fn publish_stream(&self, ssrc: u32, highest_sequence: u32, rtp_timestamp: u32, now: Instant) {
        self.publish_stream_packet(ssrc, highest_sequence, rtp_timestamp, now, None);
    }

    fn publish_stream_packet(
        &self,
        ssrc: u32,
        highest_sequence: u32,
        rtp_timestamp: u32,
        now: Instant,
        video: Option<(u32, u32, usize, bool, bool, bool)>,
    ) {
        self.video_ssrc.store(ssrc, Ordering::Release);
        let _ = self.base_sequence.compare_exchange(
            u32::MAX,
            highest_sequence,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        self.highest_sequence
            .fetch_max(highest_sequence, Ordering::AcqRel);
        self.received_packets.fetch_add(1, Ordering::AcqRel);

        let mut timing = self
            .reception_timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if timing
            .qos_packet_snapshot
            .is_some_and(|previous| previous.ssrc != ssrc)
        {
            timing.bandwidth = BandwidthEstimator::default();
            timing.first_arrival = None;
            timing.latest_rtp_timestamp = None;
            timing.jitter = 0.0;
            timing.last_transit = 0;
        }
        if let Some((frame_number, sequence, bytes, started, ended, parity)) = video {
            if parity {
                timing.bandwidth.observe_parity(frame_number, sequence);
            } else {
                timing.bandwidth.observe(PacketBandwidthSample {
                    frame_number,
                    sequence,
                    timestamp: rtp_timestamp,
                    bytes,
                    started,
                    ended,
                    received_at: now,
                });
            }
        }
        timing.qos_packet_snapshot = Some(match timing.qos_packet_snapshot {
            Some(previous) if previous.ssrc == ssrc && previous.received < u32::MAX => {
                QosPacketSnapshot {
                    highest: previous.highest.max(highest_sequence),
                    received: previous.received + 1,
                    ..previous
                }
            }
            _ => QosPacketSnapshot {
                ssrc,
                base: highest_sequence,
                highest: highest_sequence,
                received: 1,
            },
        });
        if timing
            .latest_rtp_timestamp
            .is_none_or(|latest| rtp_timestamp.wrapping_sub(latest) as i32 > 0)
        {
            timing.latest_rtp_timestamp = Some(rtp_timestamp);
        }
        let Some(first_arrival) = timing.first_arrival else {
            timing.first_arrival = Some(now);
            timing.first_rtp_timestamp = rtp_timestamp;
            timing.last_rtp_timestamp = rtp_timestamp;
            return;
        };
        if timing.last_rtp_timestamp == rtp_timestamp {
            return;
        }
        let arrival_ticks = now
            .saturating_duration_since(first_arrival)
            .as_secs_f64()
            .mul_add(90_000.0, 0.0) as i64;
        let rtp_ticks = i64::from(rtp_timestamp.wrapping_sub(timing.first_rtp_timestamp));
        let transit = arrival_ticks - rtp_ticks;
        let delta = transit.abs_diff(timing.last_transit) as f64;
        timing.last_rtp_timestamp = rtp_timestamp;
        timing.last_transit = transit;
        timing.jitter += (delta - timing.jitter) / 16.0;
    }

    pub fn request_keyframe(&self) {
        self.keyframe_needed.store(true, Ordering::Release);
    }

    fn request_nack(&self, first_missing_index: u64, last_missing_index: u64, now: Instant) {
        if first_missing_index > last_missing_index {
            return;
        }
        let mut pending = self
            .pending_nacks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.retain(|_, packet| {
            now.saturating_duration_since(packet.requested_at) < NACK_TRACKING_TIMEOUT
        });
        for index in first_missing_index..=last_missing_index {
            if pending.contains_key(&index) {
                continue;
            }
            if pending.len() == MAX_PENDING_NACK_PACKETS {
                self.nack_overflows.fetch_add(1, Ordering::Relaxed);
                self.request_keyframe();
                break;
            }
            pending.insert(
                index,
                PendingNack {
                    requested_at: now,
                    last_sent_at: None,
                    attempts: 0,
                },
            );
        }
    }

    /// Whether `index` was asked for in a NACK within `RETRANSMISSION_ACCEPT_WINDOW`; consumes
    /// the request. The Mjolnir server sends most NACK answers without SRTP protection
    /// (payload type 106, no authentication tag), so a packet that fails authentication is
    /// accepted only as the answer to a request, once.
    fn take_retransmission_request(&self, index: u64, now: Instant) -> bool {
        let mut requests = self
            .retransmission_requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        requests.retain(|_, at| now.saturating_duration_since(*at) < RETRANSMISSION_ACCEPT_WINDOW);
        requests.remove(&index).is_some()
    }

    fn resolve_nack(&self, received_index: u64) -> bool {
        let mut pending = self
            .pending_nacks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending
            .remove(&received_index)
            .is_some_and(|packet| packet.last_sent_at.is_some())
    }

    fn publish_completed_frame(&self, frame: &EncodedVideoAccessUnit) {
        self.last_sender_frame
            .store(frame.frame_index, Ordering::Release);
        self.completed_frame_bytes.fetch_add(
            u64::try_from(frame.bytes.len()).unwrap_or(u64::MAX),
            Ordering::AcqRel,
        );
        if frame.keyframe && self.keyframe_needed.swap(false, Ordering::AcqRel) {
            opennow_streamer_protocol::log::log_async(
                "INFO",
                "nvst-keyframe",
                &format!(
                    "assembled frame={} bytes={} recovery_pending=false",
                    frame.frame_index,
                    frame.bytes.len()
                ),
            );
        }
    }

    pub fn publish_assembled_frame(&self, frame_number: u32, assembled_at: Instant) {
        self.frame_stage_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .record_assembly(frame_number, assembled_at);
    }

    fn record_frame_packet(&self, frame_number: u32, received_at: Instant) {
        let mut timings = self
            .frame_packet_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(timing) = timings
            .iter_mut()
            .rev()
            .find(|entry| entry.frame_number == frame_number)
        {
            if !timing.assembled {
                timing.first_at = timing.first_at.min(received_at);
            }
            return;
        }
        if timings.len() == MAX_PENDING_FRAME_ACKS {
            timings.pop_front();
        }
        timings.push_back(FramePacketTiming {
            frame_number,
            first_at: received_at,
            assembled: false,
        });
    }

    fn complete_frame_packets(&self, frame_number: u32) {
        let mut timings = self
            .frame_packet_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(timing) = timings
            .iter_mut()
            .rev()
            .find(|entry| entry.frame_number == frame_number)
        {
            timing.assembled = true;
        }
    }

    pub fn retire_undelivered_frame(&self, frame_number: u32) {
        self.frame_packet_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|entry| entry.frame_number != frame_number);
        self.frame_stage_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retire_undelivered(frame_number);
    }

    pub fn publish_accepted_frame(&self, frame_number: u32, bytes: u32, accepted_at: Instant) {
        let packet_timing = {
            let mut timings = self
                .frame_packet_timings
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            timings
                .iter()
                .position(|entry| entry.frame_number == frame_number && entry.assembled)
                .and_then(|position| timings.remove(position))
        };
        let assembled_at = self
            .frame_stage_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .record_admission(frame_number, accepted_at);
        let mut pending = self
            .pending_frame_acks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending.len() == MAX_PENDING_FRAME_ACKS {
            pending.pop_front();
        }
        pending.push_back(CompletedFrameFeedback {
            frame_number,
            bytes,
            accepted_at,
            assembled_at,
            packet_timing,
        });
    }

    pub fn last_assembled_frame_at(&self) -> Option<Instant> {
        self.frame_stage_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last_assembled_at()
    }

    pub fn frame_stage_timings(&self) -> crate::FrameStageTimings {
        self.frame_stage_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .snapshot()
    }

    pub fn reset_frame_stage_epoch(&self) {
        self.frame_stage_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .reset_epoch(Instant::now());
        self.reception_timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .bandwidth = BandwidthEstimator::default();
    }

    fn take_completed_frame(&self) -> Option<CompletedFrameFeedback> {
        self.pending_frame_acks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
    }

    fn completed_frame_snapshot(&self) -> (u32, u32) {
        (
            self.last_sender_frame.load(Ordering::Acquire),
            self.completed_frame_bytes.load(Ordering::Acquire) as u32,
        )
    }

    #[cfg(test)]
    fn qos_report(&self, previous: &QosReport, elapsed: Duration) -> QosReport {
        self.qos_report_at(previous, elapsed, Instant::now())
    }

    fn qos_report_at(&self, previous: &QosReport, elapsed: Duration, now: Instant) -> QosReport {
        let (sender_frame_number, bytes_received) = self.completed_frame_snapshot();
        let timing = self
            .reception_timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let packet_snapshot = timing.qos_packet_snapshot;
        let bandwidth = timing.bandwidth.report(now);
        drop(timing);
        let loss_per_ten_thousand = previous
            .packet_snapshot
            .zip(packet_snapshot)
            .filter(|(prior, current)| {
                prior.ssrc == current.ssrc
                    && prior.base == current.base
                    && current.highest >= prior.highest
                    && current.received >= prior.received
            })
            .map_or(0, |(prior, current)| {
                let expected = current.highest - prior.highest;
                let received = current.received - prior.received;
                if expected == 0 {
                    return 0;
                }
                ((u64::from(expected.saturating_sub(received)) * 10_000) / u64::from(expected))
                    as u16
            });
        QosReport {
            sequence: previous.sequence.wrapping_add(1),
            sender_frame_number,
            bytes_received,
            loss_per_ten_thousand,
            client_time_90khz: elapsed.as_millis().wrapping_mul(90) as u32,
            packet_snapshot,
            bandwidth,
        }
    }

    /// SSRC + highest sequence for the next Receiver Report, if a stream is bound.
    fn stream_snapshot(&self) -> Option<(u32, u32)> {
        let ssrc = self.video_ssrc.load(Ordering::Acquire);
        (ssrc != 0).then(|| (ssrc, self.highest_sequence.load(Ordering::Acquire)))
    }

    /// Measured RTP interarrival jitter (90 kHz video clock) and cumulative
    /// packet loss percentage. Reading UI telemetry must not reset RTCP's
    /// interval counters or substitute discovery ping for streaming RTT.
    pub fn network_metrics(&self) -> Option<(f64, f64)> {
        let report = self.report_snapshot(false)?;
        let base = self.base_sequence.load(Ordering::Acquire);
        let expected = report
            .highest_sequence
            .saturating_sub(base)
            .saturating_add(1);
        let loss = f64::from(report.cumulative_lost.max(0)) * 100.0 / f64::from(expected.max(1));
        Some((f64::from(report.jitter) / 90.0, loss.clamp(0.0, 100.0)))
    }

    pub fn recent_network_metrics(&self, now: Instant) -> Option<(f64, f64)> {
        let mut recent = self
            .recent_network_metrics
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let read_counters = || NetworkCounters {
            ssrc: self.video_ssrc.load(Ordering::Acquire),
            base: self.base_sequence.load(Ordering::Acquire),
            highest: self.highest_sequence.load(Ordering::Acquire),
            received: self.received_packets.load(Ordering::Acquire),
        };
        let counters = read_counters();
        if counters != read_counters() {
            return None;
        }
        let loss = recent.sample(now, counters)?;
        let jitter = self
            .reception_timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .jitter
            .clamp(0.0, f64::from(u32::MAX)) as u32;
        Some((f64::from(jitter) / 90.0, loss))
    }

    fn report_snapshot(&self, update_interval: bool) -> Option<RtcpReportBlock> {
        let media_ssrc = self.video_ssrc.load(Ordering::Acquire);
        let base = self.base_sequence.load(Ordering::Acquire);
        if media_ssrc == 0 || base == u32::MAX {
            return None;
        }
        let highest_sequence = self.highest_sequence.load(Ordering::Acquire);
        let received = self.received_packets.load(Ordering::Acquire);
        let expected = highest_sequence.wrapping_sub(base).wrapping_add(1);
        let cumulative_lost = i64::from(expected) - i64::from(received);
        let cumulative_lost = cumulative_lost.clamp(-0x80_0000, 0x7f_ffff) as i32;
        let fraction_lost = if update_interval {
            let mut prior = self
                .report_prior
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let expected_interval = expected.wrapping_sub(prior.0);
            let received_interval = received.wrapping_sub(prior.1);
            *prior = (expected, received);
            let lost_interval = expected_interval.saturating_sub(received_interval);
            if expected_interval == 0 {
                0
            } else {
                ((u64::from(lost_interval) << 8) / u64::from(expected_interval)).min(255) as u8
            }
        } else {
            0
        };
        let jitter = self
            .reception_timing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .jitter
            .clamp(0.0, f64::from(u32::MAX)) as u32;
        Some(RtcpReportBlock {
            media_ssrc,
            fraction_lost,
            cumulative_lost,
            highest_sequence,
            jitter,
        })
    }

    fn keyframe_request_pending(&self) -> bool {
        self.keyframe_needed.load(Ordering::Acquire)
    }

    /// Control IDR does not need a video SSRC; RTCP PLI does. Sending either
    /// request is not evidence that a keyframe was received, so keep retrying.
    fn keyframe_request_routes(
        &self,
        now: Instant,
        last_attempt: Instant,
        rtcp_open: bool,
        control_open: bool,
    ) -> (bool, bool) {
        if !self.keyframe_request_pending()
            || now.saturating_duration_since(last_attempt) < IDR_RETRY_INTERVAL
        {
            return (false, false);
        }
        (rtcp_open && self.stream_snapshot().is_some(), control_open)
    }

    fn take_nack(&self, now: Instant, retry_rtt: Option<Duration>) -> Option<(u64, u64)> {
        let (retry_interval, max_attempts) =
            retry_rtt.map_or((NACK_RETRY_INTERVAL, MAX_NACK_ATTEMPTS), |rtt| {
                let attempts = if rtt.is_zero() {
                    MAX_NACK_ATTEMPTS
                } else {
                    (NACK_TRACKING_TIMEOUT.as_nanos() / rtt.as_nanos())
                        .clamp(1, u128::from(MAX_NACK_ATTEMPTS)) as u8
                };
                (rtt.saturating_add(NACK_RETRY_INTERVAL), attempts)
            });
        let mut pending = self
            .pending_nacks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.retain(|_, packet| {
            now.saturating_duration_since(packet.requested_at) < NACK_TRACKING_TIMEOUT
        });
        let eligible = |packet: &PendingNack| {
            packet.attempts < max_attempts
                && packet.last_sent_at.is_none_or(|last_sent| {
                    now.saturating_duration_since(last_sent) >= retry_interval
                })
        };
        // A gap not requested yet goes before retries, which could otherwise fill every tick.
        let anchor = *pending
            .iter()
            .filter(|(_, packet)| eligible(packet))
            .min_by_key(|(_, packet)| packet.last_sent_at.is_some())?
            .0;
        // Retries due just before it still travel in the same report.
        let mut first = anchor;
        for (&index, packet) in pending
            .range(..anchor)
            .rev()
            .take(MAX_NACK_PACKET_COUNT - 1)
        {
            if index + 1 != first || !eligible(packet) {
                break;
            }
            first = index;
        }
        let mut last = first;
        for (&index, packet) in pending.range_mut(first..).take(MAX_NACK_PACKET_COUNT) {
            if index > last.saturating_add(1) || !eligible(packet) {
                break;
            }
            packet.last_sent_at = Some(now);
            packet.attempts = packet.attempts.saturating_add(1);
            last = index;
        }
        let mut requests = self
            .retransmission_requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for index in first..=last {
            requests.entry(index).or_insert(now);
        }
        while requests.len() > MAX_RETRANSMISSION_REQUESTS {
            requests.pop_first();
        }
        Some((first, last))
    }

    fn mark_nack_send_failed(&self, first: u64, last: u64) {
        let mut pending = self
            .pending_nacks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (_, packet) in pending.range_mut(first..=last) {
            packet.last_sent_at = None;
            packet.attempts = packet.attempts.saturating_sub(1);
        }
    }

    fn clear_nacks(&self) {
        self.pending_nacks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    /// Drops the requests the reorder queue gave up on; later gaps keep their attempts.
    fn forget_nacks_through(&self, last_abandoned_index: u64) {
        let mut pending = self
            .pending_nacks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *pending = pending.split_off(&last_abandoned_index.saturating_add(1));
    }
}

/// Shared handle to the NVST feedback plane (cheap to clone, shared across threads).
pub type SharedNvstFeedback = Arc<NvstFeedbackState>;

/// Legacy `nvstVideo` configuration normalized into the bounded receive transport.
///
/// Secret material is never exposed through `Debug`. The legacy `nvstVideo` handoff defaults to
/// `AEAD_AES_256_GCM`; every SRTP profile requires an explicit `srtpSaltHex`.
#[derive(Clone)]
pub struct NvstVideoConfig {
    pub recovery_policy: crate::NvstRecoveryPolicy,
    client_udp_port: u16,
    video_peer: SocketAddr,
    video_peer_port_end: Option<u16>,
    bundle_peer: Option<SocketAddr>,
    srtp: NvstSrtpMaterial,
    ping_payload: Vec<u8>,
    ping_version: Option<u8>,
    bundle_natt_remote_username: Option<String>,
    stun_credentials: Option<NvstStunCredentials>,
    remote_dtls_fingerprint: Option<String>,
    /// The peer assigned RTCP feedback to the `rtcp1` SCTP data channel. When true, the
    /// dedicated Mjolnir socket must not send a second raw SRTCP Receiver Report.
    rtcp_on_sctp: bool,
    qos_timings_v5: bool,
    frame_pacing_feedback: bool,
    presentation_estimator: Option<crate::presentation_timing::PresentationEstimatorConfig>,
    max_control_report_bytes: usize,
    hid_device_mask: u32,
    /// Dedicated NATT-only video (Mjolnir) socket port in the official two-socket
    /// cloud model. When set, video RTP/SRTP arrives on this socket while the
    /// ICE/DTLS bundle socket only carries control/audio keepalive traffic.
    mjolnir_udp_port: Option<u16>,
    /// GFN unified-socket mode: Mjolnir video SRTP shares the ICE/DTLS bundle socket
    /// instead of a dedicated video socket, so the bundle demuxes raw video RTP.
    unified_socket: bool,
    codec: NvstVideoCodec,
    audio_track: Option<NvstAudioTrack>,
    microphone_available: bool,
    expected_payload_type: Option<u8>,
    expected_ssrc: Option<u32>,
    reorder_window_packets: usize,
    max_access_unit_bytes: usize,
    timeout: Duration,
    startup_timeout: Duration,
    /// Negotiated `x-nv-video[0].packetSize`; FEC shards are this plus 16 RTP bytes.
    video_packet_size: usize,
    /// Feedback plane shared with the ICE/DTLS bundle (cloned configs share it).
    feedback: SharedNvstFeedback,
}

impl fmt::Debug for NvstVideoConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NvstVideoConfig")
            .field("client_udp_port", &self.client_udp_port)
            .field("video_peer", &self.video_peer)
            .field("video_peer_port_end", &self.video_peer_port_end)
            .field("bundle_peer", &self.bundle_peer)
            .field("srtp", &self.srtp)
            .field("ping_payload_len", &self.ping_payload.len())
            .field("ping_version", &self.ping_version)
            .field(
                "bundle_natt_remote_username",
                &self
                    .bundle_natt_remote_username
                    .as_ref()
                    .map(|_| "[redacted]"),
            )
            .field("stun_credentials", &self.stun_credentials)
            .field(
                "remote_dtls_fingerprint_bytes",
                &self.remote_dtls_fingerprint.as_ref().map(String::len),
            )
            .field("rtcp_on_sctp", &self.rtcp_on_sctp)
            .field("qos_timings_v5", &self.qos_timings_v5)
            .field("frame_pacing_feedback", &self.frame_pacing_feedback)
            .field("max_control_report_bytes", &self.max_control_report_bytes)
            .field("hid_device_mask", &self.hid_device_mask)
            .field("mjolnir_udp_port", &self.mjolnir_udp_port)
            .field("unified_socket", &self.unified_socket)
            .field("codec", &self.codec)
            .field("audio_track", &self.audio_track)
            .field("expected_payload_type", &self.expected_payload_type)
            .field("expected_ssrc", &self.expected_ssrc)
            .field("reorder_window_packets", &self.reorder_window_packets)
            .field("max_access_unit_bytes", &self.max_access_unit_bytes)
            .field("timeout", &self.timeout)
            .field("startup_timeout", &self.startup_timeout)
            .field("video_packet_size", &self.video_packet_size)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NvstAudioTrack {
    pub payload_type: u8,
    pub clock_rate_hz: u32,
    pub channels: u8,
    pub mid: String,
    pub ssrc: Option<u32>,
}

#[derive(Clone)]
struct NvstStunCredentials {
    local_username_fragment: String,
    local_password: String,
    remote_username_fragment: String,
    remote_password: String,
}

impl fmt::Debug for NvstStunCredentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NvstStunCredentials")
            .field("local_username_fragment", &"[redacted]")
            .field("local_password", &"[redacted]")
            .field("remote_username_fragment", &"[redacted]")
            .field("remote_password", &"[redacted]")
            .finish()
    }
}

#[derive(Clone)]
enum NvstSrtpMaterial {
    AeadAes128Gcm {
        master_key: [u8; 16],
        master_salt: [u8; 12],
        authentication_tag_len: usize,
    },
    AeadAes256Gcm {
        master_key: [u8; 32],
        master_salt: [u8; 12],
        authentication_tag_len: usize,
    },
    AesCm128HmacSha1 {
        master_key: [u8; 16],
        master_salt: [u8; 14],
        authentication_tag_len: usize,
    },
    AesCm256HmacSha1 {
        master_key: [u8; 32],
        master_salt: [u8; 14],
        authentication_tag_len: usize,
    },
}

impl fmt::Debug for NvstSrtpMaterial {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NvstSrtpMaterial")
            .field("profile", &self.profile())
            .field("master_key", &"[redacted]")
            .field("master_salt", &"[redacted]")
            .finish()
    }
}

impl NvstSrtpMaterial {
    fn profile(&self) -> NvstSrtpProfile {
        match self {
            Self::AeadAes128Gcm {
                authentication_tag_len: SRTP_AEAD_AES_GCM_8_TAG_LEN,
                ..
            } => NvstSrtpProfile::AeadAes128Gcm8,
            Self::AeadAes128Gcm { .. } => NvstSrtpProfile::AeadAes128Gcm,
            Self::AeadAes256Gcm {
                authentication_tag_len: SRTP_AEAD_AES_GCM_8_TAG_LEN,
                ..
            } => NvstSrtpProfile::AeadAes256Gcm8,
            Self::AeadAes256Gcm { .. } => NvstSrtpProfile::AeadAes256Gcm,
            Self::AesCm128HmacSha1 {
                authentication_tag_len: SRTP_AES_CM_HMAC_SHA1_80_TAG_LEN,
                ..
            } => NvstSrtpProfile::AesCm128HmacSha1_80,
            Self::AesCm128HmacSha1 { .. } => NvstSrtpProfile::AesCm128HmacSha1_32,
            Self::AesCm256HmacSha1 {
                authentication_tag_len: SRTP_AES_CM_HMAC_SHA1_80_TAG_LEN,
                ..
            } => NvstSrtpProfile::AesCm256HmacSha1_80,
            Self::AesCm256HmacSha1 { .. } => NvstSrtpProfile::AesCm256HmacSha1_32,
        }
    }
}

impl NvstVideoConfig {
    /// Parses the stable `nvstVideo` handoff supplied by the RTSP probe.
    pub fn from_legacy_handoff(
        handoff: &Value,
        settings_codec: Option<&str>,
    ) -> Result<Self, NvstConfigError> {
        let object = handoff
            .as_object()
            .ok_or(NvstConfigError::HandoffNotObject)?;
        let client_udp_port = required_u16(object, "clientUdpPort")?;
        if client_udp_port == 0 {
            return Err(NvstConfigError::OutOfRange {
                field: "clientUdpPort",
            });
        }

        let peer_ip_text = required_string(object, "videoPeerIp")?;
        let peer_ip: IpAddr = peer_ip_text
            .parse()
            .map_err(|_| NvstConfigError::InvalidPeerIp(peer_ip_text.to_owned()))?;
        if !is_unicast_peer(peer_ip) {
            return Err(NvstConfigError::InvalidPeerIp(peer_ip_text.to_owned()));
        }
        let video_peer_port = required_u16(object, "videoPeerPort")?;
        if video_peer_port == 0 {
            return Err(NvstConfigError::OutOfRange {
                field: "videoPeerPort",
            });
        }
        let video_peer_port_end = optional_u16(object, "videoPeerPortEnd")?;
        if video_peer_port_end.is_some_and(|end| {
            end < video_peer_port || end - video_peer_port >= MAX_NVST_VIDEO_PEER_PORTS
        }) {
            return Err(NvstConfigError::OutOfRange {
                field: "videoPeerPortEnd",
            });
        }
        let bundle_peer =
            if object.contains_key("bundlePeerIp") || object.contains_key("bundlePeerPort") {
                let bundle_ip_text = required_string(object, "bundlePeerIp")?;
                let bundle_ip: IpAddr = bundle_ip_text
                    .parse()
                    .map_err(|_| NvstConfigError::InvalidPeerIp(bundle_ip_text.to_owned()))?;
                if !is_unicast_peer(bundle_ip) {
                    return Err(NvstConfigError::InvalidPeerIp(bundle_ip_text.to_owned()));
                }
                let bundle_port = required_u16(object, "bundlePeerPort")?;
                if bundle_port == 0 {
                    return Err(NvstConfigError::OutOfRange {
                        field: "bundlePeerPort",
                    });
                }
                Some(SocketAddr::new(bundle_ip, bundle_port))
            } else {
                None
            };

        let master_key = required_string(object, "srtpAesKeyHex")?;
        // Bifrost's SignalingHandler initializes Mjolnir video as
        // sec_serv_conf_and_auth + 256-bit keys → AES-256-GCM with an 8-byte tag.
        let srtp_profile = optional_string(object, "srtpProfile")?
            .map(NvstSrtpProfile::parse)
            .transpose()?
            .unwrap_or(NvstSrtpProfile::AeadAes256Gcm8);
        let srtp = match srtp_profile {
            NvstSrtpProfile::AeadAes128Gcm | NvstSrtpProfile::AeadAes128Gcm8 => {
                let master_salt = required_string(object, "srtpSaltHex").and_then(|salt| {
                    decode_fixed_hex::<12>(salt, NvstConfigError::InvalidSrtpSalt)
                })?;
                NvstSrtpMaterial::AeadAes128Gcm {
                    master_key: decode_fixed_hex::<16>(master_key, NvstConfigError::InvalidAesKey)?,
                    master_salt,
                    authentication_tag_len: match srtp_profile {
                        NvstSrtpProfile::AeadAes128Gcm8 => SRTP_AEAD_AES_GCM_8_TAG_LEN,
                        _ => SRTP_AEAD_AES_GCM_TAG_LEN,
                    },
                }
            }
            NvstSrtpProfile::AeadAes256Gcm | NvstSrtpProfile::AeadAes256Gcm8 => {
                let master_salt = required_string(object, "srtpSaltHex").and_then(|salt| {
                    decode_fixed_hex::<12>(salt, NvstConfigError::InvalidSrtpSalt)
                })?;
                NvstSrtpMaterial::AeadAes256Gcm {
                    master_key: decode_fixed_hex::<32>(master_key, NvstConfigError::InvalidAesKey)?,
                    master_salt,
                    authentication_tag_len: match srtp_profile {
                        NvstSrtpProfile::AeadAes256Gcm8 => SRTP_AEAD_AES_GCM_8_TAG_LEN,
                        _ => SRTP_AEAD_AES_GCM_TAG_LEN,
                    },
                }
            }
            NvstSrtpProfile::AesCm128HmacSha1_32 | NvstSrtpProfile::AesCm128HmacSha1_80 => {
                let master_salt = required_string(object, "srtpSaltHex").and_then(|salt| {
                    decode_salt_hex::<14>(salt, NvstConfigError::InvalidSrtpSalt)
                })?;
                NvstSrtpMaterial::AesCm128HmacSha1 {
                    master_key: decode_fixed_hex::<16>(master_key, NvstConfigError::InvalidAesKey)?,
                    master_salt,
                    authentication_tag_len: match srtp_profile {
                        NvstSrtpProfile::AesCm128HmacSha1_32 => 4,
                        NvstSrtpProfile::AesCm128HmacSha1_80 => SRTP_AES_CM_HMAC_SHA1_80_TAG_LEN,
                        _ => unreachable!("AES-CM profile selected above"),
                    },
                }
            }
            NvstSrtpProfile::AesCm256HmacSha1_32 | NvstSrtpProfile::AesCm256HmacSha1_80 => {
                let master_salt = required_string(object, "srtpSaltHex").and_then(|salt| {
                    decode_salt_hex::<14>(salt, NvstConfigError::InvalidSrtpSalt)
                })?;
                NvstSrtpMaterial::AesCm256HmacSha1 {
                    master_key: decode_fixed_hex::<32>(master_key, NvstConfigError::InvalidAesKey)?,
                    master_salt,
                    authentication_tag_len: match srtp_profile {
                        NvstSrtpProfile::AesCm256HmacSha1_32 => 4,
                        NvstSrtpProfile::AesCm256HmacSha1_80 => SRTP_AES_CM_HMAC_SHA1_80_TAG_LEN,
                        _ => unreachable!("AES-CM profile selected above"),
                    },
                }
            }
        };

        let codec_name = optional_string(object, "codec")?
            .or(settings_codec)
            .ok_or(NvstConfigError::MissingField("codec"))?;
        let codec = NvstVideoCodec::parse(codec_name)?;
        let audio_track = object
            .get("audioTrack")
            .map(parse_audio_track)
            .transpose()?;
        let ping_payload = optional_string(object, "pingPayload")?
            .map_or_else(|| b"PING".to_vec(), |payload| payload.as_bytes().to_vec());
        if ping_payload.is_empty() || ping_payload.len() > MAX_PING_BYTES {
            return Err(NvstConfigError::OutOfRange {
                field: "pingPayload",
            });
        }
        let ping_version = optional_u8(object, "pingVersion")?;
        let bundle_natt_remote_username = optional_string(object, "bundleNattRemoteUsername")?
            .map(|value| {
                if value.is_empty()
                    || value.len() > MAX_ICE_CREDENTIAL_BYTES
                    || !value
                        .bytes()
                        .all(|byte| byte.is_ascii_graphic() && byte != b':')
                    || ping_version != Some(6)
                {
                    return Err(NvstConfigError::OutOfRange {
                        field: "bundleNattRemoteUsername",
                    });
                }
                Ok(value.to_owned())
            })
            .transpose()?;
        let remote_dtls_fingerprint =
            optional_string(object, "remoteDtlsFingerprint")?.map(str::to_owned);
        let rtcp_on_sctp = optional_bool(object, "rtcpOnSctp")?.unwrap_or(false);
        let feedback_version = optional_u8(object, "qosFeedbackVersion")?;
        let timings_version = optional_u8(object, "qosTimingsVersion")?;
        let blob_version = optional_u8(object, "qosBlobStatsVersion")?;
        for (field, version, minimum) in [
            ("qosFeedbackVersion", feedback_version, 7),
            ("qosTimingsVersion", timings_version, 5),
            ("qosBlobStatsVersion", blob_version, 9),
        ] {
            if version.is_some_and(|version| version < minimum) {
                return Err(NvstConfigError::OutOfRange { field });
            }
        }
        let qos_timings_v5 = timings_version.is_some() && blob_version.is_some();
        let frame_pacing_feedback = match optional_u8(object, "framePacingFeedbackMode")? {
            Some(0) => false,
            Some(1) => true,
            Some(_) => {
                return Err(NvstConfigError::OutOfRange {
                    field: "framePacingFeedbackMode",
                });
            }
            None => !qos_timings_v5,
        };
        let max_control_report_bytes =
            optional_usize(object, "maxQosMessagesSize")?.unwrap_or(MAX_CONTROL_REPORT_BYTES);
        if max_control_report_bytes < MIN_CONTROL_REPORT_BYTES {
            return Err(NvstConfigError::OutOfRange {
                field: "maxQosMessagesSize",
            });
        }
        let max_control_report_bytes = max_control_report_bytes.min(MAX_CONTROL_REPORT_BYTES);
        let mjolnir_udp_port = optional_u16(object, "mjolnirUdpPort")?;
        if mjolnir_udp_port == Some(0) {
            return Err(NvstConfigError::OutOfRange {
                field: "mjolnirUdpPort",
            });
        }
        let unified_socket = optional_bool(object, "unifiedSocket")?.unwrap_or(false);
        if unified_socket && mjolnir_udp_port.is_some() {
            return Err(NvstConfigError::OutOfRange {
                field: "unifiedSocket",
            });
        }
        let hid_device_mask = optional_u32(object, "hidDeviceMask")?.unwrap_or(0);
        let stun_credentials = if ping_version == Some(6) || remote_dtls_fingerprint.is_some() {
            Some(NvstStunCredentials {
                local_username_fragment: required_ice_credential(
                    object,
                    "localIceUsernameFragment",
                )?,
                local_password: required_ice_credential(object, "localIcePassword")?,
                remote_username_fragment: required_ice_credential(
                    object,
                    "remoteIceUsernameFragment",
                )?,
                remote_password: required_ice_credential(object, "remoteIcePassword")?,
            })
        } else {
            None
        };

        let expected_payload_type = optional_u8(object, "rtpPayloadType")?;
        let expected_ssrc = optional_u32(object, "rtpSsrc")?;
        let reorder_window_packets =
            optional_usize(object, "reorderWindowPackets")?.unwrap_or(DEFAULT_REORDER_WINDOW);
        if !(1..=MAX_REORDER_WINDOW).contains(&reorder_window_packets) {
            return Err(NvstConfigError::OutOfRange {
                field: "reorderWindowPackets",
            });
        }
        let max_access_unit_bytes =
            optional_usize(object, "maxAccessUnitBytes")?.unwrap_or(DEFAULT_MAX_ACCESS_UNIT_BYTES);
        if !(1..=MAX_ACCESS_UNIT_BYTES).contains(&max_access_unit_bytes) {
            return Err(NvstConfigError::OutOfRange {
                field: "maxAccessUnitBytes",
            });
        }
        let timeout_ms = optional_u64(object, "timeoutMs")?;
        let timeout = timeout_ms
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_TIMEOUT);
        if !(MIN_TIMEOUT..=MAX_TIMEOUT).contains(&timeout) {
            return Err(NvstConfigError::OutOfRange { field: "timeoutMs" });
        }
        let startup_timeout = optional_u64(object, "startupTimeoutMs")?
            .map(Duration::from_millis)
            .unwrap_or(timeout);
        if !(timeout..=MAX_TIMEOUT).contains(&startup_timeout) {
            return Err(NvstConfigError::OutOfRange {
                field: "startupTimeoutMs",
            });
        }
        let video_packet_size =
            optional_usize(object, "packetSize")?.unwrap_or(DEFAULT_NVST_VIDEO_PACKET_SIZE);
        if !(MIN_NVST_VIDEO_PACKET_SIZE..=MAX_NVST_VIDEO_PACKET_SIZE).contains(&video_packet_size) {
            return Err(NvstConfigError::OutOfRange {
                field: "packetSize",
            });
        }

        let microphone_available = object.get("microphoneOnBundle").and_then(Value::as_bool)
            == Some(true)
            && remote_dtls_fingerprint.is_some()
            && stun_credentials.is_some();
        Ok(Self {
            recovery_policy: object
                .get("recoveryPolicy")
                .map(|value| serde_json::from_value(value.clone()))
                .transpose()
                .map_err(|_| NvstConfigError::InvalidFieldType {
                    field: "recoveryPolicy",
                    expected: "a recovery policy object",
                })?
                .unwrap_or_default(),
            client_udp_port,
            video_peer: SocketAddr::new(peer_ip, video_peer_port),
            video_peer_port_end,
            bundle_peer,
            srtp,
            ping_payload,
            ping_version,
            bundle_natt_remote_username,
            stun_credentials,
            remote_dtls_fingerprint,
            rtcp_on_sctp,
            qos_timings_v5,
            frame_pacing_feedback,
            presentation_estimator: object
                .get("presentationEstimator")
                .and_then(|value| serde_json::from_value(value.clone()).ok()),
            max_control_report_bytes,
            mjolnir_udp_port,
            unified_socket,
            hid_device_mask,
            codec,
            audio_track,
            microphone_available,
            expected_payload_type,
            expected_ssrc,
            reorder_window_packets,
            max_access_unit_bytes,
            timeout,
            startup_timeout,
            video_packet_size,
            feedback: Arc::new(NvstFeedbackState {
                frame_pacing_enabled: AtomicBool::new(frame_pacing_feedback),
                ..NvstFeedbackState::default()
            }),
        })
    }

    pub fn client_udp_port(&self) -> u16 {
        self.client_udp_port
    }

    /// Shared feedback plane (RTCP-over-SCTP state) for this session.
    pub fn feedback(&self) -> SharedNvstFeedback {
        self.feedback.clone()
    }

    pub fn bind_presentation(
        &self,
        presentation: Arc<crate::presentation_timing::PresentationTimingState>,
    ) {
        presentation.configure_estimator(self.presentation_estimator.clone());
        self.feedback.bind_presentation(presentation);
    }

    pub fn video_peer(&self) -> SocketAddr {
        self.video_peer
    }

    fn video_peer_ports(&self) -> std::ops::RangeInclusive<u16> {
        self.video_peer.port()..=self.video_peer_port_end.unwrap_or(self.video_peer.port())
    }

    fn accepts_video_source(&self, source: SocketAddr) -> bool {
        source.ip() == self.video_peer.ip() && self.video_peer_ports().contains(&source.port())
    }

    pub fn bundle_peer(&self) -> SocketAddr {
        self.bundle_peer.unwrap_or(self.video_peer)
    }

    pub fn codec(&self) -> NvstVideoCodec {
        self.codec
    }

    pub fn audio_track(&self) -> Option<&NvstAudioTrack> {
        self.audio_track.as_ref()
    }

    pub fn microphone_available(&self) -> bool {
        self.microphone_available
    }

    pub fn srtp_profile(&self) -> NvstSrtpProfile {
        self.srtp.profile()
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn remote_dtls_fingerprint(&self) -> Option<&str> {
        self.remote_dtls_fingerprint.as_deref()
    }

    pub fn rtcp_on_sctp(&self) -> bool {
        self.rtcp_on_sctp
    }

    pub fn hid_device_mask(&self) -> u32 {
        self.hid_device_mask
    }

    pub fn mjolnir_udp_port(&self) -> Option<u16> {
        self.mjolnir_udp_port
    }

    /// Unified-socket video is still Mjolnir video: it recovers through the private
    /// NACK-v2 and control IDR dialect, not bundle RTCP Generic NACK/PLI.
    fn carries_mjolnir_video(&self) -> bool {
        self.mjolnir_udp_port.is_some() || self.unified_socket
    }
}

fn parse_audio_track(value: &Value) -> Result<NvstAudioTrack, NvstConfigError> {
    let object = value
        .as_object()
        .ok_or(NvstConfigError::InvalidAudioTrack)?;
    let payload_type = object
        .get("payloadType")
        .and_then(Value::as_u64)
        .and_then(|value| u8::try_from(value).ok())
        .filter(|value| *value <= 127)
        .ok_or(NvstConfigError::InvalidAudioTrack)?;
    object
        .get("codec")
        .and_then(Value::as_str)
        .filter(|value| value.eq_ignore_ascii_case("opus"))
        .ok_or(NvstConfigError::InvalidAudioTrack)?;
    let clock_rate_hz = object
        .get("clockRateHz")
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value == 48_000)
        .ok_or(NvstConfigError::InvalidAudioTrack)?;
    let channels = object
        .get("channels")
        .and_then(Value::as_u64)
        .and_then(|value| u8::try_from(value).ok())
        .filter(|value| matches!(*value, 1 | 2))
        .ok_or(NvstConfigError::InvalidAudioTrack)?;
    let mid = match object.get("mid") {
        Some(Value::String(value)) if !value.is_empty() && value.len() <= 64 => value.clone(),
        Some(_) => return Err(NvstConfigError::InvalidAudioTrack),
        None => "audio".to_owned(),
    };
    let ssrc = match object.get("ssrc") {
        Some(value) => Some(
            value
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value != 0)
                .ok_or(NvstConfigError::InvalidAudioTrack)?,
        ),
        None => None,
    };
    Ok(NvstAudioTrack {
        payload_type,
        clock_rate_hz,
        channels,
        mid,
        ssrc,
    })
}

fn required_ice_credential(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<String, NvstConfigError> {
    let value = required_string(object, field)?;
    if value.is_empty() || value.len() > MAX_ICE_CREDENTIAL_BYTES {
        return Err(NvstConfigError::OutOfRange { field });
    }
    Ok(value.to_owned())
}

/// Parses `context.nvstVideo` without tying the rest of the transport to JSON field names.
pub fn parse_nvst_video_handoff(
    context: &Value,
) -> Result<Option<NvstVideoConfig>, NvstConfigError> {
    let Some(handoff) = context.get("nvstVideo") else {
        if context.get("nvstTransport").is_some() {
            return Err(NvstConfigError::MissingNvstVideoHandoff);
        }
        return Ok(None);
    };
    let settings_codec = context.pointer("/settings/codec").and_then(Value::as_str);
    NvstVideoConfig::from_legacy_handoff(handoff, settings_codec).map(Some)
}

fn required_string<'a>(
    object: &'a serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<&'a str, NvstConfigError> {
    let value = object
        .get(field)
        .ok_or(NvstConfigError::MissingField(field))?;
    value.as_str().ok_or(NvstConfigError::InvalidFieldType {
        field,
        expected: "string",
    })
}

fn optional_string<'a>(
    object: &'a serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<Option<&'a str>, NvstConfigError> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .map(Some)
            .ok_or(NvstConfigError::InvalidFieldType {
                field,
                expected: "string",
            }),
    }
}

fn required_u16(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<u16, NvstConfigError> {
    let value = required_u64(object, field)?;
    u16::try_from(value).map_err(|_| NvstConfigError::OutOfRange { field })
}

fn required_u64(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<u64, NvstConfigError> {
    let value = object
        .get(field)
        .ok_or(NvstConfigError::MissingField(field))?;
    value.as_u64().ok_or(NvstConfigError::InvalidFieldType {
        field,
        expected: "unsigned integer",
    })
}

fn optional_u64(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<Option<u64>, NvstConfigError> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or(NvstConfigError::InvalidFieldType {
                field,
                expected: "unsigned integer",
            }),
    }
}

fn optional_bool(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<Option<bool>, NvstConfigError> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(NvstConfigError::InvalidFieldType {
            field,
            expected: "boolean",
        }),
    }
}

fn optional_u16(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<Option<u16>, NvstConfigError> {
    optional_u64(object, field)?.map_or(Ok(None), |value| {
        u16::try_from(value)
            .map(Some)
            .map_err(|_| NvstConfigError::OutOfRange { field })
    })
}

fn optional_u8(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<Option<u8>, NvstConfigError> {
    optional_u64(object, field)?.map_or(Ok(None), |value| {
        u8::try_from(value)
            .map(Some)
            .map_err(|_| NvstConfigError::OutOfRange { field })
    })
}

fn optional_u32(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<Option<u32>, NvstConfigError> {
    optional_u64(object, field)?.map_or(Ok(None), |value| {
        u32::try_from(value)
            .map(Some)
            .map_err(|_| NvstConfigError::OutOfRange { field })
    })
}

fn optional_usize(
    object: &serde_json::Map<String, Value>,
    field: &'static str,
) -> Result<Option<usize>, NvstConfigError> {
    optional_u64(object, field)?.map_or(Ok(None), |value| {
        usize::try_from(value)
            .map(Some)
            .map_err(|_| NvstConfigError::OutOfRange { field })
    })
}

fn decode_fixed_hex<const N: usize>(
    value: &str,
    error: NvstConfigError,
) -> Result<[u8; N], NvstConfigError> {
    if value.len() != N * 2 {
        return Err(error);
    }
    let mut decoded = [0_u8; N];
    for (index, output) in decoded.iter_mut().enumerate() {
        let offset = index * 2;
        let pair = match value.get(offset..offset + 2) {
            Some(pair) => pair,
            None => return Err(error),
        };
        *output = match u8::from_str_radix(pair, 16) {
            Ok(byte) => byte,
            Err(_) => return Err(error),
        };
    }
    Ok(decoded)
}

/// GFN packs the keyId into the low 4 bytes of a 12-byte salt; libsrtp right-pads the
/// AES-CM master salt to 14 bytes. Accept the 12-byte probe form and right-pad with zeros.
fn decode_salt_hex<const N: usize>(
    value: &str,
    error: NvstConfigError,
) -> Result<[u8; N], NvstConfigError> {
    if value.len() % 2 != 0 || value.len() > N * 2 {
        return Err(error);
    }
    let mut decoded = [0_u8; N];
    for (index, output) in decoded.iter_mut().take(value.len() / 2).enumerate() {
        let offset = index * 2;
        let pair = match value.get(offset..offset + 2) {
            Some(pair) => pair,
            None => return Err(error),
        };
        *output = match u8::from_str_radix(pair, 16) {
            Ok(byte) => byte,
            Err(_) => return Err(error),
        };
    }
    Ok(decoded)
}

fn is_unicast_peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !ip.is_unspecified() && !ip.is_multicast() && ip != Ipv4Addr::BROADCAST,
        IpAddr::V6(ip) => !ip.is_unspecified() && !ip.is_multicast() && ip != Ipv6Addr::UNSPECIFIED,
    }
}

/// A received encoded video access unit ready for a decoder queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedVideoAccessUnit {
    pub codec: NvstVideoCodec,
    pub timestamp: u32,
    pub frame_index: u32,
    pub first_stream_packet_index: u32,
    /// GameStream frame-header frame type; `None` when the stream carries no frame header.
    pub frame_type: Option<NvstFrameType>,
    pub sender_timing: Option<SenderFrameTiming>,
    pub keyframe: bool,
    pub contiguous: bool,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvstReceiverState {
    Running,
    Paused,
    RecoveryRequired,
    Stopped(NvstStopCause),
}

/// Why a receiver worker stopped. Carries only operation names and OS error codes, never
/// endpoints or payloads, so it can reach diagnostics and the reported error message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvstStopCause {
    Requested,
    ControllerClosed,
    UpstreamGateClosed,
    MediaConsumerClosed,
    InputDeliveryFailed,
    HidOutputBlocked,
    RandomnessUnavailable,
    Socket {
        operation: &'static str,
        kind: std::io::ErrorKind,
        os_code: Option<i32>,
    },
    WebRtc {
        operation: &'static str,
        error: &'static str,
    },
}

impl NvstStopCause {
    fn socket(operation: &'static str, error: &std::io::Error) -> Self {
        Self::Socket {
            operation,
            kind: error.kind(),
            os_code: error.raw_os_error(),
        }
    }

    fn webrtc(operation: &'static str, error: &RtcError) -> Self {
        let error = match error {
            RtcError::RemoteSdp(_) | RtcError::Sdp(_) => "sdp",
            RtcError::Rtp(_) | RtcError::Packet(..) => "rtp",
            RtcError::Io(_) => "io",
            RtcError::Dtls(_) => "dtls",
            RtcError::Net(_) => "net",
            RtcError::Ice(_) => "ice",
            RtcError::Sctp(_) => "sctp",
            _ => "other",
        };
        Self::WebRtc { operation, error }
    }
}

impl std::fmt::Display for NvstStopCause {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Requested => formatter.write_str("cause=requested"),
            Self::ControllerClosed => formatter.write_str("cause=controller-closed"),
            Self::UpstreamGateClosed => formatter.write_str("cause=upstream-gate-closed"),
            Self::MediaConsumerClosed => formatter.write_str("cause=media-consumer-closed"),
            Self::InputDeliveryFailed => formatter.write_str("cause=input-delivery-failed"),
            Self::HidOutputBlocked => formatter.write_str("cause=hid-output-blocked"),
            Self::RandomnessUnavailable => formatter.write_str("cause=randomness-unavailable"),
            Self::Socket {
                operation,
                kind,
                os_code,
            } => {
                write!(
                    formatter,
                    "cause=socket operation={operation} kind={kind:?}"
                )?;
                match os_code {
                    Some(code) => write!(formatter, " os_code={code}"),
                    None => formatter.write_str(" os_code=none"),
                }
            }
            Self::WebRtc { operation, error } => {
                write!(
                    formatter,
                    "cause=webrtc operation={operation} error={error}"
                )
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NvstDropReason {
    UnexpectedSource {
        expected: SocketAddr,
        actual: SocketAddr,
    },
    Paused,
    Stopped,
    RecoveryRequired,
    MalformedRtp(RtpParseError),
    AuthenticationFailed,
    ReplayRejected,
    UnexpectedPayloadType {
        expected: u8,
        actual: u8,
    },
    UnexpectedSsrc {
        expected: u32,
        actual: u32,
    },
    StaleRtpPacket {
        index: u64,
    },
    DuplicateRtpPacket {
        index: u64,
    },
    Unsupported(NvstUnsupportedFeature),
    AwaitingStartOfFrame,
    FrameDiscontinuity,
    MalformedFrameHeader,
    MissingAnnexBStartCode,
    InvalidLastPacketPayloadLength {
        reported: usize,
        frame_header_size: usize,
        available: usize,
    },
    AccessUnitTooLarge {
        limit: usize,
    },
    MalformedRedAudio,
    MediaConsumerBackpressured,
    MediaConsumerClosed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RtpParseError {
    TooShort,
    InvalidVersion,
    InvalidCsrcLength,
    InvalidExtensionLength,
    MissingAuthenticationTag,
    InvalidPadding,
    MissingNvVideoHeader,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NvstRecovery {
    PacketGap {
        first_missing_index: u64,
        last_missing_index: u64,
    },
    Timeout {
        idle_for: Duration,
    },
    FrameProgress {
        idle_for: Duration,
        last_assembled_frame_index: Option<u32>,
    },
}

/// All receive decisions are explicit so callers can collect operational metrics without
/// treating malformed network traffic as a fatal thread error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NvstReceiveEvent {
    Frame(EncodedVideoAccessUnit),
    TransportReady(&'static str),
    InputReady(u16),
    InputUnavailable(&'static str),
    UserInput,
    TextRejected(&'static str),
    SessionTimer(NvstSessionTimer),
    ServerTermination(NvstServerTermination),
    MicrophoneError(String),
    Cursor(Vec<u8>),
    CursorCapture(bool),
    Dropped(NvstDropReason),
    RecoveryNeeded(NvstRecovery),
    FrameProgressStall {
        idle_for: Duration,
        last_assembled_frame_index: Option<u32>,
        recovery_required: bool,
    },
    FrameProgressResumed,
    Lifecycle(NvstReceiverState),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NvstFrameProgressPolicy {
    pub stall: Duration,
    pub keyframe_grace: Duration,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NvstFrameProgressStage {
    #[default]
    Tracking,
    KeyframePending,
    RecoveryRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NvstFrameProgress {
    pub authenticated_packets: u64,
    pub last_authenticated_packet: Option<Instant>,
    pub assembled_frames_total: u64,
    pub last_assembled_frame_index: Option<u32>,
    pub last_assembled_at: Option<Instant>,
    pub stage: NvstFrameProgressStage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NvstFrameProgressEvent {
    KeyframeRequested {
        idle_for: Duration,
        last_assembled_frame_index: Option<u32>,
    },
    RecoveryNeeded {
        idle_for: Duration,
        last_assembled_frame_index: Option<u32>,
    },
}

#[derive(Debug, Clone, Copy, Default)]
struct FrameProgressWatchdog {
    first_authenticated_at: Option<Instant>,
    first_keyframe_assembled: bool,
    last_assembled_frame_index: Option<u32>,
    stage: NvstFrameProgressStage,
    keyframe_requested_at: Option<Instant>,
}

impl FrameProgressWatchdog {
    fn authenticated(&mut self, now: Instant) {
        self.first_authenticated_at.get_or_insert(now);
    }

    fn assembled(&mut self, frame_index: u32, keyframe: bool) -> bool {
        self.last_assembled_frame_index = Some(frame_index);
        if !self.first_keyframe_assembled && !keyframe {
            return false;
        }
        self.first_keyframe_assembled = true;
        let closed_episode = self.stage != NvstFrameProgressStage::Tracking;
        self.stage = NvstFrameProgressStage::Tracking;
        self.keyframe_requested_at = None;
        closed_episode
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone, Copy)]
struct RtpHeader {
    payload_type: u8,
    sequence_number: u16,
    timestamp: u32,
    ssrc: u32,
    payload_offset: usize,
    has_padding: bool,
    gs_video_header: Option<[u8; NV_VIDEO_PACKET_LEN]>,
}

impl RtpHeader {
    fn parse(packet: &[u8]) -> Result<Self, RtpParseError> {
        if packet.len() < RTP_FIXED_HEADER_LEN {
            return Err(RtpParseError::TooShort);
        }
        let first = packet[0];
        if first >> 6 != 2 {
            return Err(RtpParseError::InvalidVersion);
        }
        let csrc_count = usize::from(first & 0x0f);
        let mut payload_offset = RTP_FIXED_HEADER_LEN
            .checked_add(csrc_count.saturating_mul(4))
            .ok_or(RtpParseError::InvalidCsrcLength)?;
        if packet.len() < payload_offset {
            return Err(RtpParseError::InvalidCsrcLength);
        }
        let mut gs_video_header = None;
        if first & 0x10 != 0 {
            if packet.len() < payload_offset + 4 {
                return Err(RtpParseError::InvalidExtensionLength);
            }
            let profile = u16::from_be_bytes([packet[payload_offset], packet[payload_offset + 1]]);
            let words =
                u16::from_be_bytes([packet[payload_offset + 2], packet[payload_offset + 3]]);
            let extension_len = usize::from(words)
                .checked_mul(4)
                .and_then(|length| length.checked_add(4))
                .ok_or(RtpParseError::InvalidExtensionLength)?;
            let extension_end = payload_offset
                .checked_add(extension_len)
                .ok_or(RtpParseError::InvalidExtensionLength)?;
            if packet.len() < extension_end {
                return Err(RtpParseError::InvalidExtensionLength);
            }
            if profile == GS_VIDEO_EXTENSION_PROFILE {
                if usize::from(words) * 4 != NV_VIDEO_PACKET_LEN {
                    return Err(RtpParseError::InvalidExtensionLength);
                }
                let body = &packet[payload_offset + 4..extension_end];
                gs_video_header = Some(
                    body[..NV_VIDEO_PACKET_LEN]
                        .try_into()
                        .expect("length checked"),
                );
            }
            payload_offset = extension_end;
        }
        Ok(Self {
            payload_type: packet[1] & 0x7f,
            sequence_number: u16::from_be_bytes([packet[2], packet[3]]),
            timestamp: u32::from_be_bytes([packet[4], packet[5], packet[6], packet[7]]),
            ssrc: u32::from_be_bytes([packet[8], packet[9], packet[10], packet[11]]),
            payload_offset,
            has_padding: first & 0x20 != 0,
            gs_video_header,
        })
    }

    fn payload<'a>(&self, packet: &'a [u8]) -> Result<&'a [u8], RtpParseError> {
        if packet.len() < self.payload_offset {
            return Err(RtpParseError::TooShort);
        }
        let mut end = packet.len();
        if self.has_padding {
            let padding = usize::from(*packet.last().ok_or(RtpParseError::InvalidPadding)?);
            if padding == 0 || padding > end.saturating_sub(self.payload_offset) {
                return Err(RtpParseError::InvalidPadding);
            }
            end -= padding;
        }
        Ok(&packet[self.payload_offset..end])
    }
}

#[derive(Debug, Clone)]
struct RtpPacket {
    index: u64,
    header: RtpHeader,
    plaintext: Vec<u8>,
    origin: RtpPacketOrigin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RtpPacketOrigin {
    Authenticated,
    /// An untagged retransmission: the server stamps it with a new RTP timestamp.
    Retransmitted,
    RecoveredData,
}

#[derive(Clone)]
struct SrtpReceiver {
    cipher: SrtpCipher,
    replay: ReplayWindow,
}

#[derive(Clone)]
enum SrtpCipher {
    AeadAes128Gcm {
        encryption_key: [u8; 16],
        session_salt: [u8; 12],
        authentication_tag_len: usize,
    },
    AeadAes256Gcm {
        encryption_key: [u8; 32],
        session_salt: [u8; 12],
        authentication_tag_len: usize,
    },
    AesCm128HmacSha1 {
        encryption_key: [u8; 16],
        authentication_key: [u8; 20],
        session_salt: [u8; 14],
        authentication_tag_len: usize,
    },
    AesCm256HmacSha1 {
        encryption_key: [u8; 32],
        authentication_key: [u8; 20],
        session_salt: [u8; 14],
        authentication_tag_len: usize,
    },
}

impl SrtpReceiver {
    /// Takes an unprotected retransmission at `index`. The replay window still rejects a
    /// second copy, and the index is committed like an authenticated packet's.
    fn accept_unprotected(
        &mut self,
        datagram: &[u8],
        header: RtpHeader,
        index: u64,
    ) -> Result<RtpPacket, NvstDropReason> {
        self.replay.check(index)?;
        header
            .payload(datagram)
            .map_err(NvstDropReason::MalformedRtp)?;
        self.replay.commit(index);
        Ok(RtpPacket {
            index,
            header,
            plaintext: datagram.to_vec(),
            origin: RtpPacketOrigin::Retransmitted,
        })
    }

    fn from_material(material: &NvstSrtpMaterial) -> Self {
        let cipher = match material {
            NvstSrtpMaterial::AeadAes128Gcm {
                master_key,
                master_salt,
                authentication_tag_len,
            } => SrtpCipher::AeadAes128Gcm {
                encryption_key: derive_aes128_cm_key::<16>(
                    master_key,
                    master_salt,
                    GFN_SRTP_KEY_LABEL,
                ),
                session_salt: derive_aes128_cm_key::<12>(
                    master_key,
                    master_salt,
                    GFN_SRTP_SALT_LABEL,
                ),
                authentication_tag_len: *authentication_tag_len,
            },
            NvstSrtpMaterial::AeadAes256Gcm {
                master_key,
                master_salt,
                authentication_tag_len,
            } => SrtpCipher::AeadAes256Gcm {
                encryption_key: derive_aes_cm_key::<32>(
                    master_key,
                    master_salt,
                    GFN_SRTP_KEY_LABEL,
                ),
                session_salt: derive_aes_cm_key::<12>(master_key, master_salt, GFN_SRTP_SALT_LABEL),
                authentication_tag_len: *authentication_tag_len,
            },
            NvstSrtpMaterial::AesCm128HmacSha1 {
                master_key,
                master_salt,
                authentication_tag_len,
            } => SrtpCipher::AesCm128HmacSha1 {
                encryption_key: derive_aes128_cm_key::<16>(master_key, master_salt, 0x00),
                authentication_key: derive_aes128_cm_key::<20>(master_key, master_salt, 0x01),
                session_salt: derive_aes128_cm_key::<14>(master_key, master_salt, 0x02),
                authentication_tag_len: *authentication_tag_len,
            },
            NvstSrtpMaterial::AesCm256HmacSha1 {
                master_key,
                master_salt,
                authentication_tag_len,
            } => SrtpCipher::AesCm256HmacSha1 {
                encryption_key: derive_aes_cm_key::<32>(master_key, master_salt, 0x00),
                authentication_key: derive_aes_cm_key::<20>(master_key, master_salt, 0x01),
                session_salt: derive_aes_cm_key::<14>(master_key, master_salt, 0x02),
                authentication_tag_len: *authentication_tag_len,
            },
        };
        Self {
            cipher,
            replay: ReplayWindow::default(),
        }
    }

    fn unprotect(&mut self, datagram: &[u8]) -> Result<RtpPacket, NvstDropReason> {
        let header = RtpHeader::parse(datagram).map_err(NvstDropReason::MalformedRtp)?;
        let packet_index = self.replay.guess_packet_index(header.sequence_number)?;
        let roc = u32::try_from(packet_index >> 16).map_err(|_| NvstDropReason::ReplayRejected)?;
        let plaintext = match &self.cipher {
            SrtpCipher::AeadAes128Gcm {
                encryption_key,
                session_salt,
                authentication_tag_len,
            } => unprotect_aes_gcm(
                datagram,
                header,
                roc,
                encryption_key,
                session_salt,
                *authentication_tag_len,
            )?,
            SrtpCipher::AeadAes256Gcm {
                encryption_key,
                session_salt,
                authentication_tag_len,
            } => unprotect_aes_gcm(
                datagram,
                header,
                roc,
                encryption_key,
                session_salt,
                *authentication_tag_len,
            )?,
            SrtpCipher::AesCm128HmacSha1 {
                encryption_key,
                authentication_key,
                session_salt,
                authentication_tag_len,
            } => unprotect_aes_cm_hmac_sha1(
                datagram,
                header,
                packet_index,
                roc,
                encryption_key,
                authentication_key,
                session_salt,
                *authentication_tag_len,
            )?,
            SrtpCipher::AesCm256HmacSha1 {
                encryption_key,
                authentication_key,
                session_salt,
                authentication_tag_len,
            } => unprotect_aes_cm_hmac_sha1(
                datagram,
                header,
                packet_index,
                roc,
                encryption_key,
                authentication_key,
                session_salt,
                *authentication_tag_len,
            )?,
        };
        self.replay.check(packet_index)?;
        header
            .payload(&plaintext)
            .map_err(NvstDropReason::MalformedRtp)?;
        self.replay.commit(packet_index);
        Ok(RtpPacket {
            index: packet_index,
            header,
            plaintext,
            origin: RtpPacketOrigin::Authenticated,
        })
    }
}

/// AES-GCM with a truncated tag. `aes-gcm` 0.10 only seals 12–16 byte tags;
/// NVIDIA's Mjolnir path uses the 8-byte `aes_gcm_*_8_auth` libsrtp policy.
fn unprotect_aes_gcm(
    datagram: &[u8],
    header: RtpHeader,
    roc: u32,
    encryption_key: &[u8],
    session_salt: &[u8; 12],
    tag_len: usize,
) -> Result<Vec<u8>, NvstDropReason> {
    let ciphertext_end =
        datagram
            .len()
            .checked_sub(tag_len)
            .ok_or(NvstDropReason::MalformedRtp(
                RtpParseError::MissingAuthenticationTag,
            ))?;
    if ciphertext_end < header.payload_offset {
        return Err(NvstDropReason::MalformedRtp(
            RtpParseError::MissingAuthenticationTag,
        ));
    }
    let iv = srtp_gcm_iv(*session_salt, header.ssrc, roc, header.sequence_number);
    let aad = &datagram[..header.payload_offset];
    let ciphertext = &datagram[header.payload_offset..ciphertext_end];
    let received_tag = &datagram[ciphertext_end..];
    let (expected_tag, mut ctr) = aes_gcm_tag_and_ctr(encryption_key, &iv, aad, ciphertext);
    if expected_tag[..tag_len].ct_eq(received_tag).unwrap_u8() != 1 {
        return Err(NvstDropReason::AuthenticationFailed);
    }
    let mut plaintext = datagram[..ciphertext_end].to_vec();
    ctr.apply_keystream(&mut plaintext[header.payload_offset..]);
    Ok(plaintext)
}

enum GcmCtr {
    Aes128(Box<Ctr32BE<Aes128>>),
    Aes256(Box<Ctr32BE<Aes256>>),
}

impl GcmCtr {
    fn apply_keystream(&mut self, buffer: &mut [u8]) {
        match self {
            Self::Aes128(cipher) => cipher.apply_keystream(buffer),
            Self::Aes256(cipher) => cipher.apply_keystream(buffer),
        }
    }
}

fn aes_gcm_tag_and_ctr(
    encryption_key: &[u8],
    iv: &[u8; 12],
    aad: &[u8],
    ciphertext: &[u8],
) -> ([u8; 16], GcmCtr) {
    let mut j0 = [0_u8; 16];
    j0[..12].copy_from_slice(iv);
    j0[15] = 1;
    let mut hash_key = [0_u8; 16];
    let mut tag_mask = [0_u8; 16];
    let ctr = match encryption_key.len() {
        16 => {
            let key: &[u8; 16] = encryption_key.try_into().expect("16-byte GCM key");
            let aes = <Aes128 as aes::cipher::KeyInit>::new(key.into());
            aes.encrypt_block((&mut hash_key).into());
            let mut ctr = Ctr32BE::<Aes128>::new(key.into(), (&j0).into());
            ctr.apply_keystream(&mut tag_mask);
            GcmCtr::Aes128(Box::new(ctr))
        }
        32 => {
            let key: &[u8; 32] = encryption_key.try_into().expect("32-byte GCM key");
            let aes = <Aes256 as aes::cipher::KeyInit>::new(key.into());
            aes.encrypt_block((&mut hash_key).into());
            let mut ctr = Ctr32BE::<Aes256>::new(key.into(), (&j0).into());
            ctr.apply_keystream(&mut tag_mask);
            GcmCtr::Aes256(Box::new(ctr))
        }
        _ => unreachable!("AES-GCM key is 16 or 32 bytes"),
    };
    let mut hasher = <GHash as ghash::universal_hash::KeyInit>::new((&hash_key).into());
    hasher.update_padded(aad);
    hasher.update_padded(ciphertext);
    let mut len_block = ghash::Block::default();
    len_block[..8].copy_from_slice(&((aad.len() as u64) * 8).to_be_bytes());
    len_block[8..].copy_from_slice(&((ciphertext.len() as u64) * 8).to_be_bytes());
    hasher.update(&[len_block]);
    let mut tag = hasher.finalize();
    for (byte, mask) in tag.iter_mut().zip(tag_mask) {
        *byte ^= mask;
    }
    let mut expected = [0_u8; 16];
    expected.copy_from_slice(&tag);
    (expected, ctr)
}

#[cfg(test)]
fn protect_aes_gcm(
    packet: &mut Vec<u8>,
    payload_offset: usize,
    encryption_key: &[u8],
    iv: &[u8; 12],
    tag_len: usize,
) {
    let aad_owned = packet[..payload_offset].to_vec();
    let (_, mut ctr) = aes_gcm_tag_and_ctr(encryption_key, iv, &aad_owned, &[]);
    ctr.apply_keystream(&mut packet[payload_offset..]);
    let (tag, _) = aes_gcm_tag_and_ctr(encryption_key, iv, &aad_owned, &packet[payload_offset..]);
    packet.extend_from_slice(&tag[..tag_len]);
}

#[allow(clippy::too_many_arguments)]
fn unprotect_aes_cm_hmac_sha1(
    datagram: &[u8],
    header: RtpHeader,
    packet_index: u64,
    roc: u32,
    encryption_key: &[u8],
    authentication_key: &[u8; 20],
    session_salt: &[u8; 14],
    authentication_tag_len: usize,
) -> Result<Vec<u8>, NvstDropReason> {
    let authenticated_len =
        datagram
            .len()
            .checked_sub(authentication_tag_len)
            .ok_or(NvstDropReason::MalformedRtp(
                RtpParseError::MissingAuthenticationTag,
            ))?;
    if authenticated_len < header.payload_offset {
        return Err(NvstDropReason::MalformedRtp(
            RtpParseError::MissingAuthenticationTag,
        ));
    }
    let mut mac =
        HmacSha1::new_from_slice(authentication_key).expect("HMAC-SHA1 accepts a fixed-size key");
    mac.update(&datagram[..authenticated_len]);
    mac.update(&roc.to_be_bytes());
    let expected_tag = mac.finalize().into_bytes();
    let received_tag = &datagram[authenticated_len..];
    if expected_tag[..authentication_tag_len]
        .ct_eq(received_tag)
        .unwrap_u8()
        != 1
    {
        return Err(NvstDropReason::AuthenticationFailed);
    }
    let mut plaintext = datagram[..authenticated_len].to_vec();
    let iv = srtp_aes_cm_iv(session_salt, header.ssrc, packet_index);
    match encryption_key.len() {
        16 => {
            let key: &[u8; 16] = encryption_key.try_into().expect("16-byte AES-CM key");
            let mut cipher = Aes128Ctr::new(key.into(), (&iv).into());
            cipher.apply_keystream(&mut plaintext[header.payload_offset..]);
        }
        32 => {
            let key: &[u8; 32] = encryption_key.try_into().expect("32-byte AES-CM key");
            let mut cipher = Aes256Ctr::new(key.into(), (&iv).into());
            cipher.apply_keystream(&mut plaintext[header.payload_offset..]);
        }
        _ => unreachable!("AES-CM key is 16 or 32 bytes"),
    }
    Ok(plaintext)
}

fn derive_aes_cm_key<const N: usize>(
    master_key: &[u8; 32],
    master_salt: &[u8],
    label: u8,
) -> [u8; N] {
    let mut iv = [0_u8; 16];
    iv[..master_salt.len()].copy_from_slice(master_salt);
    // RFC 3711 key_id = label * 2^48, then x = master_salt * 2^16 XOR key_id * 2^16.
    iv[7] ^= label;
    let mut output = [0_u8; N];
    let mut cipher = Aes256Ctr::new(master_key.into(), (&iv).into());
    cipher.apply_keystream(&mut output);
    output
}

fn derive_aes128_cm_key<const N: usize>(
    master_key: &[u8; 16],
    master_salt: &[u8],
    label: u8,
) -> [u8; N] {
    let mut iv = [0_u8; 16];
    iv[..master_salt.len()].copy_from_slice(master_salt);
    iv[7] ^= label;
    let mut output = [0_u8; N];
    let mut cipher = Aes128Ctr::new(master_key.into(), (&iv).into());
    cipher.apply_keystream(&mut output);
    output
}

fn srtp_aes_cm_iv(session_salt: &[u8; 14], ssrc: u32, packet_index: u64) -> [u8; 16] {
    let mut iv = [0_u8; 16];
    iv[..14].copy_from_slice(session_salt);
    for (target, source) in iv[4..8].iter_mut().zip(ssrc.to_be_bytes()) {
        *target ^= source;
    }
    let index_bytes = packet_index.to_be_bytes();
    for (target, source) in iv[8..14].iter_mut().zip(&index_bytes[2..]) {
        *target ^= source;
    }
    iv
}

fn srtp_gcm_iv(session_salt: [u8; 12], ssrc: u32, roc: u32, sequence_number: u16) -> [u8; 12] {
    let mut iv = session_salt;
    for (target, source) in iv[2..6].iter_mut().zip(ssrc.to_be_bytes()) {
        *target ^= source;
    }
    for (target, source) in iv[6..10].iter_mut().zip(roc.to_be_bytes()) {
        *target ^= source;
    }
    for (target, source) in iv[10..].iter_mut().zip(sequence_number.to_be_bytes()) {
        *target ^= source;
    }
    iv
}

/// RFC 7714 §9.2 SRTCP GCM IV: salt XOR (SSRC at bytes 2..6, SRTCP index at 6..10).
fn srtcp_gcm_iv(session_salt: [u8; 12], ssrc: u32, srtcp_index: u32) -> [u8; 12] {
    let mut iv = session_salt;
    for (target, source) in iv[2..6].iter_mut().zip(ssrc.to_be_bytes()) {
        *target ^= source;
    }
    for (target, source) in iv[6..10].iter_mut().zip(srtcp_index.to_be_bytes()) {
        *target ^= source;
    }
    iv
}

/// Builds and SRTCP-protects an RTCP Receiver Report carrying one report block.
/// The raw Mjolnir transport keeps the fixed eight-byte ONOW receiver header clear,
/// sets the report payload E/S bit before encryption, and appends the eight-byte GCM
/// tag before E|index. AAD is the clear header followed by the first eight ciphertext
/// bytes; the sender SSRC in that clear header selects the nonce context.
#[allow(clippy::too_many_arguments)]
fn protect_srtcp_receiver_report_gcm(
    report: RtcpReportBlock,
    srtcp_index: u32,
    encryption_key: &[u8],
    session_salt: &[u8; 12],
    tag_len: usize,
) -> Vec<u8> {
    let mut packet = Vec::with_capacity(32 + 4 + tag_len);
    packet.push(0x81); // V=2, P=0, RC=1 (one report block)
    packet.push(201); // PT=RR
    packet.extend_from_slice(&7_u16.to_be_bytes()); // length: 8 words - 1
    packet.extend_from_slice(&RTCP_SENDER_SSRC.to_be_bytes());
    packet.extend_from_slice(&report.media_ssrc.to_be_bytes());
    packet.push(report.fraction_lost);
    packet.extend_from_slice(&(report.cumulative_lost as u32).to_be_bytes()[1..]);
    packet.extend_from_slice(&report.highest_sequence.to_be_bytes());
    packet.extend_from_slice(&report.jitter.to_be_bytes());
    packet.extend_from_slice(&0_u32.to_be_bytes()); // LSR
    packet.extend_from_slice(&0_u32.to_be_bytes()); // DLSR

    let e_index = SRTCP_ENCRYPTED_FLAG | (srtcp_index & !SRTCP_ENCRYPTED_FLAG);
    let iv = srtcp_gcm_iv(*session_salt, RTCP_SENDER_SSRC, srtcp_index);
    packet[8] |= 0x80;
    let (_, mut ctr) = aes_gcm_tag_and_ctr(encryption_key, &iv, &[], &[]);
    ctr.apply_keystream(&mut packet[8..]);
    let mut aad = packet[..8].to_vec();
    aad.extend_from_slice(&packet[8..16]);
    let (tag, _) = aes_gcm_tag_and_ctr(encryption_key, &iv, &aad, &packet[8..]);
    packet.extend_from_slice(&tag[..tag_len]);
    packet.extend_from_slice(&e_index.to_be_bytes());
    packet
}

/// Builds a plain (unencrypted) RTCP Receiver Report (RFC 3550 §6.4.1) with one
/// report block for `media_ssrc`. Sent over the `rtcp1` SCTP data channel, which
/// is already encrypted by DTLS, so no SRTCP layer is applied.
fn build_rtcp_receiver_report(sender_ssrc: u32, report: RtcpReportBlock) -> Vec<u8> {
    let mut packet = Vec::with_capacity(32);
    packet.push(0x81); // V=2, P=0, RC=1 (one report block)
    packet.push(201); // PT=RR
    packet.extend_from_slice(&7_u16.to_be_bytes()); // length: 8 words - 1
    packet.extend_from_slice(&sender_ssrc.to_be_bytes());
    packet.extend_from_slice(&report.media_ssrc.to_be_bytes());
    packet.push(report.fraction_lost);
    packet.extend_from_slice(&(report.cumulative_lost as u32).to_be_bytes()[1..]);
    packet.extend_from_slice(&report.highest_sequence.to_be_bytes());
    packet.extend_from_slice(&report.jitter.to_be_bytes());
    packet.extend_from_slice(&0_u32.to_be_bytes()); // LSR
    packet.extend_from_slice(&0_u32.to_be_bytes()); // DLSR
    packet
}

/// Builds a plain RTCP Picture Loss Indication (RFC 4585 §6.3.1) asking the
/// sender of `media_ssrc` for a fresh keyframe.
fn build_rtcp_pli(sender_ssrc: u32, media_ssrc: u32) -> Vec<u8> {
    let mut packet = Vec::with_capacity(12);
    packet.push(0x81); // V=2, P=0, FMT=1 (PLI)
    packet.push(206); // PT=PSFB (payload-specific feedback)
    packet.extend_from_slice(&2_u16.to_be_bytes()); // length: 3 words - 1
    packet.extend_from_slice(&sender_ssrc.to_be_bytes());
    packet.extend_from_slice(&media_ssrc.to_be_bytes());
    packet
}

/// Builds an RFC 4585 §6.2.1 generic NACK for a continuous range of missing
/// extended RTP sequence numbers. Each FCI entry represents its PID plus up to
/// 16 following packets in the bitmask; the packet is bounded to avoid turning
/// a malicious sequence jump into an unbounded control message.
fn build_rtcp_nack(
    sender_ssrc: u32,
    media_ssrc: u32,
    first_missing_index: u64,
    last_missing_index: u64,
) -> Vec<u8> {
    let mut entries = Vec::with_capacity(MAX_NACK_FCI_ENTRIES);
    let mut current = first_missing_index;
    let effective_last = last_missing_index
        .min(first_missing_index.saturating_add((MAX_NACK_PACKET_COUNT.saturating_sub(1)) as u64));
    while current <= effective_last && entries.len() < MAX_NACK_FCI_ENTRIES {
        let pid = current as u16;
        let represented_following = (effective_last - current).min(16) as u16;
        let blp = if represented_following == 16 {
            u16::MAX
        } else {
            ((1_u32 << represented_following) - 1) as u16
        };
        entries.push((pid, blp));
        current = current.saturating_add(17);
    }

    let mut packet = Vec::with_capacity(12 + entries.len() * 4);
    packet.push(0x81); // V=2, P=0, FMT=1 (generic NACK)
    packet.push(205); // PT=RTPFB (transport-layer feedback)
    packet.extend_from_slice(&(2_u16 + entries.len() as u16).to_be_bytes());
    packet.extend_from_slice(&sender_ssrc.to_be_bytes());
    packet.extend_from_slice(&media_ssrc.to_be_bytes());
    for (pid, blp) in entries {
        packet.extend_from_slice(&pid.to_be_bytes());
        packet.extend_from_slice(&blp.to_be_bytes());
    }
    packet
}

fn send_pending_nack(
    feedback: &NvstFeedbackState,
    now: Instant,
    rtc: &mut Rtc,
    channels: NvstInputChannels,
    mjolnir: bool,
    sender_ssrc: u32,
    media_ssrc: u32,
) -> bool {
    let Some(channel) = (if mjolnir {
        Some(channels.control_partial)
    } else {
        channels.rtcp
    }) else {
        return false;
    };
    if rtc.channel(channel).is_none() {
        return false;
    }
    let retry_rtt = mjolnir.then(|| feedback.ping(now).unwrap_or(DEFAULT_NACK_RTT));
    let Some((first, last)) = feedback.take_nack(now, retry_rtt) else {
        return false;
    };
    let admitted = if mjolnir {
        let missing: Vec<u16> = (first..=last).map(|index| index as u16).collect();
        nack_v2(0, &missing)
            .is_some_and(|command| channels.send_partial_control(rtc, &command.encoded()))
    } else {
        channels.send_rtcp(rtc, &build_rtcp_nack(sender_ssrc, media_ssrc, first, last))
    };
    if admitted {
        let format = if mjolnir {
            "private-v2"
        } else {
            "rtcp-generic"
        };
        eprintln!(
            "NVST NACK sent format={format} channel={} mediaSsrc={media_ssrc} missing={first}..={last}",
            channels.label(channel),
        );
    } else {
        feedback.mark_nack_send_failed(first, last);
    }
    admitted
}

fn send_pending_frame_invalidation(
    feedback: &NvstFeedbackState,
    now: Instant,
    rtc: &mut Rtc,
    channels: NvstInputChannels,
) {
    let Some((first, last)) = feedback.frame_invalidation.take() else {
        return;
    };
    if !channels.send_control(rtc, &frame_invalidation_range(first, last, 0).encoded()) {
        feedback.frame_invalidation.restore((first, last));
        return;
    }
    feedback.frame_invalidation.record_sent(now);
    opennow_streamer_protocol::log::log_async(
        "INFO",
        "nvst-rfi",
        &format!("invalidation sent frames={first}..={last}"),
    );
}

fn uses_rtcp_video_feedback(mjolnir: bool, rtcp_channel_open: bool) -> bool {
    !mjolnir && rtcp_channel_open
}

#[derive(Clone)]
struct ReplayWindow {
    highest_index: Option<u64>,
    // Bit N records `highest_index - N`. Words are little-endian by packet age.
    seen: [u64; SRTP_REPLAY_WINDOW_WORDS],
}

impl Default for ReplayWindow {
    fn default() -> Self {
        Self {
            highest_index: None,
            seen: [0; SRTP_REPLAY_WINDOW_WORDS],
        }
    }
}

impl ReplayWindow {
    fn guess_packet_index(&self, sequence_number: u16) -> Result<u64, NvstDropReason> {
        let Some(highest_index) = self.highest_index else {
            return Ok(u64::from(sequence_number));
        };
        let roc = highest_index >> 16;
        let highest_sequence = (highest_index & 0xffff) as u16;
        let delta = i32::from(sequence_number) - i32::from(highest_sequence);
        let guessed_roc = if delta < -32_768 {
            roc.checked_add(1).ok_or(NvstDropReason::ReplayRejected)?
        } else if delta > 32_768 {
            roc.checked_sub(1).ok_or(NvstDropReason::ReplayRejected)?
        } else {
            roc
        };
        Ok((guessed_roc << 16) | u64::from(sequence_number))
    }

    fn check(&self, index: u64) -> Result<(), NvstDropReason> {
        let Some(highest_index) = self.highest_index else {
            return Ok(());
        };
        if index > highest_index {
            return Ok(());
        }
        let age = highest_index - index;
        let Ok(age) = usize::try_from(age) else {
            return Err(NvstDropReason::ReplayRejected);
        };
        if age >= SRTP_REPLAY_WINDOW_PACKETS
            || self.seen[age / u64::BITS as usize] & (1_u64 << (age % u64::BITS as usize)) != 0
        {
            return Err(NvstDropReason::ReplayRejected);
        }
        Ok(())
    }

    fn commit(&mut self, index: u64) {
        match self.highest_index {
            None => {
                self.highest_index = Some(index);
                self.seen.fill(0);
                self.seen[0] = 1;
            }
            Some(highest_index) if index > highest_index => {
                let advance = usize::try_from(index - highest_index).unwrap_or(usize::MAX);
                if advance >= SRTP_REPLAY_WINDOW_PACKETS {
                    self.seen.fill(0);
                } else {
                    let word_shift = advance / u64::BITS as usize;
                    let bit_shift = advance % u64::BITS as usize;
                    for destination in (0..SRTP_REPLAY_WINDOW_WORDS).rev() {
                        self.seen[destination] = if destination < word_shift {
                            0
                        } else {
                            let source = destination - word_shift;
                            let mut shifted = self.seen[source] << bit_shift;
                            if bit_shift != 0 && source > 0 {
                                shifted |=
                                    self.seen[source - 1] >> (u64::BITS as usize - bit_shift);
                            }
                            shifted
                        };
                    }
                }
                self.seen[0] |= 1;
                self.highest_index = Some(index);
            }
            Some(highest_index) => {
                let age = usize::try_from(highest_index - index)
                    .expect("replay age was validated before commit");
                self.seen[age / u64::BITS as usize] |= 1_u64 << (age % u64::BITS as usize);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct NvVideoPacket {
    stream_packet_index: u32,
    frame_index: u32,
    flags: u8,
    fec_current_block: u8,
    fec_last_block: u8,
    is_fec: bool,
}

impl NvVideoPacket {
    /// Reads the Mjolnir video metadata from the `0x4753` ("GS") RTP extension:
    /// a 16-byte little-endian block holding the stream packet index, frame index,
    /// the packet-type nibble (picture data / SOF / EOF), and FEC group
    /// coordinates. The RTP payload starts with the GameStream frame header on an
    /// SOF packet and otherwise continues the H.264 access-unit data directly.
    fn parse<'a>(header: &RtpHeader, payload: &'a [u8]) -> Result<(Self, &'a [u8]), RtpParseError> {
        let Some(extension) = header.gs_video_header else {
            return Err(RtpParseError::MissingNvVideoHeader);
        };
        let packet_word = u32::from_le_bytes(extension[0..4].try_into().expect("length checked"));
        let flags_word = u32::from_le_bytes(extension[8..12].try_into().expect("length checked"));
        let fec_word = u32::from_le_bytes(extension[12..16].try_into().expect("length checked"));
        let multi_fec_blocks = extension[11];
        let fec_percentage = (fec_word >> 4) & 0xff;
        let fec_index = (fec_word >> 12) & 0x3ff;
        let fec_source_packets = (fec_word >> 22) & 0x3ff;
        let packet = Self {
            stream_packet_index: (packet_word >> 8) & STREAM_PACKET_INDEX_MASK,
            frame_index: u32::from_le_bytes(extension[4..8].try_into().expect("length checked")),
            flags: (flags_word & 0x0f) as u8,
            fec_current_block: (multi_fec_blocks >> 4) & 0x03,
            fec_last_block: (multi_fec_blocks >> 6) & 0x03,
            is_fec: fec_percentage != 0 && fec_index >= fec_source_packets,
        };
        Ok((packet, payload))
    }

    fn is_start_of_frame(self) -> bool {
        self.flags & FLAG_SOF != 0 && self.fec_current_block == 0
    }

    fn is_end_of_frame(self) -> bool {
        self.flags & FLAG_EOF != 0 && self.fec_current_block == self.fec_last_block
    }
}

struct VideoAccessUnitAssembler {
    codec: NvstVideoCodec,
    current_frame: Option<u32>,
    first_stream_packet_index: Option<u32>,
    invalid_av1_length_logged: bool,
    first_start_payload_logged: bool,
    first_access_unit_logged: bool,
    bytes: Vec<u8>,
    max_access_unit_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GsFrameHeader {
    frame_type: NvstFrameType,
}

impl GsFrameHeader {
    fn parse(payload: &[u8], header_size: usize) -> Option<Self> {
        let frame_type = match payload {
            [0x47, 0x53, _, value, ..] if header_size >= 4 => {
                NvstFrameType::from_wire(value & 0x0f)
            }
            [0x01 | 0x81, _, _, value, ..] if header_size > 0 => NvstFrameType::from_wire(*value),
            _ => return None,
        };
        Some(Self { frame_type })
    }
}

const MAX_SENDER_EXTENSION_BYTES: usize = 1024;
const MAX_ASSEMBLED_FRAME_PREFIX_BYTES: usize = u8::MAX as usize + 4 + MAX_SENDER_EXTENSION_BYTES;

struct AssembledVideoPayload<'a> {
    bytes: &'a [u8],
    frame_type: Option<NvstFrameType>,
    sender_timing: Option<SenderFrameTiming>,
    expected_access_unit_length: Option<usize>,
}

fn assembled_video_payload(
    codec: NvstVideoCodec,
    payload: &[u8],
) -> Result<AssembledVideoPayload<'_>, NvstDropReason> {
    let invalid = NvstDropReason::MalformedFrameHeader;
    if let [version, header_size, ..] = payload
        && version & 0x7f == 1
        && *header_size != 0
    {
        let header_size = usize::from(*header_size);
        if header_size < 8 || payload.len() < header_size {
            return Err(NvstDropReason::MissingAnnexBStartCode);
        }
        let mut timing = SenderFrameTiming {
            capture_time_us: u32::from_le_bytes(payload[4..8].try_into().expect("header checked")),
            ..SenderFrameTiming::default()
        };
        let mut expected_access_unit_length = None;
        let mut codec_offset = header_size;
        if version & 0x80 != 0 {
            let length = payload
                .get(header_size..header_size + 4)
                .ok_or(invalid.clone())?;
            let length = u32::from_le_bytes(length.try_into().expect("length checked")) as usize;
            if length > MAX_SENDER_EXTENSION_BYTES {
                return Err(invalid);
            }
            codec_offset += 4 + length;
            let mut extensions = payload
                .get(header_size + 4..codec_offset)
                .ok_or(invalid.clone())?;
            while !extensions.is_empty() {
                let header = extensions.get(..4).ok_or(invalid.clone())?;
                let tag = u16::from_le_bytes([header[0], header[1]]);
                let length = usize::from(u16::from_le_bytes([header[2], header[3]]));
                let value = extensions.get(4..4 + length).ok_or(invalid.clone())?;
                match tag {
                    0x200 => timing.sender_paced = Some(*value.first().ok_or(invalid.clone())?),
                    0x201 => {
                        let time = value.get(..8).ok_or(invalid.clone())?;
                        timing.presentation_time_us = Some(u64::from_le_bytes(
                            time.try_into().expect("timestamp length checked"),
                        ));
                    }
                    0x202 => {
                        let length = value.get(..4).ok_or(invalid.clone())?;
                        expected_access_unit_length = Some(u32::from_le_bytes(
                            length.try_into().expect("AU length checked"),
                        ) as usize);
                    }
                    _ => {}
                }
                extensions = &extensions[4 + length..];
            }
        }
        let bytes = &payload[codec_offset..];
        if bytes.is_empty() {
            return Err(invalid);
        }
        return Ok(AssembledVideoPayload {
            bytes,
            frame_type: Some(NvstFrameType::from_wire(payload[3] & 0x0f)),
            sender_timing: Some(timing),
            expected_access_unit_length,
        });
    }
    let bytes =
        video_picture_payload(codec, payload).ok_or(NvstDropReason::MissingAnnexBStartCode)?;
    if bytes.is_empty() {
        return Err(NvstDropReason::MissingAnnexBStartCode);
    }
    Ok(AssembledVideoPayload {
        bytes,
        frame_type: GsFrameHeader::parse(payload, payload.len() - bytes.len())
            .map(|header| header.frame_type),
        sender_timing: None,
        expected_access_unit_length: None,
    })
}

impl VideoAccessUnitAssembler {
    fn new(codec: NvstVideoCodec, max_access_unit_bytes: usize) -> Self {
        Self {
            codec,
            current_frame: None,
            first_stream_packet_index: None,
            invalid_av1_length_logged: false,
            first_start_payload_logged: false,
            first_access_unit_logged: false,
            bytes: Vec::new(),
            max_access_unit_bytes,
        }
    }

    fn reset(&mut self) {
        self.current_frame = None;
        self.first_stream_packet_index = None;
        self.bytes.clear();
    }

    fn push(
        &mut self,
        header: NvVideoPacket,
        timestamp: u32,
        payload: &[u8],
    ) -> Result<Option<EncodedVideoAccessUnit>, NvstDropReason> {
        if header.is_fec {
            return Err(NvstDropReason::Unsupported(
                NvstUnsupportedFeature::FecRepair,
            ));
        }
        if header.is_start_of_frame() {
            self.reset();
            self.current_frame = Some(header.frame_index);
            self.first_stream_packet_index = Some(header.stream_packet_index);
        } else if self.current_frame != Some(header.frame_index) {
            self.reset();
            return Err(NvstDropReason::AwaitingStartOfFrame);
        }

        let mut raw_limit = self
            .max_access_unit_bytes
            .saturating_add(MAX_ASSEMBLED_FRAME_PREFIX_BYTES);
        if self.codec == NvstVideoCodec::Av1 && header.is_end_of_frame() {
            raw_limit = raw_limit.saturating_add(MAX_NVST_VIDEO_PACKET_SIZE);
        }
        let remaining = raw_limit.saturating_sub(self.bytes.len());
        if payload.len() > remaining {
            self.reset();
            return Err(NvstDropReason::AccessUnitTooLarge {
                limit: self.max_access_unit_bytes,
            });
        }
        let final_packet_start = self.bytes.len();
        self.bytes.extend_from_slice(payload);
        if !header.is_end_of_frame() {
            return Ok(None);
        }

        let mut bytes = std::mem::take(&mut self.bytes);
        let parsed = match assembled_video_payload(self.codec, &bytes) {
            Ok(parsed) => parsed,
            Err(reason) => {
                self.reset();
                return Err(reason);
            }
        };
        let frame_header_size = bytes.len() - parsed.bytes.len();
        let frame_type = parsed.frame_type;
        let sender_timing = parsed.sender_timing;
        let expected_access_unit_length = parsed.expected_access_unit_length;
        if !self.first_start_payload_logged {
            self.first_start_payload_logged = true;
            eprintln!(
                "NVST first {} assembled payload: frame={} bytes={} frameHeader={} raw={}",
                self.codec.label(),
                header.frame_index,
                bytes.len(),
                frame_header_size,
                diagnostic_hex(&bytes, 64),
            );
        }
        let legacy_av1 = self.codec == NvstVideoCodec::Av1
            && sender_timing.is_none()
            && bytes.get(1) == Some(&0);
        if legacy_av1 && bytes.first() == Some(&0x01) {
            let reported = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
            let final_header_size = frame_header_size.saturating_sub(final_packet_start);
            if reported > final_header_size && reported <= payload.len() {
                bytes.truncate(final_packet_start + reported);
            } else if !self.invalid_av1_length_logged {
                self.invalid_av1_length_logged = true;
                eprintln!(
                    "NVST AV1 final-packet length hint ignored: reported={reported} frameHeader={final_header_size} available={}",
                    payload.len().saturating_sub(final_header_size),
                );
            }
        }
        let expected_access_unit_length = if legacy_av1 && bytes.first() == Some(&0x81) {
            Some(
                u32::from_le_bytes(bytes[16..20].try_into().expect("legacy header checked"))
                    as usize,
            )
        } else {
            expected_access_unit_length.filter(|length| *length != 0)
        };
        bytes.drain(..frame_header_size);
        if sender_timing.is_none() && bytes.len() > self.max_access_unit_bytes {
            self.reset();
            return Err(NvstDropReason::AccessUnitTooLarge {
                limit: self.max_access_unit_bytes,
            });
        }
        if let Some(reported) = expected_access_unit_length {
            if reported > 0 && reported <= bytes.len() {
                bytes.truncate(reported);
            } else {
                let available = bytes.len();
                self.reset();
                return Err(NvstDropReason::InvalidLastPacketPayloadLength {
                    reported,
                    frame_header_size,
                    available,
                });
            }
        }
        if bytes.len() > self.max_access_unit_bytes {
            self.reset();
            return Err(NvstDropReason::AccessUnitTooLarge {
                limit: self.max_access_unit_bytes,
            });
        }
        strip_trailing_access_unit_delimiter(self.codec, &mut bytes);
        if !self.first_access_unit_logged {
            self.first_access_unit_logged = true;
            eprintln!(
                "NVST first {} access unit: frame={} bytes={} frameType={:?} raw={}",
                self.codec.label(),
                header.frame_index,
                bytes.len(),
                frame_type,
                diagnostic_hex(&bytes, 64),
            );
        }
        self.current_frame = None;
        let first_stream_packet_index = self
            .first_stream_packet_index
            .take()
            .expect("start-of-frame initializes the packet index");
        Ok(Some(EncodedVideoAccessUnit {
            codec: self.codec,
            timestamp,
            frame_index: header.frame_index,
            first_stream_packet_index,
            frame_type,
            sender_timing,
            keyframe: video_access_unit_is_keyframe(
                self.codec,
                &bytes,
                frame_type == Some(NvstFrameType::I),
            ),
            contiguous: true,
            bytes,
        }))
    }
}

fn strip_trailing_access_unit_delimiter(codec: NvstVideoCodec, bytes: &mut Vec<u8>) {
    if codec == NvstVideoCodec::Av1 {
        return;
    }
    let mut offset = 0;
    let mut last_nal = None;
    while let Some((start, prefix_len)) = find_annex_b_start_code(&bytes[offset..]) {
        let start = offset + start;
        let nal_start = start + prefix_len;
        last_nal = Some((start, nal_start));
        offset = nal_start;
    }
    if let Some((start, nal_start)) = last_nal
        && bytes.get(nal_start).is_some_and(|header| match codec {
            NvstVideoCodec::H264 => header & 0x1f == 9,
            NvstVideoCodec::H265 => (header >> 1) & 0x3f == 35,
            NvstVideoCodec::Av1 => false,
        })
    {
        bytes.truncate(start);
    }
}

fn video_picture_payload(codec: NvstVideoCodec, payload: &[u8]) -> Option<&[u8]> {
    match codec {
        NvstVideoCodec::H264 | NvstVideoCodec::H265 => {
            let search_len = payload.len().min(MAX_GS_FRAME_HEADER_BYTES + 4);
            let (offset, _) = find_annex_b_start_code(&payload[..search_len])?;
            Some(&payload[offset..])
        }
        NvstVideoCodec::Av1 => match payload.first()? {
            // Unlike AVC/HEVC, AV1 has no Annex-B start code that can be used
            // to discover this boundary. Use the GFN cloud header sizes seen
            // on the same NVST video track instead of the similarly named but
            // different consumer GameStream extended-header layout.
            0x01 => payload.get(GS_SHORT_FRAME_HEADER_BYTES..),
            0x81 => payload.get(GFN_EXTENDED_FRAME_HEADER_BYTES..),
            _ => None,
        },
    }
}

fn video_access_unit_is_keyframe(
    codec: NvstVideoCodec,
    bytes: &[u8],
    frame_header_hint: bool,
) -> bool {
    if codec == NvstVideoCodec::Av1 {
        return frame_header_hint;
    }
    let mut offset = 0;
    while let Some((start, prefix_len)) = find_annex_b_start_code(&bytes[offset..]) {
        let nal_start = offset + start + prefix_len;
        if let Some(nal_header) = bytes.get(nal_start)
            && match codec {
                NvstVideoCodec::H264 => nal_header & 0x1f == 5,
                NvstVideoCodec::H265 => matches!((nal_header >> 1) & 0x3f, 16..=21),
                NvstVideoCodec::Av1 => false,
            }
        {
            return true;
        }
        offset = nal_start;
    }
    false
}

fn find_annex_b_start_code(bytes: &[u8]) -> Option<(usize, usize)> {
    for (offset, prefix) in bytes.windows(3).enumerate() {
        if prefix == [0, 0, 1] {
            return Some((offset, 3));
        }
        if prefix == [0, 0, 0] && bytes.get(offset + 3) == Some(&1) {
            return Some((offset, 4));
        }
    }
    None
}

struct RtpReorderBuffer {
    next_index: Option<u64>,
    packets: BTreeMap<u64, RtpPacket>,
    max_packets: usize,
    gap_wait: Option<(u64, Instant)>,
}

struct ReorderResult {
    ready: Vec<RtpPacket>,
    nack: Option<(u64, u64)>,
    /// Gaps behind the head of the FEC queue.
    later_nacks: Vec<(u64, u64)>,
    recovery: Option<NvstRecovery>,
    dropped: Option<NvstDropReason>,
    fec_repaired: usize,
}

impl RtpReorderBuffer {
    fn new(max_packets: usize) -> Self {
        Self {
            next_index: None,
            packets: BTreeMap::new(),
            max_packets,
            gap_wait: None,
        }
    }

    fn reset(&mut self) {
        self.next_index = None;
        self.packets.clear();
        self.gap_wait = None;
    }

    fn push(&mut self, packet: RtpPacket, now: Instant) -> ReorderResult {
        let index = packet.index;
        let next_index = *self.next_index.get_or_insert(index);
        if index < next_index {
            return ReorderResult {
                ready: Vec::new(),
                nack: None,
                later_nacks: Vec::new(),
                recovery: None,
                dropped: Some(NvstDropReason::StaleRtpPacket { index }),
                fec_repaired: 0,
            };
        }
        if self.packets.contains_key(&index) {
            return ReorderResult {
                ready: Vec::new(),
                nack: None,
                later_nacks: Vec::new(),
                recovery: None,
                dropped: Some(NvstDropReason::DuplicateRtpPacket { index }),
                fec_repaired: 0,
            };
        }

        let buffered_before = self.packets.len();
        let mut recovery = None;
        if buffered_before == 0 && index.saturating_sub(next_index) >= self.max_packets as u64 {
            recovery = Some(NvstRecovery::PacketGap {
                first_missing_index: next_index,
                last_missing_index: index - 1,
            });
            self.next_index = Some(index);
            self.gap_wait = None;
        }
        self.packets.insert(index, packet);
        self.drain(now, recovery)
    }

    fn poll_deadline(&mut self, now: Instant) -> ReorderResult {
        self.drain(now, None)
    }

    fn drain(&mut self, now: Instant, mut recovery: Option<NvstRecovery>) -> ReorderResult {
        let mut ready = Vec::new();
        let mut nack = None;
        loop {
            while let Some(next) = self.next_index {
                let Some(packet) = self.packets.remove(&next) else {
                    break;
                };
                ready.push(packet);
                self.next_index = Some(next + 1);
            }

            let Some((&first_available, _)) = self.packets.first_key_value() else {
                self.gap_wait = None;
                break;
            };
            let expected = self.next_index.expect("next index remains initialized");
            debug_assert!(first_available > expected);

            // Only NACK sequence numbers that are genuinely absent. Using the
            // newest packet index as the range end also requested every packet
            // already held in the reorder map, causing duplicate retransmission
            // bursts that competed with live video traffic.
            nack = Some((expected, first_available.saturating_sub(1)));
            let gap_started = match self.gap_wait {
                Some((waiting_for, started)) if waiting_for == expected => started,
                _ => {
                    self.gap_wait = Some((expected, now));
                    now
                }
            };
            let gap_exceeded_window = first_available.saturating_sub(expected)
                >= self.max_packets as u64
                || self.packets.len() >= self.max_packets;
            let gap_timed_out =
                now.saturating_duration_since(gap_started) >= MJOLNIR_REORDER_DEQUEUE_TIMEOUT;
            if !gap_exceeded_window && !gap_timed_out {
                break;
            }

            recovery = Some(NvstRecovery::PacketGap {
                first_missing_index: expected,
                last_missing_index: first_available - 1,
            });
            ready.clear();
            self.next_index = Some(first_available);
            self.gap_wait = None;
            nack = None;
        }
        ReorderResult {
            ready,
            nack,
            later_nacks: Vec::new(),
            recovery,
            dropped: None,
            fec_repaired: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FecPacketLayout {
    frame_index: u32,
    block_index: u8,
    last_block_index: u8,
    shard_index: usize,
    data_shards: usize,
    parity_shards: usize,
}

impl FecPacketLayout {
    fn from_packet(packet: &RtpPacket) -> Option<Self> {
        let extension = packet.header.gs_video_header?;
        let frame_index = u32::from_le_bytes(extension[4..8].try_into().ok()?);
        let fec_word = u32::from_le_bytes(extension[12..16].try_into().ok()?);
        let repair_percent = usize::try_from((fec_word >> 4) & 0xff).ok()?;
        let shard_index = usize::try_from((fec_word >> 12) & 0x3ff).ok()?;
        let data_shards = usize::try_from((fec_word >> 22) & 0x3ff).ok()?;
        if data_shards == 0 || repair_percent == 0 {
            return None;
        }
        let parity_shards = data_shards.saturating_mul(repair_percent).div_ceil(100);
        let total_shards = data_shards.checked_add(parity_shards)?;
        if parity_shards == 0 || shard_index >= total_shards || total_shards > 1_023 {
            return None;
        }
        Some(Self {
            frame_index,
            block_index: (extension[11] >> 4) & 0x03,
            last_block_index: (extension[11] >> 6) & 0x03,
            shard_index,
            data_shards,
            parity_shards,
        })
    }
}

#[derive(Clone)]
struct FecBlock {
    layout: FecPacketLayout,
    base_index: u64,
    shards: Vec<Option<RtpPacket>>,
    repair_failed: bool,
    /// When its first packet arrived or, for a block that fills a hole, the first block behind it.
    arrived_at: Instant,
    /// When a later block arrived or reconstruction failed: the start of its NACK wait.
    stalled_since: Option<Instant>,
}

struct Gf256Tables {
    exponent: [u8; 512],
    logarithm: [u8; 256],
}

fn gf256_tables() -> &'static Gf256Tables {
    static TABLES: OnceLock<Gf256Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        // NVIDIA's GameStream FEC uses GF(2^8) with primitive polynomial 0x11d.
        let mut exponent = [0_u8; 512];
        let mut logarithm = [0_u8; 256];
        let mut value = 1_u16;
        for (power, slot) in exponent.iter_mut().take(255).enumerate() {
            *slot = value as u8;
            logarithm[value as usize] = power as u8;
            value <<= 1;
            if value & 0x100 != 0 {
                value ^= 0x11d;
            }
        }
        let mut power = 255;
        while power < exponent.len() {
            exponent[power] = exponent[power - 255];
            power += 1;
        }
        Gf256Tables {
            exponent,
            logarithm,
        }
    })
}

fn gf256_multiply(left: u8, right: u8) -> u8 {
    if left == 0 || right == 0 {
        return 0;
    }
    let tables = gf256_tables();
    tables.exponent[usize::from(tables.logarithm[left as usize])
        + usize::from(tables.logarithm[right as usize])]
}

fn gf256_inverse(value: u8) -> Option<u8> {
    (value != 0).then(|| {
        let tables = gf256_tables();
        tables.exponent[255 - usize::from(tables.logarithm[value as usize])]
    })
}

fn gf256_axpy(destination: &mut [u8], source: &[u8], coefficient: u8) {
    debug_assert_eq!(destination.len(), source.len());
    if coefficient == 0 {
        return;
    }
    if coefficient == 1 {
        for (destination, source) in destination.iter_mut().zip(source) {
            *destination ^= *source;
        }
        return;
    }
    for (destination, source) in destination.iter_mut().zip(source) {
        *destination ^= gf256_multiply(coefficient, *source);
    }
}

fn gf256_scale(bytes: &mut [u8], coefficient: u8) {
    if coefficient == 1 {
        return;
    }
    for byte in bytes {
        *byte = gf256_multiply(*byte, coefficient);
    }
}

fn nvst_cauchy_coefficient(
    data_index: usize,
    parity_index: usize,
    parity_shards: usize,
) -> Option<u8> {
    let data_coordinate = u8::try_from(parity_shards.checked_add(data_index)?).ok()?;
    let parity_coordinate = u8::try_from(parity_index).ok()?;
    gf256_inverse(data_coordinate ^ parity_coordinate)
}

/// Reconstructs GameStream's systematic Cauchy Reed-Solomon data shards. Common generic Reed-
/// Solomon crates use a different Vandermonde generator matrix; feeding NVIDIA parity to one
/// produces mathematically valid but corrupt H.264 packets.
fn reconstruct_nvst_cauchy_data(
    shards: &mut [Option<Vec<u8>>],
    data_shards: usize,
    parity_shards: usize,
    shard_len: usize,
) -> Result<(), NvstDropReason> {
    if data_shards == 0
        || parity_shards == 0
        || data_shards + parity_shards > u8::MAX as usize
        || shards.len() != data_shards + parity_shards
    {
        return Err(NvstDropReason::Unsupported(
            NvstUnsupportedFeature::FecRepair,
        ));
    }
    let missing = shards[..data_shards]
        .iter()
        .enumerate()
        .filter_map(|(index, shard)| shard.is_none().then_some(index))
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(());
    }
    let parity_rows = shards[data_shards..]
        .iter()
        .enumerate()
        .filter_map(|(index, shard)| shard.is_some().then_some(index))
        .take(missing.len())
        .collect::<Vec<_>>();
    if parity_rows.len() != missing.len() {
        return Err(NvstDropReason::Unsupported(
            NvstUnsupportedFeature::FecRepair,
        ));
    }

    let mut matrix = parity_rows
        .iter()
        .map(|&parity_index| {
            missing
                .iter()
                .map(|&data_index| {
                    nvst_cauchy_coefficient(data_index, parity_index, parity_shards).ok_or(
                        NvstDropReason::Unsupported(NvstUnsupportedFeature::FecRepair),
                    )
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut recovered = parity_rows
        .iter()
        .map(|&parity_index| {
            let mut bytes = shards[data_shards + parity_index]
                .as_ref()
                .expect("selected parity shard is present")
                .clone();
            bytes.resize(shard_len, 0);
            bytes
        })
        .collect::<Vec<_>>();

    for (row, &parity_index) in parity_rows.iter().enumerate() {
        for (data_index, known) in shards[..data_shards].iter().enumerate() {
            let Some(known) = known.as_ref() else {
                continue;
            };
            let coefficient = nvst_cauchy_coefficient(data_index, parity_index, parity_shards)
                .ok_or(NvstDropReason::Unsupported(
                    NvstUnsupportedFeature::FecRepair,
                ))?;
            let known_len = known.len().min(shard_len);
            gf256_axpy(
                &mut recovered[row][..known_len],
                &known[..known_len],
                coefficient,
            );
        }
    }

    // Reduce the missing-data coefficient matrix to identity while applying the same row
    // operations to whole packet shards.
    for column in 0..missing.len() {
        let pivot = (column..missing.len())
            .find(|&row| matrix[row][column] != 0)
            .ok_or(NvstDropReason::Unsupported(
                NvstUnsupportedFeature::FecRepair,
            ))?;
        matrix.swap(column, pivot);
        recovered.swap(column, pivot);
        let inverse = gf256_inverse(matrix[column][column]).ok_or(NvstDropReason::Unsupported(
            NvstUnsupportedFeature::FecRepair,
        ))?;
        gf256_scale(&mut matrix[column][column..], inverse);
        gf256_scale(&mut recovered[column], inverse);
        for row in 0..missing.len() {
            if row == column {
                continue;
            }
            let coefficient = matrix[row][column];
            if coefficient == 0 {
                continue;
            }
            let (target_matrix, pivot_matrix) = if row < column {
                let (before, after) = matrix.split_at_mut(column);
                (&mut before[row], &after[0])
            } else {
                let (before, after) = matrix.split_at_mut(row);
                (&mut after[0], &before[column])
            };
            gf256_axpy(
                &mut target_matrix[column..],
                &pivot_matrix[column..],
                coefficient,
            );
            let (target_shard, pivot_shard) = if row < column {
                let (before, after) = recovered.split_at_mut(column);
                (&mut before[row], &after[0])
            } else {
                let (before, after) = recovered.split_at_mut(row);
                (&mut after[0], &before[column])
            };
            gf256_axpy(target_shard, pivot_shard, coefficient);
        }
    }

    for (data_index, bytes) in missing.into_iter().zip(recovered) {
        shards[data_index] = Some(bytes);
    }
    Ok(())
}

impl FecBlock {
    fn new(layout: FecPacketLayout, packet_index: u64, now: Instant) -> Self {
        let total = layout.data_shards + layout.parity_shards;
        Self {
            layout,
            base_index: packet_index.saturating_sub(layout.shard_index as u64),
            shards: (0..total).map(|_| None).collect(),
            repair_failed: false,
            arrived_at: now,
            stalled_since: None,
        }
    }

    fn matches(&self, layout: FecPacketLayout, packet_index: u64) -> bool {
        self.layout.frame_index == layout.frame_index
            && self.layout.block_index == layout.block_index
            && self.layout.last_block_index == layout.last_block_index
            && self.layout.data_shards == layout.data_shards
            && self.layout.parity_shards == layout.parity_shards
            && self.base_index == packet_index.saturating_sub(layout.shard_index as u64)
    }

    fn missing_data_range(&self) -> Option<(u64, u64)> {
        let first = self.shards[..self.layout.data_shards]
            .iter()
            .position(Option::is_none)?;
        let last = self.shards[..self.layout.data_shards]
            .iter()
            .rposition(Option::is_none)
            .unwrap_or(first);
        Some((
            self.base_index + first as u64,
            self.base_index + last as u64,
        ))
    }

    fn first_missing_data_run(&self) -> Option<(u64, u64)> {
        let first = self.shards[..self.layout.data_shards]
            .iter()
            .position(Option::is_none)?;
        let length = self.shards[first..self.layout.data_shards]
            .iter()
            .take_while(|shard| shard.is_none())
            .count();
        Some((
            self.base_index + first as u64,
            self.base_index + first as u64 + length.saturating_sub(1) as u64,
        ))
    }

    /// The leading missing data runs that, once retransmitted, let the block be reconstructed.
    fn missing_runs_to_complete(&self) -> Vec<(u64, u64)> {
        let present = self.shards.iter().flatten().count();
        let mut shortfall = self.layout.data_shards.saturating_sub(present);
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for shard in (0..self.layout.data_shards).filter(|&shard| self.shards[shard].is_none()) {
            let index = self.base_index + shard as u64;
            match runs.last_mut() {
                Some((_, last)) if *last + 1 == index => *last = index,
                _ if shortfall == 0 => break,
                _ => runs.push((index, index)),
            }
            shortfall = shortfall.saturating_sub(1);
        }
        runs
    }

    fn insert(&mut self, layout: FecPacketLayout, packet: RtpPacket) -> Option<NvstDropReason> {
        let slot = &mut self.shards[layout.shard_index];
        if slot.is_some() {
            return Some(NvstDropReason::DuplicateRtpPacket {
                index: packet.index,
            });
        }
        *slot = Some(packet);
        // A newly arrived data or parity shard can make a previously failed reconstruction
        // solvable. Permit one new attempt, but do not spin on every unrelated packet.
        self.repair_failed = false;
        None
    }

    fn has_enough_shards(&self) -> bool {
        self.shards.iter().filter(|shard| shard.is_some()).count() >= self.layout.data_shards
    }

    /// Whether this block opens a frame that ends a loss episode, read from the frame header
    /// in the frame's first packet.
    fn opens_recovery_frame(&self) -> bool {
        self.layout.block_index == 0
            && self.shards[0]
                .as_ref()
                .and_then(|packet| packet.header.payload(&packet.plaintext).ok())
                .is_some_and(|payload| {
                    matches!(payload, [version, _, _, kind, ..] if version & 0x7f == 1
                        && NvstFrameType::from_wire(kind & 0x0f).clears_invalidation())
                })
    }

    fn finish(mut self, shard_len: usize) -> Result<(Vec<RtpPacket>, usize), NvstDropReason> {
        // Copies keep the frame's own timestamp, also for the packets rebuilt from them.
        let own = self
            .shards
            .iter()
            .flatten()
            .find(|packet| packet.origin != RtpPacketOrigin::Retransmitted)
            .map(|packet| packet.header.timestamp);
        for packet in self
            .shards
            .iter_mut()
            .flatten()
            .filter(|packet| packet.origin == RtpPacketOrigin::Retransmitted)
        {
            packet.header.timestamp = own.unwrap_or(packet.header.timestamp);
            packet.plaintext[4..8].copy_from_slice(&packet.header.timestamp.to_be_bytes());
        }
        let missing_data = self.shards[..self.layout.data_shards]
            .iter()
            .filter(|shard| shard.is_none())
            .count();
        if missing_data == 0 {
            return Ok((
                self.shards[..self.layout.data_shards]
                    .iter_mut()
                    .filter_map(Option::take)
                    .collect(),
                0,
            ));
        }

        if self
            .shards
            .iter()
            .flatten()
            .any(|packet| packet.plaintext.len() > shard_len)
        {
            return Err(NvstDropReason::Unsupported(
                NvstUnsupportedFeature::FecRepair,
            ));
        }
        // The RTP envelope is transport framing, not protected video data. A received parity
        // packet therefore provides an equally valid envelope template. This matters for the
        // common 1-data/2-parity layout: if that one data packet is lost, parity is all we have
        // and the block is still fully recoverable.
        let template = self
            .shards
            .iter()
            .flatten()
            .next()
            .ok_or(NvstDropReason::Unsupported(
                NvstUnsupportedFeature::FecRepair,
            ))?;
        let template_header = template.header;
        let mut shard_bytes = self
            .shards
            .iter()
            .map(|shard| {
                shard.as_ref().map(|packet| {
                    let mut bytes = packet.plaintext.clone();
                    bytes.resize(shard_len, 0);
                    bytes
                })
            })
            .collect::<Vec<_>>();
        reconstruct_nvst_cauchy_data(
            &mut shard_bytes,
            self.layout.data_shards,
            self.layout.parity_shards,
            shard_len,
        )?;

        let extension_start = template_header
            .payload_offset
            .checked_sub(NV_VIDEO_PACKET_LEN)
            .ok_or(NvstDropReason::MalformedRtp(
                RtpParseError::InvalidExtensionLength,
            ))?;
        let template_rtp_envelope = template.plaintext[..extension_start].to_vec();
        for (index, shard) in shard_bytes[..self.layout.data_shards]
            .iter_mut()
            .enumerate()
        {
            if self.shards[index].is_some() {
                continue;
            }
            let plaintext = shard.as_mut().ok_or(NvstDropReason::Unsupported(
                NvstUnsupportedFeature::FecRepair,
            ))?;
            if plaintext.len() < extension_start + NV_VIDEO_PACKET_LEN {
                return Err(NvstDropReason::MalformedRtp(
                    RtpParseError::InvalidExtensionLength,
                ));
            }
            let sequence = (self.base_index + index as u64) as u16;
            // A parity packet has its own valid RTP envelope, so those bytes are not necessarily
            // the raw Reed-Solomon parity of the data-packet envelopes. Moonlight restores the
            // recovered RTP header from a received packet before consuming NV_VIDEO_PACKET. Do
            // the equivalent here, including the GS extension profile/length that our strict RTP
            // parser validates. The NVIDIA metadata and encoded payload remain FEC output.
            plaintext[..extension_start].copy_from_slice(&template_rtp_envelope);
            plaintext[2..4].copy_from_slice(&sequence.to_be_bytes());
            plaintext[extension_start + 4..extension_start + 8]
                .copy_from_slice(&self.layout.frame_index.to_le_bytes());
            plaintext[extension_start + 11] =
                (self.layout.last_block_index << 6) | (self.layout.block_index << 4);
            let header = RtpHeader::parse(plaintext).map_err(NvstDropReason::MalformedRtp)?;
            let flags = header.gs_video_header.ok_or(NvstDropReason::MalformedRtp(
                RtpParseError::MissingNvVideoHeader,
            ))?[8]
                & 0x0f;
            let invalid_flags = flags & !(FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA) != 0;
            if invalid_flags {
                return Err(NvstDropReason::Unsupported(
                    NvstUnsupportedFeature::FecRepair,
                ));
            }
            let recovered = RtpPacket {
                index: self.base_index + index as u64,
                header,
                plaintext: std::mem::take(plaintext),
                origin: RtpPacketOrigin::RecoveredData,
            };
            // Do not validate the reconstructed FEC word. NVIDIA's reference-compatible
            // receivers explicitly exclude fecInfo from recovered-packet validation because
            // it is transport metadata and can differ in a valid repaired data shard. The
            // frame and multi-FEC block coordinates above are restored from the already
            // authenticated block, just like the RTP envelope. Requiring fecInfo to describe
            // a data shard caused every real cloud repair to be rejected even though the H.264
            // payload had been reconstructed successfully.
            self.shards[index] = Some(recovered);
        }
        Ok((
            self.shards[..self.layout.data_shards]
                .iter_mut()
                .filter_map(Option::take)
                .collect(),
            missing_data,
        ))
    }
}

struct FecReorderBuffer {
    blocks: BTreeMap<u64, FecBlock>,
    completed_through: Option<u64>,
    /// How much longer than `MJOLNIR_REORDER_DEQUEUE_TIMEOUT` a gap is held for its
    /// retransmission, set by the receiver. See `overdue`.
    grace: Duration,
    /// A loss episode is open: frames are withheld until a recovery frame. Set by the receiver.
    recovering: bool,
    shard_len: usize,
}

impl FecReorderBuffer {
    fn new(video_packet_size: usize) -> Self {
        Self {
            blocks: BTreeMap::new(),
            completed_through: None,
            grace: Duration::ZERO,
            recovering: false,
            shard_len: video_packet_size + NVST_FEC_RTP_HEADER_ALLOWANCE,
        }
    }

    fn reset(&mut self) {
        self.blocks.clear();
        self.completed_through = None;
    }

    fn push(&mut self, packet: RtpPacket, layout: FecPacketLayout, now: Instant) -> ReorderResult {
        let packet_base = packet.index.saturating_sub(layout.shard_index as u64);
        if self
            .completed_through
            .is_some_and(|completed_through| packet.index < completed_through)
        {
            return ReorderResult {
                ready: Vec::new(),
                nack: None,
                later_nacks: Vec::new(),
                recovery: None,
                dropped: None,
                fec_repaired: 0,
            };
        }
        let created = !self.blocks.contains_key(&packet_base);
        let block = self
            .blocks
            .entry(packet_base)
            .or_insert_with(|| FecBlock::new(layout, packet.index, now));
        if !block.matches(layout, packet.index) {
            return ReorderResult {
                ready: Vec::new(),
                nack: None,
                later_nacks: Vec::new(),
                recovery: None,
                dropped: Some(NvstDropReason::Unsupported(
                    NvstUnsupportedFeature::FecRepair,
                )),
                fec_repaired: 0,
            };
        }
        let dropped = block.insert(layout, packet);
        if dropped.is_some() {
            return ReorderResult {
                ready: Vec::new(),
                nack: None,
                later_nacks: Vec::new(),
                recovery: None,
                dropped,
                fec_repaired: 0,
            };
        }

        let later_nacks = if created {
            self.start_gap_waits(packet_base, now)
        } else {
            Vec::new()
        };
        let mut result = self.poll_deadline(now);
        result.later_nacks = later_nacks;
        result
    }

    /// How long the head gap is held. The extra wait for its retransmission lasts only while the
    /// frames it would release at once fit the smallest media queue behind the receiver.
    fn hold(&self) -> Duration {
        let held_frames = self
            .blocks
            .values()
            .filter(|block| block.layout.block_index == block.layout.last_block_index)
            .count();
        if held_frames < MAX_HELD_FRAMES {
            MJOLNIR_REORDER_DEQUEUE_TIMEOUT + self.grace
        } else {
            MJOLNIR_REORDER_DEQUEUE_TIMEOUT
        }
    }

    /// The frame after the head gap, once the gap has waited the usual 52 ms but is still held
    /// for its retransmission.
    fn overdue(&self, now: Instant) -> Option<u32> {
        let (&base, head) = self.blocks.first_key_value()?;
        let between_blocks = self
            .completed_through
            .is_some_and(|expected| base > expected);
        let since = if between_blocks {
            head.arrived_at
        } else {
            head.stalled_since?
        };
        let lost_head = !between_blocks || head.layout.block_index > 0;
        (now.saturating_duration_since(since) >= MJOLNIR_REORDER_DEQUEUE_TIMEOUT)
            .then_some(head.layout.frame_index.saturating_add(u32::from(lost_head)))
    }

    /// Whether the head gap should stop waiting because a complete frame that ends the loss
    /// episode is buffered behind it. Nothing in front of that frame can be shown once it is
    /// decoded. Only once a recovery frame has been asked for, so an I-frame that merely
    /// follows a fresh gap does not cut its retransmission short.
    fn recovery_frame_ready(&self, waited: Duration) -> bool {
        if !self.recovering && waited < MJOLNIR_REORDER_DEQUEUE_TIMEOUT {
            return false;
        }
        let mut awaited = None;
        for (&base, block) in &self.blocks {
            let layout = block.layout;
            let continues = awaited == Some((layout.frame_index, layout.block_index, base));
            awaited = None;
            if !(continues || block.opens_recovery_frame())
                || !block.has_enough_shards()
                || block.repair_failed
            {
                continue;
            }
            if layout.block_index == layout.last_block_index {
                return true;
            }
            awaited = Some((
                layout.frame_index,
                layout.block_index + 1,
                block.base_index + block.shards.len() as u64,
            ));
        }
        false
    }

    /// A packet from a new block proves that what earlier blocks lack was lost, not delayed.
    /// Their NACK waits start now and run side by side. Returns the gaps to request.
    fn start_gap_waits(&mut self, new_base: u64, now: Instant) -> Vec<(u64, u64)> {
        let mut nacks = Vec::new();
        let mut expected = self.completed_through;
        for block in self.blocks.range_mut(..new_base).map(|(_, block)| block) {
            if block.stalled_since.is_none() {
                block.stalled_since = Some(now);
                nacks.append(&mut block.missing_runs_to_complete());
            }
            expected = Some(block.base_index + block.shards.len() as u64);
        }
        if let Some(expected) = expected
            && new_base > expected
            && new_base - expected < MAX_REORDER_WINDOW as u64
        {
            nacks.push((expected, new_base - 1));
        }
        // A block that fills a hole was overtaken when the first block behind it arrived.
        let overtaken_at = self
            .blocks
            .range(new_base + 1..)
            .map(|(_, block)| block.arrived_at)
            .min();
        if let (Some(overtaken_at), Some(block)) = (overtaken_at, self.blocks.get_mut(&new_base)) {
            block.arrived_at = overtaken_at;
            block.stalled_since = Some(overtaken_at);
        }
        nacks
    }

    /// Reports at most one discontinuity per call, after the packets completed ahead of it.
    /// Waits overlap, so the caller polls again while a call makes progress.
    fn poll_deadline(&mut self, now: Instant) -> ReorderResult {
        let mut result = ReorderResult {
            ready: Vec::new(),
            nack: None,
            later_nacks: Vec::new(),
            recovery: None,
            dropped: None,
            fec_repaired: 0,
        };
        while let Some((&base, head)) = self.blocks.first_key_value() {
            if let Some(expected) = self.completed_through
                && base > expected
            {
                let waited = now.saturating_duration_since(head.arrived_at);
                if waited < self.hold()
                    && base.saturating_sub(expected) < MAX_REORDER_WINDOW as u64
                    && self.blocks.len() < MAX_PENDING_FEC_BLOCKS
                    && !self.recovery_frame_ready(waited)
                {
                    // In the extra wait the request has expired. A new one could not be
                    // answered in time and would only have the packets sent twice.
                    result.nack =
                        (waited < MJOLNIR_REORDER_DEQUEUE_TIMEOUT).then_some((expected, base - 1));
                    break;
                }
                if result.recovery.is_some() || !result.ready.is_empty() {
                    break;
                }
                result.recovery = Some(NvstRecovery::PacketGap {
                    first_missing_index: expected,
                    last_missing_index: base - 1,
                });
                self.completed_through = Some(base);
                continue;
            }

            if head.has_enough_shards() && !head.repair_failed {
                let completed = self
                    .blocks
                    .remove(&base)
                    .expect("head FEC block is present");
                let completed_through =
                    base + (completed.layout.data_shards + completed.layout.parity_shards) as u64;
                // Only reconstruction can fail. Healthy blocks move their RTP
                // buffers straight to assembly without copying the video payload.
                let repair_backup = completed.missing_data_range().map(|_| completed.clone());
                match completed.finish(self.shard_len) {
                    Ok((mut ready, repaired)) => {
                        result.ready.append(&mut ready);
                        result.fec_repaired += repaired;
                        self.completed_through = Some(completed_through);
                        continue;
                    }
                    Err(reason) => {
                        let mut pending = repair_backup.expect("failed repair has missing data");
                        pending.repair_failed = true;
                        pending.stalled_since = Some(now);
                        let (first_missing, last_missing) = pending
                            .first_missing_data_run()
                            .expect("failed FEC reconstruction has missing data");
                        eprintln!(
                            "NVST FEC reconstruction deferred to NACK: frame={} block={}/{} data={} parity={} missing={}..={} reason={reason:?}",
                            pending.layout.frame_index,
                            pending.layout.block_index,
                            pending.layout.last_block_index,
                            pending.layout.data_shards,
                            pending.layout.parity_shards,
                            first_missing,
                            last_missing,
                        );
                        self.blocks.insert(base, pending);
                        result.nack = Some((first_missing, last_missing));
                        break;
                    }
                }
            }

            // A later block proves that the head block has stopped arriving normally. Ask for
            // the first contiguous missing run and retain all subsequent blocks while the
            // retransmission is in flight.
            let Some(stalled_since) = head.stalled_since else {
                break;
            };
            let block_span = self
                .blocks
                .last_key_value()
                .map_or(0, |(&last_base, _)| last_base.saturating_sub(base));
            let waited = now.saturating_duration_since(stalled_since);
            if waited < self.hold()
                && block_span < MAX_REORDER_WINDOW as u64
                && self.blocks.len() < MAX_PENDING_FEC_BLOCKS
                && !self.recovery_frame_ready(waited)
            {
                if waited < MJOLNIR_REORDER_DEQUEUE_TIMEOUT {
                    result.nack = head.first_missing_data_run();
                }
                break;
            }
            if result.recovery.is_some() || !result.ready.is_empty() {
                break;
            }

            let failed = self
                .blocks
                .remove(&base)
                .expect("head FEC block is present");
            let (first_missing_index, last_missing_index) = failed
                .missing_data_range()
                .expect("an incomplete FEC block has missing data");
            result.recovery = Some(NvstRecovery::PacketGap {
                first_missing_index,
                last_missing_index,
            });
            self.completed_through =
                Some(base + (failed.layout.data_shards + failed.layout.parity_shards) as u64);
            // Emit any complete successors after the assembler has been marked discontinuous.
        }
        result
    }
}

/// Sends periodic SRTCP Receiver Reports so the peer keeps the video flowing.
/// The official client maintains an SRTCP session (hook captures show the 0x03/0x05
/// KDF labels); without any receiver feedback the server stops video after an
/// initial burst. Only the GCM profiles are supported (the active Mjolnir policy).
struct SrtcpSender {
    encryption_key: SrtcpKey,
    session_salt: [u8; 12],
    tag_len: usize,
    next_index: u32,
    last_sent: Option<Instant>,
}

enum SrtcpKey {
    Aes128([u8; 16]),
    Aes256([u8; 32]),
}

impl SrtcpKey {
    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Aes128(key) => key,
            Self::Aes256(key) => key,
        }
    }
}

impl SrtcpSender {
    fn from_material(material: &NvstSrtpMaterial) -> Option<Self> {
        let (encryption_key, session_salt, tag_len) = match material {
            NvstSrtpMaterial::AeadAes128Gcm {
                master_key,
                master_salt,
                authentication_tag_len,
            } => (
                SrtcpKey::Aes128(derive_aes128_cm_key::<16>(
                    master_key,
                    master_salt,
                    GFN_SRTCP_KEY_LABEL,
                )),
                derive_aes128_cm_key::<12>(master_key, master_salt, GFN_SRTCP_SALT_LABEL),
                *authentication_tag_len,
            ),
            NvstSrtpMaterial::AeadAes256Gcm {
                master_key,
                master_salt,
                authentication_tag_len,
            } => (
                SrtcpKey::Aes256(derive_aes_cm_key::<32>(
                    master_key,
                    master_salt,
                    GFN_SRTCP_KEY_LABEL,
                )),
                derive_aes_cm_key::<12>(master_key, master_salt, GFN_SRTCP_SALT_LABEL),
                *authentication_tag_len,
            ),
            _ => return None,
        };
        Some(Self {
            encryption_key,
            session_salt,
            tag_len,
            next_index: 0,
            last_sent: None,
        })
    }

    /// Returns an SRTCP Receiver Report to send once per interval, after the media
    /// SSRC is known. Returns `None` when it is not yet time or nothing to report on.
    fn poll_receiver_report(
        &mut self,
        report: Option<RtcpReportBlock>,
        now: Instant,
    ) -> Option<Vec<u8>> {
        let report = report?;
        if let Some(last) = self.last_sent
            && now.duration_since(last) < SRTCP_RR_INTERVAL
        {
            return None;
        }
        self.last_sent = Some(now);
        let index = self.next_index;
        self.next_index = self.next_index.wrapping_add(1);
        Some(protect_srtcp_receiver_report_gcm(
            report,
            index,
            self.encryption_key.as_bytes(),
            &self.session_salt,
            self.tag_len,
        ))
    }
}

/// Stateful, non-blocking NVST video receiver. `process_datagram` is deterministic and testable;
/// `spawn_nvst_udp_receiver` below is a thin UDP/thread wrapper for the production path.
pub struct NvstVideoReceiver {
    config: NvstVideoConfig,
    srtp: SrtpReceiver,
    srtcp: Option<SrtcpSender>,
    reorder: RtpReorderBuffer,
    fec_reorder: FecReorderBuffer,
    assembler: VideoAccessUnitAssembler,
    last_stream_packet_index: Option<u32>,
    next_frame_contiguous: bool,
    state: NvstReceiverState,
    bound_ssrc: Option<u32>,
    highest_sequence_received: u32,
    authenticated_packets: u64,
    fec_packets: u64,
    fec_repaired_packets: u64,
    frames_emitted: u64,
    replay_rejections: u64,
    unprotected_retransmissions: u64,
    stale_packets: u64,
    recovered_retransmissions: u64,
    packet_gap_recoveries: u64,
    timeout_origin: Instant,
    last_authenticated_packet: Option<Instant>,
    initial_timeout_pending: bool,
    frame_progress: FrameProgressWatchdog,
    frame_invalidation: FrameInvalidation,
}

impl NvstVideoReceiver {
    pub fn new(config: NvstVideoConfig) -> Self {
        let srtp = SrtpReceiver::from_material(&config.srtp);
        let srtcp = (!config.rtcp_on_sctp)
            .then(|| SrtcpSender::from_material(&config.srtp))
            .flatten();
        let reorder = RtpReorderBuffer::new(config.reorder_window_packets);
        let fec_reorder = FecReorderBuffer::new(config.video_packet_size);
        let assembler = VideoAccessUnitAssembler::new(config.codec, config.max_access_unit_bytes);
        Self {
            config,
            srtp,
            srtcp,
            reorder,
            fec_reorder,
            assembler,
            last_stream_packet_index: None,
            next_frame_contiguous: true,
            state: NvstReceiverState::Running,
            bound_ssrc: None,
            highest_sequence_received: 0,
            authenticated_packets: 0,
            fec_packets: 0,
            fec_repaired_packets: 0,
            frames_emitted: 0,
            replay_rejections: 0,
            unprotected_retransmissions: 0,
            stale_packets: 0,
            recovered_retransmissions: 0,
            packet_gap_recoveries: 0,
            timeout_origin: Instant::now(),
            last_authenticated_packet: None,
            initial_timeout_pending: true,
            frame_progress: FrameProgressWatchdog::default(),
            frame_invalidation: FrameInvalidation::default(),
        }
    }

    pub fn state(&self) -> NvstReceiverState {
        self.state
    }

    pub fn pause(&mut self) -> Option<NvstReceiveEvent> {
        if self.state != NvstReceiverState::Running {
            return None;
        }
        self.reset_media_state();
        self.state = NvstReceiverState::Paused;
        Some(NvstReceiveEvent::Lifecycle(self.state))
    }

    pub fn resume(&mut self) -> Option<NvstReceiveEvent> {
        if self.state != NvstReceiverState::Paused {
            return None;
        }
        self.reset_media_state();
        self.last_authenticated_packet = None;
        self.timeout_origin = Instant::now();
        self.initial_timeout_pending = false;
        self.state = NvstReceiverState::Running;
        Some(NvstReceiveEvent::Lifecycle(self.state))
    }

    pub fn recover(&mut self) -> Option<NvstReceiveEvent> {
        if self.state != NvstReceiverState::RecoveryRequired {
            return None;
        }
        self.reset_media_state();
        self.last_authenticated_packet = None;
        self.timeout_origin = Instant::now();
        self.initial_timeout_pending = false;
        self.state = NvstReceiverState::Running;
        Some(NvstReceiveEvent::Lifecycle(self.state))
    }

    pub fn stop(&mut self, cause: NvstStopCause) -> Option<NvstReceiveEvent> {
        if matches!(self.state, NvstReceiverState::Stopped(_)) {
            return None;
        }
        self.reset_media_state();
        self.state = NvstReceiverState::Stopped(cause);
        Some(NvstReceiveEvent::Lifecycle(self.state))
    }

    /// Returns a typed timeout only once. The caller must deliberately call `recover` before
    /// more media is accepted, preventing a stale stream from silently resuming.
    pub fn poll_timeout(&mut self, now: Instant) -> Option<NvstReceiveEvent> {
        if self.state != NvstReceiverState::Running {
            return None;
        }
        let last_packet = self.config.feedback.video_timeout_origin(
            self.last_authenticated_packet
                .unwrap_or(self.timeout_origin),
        )?;
        let idle_for = now.saturating_duration_since(last_packet);
        let timeout = if self.initial_timeout_pending {
            self.config.startup_timeout
        } else {
            self.config.timeout
        };
        if idle_for < timeout {
            return None;
        }
        self.reset_media_state();
        self.state = NvstReceiverState::RecoveryRequired;
        Some(NvstReceiveEvent::RecoveryNeeded(NvstRecovery::Timeout {
            idle_for,
        }))
    }

    pub fn frame_progress(&self) -> NvstFrameProgress {
        let stage = self.config.feedback().frame_stage_timings();
        NvstFrameProgress {
            authenticated_packets: self.authenticated_packets,
            last_authenticated_packet: self.last_authenticated_packet,
            assembled_frames_total: stage.assembled_frames_total,
            last_assembled_frame_index: self.frame_progress.last_assembled_frame_index,
            last_assembled_at: stage.last_assembled_at,
            stage: self.frame_progress.stage,
        }
    }

    pub fn poll_frame_progress(
        &mut self,
        now: Instant,
        policy: NvstFrameProgressPolicy,
    ) -> Option<NvstFrameProgressEvent> {
        if self.state != NvstReceiverState::Running || self.initial_timeout_pending {
            return None;
        }
        let assembled_at = self.config.feedback().last_assembled_frame_at();
        let epoch_at = self.frame_progress.first_authenticated_at;
        let base = if !self.frame_progress.first_keyframe_assembled {
            epoch_at?
        } else {
            match (assembled_at, epoch_at) {
                (Some(assembled), Some(epoch)) => assembled.max(epoch),
                (Some(assembled), None) => assembled,
                (None, epoch) => epoch?,
            }
        };
        let base = self.config.feedback.video_timeout_origin(base)?;
        let idle_for = now.saturating_duration_since(base);
        match self.frame_progress.stage {
            NvstFrameProgressStage::Tracking => {
                if idle_for < policy.stall {
                    return None;
                }
                self.frame_progress.stage = NvstFrameProgressStage::KeyframePending;
                self.frame_progress.keyframe_requested_at = Some(now);
                self.config.feedback.request_keyframe();
                Some(NvstFrameProgressEvent::KeyframeRequested {
                    idle_for,
                    last_assembled_frame_index: self.frame_progress.last_assembled_frame_index,
                })
            }
            NvstFrameProgressStage::KeyframePending => {
                let grace_started = self.frame_progress.keyframe_requested_at.unwrap_or(now);
                if now.saturating_duration_since(grace_started) < policy.keyframe_grace {
                    return None;
                }
                self.frame_progress.stage = NvstFrameProgressStage::RecoveryRequired;
                self.state = NvstReceiverState::RecoveryRequired;
                Some(NvstFrameProgressEvent::RecoveryNeeded {
                    idle_for,
                    last_assembled_frame_index: self.frame_progress.last_assembled_frame_index,
                })
            }
            NvstFrameProgressStage::RecoveryRequired => None,
        }
    }

    /// An unprotected answer to one of this receiver's NACKs, on the bound SSRC. This is not
    /// authentication: a sender that can use the server's address, port and SSRC gets one packet
    /// into the stream for each index NACKed in the last 500 ms that the replay window allows.
    fn unprotected_retransmission(&mut self, datagram: &[u8], now: Instant) -> Option<RtpPacket> {
        let header = RtpHeader::parse(datagram).ok()?;
        if self.bound_ssrc.is_some_and(|ssrc| ssrc != header.ssrc) {
            return None;
        }
        let index = self
            .srtp
            .replay
            .guess_packet_index(header.sequence_number)
            .ok()?;
        if !self.config.feedback.take_retransmission_request(index, now) {
            return None;
        }
        let packet = self.srtp.accept_unprotected(datagram, header, index).ok()?;
        self.unprotected_retransmissions += 1;
        Some(packet)
    }

    pub fn process_datagram(
        &mut self,
        source: SocketAddr,
        datagram: &[u8],
        now: Instant,
    ) -> Vec<NvstReceiveEvent> {
        if !self.config.accepts_video_source(source) {
            return vec![NvstReceiveEvent::Dropped(
                NvstDropReason::UnexpectedSource {
                    expected: self.config.video_peer,
                    actual: source,
                },
            )];
        }
        match self.state {
            NvstReceiverState::Paused => {
                return vec![NvstReceiveEvent::Dropped(NvstDropReason::Paused)];
            }
            NvstReceiverState::Stopped(_) => {
                return vec![NvstReceiveEvent::Dropped(NvstDropReason::Stopped)];
            }
            NvstReceiverState::RecoveryRequired => {
                return vec![NvstReceiveEvent::Dropped(NvstDropReason::RecoveryRequired)];
            }
            NvstReceiverState::Running => {}
        }
        let packet = match self.srtp.unprotect(datagram) {
            Ok(packet) => packet,
            Err(reason) => match (reason == NvstDropReason::AuthenticationFailed)
                .then(|| self.unprotected_retransmission(datagram, now))
                .flatten()
            {
                Some(packet) => packet,
                None => {
                    if reason == NvstDropReason::ReplayRejected {
                        self.replay_rejections += 1;
                    }
                    return vec![NvstReceiveEvent::Dropped(reason)];
                }
            },
        };
        if let Some(expected) = self.config.expected_payload_type
            && packet.header.payload_type != expected
        {
            return vec![NvstReceiveEvent::Dropped(
                NvstDropReason::UnexpectedPayloadType {
                    expected,
                    actual: packet.header.payload_type,
                },
            )];
        }
        let expected_ssrc = self.config.expected_ssrc.or(self.bound_ssrc);
        if let Some(expected) = expected_ssrc
            && packet.header.ssrc != expected
        {
            return vec![NvstReceiveEvent::Dropped(NvstDropReason::UnexpectedSsrc {
                expected,
                actual: packet.header.ssrc,
            })];
        }
        if let Some(extension) = packet.header.gs_video_header {
            let frame_number =
                u32::from_le_bytes(extension[4..8].try_into().expect("GS header length"));
            self.config.feedback.record_frame_packet(frame_number, now);
        }
        self.bound_ssrc.get_or_insert(packet.header.ssrc);
        self.last_authenticated_packet = Some(now);
        if !self.initial_timeout_pending || self.config.feedback.video_timeout_origin(now).is_some()
        {
            self.initial_timeout_pending = false;
            self.frame_progress.authenticated(now);
        }
        self.frame_invalidation
            .poll_backstop(now, RFI_BACKSTOP_TIMEOUT, &self.config.feedback);
        self.authenticated_packets += 1;
        let sequence = u32::try_from(packet.index & 0xffff_ffff).unwrap_or(u32::MAX);
        let reordered =
            self.authenticated_packets > 1 && sequence <= self.highest_sequence_received;
        self.highest_sequence_received = self.highest_sequence_received.max(sequence);
        let retransmitted = self.config.feedback.resolve_nack(packet.index);
        if retransmitted {
            self.recovered_retransmissions += 1;
        }
        let video = (!retransmitted && !reordered)
            .then(|| packet.header.payload(&packet.plaintext).ok())
            .flatten()
            .and_then(|payload| NvVideoPacket::parse(&packet.header, payload).ok())
            .map(|(video, payload)| {
                (
                    video.frame_index,
                    sequence,
                    payload.len(),
                    video.is_start_of_frame(),
                    video.is_end_of_frame(),
                    video.is_fec,
                )
            });
        self.config.feedback.publish_stream_packet(
            packet.header.ssrc,
            self.highest_sequence_received,
            packet.header.timestamp,
            now,
            video,
        );

        let result = if let Some(layout) = FecPacketLayout::from_packet(&packet) {
            if layout.shard_index >= layout.data_shards {
                self.fec_packets += 1;
            }
            self.tune_fec_reorder();
            let result = self.fec_reorder.push(packet, layout, now);
            if layout.shard_index < layout.data_shards
                && matches!(result.dropped, Some(NvstDropReason::Unsupported(_)))
            {
                self.invalidate_picture(now);
            }
            return self.consume_fec_result(result, now);
        } else {
            self.reorder.push(packet, now)
        };
        self.consume_reorder_result(result, now)
    }

    pub fn poll_recovery(&mut self, now: Instant) -> Vec<NvstReceiveEvent> {
        if self.state != NvstReceiverState::Running {
            return Vec::new();
        }
        self.frame_invalidation
            .poll_backstop(now, RFI_BACKSTOP_TIMEOUT, &self.config.feedback);
        let reordered = self.reorder.poll_deadline(now);
        let mut events = self.consume_reorder_result(reordered, now);
        self.tune_fec_reorder();
        let fec = self.fec_reorder.poll_deadline(now);
        events.extend(self.consume_fec_result(fec, now));
        events
    }

    fn tune_fec_reorder(&mut self) {
        self.fec_reorder.recovering = self.frame_invalidation.active();
        self.fec_reorder.grace = self.retransmission_grace();
    }

    /// Holds a gap until its retransmission can arrive, while frame types are known. The
    /// recovery frame is still requested at the usual time (`anticipate`, or the open episode's
    /// request), and a complete recovery frame queued behind the gap ends the wait. One whose
    /// first packet was lost is not recognised (the type is read from it): its gap is held on.
    fn retransmission_grace(&self) -> Duration {
        if !self.frame_invalidation.frame_types_known() {
            return Duration::ZERO;
        }
        RETRANSMISSION_WAIT.saturating_sub(MJOLNIR_REORDER_DEQUEUE_TIMEOUT)
    }

    fn consume_fec_result(
        &mut self,
        mut result: ReorderResult,
        now: Instant,
    ) -> Vec<NvstReceiveEvent> {
        let mut events = Vec::new();
        loop {
            let progressed = result.recovery.is_some() || !result.ready.is_empty();
            events.extend(self.consume_reorder_result(result, now));
            if !progressed {
                if let Some(frame) = self.fec_reorder.overdue(now) {
                    self.frame_invalidation
                        .anticipate(frame, &self.config.feedback);
                }
                return events;
            }
            result = self.fec_reorder.poll_deadline(now);
        }
    }

    fn consume_reorder_result(
        &mut self,
        result: ReorderResult,
        now: Instant,
    ) -> Vec<NvstReceiveEvent> {
        self.fec_repaired_packets += result.fec_repaired as u64;
        let mut events = Vec::new();
        for (first_missing_index, last_missing_index) in
            result.nack.into_iter().chain(result.later_nacks)
        {
            self.config
                .feedback
                .request_nack(first_missing_index, last_missing_index, now);
        }
        if let Some(reason) = result.dropped {
            if matches!(reason, NvstDropReason::StaleRtpPacket { .. }) {
                self.stale_packets += 1;
            }
            events.push(NvstReceiveEvent::Dropped(reason));
        }
        if let Some(recovery) = result.recovery {
            self.packet_gap_recoveries += 1;
            self.invalidate_picture(now);
            if let NvstRecovery::PacketGap {
                last_missing_index, ..
            } = recovery
            {
                self.config
                    .feedback
                    .forget_nacks_through(last_missing_index);
            } else {
                self.config.feedback.clear_nacks();
            }
            events.push(NvstReceiveEvent::RecoveryNeeded(recovery));
        }
        for packet in result.ready {
            let payload = match packet.header.payload(&packet.plaintext) {
                Ok(payload) => payload,
                Err(error) => {
                    self.invalidate_picture(now);
                    events.push(NvstReceiveEvent::Dropped(NvstDropReason::MalformedRtp(
                        error,
                    )));
                    continue;
                }
            };
            let (mut nv_packet, media) = match NvVideoPacket::parse(&packet.header, payload) {
                Ok(value) => value,
                Err(error) => {
                    self.invalidate_picture(now);
                    events.push(NvstReceiveEvent::Dropped(NvstDropReason::MalformedRtp(
                        error,
                    )));
                    continue;
                }
            };
            if packet.origin == RtpPacketOrigin::RecoveredData {
                nv_packet.is_fec = false;
            }
            if nv_packet.is_fec {
                self.fec_packets += 1;
                events.push(NvstReceiveEvent::Dropped(NvstDropReason::Unsupported(
                    NvstUnsupportedFeature::FecRepair,
                )));
                continue;
            }
            if nv_packet.is_start_of_frame()
                && self
                    .assembler
                    .current_frame
                    .is_some_and(|current| current != nv_packet.frame_index)
            {
                // A new SOF before EOF means the previous reference frame was
                // incomplete even when RTP sequence numbers were continuous.
                // Never let the following P-frame look contiguous to the decoder.
                self.invalidate_picture(now);
                self.config.feedback.clear_nacks();
                events.push(NvstReceiveEvent::Dropped(
                    NvstDropReason::FrameDiscontinuity,
                ));
            }
            let same_frame_continuation = !nv_packet.is_start_of_frame()
                && self.assembler.current_frame == Some(nv_packet.frame_index);
            if same_frame_continuation
                && self.last_stream_packet_index.is_some_and(|last| {
                    last.wrapping_add(1) & STREAM_PACKET_INDEX_MASK != nv_packet.stream_packet_index
                })
            {
                self.invalidate_picture(now);
                events.push(NvstReceiveEvent::Dropped(
                    NvstDropReason::FrameDiscontinuity,
                ));
                continue;
            }
            self.last_stream_packet_index = Some(nv_packet.stream_packet_index);
            match self
                .assembler
                .push(nv_packet, packet.header.timestamp, media)
            {
                Ok(Some(mut frame)) => {
                    let loss_before = !self.next_frame_contiguous;
                    self.next_frame_contiguous = true;
                    if !self.frame_invalidation.admit(
                        &mut frame,
                        loss_before,
                        now,
                        &self.config.feedback,
                    ) {
                        self.config.feedback.publish_completed_frame(&frame);
                        self.config
                            .feedback
                            .retire_undelivered_frame(frame.frame_index);
                        continue;
                    }
                    self.frames_emitted += 1;
                    if self
                        .frame_progress
                        .assembled(frame.frame_index, frame.keyframe)
                    {
                        events.push(NvstReceiveEvent::FrameProgressResumed);
                    }
                    self.config.feedback.publish_completed_frame(&frame);
                    self.config
                        .feedback
                        .complete_frame_packets(frame.frame_index);
                    events.push(NvstReceiveEvent::Frame(frame));
                }
                Ok(None) => {}
                Err(reason) => {
                    self.invalidate_picture(now);
                    events.push(NvstReceiveEvent::Dropped(reason));
                }
            }
        }
        events
    }

    fn invalidate_picture(&mut self, now: Instant) {
        self.assembler.reset();
        self.last_stream_packet_index = None;
        self.next_frame_contiguous = false;
        if !self.frame_invalidation.lose(now) {
            self.config.feedback.request_keyframe();
        }
    }

    /// Returns an SRTCP Receiver Report to send to the video peer, at most once per
    /// interval, once the media SSRC is known. Keeps the peer's video flowing.
    pub fn poll_receiver_report(&mut self, now: Instant) -> Option<Vec<u8>> {
        if self.state != NvstReceiverState::Running {
            return None;
        }
        self.srtcp
            .as_mut()?
            .poll_receiver_report(self.config.feedback.report_snapshot(true), now)
    }

    /// Elapsed-since-start receive counters for ground-truth timing that does not
    /// depend on when buffered log lines happen to flush.
    pub fn stats_line(&self, origin: Instant) -> String {
        format!(
            "elapsed={:.1}s auth={} fec={} fecRecovered={} frames={} replay={} stale={} nackRecovered={} nackPending={} nackOverflow={} unprotectedRtx={} gaps={} {} ssrc={:?}",
            origin.elapsed().as_secs_f64(),
            self.authenticated_packets,
            self.fec_packets,
            self.fec_repaired_packets,
            self.frames_emitted,
            self.replay_rejections,
            self.stale_packets,
            self.recovered_retransmissions,
            self.config
                .feedback
                .pending_nacks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len(),
            self.config.feedback.nack_overflows.load(Ordering::Relaxed),
            self.unprotected_retransmissions,
            self.packet_gap_recoveries,
            self.config.feedback.frame_invalidation.stats(),
            self.bound_ssrc,
        )
    }

    fn process_mjolnir_payload(
        &mut self,
        ssrc: u32,
        rtp_timestamp: u32,
        _payload: &[u8],
        now: Instant,
    ) -> Vec<NvstReceiveEvent> {
        match self.state {
            NvstReceiverState::Paused => {
                return vec![NvstReceiveEvent::Dropped(NvstDropReason::Paused)];
            }
            NvstReceiverState::Stopped(_) => {
                return vec![NvstReceiveEvent::Dropped(NvstDropReason::Stopped)];
            }
            NvstReceiverState::RecoveryRequired => {
                return vec![NvstReceiveEvent::Dropped(NvstDropReason::RecoveryRequired)];
            }
            NvstReceiverState::Running => {}
        }
        self.bound_ssrc.get_or_insert(ssrc);
        self.last_authenticated_packet = Some(now);
        if !self.initial_timeout_pending || self.config.feedback.video_timeout_origin(now).is_some()
        {
            self.initial_timeout_pending = false;
        }
        // The bundle path cannot assemble video: the Mjolnir frame metadata lives
        // in the `0x4753` RTP extension, which str0m does not surface. The official
        // cloud path delivers video exclusively on the raw Mjolnir socket, so bundle
        // RTP (audio/control) is intentionally ignored here.
        let _ = rtp_timestamp;
        Vec::new()
    }

    fn reset_media_state(&mut self) {
        self.reorder.reset();
        self.fec_reorder.reset();
        self.assembler.reset();
        self.last_stream_packet_index = None;
        self.next_frame_contiguous = false;
        self.config
            .feedback
            .frame_packet_timings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.config.feedback().reset_frame_stage_epoch();
        self.frame_progress.reset();
        self.frame_invalidation.reset(&self.config.feedback);
    }
}

enum StunDatagram {
    NotStun,
    Invalid,
    Handled(Option<Vec<u8>>),
}

fn append_stun_attribute(packet: &mut Vec<u8>, attribute_type: u16, value: &[u8]) {
    packet.extend_from_slice(&attribute_type.to_be_bytes());
    packet.extend_from_slice(&(value.len() as u16).to_be_bytes());
    packet.extend_from_slice(value);
    packet.resize(packet.len().next_multiple_of(4), 0);
}

fn build_authenticated_stun_packet(
    message_type: u16,
    transaction_id: &[u8; 12],
    key: &[u8],
    attributes: &[(u16, Vec<u8>)],
) -> Vec<u8> {
    let mut packet = Vec::with_capacity(128);
    packet.extend_from_slice(&message_type.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    packet.extend_from_slice(transaction_id);
    for (attribute_type, value) in attributes {
        append_stun_attribute(&mut packet, *attribute_type, value);
    }

    let length_through_integrity = packet.len() - STUN_HEADER_LEN + 24;
    packet[2..4].copy_from_slice(&(length_through_integrity as u16).to_be_bytes());
    let mut mac = HmacSha1::new_from_slice(key).expect("HMAC accepts variable-size ICE passwords");
    mac.update(&packet);
    append_stun_attribute(
        &mut packet,
        STUN_ATTR_MESSAGE_INTEGRITY,
        &mac.finalize().into_bytes(),
    );

    let final_length = packet.len() - STUN_HEADER_LEN + 8;
    packet[2..4].copy_from_slice(&(final_length as u16).to_be_bytes());
    let fingerprint = crc32(&packet) ^ STUN_FINGERPRINT_XOR;
    append_stun_attribute(
        &mut packet,
        STUN_ATTR_FINGERPRINT,
        &fingerprint.to_be_bytes(),
    );
    packet
}

fn build_stun_binding_request(
    credentials: &NvstStunCredentials,
    transaction_id: &[u8; 12],
) -> Vec<u8> {
    let username = format!(
        "{}:{}",
        credentials.remote_username_fragment, credentials.local_username_fragment
    );
    build_authenticated_stun_packet(
        STUN_BINDING_REQUEST,
        transaction_id,
        credentials.remote_password.as_bytes(),
        &[(STUN_ATTR_USERNAME, username.into_bytes())],
    )
}

/// Official `NattHolePunch::SendPing` (pingVersion=6) encodes
/// `SetStunCredentials(local, pingPayload, …, describePassword)` as
/// USERNAME `pingPayload:localUfrag` and HMAC-SHA1 with the DESCRIBE password.
/// WebRtcTransport ICE uses the V2 ufrag via [`build_stun_binding_request`].
fn build_natt_hole_punch_request(
    local_username_fragment: &str,
    ping_payload: &[u8],
    remote_password: &str,
    transaction_id: &[u8; 12],
) -> Vec<u8> {
    let username = format!(
        "{}:{local_username_fragment}",
        String::from_utf8_lossy(ping_payload)
    );
    build_authenticated_stun_packet(
        STUN_BINDING_REQUEST,
        transaction_id,
        remote_password.as_bytes(),
        &[(STUN_ATTR_USERNAME, username.into_bytes())],
    )
}

fn xor_mapped_address(source: SocketAddr, transaction_id: &[u8; 12]) -> Vec<u8> {
    let mut value = Vec::with_capacity(20);
    value.push(0);
    value.push(if source.is_ipv4() { 1 } else { 2 });
    value.extend_from_slice(&(source.port() ^ ((STUN_MAGIC_COOKIE >> 16) as u16)).to_be_bytes());
    match source.ip() {
        IpAddr::V4(ip) => {
            for (octet, mask) in ip.octets().into_iter().zip(STUN_MAGIC_COOKIE.to_be_bytes()) {
                value.push(octet ^ mask);
            }
        }
        IpAddr::V6(ip) => {
            let mut mask = [0_u8; 16];
            mask[..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
            mask[4..].copy_from_slice(transaction_id);
            for (octet, mask) in ip.octets().into_iter().zip(mask) {
                value.push(octet ^ mask);
            }
        }
    }
    value
}

pub(crate) fn find_stun_attribute(packet: &[u8], wanted_type: u16) -> Option<(usize, &[u8])> {
    let mut offset = STUN_HEADER_LEN;
    while offset + 4 <= packet.len() {
        let attribute_type = u16::from_be_bytes([packet[offset], packet[offset + 1]]);
        let length = usize::from(u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]));
        let value_start = offset + 4;
        let value_end = value_start.checked_add(length)?;
        if value_end > packet.len() {
            return None;
        }
        if attribute_type == wanted_type {
            return Some((offset, &packet[value_start..value_end]));
        }
        offset = value_end.next_multiple_of(4);
    }
    None
}

fn valid_stun_fingerprint(packet: &[u8]) -> bool {
    let Some((offset, value)) = find_stun_attribute(packet, STUN_ATTR_FINGERPRINT) else {
        return false;
    };
    if value.len() != 4 || offset + 8 != packet.len() {
        return false;
    }
    let expected = crc32(&packet[..offset]) ^ STUN_FINGERPRINT_XOR;
    expected.to_be_bytes().ct_eq(value).into()
}

fn valid_stun_message_integrity(packet: &[u8], key: &[u8]) -> bool {
    let Some((integrity_offset, integrity)) =
        find_stun_attribute(packet, STUN_ATTR_MESSAGE_INTEGRITY)
    else {
        return false;
    };
    if integrity.len() != 20 {
        return false;
    }
    let fingerprint_bytes = if find_stun_attribute(packet, STUN_ATTR_FINGERPRINT).is_some() {
        8
    } else {
        0
    };
    let Some(adjusted_length) = packet
        .len()
        .checked_sub(STUN_HEADER_LEN + fingerprint_bytes)
    else {
        return false;
    };
    let mut authenticated = packet[..integrity_offset].to_vec();
    authenticated[2..4].copy_from_slice(&(adjusted_length as u16).to_be_bytes());
    let mut mac = HmacSha1::new_from_slice(key).expect("HMAC accepts variable-size ICE passwords");
    mac.update(&authenticated);
    mac.finalize().into_bytes().ct_eq(integrity).into()
}

fn handle_stun_datagram(
    datagram: &[u8],
    source: SocketAddr,
    credentials: &NvstStunCredentials,
) -> StunDatagram {
    if datagram.len() < STUN_HEADER_LEN
        || datagram[0] & 0xc0 != 0
        || u32::from_be_bytes([datagram[4], datagram[5], datagram[6], datagram[7]])
            != STUN_MAGIC_COOKIE
    {
        return StunDatagram::NotStun;
    }
    let message_length = usize::from(u16::from_be_bytes([datagram[2], datagram[3]]));
    if STUN_HEADER_LEN + message_length != datagram.len() || !valid_stun_fingerprint(datagram) {
        return StunDatagram::Invalid;
    }
    let message_type = u16::from_be_bytes([datagram[0], datagram[1]]);
    let transaction_id: [u8; 12] = datagram[8..20]
        .try_into()
        .expect("STUN header length checked above");
    match message_type {
        STUN_BINDING_REQUEST => {
            let Some((_, username)) = find_stun_attribute(datagram, STUN_ATTR_USERNAME) else {
                return StunDatagram::Invalid;
            };
            let expected_username = format!(
                "{}:{}",
                credentials.local_username_fragment, credentials.remote_username_fragment
            );
            if !bool::from(expected_username.as_bytes().ct_eq(username))
                || !valid_stun_message_integrity(datagram, credentials.local_password.as_bytes())
            {
                return StunDatagram::Invalid;
            }
            let mapped_address = xor_mapped_address(source, &transaction_id);
            StunDatagram::Handled(Some(build_authenticated_stun_packet(
                STUN_BINDING_SUCCESS_RESPONSE,
                &transaction_id,
                credentials.local_password.as_bytes(),
                &[(STUN_ATTR_XOR_MAPPED_ADDRESS, mapped_address)],
            )))
        }
        STUN_BINDING_SUCCESS_RESPONSE => {
            if valid_stun_message_integrity(datagram, credentials.remote_password.as_bytes()) {
                StunDatagram::Handled(None)
            } else {
                StunDatagram::Invalid
            }
        }
        _ => StunDatagram::Invalid,
    }
}

#[path = "nvst_commands.rs"]
mod commands;
use commands::{COMMANDS_PER_ITERATION, CommandReceiver, CommandSender, command_queue};

enum UdpReceiverCommand {
    SendText {
        text: opennow_streamer_protocol::text_input::UnicodeText,
        timestamp_us: u64,
    },
    Pause,
    Resume,
    Recover,
    SendInput {
        bytes: Vec<u8>,
        reply: Option<mpsc::SyncSender<Result<(), TransportError>>>,
    },
    Stop(NvstStopCause),
}

/// Owns the bounded UDP receive worker. Frames go through the same bounded `MediaConsumer` used
/// by WebRTC, so a slow decoder cannot make UDP receive unbounded.
pub struct NvstUdpReceiverSession {
    commands: CommandSender,
    join: Option<JoinHandle<()>>,
    input_ready: Arc<AtomicBool>,
    microphone: Arc<Mutex<MicrophoneQueue>>,
}

#[derive(Clone)]
pub struct NvstUdpReceiverControl {
    commands: CommandSender,
    input_ready: Arc<AtomicBool>,
    microphone: Arc<Mutex<MicrophoneQueue>>,
}

#[derive(Debug, Error)]
pub enum NvstUdpReceiverError {
    #[error("failed to bind NVST UDP socket: {0}")]
    Bind(#[source] std::io::Error),
    #[error("failed to configure NVST UDP socket: {0}")]
    Configure(#[source] std::io::Error),
    #[error("failed to start NVST receive worker: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("NVST receive worker is no longer running")]
    Closed,
    #[error("failed to prepare NVST control/audio bundle: {0}")]
    WebrtcBundle(String),
    #[error("the server did not negotiate native bundled microphone audio")]
    MicrophoneUnavailable,
    #[error("microphone transmission is disabled")]
    MicrophoneDisabled,
    #[error("microphone Opus payload must contain 1 to 1275 bytes")]
    InvalidMicrophoneFrame,
}

impl NvstUdpReceiverSession {
    pub fn control(&self) -> NvstUdpReceiverControl {
        NvstUdpReceiverControl {
            commands: self.commands.clone(),
            input_ready: Arc::clone(&self.input_ready),
            microphone: Arc::clone(&self.microphone),
        }
    }

    pub fn pause(&self) -> Result<(), NvstUdpReceiverError> {
        self.control().pause()
    }

    pub fn resume(&self) -> Result<(), NvstUdpReceiverError> {
        self.control().resume()
    }

    pub fn recover(&self) -> Result<(), NvstUdpReceiverError> {
        self.control().recover()
    }

    pub fn send_input(
        &self,
        bytes: Vec<u8>,
        partially_reliable: bool,
    ) -> Result<(), TransportError> {
        self.control().send_input(bytes, partially_reliable)
    }

    pub fn stop(mut self) {
        if let Ok(mut queue) = self.microphone.lock() {
            queue.close();
        }
        let _ = self
            .commands
            .send(UdpReceiverCommand::Stop(NvstStopCause::Requested));
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl NvstUdpReceiverControl {
    pub fn queue_text(
        &self,
        text: opennow_streamer_protocol::text_input::UnicodeText,
        timestamp_us: u64,
    ) -> Result<(), TransportError> {
        if !self.input_ready.load(Ordering::Acquire) {
            return Err(TransportError::InputNotReady);
        }
        self.commands
            .send(UdpReceiverCommand::SendText { text, timestamp_us })
            .map_err(|_| TransportError::Closed)
    }

    pub fn set_microphone_enabled(&self, enabled: bool) -> Result<(), NvstUdpReceiverError> {
        self.microphone
            .lock()
            .map_err(|_| NvstUdpReceiverError::Closed)?
            .set_enabled(enabled)
    }

    pub fn send_microphone_opus(
        &self,
        payload: Vec<u8>,
        rtp_timestamp: u32,
    ) -> Result<(), NvstUdpReceiverError> {
        self.microphone
            .lock()
            .map_err(|_| NvstUdpReceiverError::Closed)?
            .push(payload, rtp_timestamp, Instant::now())
    }

    pub fn microphone_dropped_frames(&self) -> u64 {
        self.microphone.lock().map_or(0, |queue| queue.dropped())
    }

    pub fn pause(&self) -> Result<(), NvstUdpReceiverError> {
        self.send(UdpReceiverCommand::Pause)
    }

    pub fn resume(&self) -> Result<(), NvstUdpReceiverError> {
        self.send(UdpReceiverCommand::Resume)
    }

    pub fn recover(&self) -> Result<(), NvstUdpReceiverError> {
        self.send(UdpReceiverCommand::Recover)
    }

    pub fn send_input(
        &self,
        bytes: Vec<u8>,
        _partially_reliable: bool,
    ) -> Result<(), TransportError> {
        if !self.input_ready.load(Ordering::Acquire) {
            return Err(TransportError::InputNotReady);
        }
        let (reply, result) = mpsc::sync_channel(1);
        self.commands
            .send(UdpReceiverCommand::SendInput {
                bytes,
                reply: Some(reply),
            })
            .map_err(|_| TransportError::Closed)?;
        result
            .recv_timeout(Duration::from_millis(500))
            .map_err(|_| TransportError::Closed)?
    }

    /// Queues latency-sensitive locally captured input without waiting for the
    /// receive worker to round-trip an acknowledgement. Readiness is still
    /// checked before bounded admission. Motion may be dropped under pressure;
    /// discrete input keeps its order or terminates the session on exhaustion.
    pub fn queue_input(
        &self,
        bytes: Vec<u8>,
        _partially_reliable: bool,
    ) -> Result<(), TransportError> {
        if !self.input_ready.load(Ordering::Acquire) {
            return Err(TransportError::InputNotReady);
        }
        self.commands
            .send(UdpReceiverCommand::SendInput { bytes, reply: None })
            .map_err(|_| TransportError::Closed)
    }

    pub fn stop(&self) -> Result<(), NvstUdpReceiverError> {
        self.microphone
            .lock()
            .map_err(|_| NvstUdpReceiverError::Closed)?
            .close();
        self.send(UdpReceiverCommand::Stop(NvstStopCause::Requested))
    }

    fn send(&self, command: UdpReceiverCommand) -> Result<(), NvstUdpReceiverError> {
        self.commands
            .send(command)
            .map_err(|_| NvstUdpReceiverError::Closed)
    }
}

impl Drop for NvstUdpReceiverSession {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.microphone.lock() {
            queue.close();
        }
        let _ = self
            .commands
            .send(UdpReceiverCommand::Stop(NvstStopCause::Requested));
    }
}

fn discover_routed_ipv4() -> Option<IpAddr> {
    let probe = UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)).ok()?;
    probe
        .connect(SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 9))
        .ok()?;
    let addr = probe.local_addr().ok()?;
    if addr.ip().is_unspecified() || addr.ip().is_loopback() {
        return None;
    }
    Some(addr.ip())
}

pub fn reserve_nvst_udp_socket() -> std::io::Result<UdpSocket> {
    // Official binds the bundle sockets on 0.0.0.0 and advertises the routed
    // NIC IPv4 separately via clientPorts.localAddress + host a=candidate.
    bind_nvst_udp(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)
}

/// IPv4 OpenNOW should put in ANNOUNCE `localAddress` / host candidate.
/// Independent of the bind address: official listens on 0.0.0.0.
pub fn advertised_nvst_ipv4() -> Option<IpAddr> {
    discover_routed_ipv4()
}

pub fn nvst_video_packet_size(peer: IpAddr) -> std::io::Result<usize> {
    let (interface, route_mtu) = match mtu::interface_and_mtu(peer) {
        Ok(route) => route,
        Err(error) => {
            opennow_streamer_protocol::log::log_line(
                "WARN",
                "nvst-udp",
                &format!(
                    "video route lookup failed: {error}; VPN unverified, retaining packet_size={DEFAULT_NVST_VIDEO_PACKET_SIZE}"
                ),
            );
            return Ok(DEFAULT_NVST_VIDEO_PACKET_SIZE);
        }
    };
    let vpn_detected = is_vpn_interface(&interface);
    let packet_size = video_packet_size_for_vpn_mtu(peer, vpn_detected.then_some(route_mtu))?;
    opennow_streamer_protocol::log::log_line(
        "INFO",
        "nvst-udp",
        &format!(
            "video route peer={peer} interface_mtu={route_mtu} vpn_detected={vpn_detected} packet_size={packet_size}",
        ),
    );
    Ok(packet_size)
}

fn wire_overhead_bytes(peer: IpAddr) -> usize {
    let ip_header_bytes = if peer.is_ipv4() { 20 } else { 40 };
    ip_header_bytes + UDP_HEADER_BYTES + NVST_FEC_RTP_HEADER_ALLOWANCE + SRTP_AEAD_AES_GCM_TAG_LEN
}

pub fn measured_video_packet_size(datagram_size: usize, peer: IpAddr) -> Option<usize> {
    let ip_header_bytes = if peer.is_ipv4() { 20 } else { 40 };
    let route_mtu = datagram_size
        .checked_add(UDP_HEADER_BYTES)?
        .checked_add(ip_header_bytes)?;
    video_packet_size_for_vpn_mtu(peer, Some(route_mtu)).ok()
}

fn video_packet_size_for_vpn_mtu(peer: IpAddr, route_mtu: Option<usize>) -> std::io::Result<usize> {
    let Some(route_mtu) = route_mtu else {
        return Ok(DEFAULT_NVST_VIDEO_PACKET_SIZE);
    };
    let packet_size = route_mtu
        .saturating_sub(wire_overhead_bytes(peer))
        .min(DEFAULT_NVST_VIDEO_PACKET_SIZE)
        / 16
        * 16;
    if packet_size < MIN_NVST_VIDEO_PACKET_SIZE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "video route MTU is too small for an NVST video packet",
        ));
    }
    Ok(packet_size)
}

/// ICE + DTLS identity that already owns the reserved bundle socket.
#[derive(Debug, Clone)]
pub struct NvstBundleIdentity {
    pub ice_username_fragment: String,
    pub ice_password: String,
    pub dtls_fingerprint: String,
}

/// UDP socket plus the `Rtc` that will speak ICE/DTLS on it, plus the dedicated
/// NATT-only video (Mjolnir) socket the official two-socket cloud model uses for
/// raw-SRTP video.
pub struct ReservedNvstBundle {
    socket: UdpSocket,
    rtc: Rtc,
    mjolnir_socket: UdpSocket,
}

impl ReservedNvstBundle {
    pub fn reserve() -> Result<Self, NvstUdpReceiverError> {
        // Bifrost's legacy dedicated-socket layout assigns video to N and the
        // native ICE/DTLS bundle to N+1. The server still relies on this pairing
        // even though ANNOUNCE advertises clientPorts.video=0 and routes video
        // after the Mjolnir NATT ping. Reserving the bundle first reverses those
        // ports and causes some seats to keep all video off the client entirely.
        let (socket, mjolnir_socket) =
            reserve_nvst_socket_pair().map_err(NvstUdpReceiverError::Bind)?;
        let rtc = create_nvst_bundle_rtc(&socket)?;
        Ok(Self {
            socket,
            rtc,
            mjolnir_socket,
        })
    }

    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    pub fn mjolnir_local_addr(&self) -> std::io::Result<SocketAddr> {
        self.mjolnir_socket.local_addr()
    }

    pub fn advertised_local_address(&self) -> Option<String> {
        match self.socket.local_addr().ok()?.ip() {
            IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip.to_string()),
            _ => advertised_nvst_ipv4().map(|ip| ip.to_string()),
        }
    }

    /// Use the route to the negotiated media peer, not a public DNS service.
    /// Split-tunnel VPNs can send those destinations through different NICs.
    pub fn advertised_local_address_for(&self, peer: SocketAddr) -> std::io::Result<String> {
        let local = self.socket.local_addr()?;
        let probe = UdpSocket::bind(SocketAddr::new(local.ip(), 0))?;
        probe.connect(peer)?;
        let address = probe.local_addr()?.ip();
        if address.is_unspecified() || !address.is_ipv4() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrNotAvailable,
                "no local IPv4 route to the NVST media peer",
            ));
        }
        Ok(address.to_string())
    }

    pub fn identity(&mut self) -> NvstBundleIdentity {
        nvst_local_bundle_identity(&mut self.rtc)
    }

    pub fn send_to(&self, payload: &[u8], host: &str, port: u16) -> std::io::Result<usize> {
        self.socket.send_to(payload, (host, port))
    }

    pub fn try_clone_socket(&self) -> std::io::Result<UdpSocket> {
        self.socket.try_clone()
    }

    pub fn into_parts(self) -> (UdpSocket, Rtc, UdpSocket) {
        (self.socket, self.rtc, self.mjolnir_socket)
    }
}

fn generate_gfn_local_ice_credentials() -> Result<IceCreds, getrandom::Error> {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/";
    let mut random = [0_u8; 26];
    getrandom::fill(&mut random)?;
    let encode = |start: usize, length: usize| {
        random[start..start + length]
            .iter()
            .map(|value| ALPHABET[usize::from(*value) & 0x3f] as char)
            .collect::<String>()
    };
    Ok(IceCreds {
        ufrag: encode(0, 4),
        pass: encode(4, 22),
    })
}

fn create_nvst_bundle_rtc(socket: &UdpSocket) -> Result<Rtc, NvstUdpReceiverError> {
    install_crypto();
    let _ = socket;
    // Official GenerateIceCredentials() is 4-char ufrag / 22-char password.
    // str0m's default 16-char ufrag is rejected by Bifrost length checks.
    let mut rtc_config = RtcConfig::new()
        .set_rtp_mode(true)
        .set_stats_interval(Some(Duration::from_secs(1)))
        .set_send_buffer_audio(MICROPHONE_QUEUE_CAPACITY);
    rtc_config.codec_config().add_config(
        GFN_RED_PAYLOAD_TYPE.into(),
        None,
        Codec::Opus,
        Frequency::FORTY_EIGHT_KHZ,
        Some(2),
        FormatParams::default(),
    );
    let mut rtc = rtc_config.build(Instant::now());
    let credentials = generate_gfn_local_ice_credentials()
        .map_err(|error| NvstUdpReceiverError::WebrtcBundle(error.to_string()))?;
    rtc.direct_api().set_local_ice_credentials(credentials);
    Ok(rtc)
}

fn nvst_local_bundle_identity(rtc: &mut Rtc) -> NvstBundleIdentity {
    let creds = rtc.direct_api().local_ice_credentials();
    let fingerprint = rtc.direct_api().local_dtls_fingerprint().clone();
    NvstBundleIdentity {
        ice_username_fragment: creds.ufrag,
        ice_password: creds.pass,
        dtls_fingerprint: nvst_fingerprint_hex(&fingerprint),
    }
}

fn nvst_fingerprint_hex(fingerprint: &Fingerprint) -> String {
    fingerprint
        .bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn routed_host_addr(peer: Option<SocketAddr>, local: SocketAddr) -> SocketAddr {
    if !local.ip().is_unspecified() && !local.ip().is_loopback() {
        return local;
    }
    if let Some(peer) = peer
        && let Ok(probe) = UdpSocket::bind(SocketAddr::new(
            if peer.is_ipv4() {
                IpAddr::V4(Ipv4Addr::UNSPECIFIED)
            } else {
                IpAddr::V6(Ipv6Addr::UNSPECIFIED)
            },
            0,
        ))
    {
        let _ = probe.connect(peer);
        if let Ok(addr) = probe.local_addr()
            && !addr.ip().is_unspecified()
            && !addr.ip().is_loopback()
        {
            return SocketAddr::new(addr.ip(), local.port());
        }
    }
    local
}

pub fn logical_ice_addr(addr: SocketAddr, loopback_octet: u8) -> SocketAddr {
    match addr.ip() {
        IpAddr::V4(ip) if ip.is_link_local() => SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(127, 0, 0, loopback_octet)),
            addr.port(),
        ),
        _ => addr,
    }
}

fn parse_nvst_fingerprint(value: &str) -> Result<Fingerprint, String> {
    let trimmed = value.trim();
    let sdp = if trimmed.contains(' ') {
        trimmed.to_owned()
    } else {
        format!("sha-256 {trimmed}")
    };
    sdp.parse()
}

fn bind_nvst_udp(bind_ip: IpAddr, port: u16) -> std::io::Result<UdpSocket> {
    #[cfg(unix)]
    if let Ok(fd_text) = std::env::var("OPENNOW_NVST_VIDEO_UDP_FD") {
        if let Ok(fd) = fd_text.parse::<std::os::unix::io::RawFd>() {
            use std::os::unix::io::FromRawFd;
            // A legacy parent can dup the probe socket onto this fd so native never rebinds.
            eprintln!("NVST inheriting video UDP socket from fd {fd}");
            return Ok(unsafe { UdpSocket::from_raw_fd(fd) });
        }
    }
    bind_nvst_udp_socket(bind_ip, port)
}

fn bind_nvst_udp_socket(bind_ip: IpAddr, port: u16) -> std::io::Result<UdpSocket> {
    let domain = if bind_ip.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    // Reservation is the availability check: never probe, close, then rebind.
    // SO_REUSEADDR on Windows can steal an occupied UDP port and makes packet
    // delivery indeterminate. Keep this exact exclusive socket through ANNOUNCE.
    #[cfg(windows)]
    set_exclusive_udp_address(&socket)?;
    // ICMP port unreachable must not become WSAECONNRESET. Hole-punch pings
    // run before the peer socket exists; that reset was exiting the receiver
    // and closing the HID endpoint.
    #[cfg(windows)]
    if let Err(error) = disable_udp_connreset(&socket) {
        log_udp_error("disable-connreset", port, &error);
    }
    if let Err(error) = socket.set_recv_buffer_size(NVST_UDP_RECEIVE_BUFFER_BYTES) {
        log_udp_error("receive-buffer", port, &error);
        eprintln!(
            "NVST could not enlarge UDP receive buffer to {NVST_UDP_RECEIVE_BUFFER_BYTES} bytes: {error}"
        );
    }
    if let Err(error) = socket.bind(&SocketAddr::new(bind_ip, port).into()) {
        log_udp_error("bind-unavailable", port, &error);
        return Err(error);
    }
    opennow_streamer_protocol::log::log_async(
        "INFO",
        "nvst-udp",
        &format!(
            "bound local_port={} ipv4={} exclusive={} receive_buffer_bytes={} reachability=unverified",
            socket
                .local_addr()?
                .as_socket()
                .map_or(0, |addr| addr.port()),
            bind_ip.is_ipv4(),
            cfg!(windows),
            socket.recv_buffer_size().unwrap_or(0)
        ),
    );
    Ok(socket.into())
}

#[cfg(windows)]
fn set_exclusive_udp_address(socket: &Socket) -> std::io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        SO_EXCLUSIVEADDRUSE, SOCKET_ERROR, SOL_SOCKET, WSAGetLastError, setsockopt,
    };
    let enabled: u32 = 1;
    // SAFETY: socket is live; enabled is a valid DWORD for the duration of the
    // synchronous setsockopt call. This runs before bind and before publication.
    let result = unsafe {
        setsockopt(
            socket.as_raw_socket() as _,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&enabled as *const u32).cast(),
            std::mem::size_of_val(&enabled) as i32,
        )
    };
    if result == SOCKET_ERROR {
        // SAFETY: read the calling thread's Winsock error immediately on failure.
        return Err(std::io::Error::from_raw_os_error(unsafe {
            WSAGetLastError()
        }));
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn disable_udp_connreset(socket: &Socket) -> std::io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        SIO_UDP_CONNRESET, SOCKET_ERROR, WSAGetLastError, WSAIoctl,
    };

    let disabled: windows_sys::core::BOOL = 0;
    let mut bytes_returned = 0_u32;
    // SAFETY: socket is live and `disabled` outlives this synchronous ioctl.
    // FALSE restores the pre-Windows 2000 behavior: ICMP port unreachable is
    // discarded instead of failing the next recv/send with WSAECONNRESET.
    let result = unsafe {
        WSAIoctl(
            socket.as_raw_socket() as _,
            SIO_UDP_CONNRESET,
            (&disabled as *const windows_sys::core::BOOL).cast(),
            std::mem::size_of_val(&disabled) as u32,
            std::ptr::null_mut(),
            0,
            &mut bytes_returned,
            std::ptr::null_mut(),
            None,
        )
    };
    if result == SOCKET_ERROR {
        // SAFETY: read the calling thread's Winsock error immediately on failure.
        return Err(std::io::Error::from_raw_os_error(unsafe {
            WSAGetLastError()
        }));
    }
    Ok(())
}

fn idle_ms(last: Option<Instant>, now: Instant) -> String {
    last.map_or_else(
        || "none".to_owned(),
        |last| now.saturating_duration_since(last).as_millis().to_string(),
    )
}

/// Failure-time bundle state: when each direction last moved, so a report can tell whether
/// ingress stopped at the socket, the SCTP association, or downstream of both.
#[derive(Debug, Default)]
struct BundleLiveness {
    last_inbound: Option<Instant>,
    last_peer_inbound: Option<Instant>,
    last_outbound: Option<Instant>,
    last_channel_data: Option<Instant>,
    ice_state: Option<IceConnectionState>,
    port_unreachable: u64,
    channels_closed: u64,
}

impl BundleLiveness {
    fn snapshot(&self, now: Instant) -> String {
        format!(
            "rx_idle_ms={} peer_rx_idle_ms={} tx_idle_ms={} sctp_rx_idle_ms={} ice_state={} port_unreachable={} channels_closed={}",
            idle_ms(self.last_inbound, now),
            idle_ms(self.last_peer_inbound, now),
            idle_ms(self.last_outbound, now),
            idle_ms(self.last_channel_data, now),
            self.ice_state
                .map_or_else(|| "none".to_owned(), |state| format!("{state:?}")),
            self.port_unreachable,
            self.channels_closed,
        )
    }
}

fn log_udp_error(operation: &str, local_port: u16, error: &std::io::Error) {
    // Structured OS codes, never endpoints, payloads, or ICE credentials.
    opennow_streamer_protocol::log::log_async(
        "WARN",
        "nvst-udp",
        &format!(
            "operation={operation} local_port={local_port} kind={:?} os_code={:?}",
            error.kind(),
            error.raw_os_error()
        ),
    );
}

/// Windows reports ICMP port unreachable for an earlier UDP send as
/// `WSAECONNRESET` (`ErrorKind::ConnectionReset`). A hole-punch ping toward a
/// peer that is not listening yet is expected. Stopping the receiver on that
/// error exits the thread and closes the HID endpoint.
fn udp_icmp_port_unreachable(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::ConnectionReset
}

fn udp_receive_is_idle(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::ConnectionReset
    )
}

#[derive(Default)]
struct UdpKeepaliveState {
    pings_sent: u64,
    ping_tracker: StreamPingTracker,
    first_failure: Option<Instant>,
    failed_attempts: u64,
    deferred_total: u64,
}

impl UdpKeepaliveState {
    fn record_send(
        &mut self,
        result: std::io::Result<usize>,
        transaction_id: Option<[u8; 12]>,
        now: Instant,
        budget: Duration,
        operation: &'static str,
        local_port: u16,
    ) -> std::io::Result<()> {
        const WSAENOBUFS: i32 = 10055;
        match result {
            Ok(_) => {
                if let Some(first_failure) = self.first_failure.take() {
                    opennow_streamer_protocol::log::log_async(
                        "INFO",
                        "nvst-udp",
                        &format!(
                            "operation={operation} local_port={local_port} keepalive_send=recovered failed_attempts={} failure_ms={}",
                            self.failed_attempts,
                            now.saturating_duration_since(first_failure).as_millis(),
                        ),
                    );
                }
                self.failed_attempts = 0;
                self.pings_sent += 1;
                if let Some(transaction_id) = transaction_id {
                    self.ping_tracker.sent(transaction_id, now);
                }
                Ok(())
            }
            Err(error) => {
                if let Some(first_failure) = self.first_failure
                    && now.saturating_duration_since(first_failure) >= budget
                {
                    opennow_streamer_protocol::log::log_async(
                        "WARN",
                        "nvst-udp",
                        &format!(
                            "operation={operation} local_port={local_port} keepalive_send=exhausted failed_attempts={} failure_ms={} budget_ms={}",
                            self.failed_attempts.saturating_add(1),
                            now.saturating_duration_since(first_failure).as_millis(),
                            budget.as_millis(),
                        ),
                    );
                    return Err(error);
                }
                if udp_icmp_port_unreachable(&error) {
                    if self.first_failure.is_some() {
                        self.failed_attempts = self.failed_attempts.saturating_add(1);
                    }
                    return Ok(());
                }
                if error.raw_os_error() != Some(WSAENOBUFS)
                    && !matches!(
                        error.kind(),
                        std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                    )
                {
                    return Err(error);
                }
                self.failed_attempts = self.failed_attempts.saturating_add(1);
                self.first_failure.get_or_insert(now);
                self.deferred_total = self.deferred_total.saturating_add(1);
                if self.failed_attempts == 1 {
                    log_udp_error(operation, local_port, &error);
                    opennow_streamer_protocol::log::log_async(
                        "WARN",
                        "nvst-udp",
                        &format!(
                            "operation={operation} local_port={local_port} keepalive_send=deferred budget_ms={} retry=next-scheduled-keepalive",
                            budget.as_millis(),
                        ),
                    );
                }
                Ok(())
            }
        }
    }
}

/// Reserves the dedicated NATT-only video (Mjolnir) socket. The native streamer
/// always owns this socket outright, so it never inherits a parent-owned fd.
pub fn reserve_nvst_mjolnir_udp_socket() -> std::io::Result<UdpSocket> {
    bind_nvst_udp_socket(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0)
}

fn reserve_nvst_socket_pair() -> std::io::Result<(UdpSocket, UdpSocket)> {
    reserve_nvst_socket_pair_from(49_005)
}

fn reserve_nvst_socket_pair_from(
    preferred_video_port: u16,
) -> std::io::Result<(UdpSocket, UdpSocket)> {
    // Bifrost's Windows client reserves this exact pair first
    // (`general.clientPorts.useReserved=1`) and only falls back to dynamic
    // ports when it is unavailable. Some cloud seats do not route the
    // dedicated Mjolnir video flow back to an arbitrary source port even
    // though the version-6 NATT request is otherwise valid. Match the
    // official preference while preserving a non-fatal fallback for users
    // that already have either port occupied.
    let preferred_bundle_port = preferred_video_port.checked_add(1).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "NVST port pair overflows")
    })?;
    reserve_nvst_socket_pair_preferred(preferred_video_port, preferred_bundle_port)
}

fn reserve_nvst_socket_pair_preferred(
    video_port: u16,
    bundle_port: u16,
) -> std::io::Result<(UdpSocket, UdpSocket)> {
    const MAX_PAIR_ATTEMPTS: usize = 32;
    let bind_ip = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    let mut last_error = match bind_nvst_udp_socket(bind_ip, video_port) {
        Ok(mjolnir) => match bind_nvst_udp_socket(bind_ip, bundle_port) {
            Ok(bundle) => {
                log_reserved_pair("preferred", &bundle, &mjolnir);
                return Ok((bundle, mjolnir));
            }
            Err(error) => error,
        },
        Err(error) => error,
    };
    opennow_streamer_protocol::log::log_async(
        "WARN",
        "nvst-udp",
        "preferred-pair-unavailable falling_back=dynamic-adjacent",
    );

    opennow_streamer_protocol::log::log_async(
        "INFO",
        "transport",
        &format!(
            "NVST preferred UDP pair unavailable; reserving an exclusive dynamic pair: {last_error}"
        ),
    );

    for _ in 0..MAX_PAIR_ATTEMPTS {
        let mjolnir = reserve_nvst_mjolnir_udp_socket()?;
        let video_port = mjolnir.local_addr()?.port();
        let Some(bundle_port) = video_port.checked_add(1) else {
            continue;
        };
        match bind_nvst_udp_socket(bind_ip, bundle_port) {
            Ok(bundle) => {
                log_reserved_pair("dynamic", &bundle, &mjolnir);
                return Ok((bundle, mjolnir));
            }
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

fn log_reserved_pair(selection: &str, bundle: &UdpSocket, video: &UdpSocket) {
    opennow_streamer_protocol::log::log_async(
        "INFO",
        "nvst-udp",
        &format!(
            "reserved selection={selection} video_local_port={} bundle_local_port={} sockets_retained=true reachability=unverified",
            video.local_addr().map_or(0, |addr| addr.port()),
            bundle.local_addr().map_or(0, |addr| addr.port())
        ),
    );
}

fn log_udp_receiver_start(
    role: &str,
    socket: &UdpSocket,
    peer: SocketAddr,
    config: &NvstVideoConfig,
    ping_payload: &[u8],
) {
    opennow_streamer_protocol::log::log_async(
        "INFO",
        "nvst-udp",
        &format!(
            "receiver-start role={role} local_port={} peer_port={} ipv4={} ping_version={:?} ping_bytes={} authenticated_natt={} same_video_bundle_host={} reachability=awaiting-inbound",
            socket.local_addr().map_or(0, |addr| addr.port()),
            peer.port(),
            peer.is_ipv4(),
            config.ping_version,
            ping_payload.len(),
            config.stun_credentials.is_some(),
            config.video_peer.ip() == config.bundle_peer().ip()
        ),
    );
}

fn log_udp_first_inbound(
    role: &str,
    local_port: u16,
    expected_peer: bool,
    source: SocketAddr,
    bytes: usize,
    origin: Instant,
) {
    opennow_streamer_protocol::log::log_async(
        "INFO",
        "nvst-udp",
        &format!(
            "first-inbound role={role} local_port={local_port} source_port={} expected_peer={expected_peer} bytes={bytes} elapsed_ms={} authentication=not-yet-checked",
            source.port(),
            origin.elapsed().as_millis()
        ),
    );
}

pub fn spawn_nvst_udp_receiver(
    config: NvstVideoConfig,
    media_consumer: MediaConsumer,
    event_sender: Sender<NvstReceiveEvent>,
    hid_runtime: Arc<HidRuntime>,
) -> Result<NvstUdpReceiverSession, NvstUdpReceiverError> {
    spawn_nvst_udp_receiver_with_socket(
        config,
        media_consumer,
        event_sender,
        None,
        None,
        hid_runtime,
        None,
    )
}

pub fn spawn_nvst_udp_receiver_with_socket(
    config: NvstVideoConfig,
    media_consumer: MediaConsumer,
    event_sender: Sender<NvstReceiveEvent>,
    reserved_socket: Option<UdpSocket>,
    reserved_rtc: Option<Rtc>,
    hid_runtime: Arc<HidRuntime>,
    upstream_ready: Option<Receiver<()>>,
) -> Result<NvstUdpReceiverSession, NvstUdpReceiverError> {
    let bind_ip = match config.video_peer.ip() {
        IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
    };
    let socket = match reserved_socket {
        Some(socket) => {
            eprintln!(
                "NVST using UDP socket reserved before ANNOUNCE ({})",
                socket
                    .local_addr()
                    .map(|addr| addr.to_string())
                    .unwrap_or_else(|_| "unknown".to_owned())
            );
            socket
        }
        None => {
            bind_nvst_udp(bind_ip, config.client_udp_port).map_err(NvstUdpReceiverError::Bind)?
        }
    };
    socket
        .set_read_timeout(Some(UDP_RECEIVE_POLL_INTERVAL))
        .map_err(NvstUdpReceiverError::Configure)?;
    let rtc = if config.remote_dtls_fingerprint().is_some() {
        let rtc = match reserved_rtc {
            Some(rtc) => rtc,
            None => create_nvst_bundle_rtc(&socket)?,
        };
        Some(prepare_nvst_webrtc_bundle(&socket, &config, rtc)?)
    } else {
        None
    };
    spawn_receiver_thread(
        "opennow-nvst-video",
        socket,
        config,
        media_consumer,
        event_sender,
        NvstWorkerSetup {
            rtc,
            hid_runtime: Some(hid_runtime),
            upstream_ready,
        },
    )
}

/// Spawns the raw-SRTP NATT video receiver on the reserved Mjolnir socket.
///
/// Official GFN cloud (`nativeRtcOnBundlePort=1`) delivers video RTP/SRTP to this
/// dedicated NATT-only socket while the ICE/DTLS bundle socket carries
/// control/audio. The raw receiver's NATT keepalive pings are what route video
/// here, and it decrypts with the runtime encryptionKey sent in ANNOUNCE.
pub fn spawn_nvst_mjolnir_receiver(
    socket: UdpSocket,
    config: NvstVideoConfig,
    media_consumer: MediaConsumer,
    event_sender: Sender<NvstReceiveEvent>,
) -> Result<NvstUdpReceiverSession, NvstUdpReceiverError> {
    opennow_streamer_protocol::log::diagnostic(
        "INFO",
        "transport",
        &format!(
            "NVST Mjolnir raw-SRTP video receiver arming on {} peer={}",
            socket
                .local_addr()
                .map(|addr| addr.to_string())
                .unwrap_or_else(|_| "unknown".to_owned()),
            config.video_peer,
        ),
    );
    spawn_receiver_thread(
        "opennow-nvst-mjolnir",
        socket,
        config,
        media_consumer,
        event_sender,
        NvstWorkerSetup {
            rtc: None,
            hid_runtime: None,
            upstream_ready: None,
        },
    )
}

struct NvstReceiverOutputs {
    media_consumer: MediaConsumer,
    event_sender: Sender<NvstReceiveEvent>,
    input_ready: Arc<AtomicBool>,
    microphone: Arc<Mutex<MicrophoneQueue>>,
}

struct NvstWorkerSetup {
    rtc: Option<Rtc>,
    hid_runtime: Option<Arc<HidRuntime>>,
    upstream_ready: Option<Receiver<()>>,
}

fn spawn_receiver_thread(
    name: &str,
    socket: UdpSocket,
    config: NvstVideoConfig,
    media_consumer: MediaConsumer,
    event_sender: Sender<NvstReceiveEvent>,
    setup: NvstWorkerSetup,
) -> Result<NvstUdpReceiverSession, NvstUdpReceiverError> {
    if setup.rtc.is_some() && setup.upstream_ready.is_some() {
        config.feedback.wait_for_play();
    }
    socket
        .set_read_timeout(Some(UDP_RECEIVE_POLL_INTERVAL))
        .map_err(NvstUdpReceiverError::Configure)?;
    let (commands, receiver) = command_queue();
    let input_ready = Arc::new(AtomicBool::new(false));
    let worker_input_ready = input_ready.clone();
    let microphone = Arc::new(Mutex::new(MicrophoneQueue::new(
        config.microphone_available() && setup.rtc.is_some(),
    )));
    let worker_microphone = microphone.clone();
    let transport_origin = Instant::now();
    let endpoint = setup
        .hid_runtime
        .as_ref()
        .map(|runtime| (Arc::clone(runtime), runtime.open_endpoint()));
    let worker_endpoint = endpoint.clone();
    let join = thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _endpoint_guard =
                worker_endpoint.map(|(runtime, token)| EndpointGuard { runtime, token });
            run_nvst_udp_receiver(
                socket,
                config,
                receiver,
                NvstReceiverOutputs {
                    media_consumer,
                    event_sender,
                    input_ready: worker_input_ready.clone(),
                    microphone: worker_microphone.clone(),
                },
                transport_origin,
                setup,
            );
            worker_input_ready.store(false, Ordering::Release);
            if let Ok(mut queue) = worker_microphone.lock() {
                queue.close();
            }
        })
        .map_err(|error| {
            if let Some((runtime, token)) = endpoint {
                runtime.close_endpoint(token);
            }
            NvstUdpReceiverError::Spawn(error)
        })?;
    Ok(NvstUdpReceiverSession {
        commands,
        join: Some(join),
        input_ready,
        microphone,
    })
}

fn prepare_nvst_webrtc_bundle(
    socket: &UdpSocket,
    config: &NvstVideoConfig,
    mut rtc: Rtc,
) -> Result<Rtc, NvstUdpReceiverError> {
    let fingerprint = config.remote_dtls_fingerprint().ok_or_else(|| {
        NvstUdpReceiverError::WebrtcBundle("missing remote DTLS fingerprint".into())
    })?;
    let remote_fingerprint =
        parse_nvst_fingerprint(fingerprint).map_err(NvstUdpReceiverError::WebrtcBundle)?;
    let credentials = config.stun_credentials.as_ref().ok_or_else(|| {
        NvstUdpReceiverError::WebrtcBundle(
            "DTLS bundle requires local and remote ICE credentials".into(),
        )
    })?;
    let local_addr = socket
        .local_addr()
        .map_err(NvstUdpReceiverError::Configure)?;
    let bundle_peer = config.bundle_peer();
    let physical_local = routed_host_addr(Some(bundle_peer), local_addr);
    let local_candidate = Candidate::host(logical_ice_addr(physical_local, 1), "udp")
        .map_err(|error| NvstUdpReceiverError::WebrtcBundle(error.to_string()))?;
    let remote_candidate = Candidate::host(logical_ice_addr(bundle_peer, 2), "udp")
        .map_err(|error| NvstUdpReceiverError::WebrtcBundle(error.to_string()))?;
    rtc.add_local_candidate(local_candidate);
    rtc.add_remote_candidate(remote_candidate);
    {
        let mut api = rtc.direct_api();
        api.set_ice_controlling(true);
        api.set_local_ice_credentials(IceCreds {
            ufrag: credentials.local_username_fragment.clone(),
            pass: credentials.local_password.clone(),
        });
        api.set_remote_ice_credentials(IceCreds {
            ufrag: credentials.remote_username_fragment.clone(),
            pass: credentials.remote_password.clone(),
        });
        api.set_remote_fingerprint(remote_fingerprint);
        if let Some(audio) = config.audio_track() {
            api.declare_media(Mid::from(audio.mid.as_str()), MediaKind::Audio);
        }
        if config.microphone_available() {
            api.declare_media(Mid::from("2"), MediaKind::Audio);
            api.declare_stream_tx(Ssrc::from(1), None, Mid::from("2"), None);
        }
        api.start_dtls(true)
            .map_err(|error| NvstUdpReceiverError::WebrtcBundle(error.to_string()))?;
    }
    eprintln!(
        "NVST control/audio bundle armed (local={}, peer={}, remoteFingerprintBytes={})",
        physical_local,
        bundle_peer,
        fingerprint.len()
    );
    Ok(rtc)
}

fn looks_like_rtp(datagram: &[u8]) -> bool {
    datagram.len() >= RTP_FIXED_HEADER_LEN
        && datagram[0] >> 6 == 2
        && !looks_like_stun(datagram)
        && !looks_like_dtls(datagram)
        && !looks_like_rtcp(datagram)
}

fn looks_like_rtcp(datagram: &[u8]) -> bool {
    datagram.len() >= 4 && datagram[0] >> 6 == 2 && matches!(datagram[1], 192..=223)
}

fn looks_like_stun(datagram: &[u8]) -> bool {
    datagram.len() >= STUN_HEADER_LEN && datagram[4..8] == STUN_MAGIC_COOKIE.to_be_bytes()
}

#[cfg_attr(not(test), allow(dead_code))]
fn synthesize_ice_binding_success(
    transaction_id: &[u8; 12],
    mapped: SocketAddr,
    remote_password: &str,
) -> Vec<u8> {
    build_authenticated_stun_packet(
        STUN_BINDING_SUCCESS_RESPONSE,
        transaction_id,
        remote_password.as_bytes(),
        &[(
            STUN_ATTR_XOR_MAPPED_ADDRESS,
            xor_mapped_address(mapped, transaction_id),
        )],
    )
}

fn looks_like_dtls(datagram: &[u8]) -> bool {
    matches!(datagram.first().copied(), Some(20..=63))
}

fn peek_rtp_ssrc(datagram: &[u8]) -> Option<u32> {
    looks_like_rtp(datagram)
        .then(|| u32::from_be_bytes([datagram[8], datagram[9], datagram[10], datagram[11]]))
}

fn peek_rtp_payload_type(datagram: &[u8]) -> Option<u8> {
    looks_like_rtp(datagram).then(|| datagram[1] & 0x7f)
}

fn matches_audio_track(track: &NvstAudioTrack, payload_type: u8, ssrc: u32) -> bool {
    let matches_payload_type = payload_type == track.payload_type
        || (track.payload_type == GFN_OPUS_PAYLOAD_TYPE && payload_type == GFN_RED_PAYLOAD_TYPE);
    matches_payload_type && track.ssrc.is_none_or(|expected| expected == ssrc)
}

#[derive(Default)]
struct NvstAudioStreams {
    authenticated: VecDeque<u32>,
    provisional: Option<u32>,
}

impl NvstAudioStreams {
    fn admit(&mut self, rtc: &mut Rtc, track: &NvstAudioTrack, datagram: &[u8]) -> bool {
        let Some(ssrc) = peek_rtp_ssrc(datagram) else {
            return false;
        };
        if ssrc == 0
            || !peek_rtp_payload_type(datagram)
                .is_some_and(|payload_type| matches_audio_track(track, payload_type, ssrc))
        {
            return false;
        }
        self.finish_poll(rtc);
        if !self.authenticated.contains(&ssrc) {
            rtc.direct_api().expect_stream_rx(
                Ssrc::from(ssrc),
                None,
                Mid::from(track.mid.as_str()),
                None,
            );
            self.provisional = Some(ssrc);
        }
        true
    }

    fn authenticated(&mut self, rtc: &mut Rtc, ssrc: u32) {
        if self.provisional != Some(ssrc) {
            return;
        }
        self.provisional = None;
        if self.authenticated.len() == 2
            && let Some(retired) = self.authenticated.pop_front()
        {
            rtc.direct_api().remove_stream_rx(Ssrc::from(retired));
        }
        self.authenticated.push_back(ssrc);
    }

    fn finish_poll(&mut self, rtc: &mut Rtc) {
        if let Some(rejected) = self.provisional.take() {
            rtc.direct_api().remove_stream_rx(Ssrc::from(rejected));
        }
    }
}

#[derive(Default)]
struct NvstAudioReceiver {
    last_sequence: Option<(u32, u16)>,
    discontinuity_pending: bool,
}

impl NvstAudioReceiver {
    fn depacketize(
        &mut self,
        track: &NvstAudioTrack,
        header: &BundleRtpHeader,
        payload: Arc<[u8]>,
        received_at_us: u64,
    ) -> Result<Vec<EncodedMediaFrame>, NvstDropReason> {
        let mut source_changed = false;
        let missing_packets = match self.last_sequence {
            Some((ssrc, previous)) if ssrc == *header.ssrc => {
                let delta = header.sequence_number.wrapping_sub(previous);
                if delta == 0 || delta >= 0x8000 {
                    return Ok(Vec::new());
                }
                usize::from(delta - 1)
            }
            Some(_) => {
                source_changed = true;
                0
            }
            None => 0,
        };
        let mut frames = Vec::with_capacity(missing_packets.min(MAX_REDUNDANT_AUDIO_BLOCKS) + 1);
        let mut append = |payload: Arc<[u8]>, timestamp: u32| {
            frames.push(EncodedMediaFrame {
                sender_timing: None,
                mid: track.mid.clone(),
                codec: "opus".to_owned(),
                payload,
                frame_index: None,
                rtp_timestamp: u64::from(timestamp),
                clock_rate_hz: track.clock_rate_hz,
                channels: Some(track.channels),
                received_at_us,
                keyframe: false,
                contiguous: true,
                ssrc: Some(*header.ssrc),
            });
        };
        let recovered_packets = if *header.payload_type == GFN_RED_PAYLOAD_TYPE {
            let red = parse_red_opus(&payload).ok_or(NvstDropReason::MalformedRedAudio)?;
            let recover_count = missing_packets.min(red.redundant.len());
            for block in red
                .redundant
                .iter()
                .skip(red.redundant.len() - recover_count)
            {
                append(
                    Arc::from(block.payload),
                    header
                        .timestamp
                        .wrapping_sub(u32::from(block.timestamp_offset)),
                );
            }
            append(Arc::from(red.primary), header.timestamp);
            recover_count
        } else {
            append(payload, header.timestamp);
            0
        };
        frames[0].contiguous = !source_changed && missing_packets == recovered_packets;
        self.last_sequence = Some((*header.ssrc, header.sequence_number));
        Ok(frames)
    }

    fn deliver(
        &mut self,
        consumer: &MediaConsumer,
        mut frame: EncodedMediaFrame,
    ) -> Result<(), TransportError> {
        frame.contiguous &= !self.discontinuity_pending;
        let result = deliver_media_frame(consumer, frame);
        self.discontinuity_pending = result.is_err();
        result
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RedOpusBlock<'a> {
    timestamp_offset: u16,
    payload: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
struct RedOpusPayload<'a> {
    redundant: Vec<RedOpusBlock<'a>>,
    primary: &'a [u8],
}

fn parse_red_opus(payload: &[u8]) -> Option<RedOpusPayload<'_>> {
    let mut header_offset = 0_usize;
    let mut headers = Vec::new();
    loop {
        let header = *payload.get(header_offset)?;
        let payload_type = header & 0x7f;
        if header & 0x80 == 0 {
            if payload_type != GFN_OPUS_PAYLOAD_TYPE {
                return None;
            }
            let mut block_offset = header_offset.checked_add(1)?;
            let mut redundant = Vec::with_capacity(headers.len());
            for (timestamp_offset, block_len) in headers {
                let block_end = block_offset.checked_add(block_len)?;
                let block = payload.get(block_offset..block_end)?;
                if block.is_empty() || block.len() > MAX_OPUS_PACKET_BYTES {
                    return None;
                }
                redundant.push(RedOpusBlock {
                    timestamp_offset,
                    payload: block,
                });
                block_offset = block_end;
            }
            let primary = payload.get(block_offset..)?;
            return (!primary.is_empty() && primary.len() <= MAX_OPUS_PACKET_BYTES)
                .then_some(RedOpusPayload { redundant, primary });
        }
        if payload_type != GFN_OPUS_PAYLOAD_TYPE || headers.len() == MAX_REDUNDANT_AUDIO_BLOCKS {
            return None;
        }
        let header_bytes = payload.get(header_offset..header_offset.checked_add(4)?)?;
        let timestamp_offset =
            (u16::from(header_bytes[1]) << 6) | (u16::from(header_bytes[2]) >> 2);
        let block_len = (usize::from(header_bytes[2] & 0x03) << 8) | usize::from(header_bytes[3]);
        headers.push((timestamp_offset, block_len));
        header_offset = header_offset.checked_add(4)?;
    }
}

#[cfg(test)]
fn extract_red_opus_primary(payload: &[u8]) -> Option<&[u8]> {
    parse_red_opus(payload).map(|red| red.primary)
}

fn finish_nvst_input_handshake(
    input_state: &mut NvstInputChannelState,
    channels: NvstInputChannels,
    rtc: &mut Rtc,
    transport_origin: Instant,
    input_ready: &AtomicBool,
    event_sender: &Sender<NvstReceiveEvent>,
    version: u16,
) -> bool {
    if !input_state.activation_sent() {
        let timestamp_us = transport_origin
            .elapsed()
            .as_micros()
            .try_into()
            .unwrap_or(u64::MAX);
        if !channels.send_activation(rtc, timestamp_us) {
            let _ = event_sender.send(NvstReceiveEvent::InputUnavailable(
                "input activation could not be queued",
            ));
            return false;
        }
        eprintln!(
            "NVST cursor capture tx: channel={} command=0x0308 enabled=true reason=input-activation",
            channels.label(channels.control_reliable),
        );
        eprintln!(
            "NVST remote cursor tracking tx: channel={} command=0x030d enabled=true reason=input-activation",
            channels.label(channels.control_reliable),
        );
        eprintln!(
            "NVST client state tx: channel={} window_state=19 system_state=0 frame=0",
            channels.label(channels.control_reliable),
        );
        input_state.mark_activation_sent();
    }
    input_ready.store(true, Ordering::Release);
    let _ = event_sender.send(NvstReceiveEvent::InputReady(version));
    true
}

fn classify_nvst_unready_input(
    rtc: &mut Rtc,
    channels: Option<NvstInputChannels>,
    message: &NvstEncodedInput,
) -> NvstInputWrite {
    if !rtc.is_alive()
        || channels.is_some_and(|channels| !channels.encoded_channel_is_open(rtc, message))
    {
        NvstInputWrite::Closed
    } else {
        NvstInputWrite::Deferred
    }
}

#[allow(clippy::too_many_arguments)]
fn send_nvst_captured_input(
    codec: &mut NvstInputCodec,
    delivery: &mut NvstInputDelivery,
    bytes: &[u8],
    timestamp_us: u64,
    reply: Option<mpsc::SyncSender<Result<(), TransportError>>>,
    input_ready: &AtomicBool,
    event_sender: &Sender<NvstReceiveEvent>,
    idle_warning_active: &AtomicBool,
    mut send: impl FnMut(&NvstEncodedInput) -> NvstInputWrite,
) -> bool {
    let result = delivery.submit(codec, bytes, timestamp_us, |message| {
        let outcome = send(message);
        report_nvst_user_input(message, outcome, idle_warning_active, event_sender);
        outcome
    });
    if let Err(error) = &result {
        match error {
            NvstInputDeliveryError::Encoding(error) => {
                eprintln!("NVST input packet rejected: {error}")
            }
            NvstInputDeliveryError::Exhausted => eprintln!("NVST pending input queue exhausted"),
            NvstInputDeliveryError::Closed => eprintln!("NVST input channel closed"),
        }
    }
    let failed = result.is_err();
    if let Some(reply) = reply {
        let _ = reply.send(result.map_err(|_| TransportError::Closed));
    }
    if !failed {
        return true;
    }
    input_ready.store(false, Ordering::Release);
    let _ = event_sender.send(NvstReceiveEvent::InputUnavailable(
        "discrete input delivery failed; stopping to prevent stuck input",
    ));
    false
}

fn report_nvst_user_input(
    message: &NvstEncodedInput,
    outcome: NvstInputWrite,
    idle_warning_active: &AtomicBool,
    event_sender: &Sender<NvstReceiveEvent>,
) {
    if outcome.is_sent()
        && message.is_meaningful()
        && idle_warning_active.swap(false, Ordering::AcqRel)
    {
        let _ = event_sender.send(NvstReceiveEvent::UserInput);
    }
}

struct EndpointGuard {
    runtime: Arc<HidRuntime>,
    token: EndpointToken,
}

impl Drop for EndpointGuard {
    fn drop(&mut self) {
        self.runtime.close_endpoint(self.token);
    }
}

const SONY_SHUTDOWN_FLUSH_BUDGET: Duration = Duration::from_millis(50);

fn queue_hid_shutdown(
    hid_session: &mut HidSession,
    channels: NvstInputChannels,
    rtc: &mut Rtc,
) -> bool {
    let mut queued = true;
    for outbound in hid_session.retire_all() {
        let command = match outbound {
            HidOutbound::Release { low_id, bytes } => sony_report_command(low_id, &bytes),
            HidOutbound::Removal { low_id } => {
                sony_device_change_command(SonyDeviceControl::Removal, low_id)
            }
            HidOutbound::Attach { .. } | HidOutbound::Report { .. } => None,
        };
        if let Some(command) = command {
            queued &= channels.send_control_teardown(rtc, &command);
        }
    }
    queued
}

fn send_generic_hid_actions(
    session: &mut GenericSession,
    actions: Vec<GenericOutbound>,
    mut send: impl FnMut(&[u8], bool) -> bool,
) -> bool {
    for action in actions {
        let teardown = matches!(
            action,
            GenericOutbound::Detach { .. } | GenericOutbound::Report { release: true, .. }
        );
        let Some(command) = generic_hid_command(&action) else {
            return false;
        };
        if !send(&command, teardown) {
            return false;
        }
        session.sent(&action);
    }
    true
}

fn pump_generic_hid_pending(
    runtime: &GenericRuntime,
    session: &mut GenericSession,
    release_epoch: &mut u64,
    mut send: impl FnMut(&[u8], bool) -> bool,
) -> bool {
    let (capture, current_epoch) = runtime.capture_state();
    if *release_epoch != current_epoch {
        let releases = session.set_capture(false);
        if !send_generic_hid_actions(session, releases, &mut send) {
            return false;
        }
        *release_epoch = current_epoch;
    }
    let (inventory, _) = runtime.inventory_snapshot();
    let actions = session.reconcile(&inventory, capture);
    if !send_generic_hid_actions(session, actions, &mut send) {
        return false;
    }
    for item in runtime.drain(32) {
        let actions = match item {
            GenericIngress::Report(report) => session.report(report).into_iter().collect(),
            GenericIngress::Fault { slot, incarnation } => session.fault(slot, incarnation),
            GenericIngress::Release { .. } => Vec::new(),
        };
        if !send_generic_hid_actions(session, actions, &mut send) {
            return false;
        }
    }
    runtime.publish_admissions(session);
    true
}

fn store_generic_hid_message(
    session: &mut GenericSession,
    runtime: &GenericRuntime,
    message: GenericHidMessage<'_>,
    send: impl FnMut(&[u8], bool) -> bool,
) -> bool {
    match message {
        GenericHidMessage::Response {
            request_id,
            control,
            opaque,
            device_id,
        } => {
            session.handle_response(request_id, control, opaque, device_id);
            runtime.publish_admissions(session);
        }
        GenericHidMessage::Output {
            device_id,
            interface,
            operation,
            bytes,
        } => {
            if let Some(output) = session.output(device_id, interface, operation, bytes) {
                let (slot, incarnation) = (output.slot, output.incarnation);
                match runtime.push_output(output) {
                    Ok(())
                    | Err(
                        GenericError::Inactive | GenericError::Unbound | GenericError::StaleSource,
                    ) => {}
                    Err(_) => {
                        let actions = session.fault(slot, incarnation);
                        runtime.publish_admissions(session);
                        return send_generic_hid_actions(session, actions, send);
                    }
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod generic_hid_tests {
    use super::*;
    use opennow_streamer_hid::generic::{GenericDevice, GenericInterface, GenericReport};

    fn device(incarnation: u64) -> GenericDevice {
        GenericDevice {
            slot: 0,
            incarnation,
            vendor: 0x044f,
            product: 0x0402,
            revision: 0x0100,
            interfaces: vec![GenericInterface {
                number: 2,
                descriptor: vec![
                    0x05, 0x01, 0x09, 0x04, 0xa1, 0x01, 0x05, 0x09, 0x19, 0x01, 0x29, 0x08, 0x15,
                    0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x05, 0x01, 0x09, 0x30,
                    0x26, 0xff, 0x00, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02, 0xc0,
                ],
            }],
        }
    }

    fn report(axis: u8) -> GenericReport {
        GenericReport {
            slot: 0,
            incarnation: 1,
            interface: 2,
            operation: 0,
            error: false,
            bytes: vec![0xff, axis],
        }
    }

    fn runtime() -> GenericRuntime {
        let runtime = GenericRuntime::new();
        runtime.replace_inventory(vec![device(1)]).unwrap();
        runtime.bind_session(1);
        runtime.set_capture(true);
        runtime
    }

    fn admit(runtime: &GenericRuntime, session: &mut GenericSession) {
        assert!(pump_generic_hid_pending(
            runtime,
            session,
            &mut 0,
            |_, teardown| {
                assert!(!teardown);
                true
            }
        ));
        session.handle_response(10, 1, 0, 42);
        assert!(session.output(42, 2, 0, &[1]).is_some());
    }

    #[test]
    fn generic_admission_publication_tracks_server_response_and_pause_detach() {
        use opennow_streamer_hid::generic::GenericAdmission;
        for control in [0, 1, 2, 255] {
            let runtime = runtime();
            let mut source = device(1);
            source.interfaces[0].descriptor.clear();
            runtime.replace_inventory(vec![source]).unwrap();
            let mut session = GenericSession::new(1);
            let mut release_epoch = 0;
            assert!(pump_generic_hid_pending(
                &runtime,
                &mut session,
                &mut release_epoch,
                |_, _| true
            ));
            assert_eq!(
                runtime.admissions_snapshot()[0].admission,
                GenericAdmission::Pending
            );
            assert!(store_generic_hid_message(
                &mut session,
                &runtime,
                GenericHidMessage::Response {
                    request_id: 10,
                    control,
                    opaque: u32::MAX,
                    device_id: 42,
                },
                |_, _| true
            ));
            let expected = if control == 1 {
                GenericAdmission::Admitted
            } else {
                GenericAdmission::Declined
            };
            assert_eq!(runtime.admissions_snapshot()[0].admission, expected);
            if control != 1 {
                continue;
            }
            runtime.set_capture(false);
            assert!(pump_generic_hid_pending(
                &runtime,
                &mut session,
                &mut release_epoch,
                |_, teardown| teardown
            ));
            let status = runtime.admissions_snapshot()[0];
            assert_eq!(status.incarnation, 1);
            assert_eq!(status.admission, GenericAdmission::Pending);
            runtime.set_capture(true);
            assert!(pump_generic_hid_pending(
                &runtime,
                &mut session,
                &mut release_epoch,
                |_, teardown| !teardown
            ));
            assert_eq!(
                runtime.admissions_snapshot()[0].admission,
                GenericAdmission::Pending
            );
        }
    }

    #[test]
    fn generic_registration_accepts_only_pending_sent_control_one_and_rejects_stale_ack() {
        let runtime = runtime();
        let mut session = GenericSession::new(1);
        assert!(!pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |_, _| false
        ));
        session.handle_response(10, 1, 0, 42);
        assert!(session.output(42, 2, 0, &[1]).is_none());
        for (control, opaque, returned) in [(3, 0, 42), (1, 0, 255), (1, 0, 9)] {
            let mut session = GenericSession::new(1);
            assert!(pump_generic_hid_pending(
                &runtime,
                &mut session,
                &mut 0,
                |_, _| true
            ));
            session.handle_response(99, 1, 0, 42);
            assert!(session.output(42, 2, 0, &[1]).is_none());
            session.handle_response(10, control, opaque, returned);
            assert!(session.output(returned, 2, 0, &[1]).is_none());
        }
        let mut session = GenericSession::new(1);
        admit(&runtime, &mut session);
        let actions = session.retire_all();
        assert!(send_generic_hid_actions(
            &mut session,
            actions,
            |_, teardown| teardown
        ));
        runtime.replace_inventory(vec![device(2)]).unwrap();
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |_, _| true
        ));
        session.handle_response(10, 1, 0, 43);
        assert!(session.output(43, 2, 0, &[1]).is_none());
        session.handle_response(11, 1, 0xf, 44);
        assert_eq!(session.output(44, 2, 0, &[1]).unwrap().incarnation, 2);
    }

    #[test]
    fn generic_release_uses_last_successful_send_and_precedes_collapsed_capture_reports() {
        let runtime = runtime();
        let mut session = GenericSession::new(1);
        admit(&runtime, &mut session);
        runtime.submit_report(report(0xa5)).unwrap();
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |_, _| true
        ));
        runtime.submit_report(report(0x55)).unwrap();
        assert!(!pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |_, _| false
        ));
        runtime.set_capture(false);
        runtime.set_capture(true);
        runtime.submit_report(report(0x66)).unwrap();
        let mut sent = vec![];
        let mut epoch = 0;
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut epoch,
            |command, teardown| {
                sent.push((command.to_vec(), teardown));
                true
            }
        ));
        assert_eq!(epoch, 1);
        assert_eq!(sent.len(), 2);
        assert_eq!(&sent[0].0[12..], &[0, 0xa5]);
        assert!(sent[0].1);
        assert_eq!(&sent[1].0[12..], &[0xff, 0x66]);
        assert!(!sent[1].1);
        runtime.set_capture(false);
        assert!(!pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut epoch,
            |_, _| false
        ));
        assert_eq!(epoch, 1);
    }

    #[test]
    fn generic_wire_response_and_empty_get_error_round_trip_without_sony_haptics() {
        let runtime = runtime();
        let mut session = GenericSession::new(1);
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |_, _| true
        ));
        let response = [0x06, 0x02, 0x0b, 0, 0x1a, 0, 0, 0, 10, 1, 0, 0, 0, 0xf, 42];
        for_each_generic_hid_message(&response, |message| {
            assert!(store_generic_hid_message(
                &mut session,
                &runtime,
                message,
                |_, _| true
            ));
        });
        assert!(session.output(42, 2, 0, &[1]).is_some());
        let get = [0x06, 0x02, 0x0a, 0, 0x11, 0, 0, 0, 42, 2, 3, 1, 0, 1];
        for_each_generic_hid_message(&get, |message| {
            assert!(store_generic_hid_message(
                &mut session,
                &runtime,
                message,
                |_, _| true
            ));
        });
        let output = runtime.take_output().unwrap();
        assert_eq!(output.bytes, [1, 0, 1]);
        runtime
            .submit_report(GenericReport {
                slot: output.slot,
                incarnation: output.incarnation,
                interface: output.interface,
                operation: output.operation,
                error: true,
                bytes: vec![],
            })
            .unwrap();
        let mut sent = vec![];
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |command, teardown| {
                assert!(!teardown);
                sent.push(command.to_vec());
                true
            }
        ));
        assert_eq!(
            sent,
            vec![vec![0x0d, 0x02, 8, 0, 0x22, 0x11, 0, 0, 0, 42, 1, 3]]
        );
        runtime.submit_report(report(0xa5)).unwrap();
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |_, _| true
        ));
        runtime.set_capture(false);
        sent.clear();
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |command, teardown| {
                assert!(teardown);
                sent.push(command.to_vec());
                true
            }
        ));
        assert_eq!(sent.len(), 1);
        assert_eq!(&sent[0][12..], &[0, 0xa5]);
    }

    #[test]
    fn generic_drain_is_bounded_and_fault_or_inventory_removal_releases_before_detach() {
        let runtime = runtime();
        let mut session = GenericSession::new(1);
        admit(&runtime, &mut session);
        for _ in 0..40 {
            runtime.submit_report(report(0x77)).unwrap();
        }
        let mut count = 0;
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |_, _| {
                count += 1;
                true
            }
        ));
        assert_eq!(count, 32);
        assert_eq!(runtime.drain(32).len(), 8);
        for _ in 0..64 {
            runtime.submit_report(report(0x77)).unwrap();
        }
        assert_eq!(
            runtime.submit_report(report(0x77)),
            Err(GenericError::Overflow)
        );
        let mut sent = vec![];
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |command, teardown| {
                sent.push(command.to_vec());
                assert!(teardown);
                true
            }
        ));
        assert_eq!(sent.len(), 2);
        assert_eq!(&sent[0][12..], &[0, 0x77]);
        assert_eq!(&sent[1][12..14], &[42, 3]);
        assert!(session.output(42, 2, 0, &[1]).is_none());
        runtime.replace_inventory(vec![device(2)]).unwrap();
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |_, _| true
        ));
        session.handle_response(11, 1, 0, 43);
        runtime.replace_inventory(vec![]).unwrap();
        sent.clear();
        assert!(pump_generic_hid_pending(
            &runtime,
            &mut session,
            &mut 0,
            |command, teardown| {
                sent.push(command.to_vec());
                assert!(teardown);
                true
            }
        ));
        assert_eq!(sent.len(), 1);
        assert_eq!(&sent[0][12..14], &[43, 3]);
    }

    #[test]
    fn generic_outputs_are_typed_and_overflow_retires_source_or_reports_queue_failure() {
        for queues_release in [true, false] {
            let runtime = runtime();
            let mut session = GenericSession::new(1);
            admit(&runtime, &mut session);
            runtime.submit_report(report(0xa5)).unwrap();
            assert!(pump_generic_hid_pending(
                &runtime,
                &mut session,
                &mut 0,
                |_, _| true
            ));
            for _ in 0..32 {
                assert!(store_generic_hid_message(
                    &mut session,
                    &runtime,
                    GenericHidMessage::Output {
                        device_id: 42,
                        interface: 2,
                        operation: 3,
                        bytes: &[1, 0, 1],
                    },
                    |_, _| panic!("valid output should not send transport response")
                ));
            }
            let mut sent = vec![];
            assert_eq!(
                store_generic_hid_message(
                    &mut session,
                    &runtime,
                    GenericHidMessage::Output {
                        device_id: 42,
                        interface: 2,
                        operation: 3,
                        bytes: &[1, 0, 1],
                    },
                    |command, teardown| {
                        sent.push(command.to_vec());
                        assert!(teardown);
                        queues_release
                    }
                ),
                queues_release
            );
            assert!(session.output(42, 2, 0, &[1]).is_none());
            assert_eq!(sent.len(), if queues_release { 2 } else { 1 });
            let output = runtime.take_output().unwrap();
            assert_eq!(
                (
                    output.slot,
                    output.incarnation,
                    output.interface,
                    output.operation
                ),
                (0, 1, 2, 3)
            );
            assert_eq!(output.bytes, [1, 0, 1]);
        }
    }

    #[test]
    fn generic_shutdown_queues_release_and_detach_and_invalid_descriptor_uses_detach() {
        for valid_descriptor in [true, false] {
            let runtime = runtime();
            if !valid_descriptor {
                let mut entry = device(1);
                entry.interfaces[0].descriptor.clear();
                runtime.replace_inventory(vec![entry]).unwrap();
            }
            let mut session = GenericSession::new(1);
            admit(&runtime, &mut session);
            runtime.submit_report(report(0xa5)).unwrap();
            assert!(pump_generic_hid_pending(
                &runtime,
                &mut session,
                &mut 0,
                |_, _| true
            ));
            let mut sent = vec![];
            let actions = session.retire_all();
            assert!(send_generic_hid_actions(
                &mut session,
                actions,
                |command, teardown| {
                    sent.push(command.to_vec());
                    assert!(teardown);
                    true
                }
            ));
            assert_eq!(sent.len(), if valid_descriptor { 2 } else { 1 });
            assert_eq!(&sent.last().unwrap()[12..14], &[42, 3]);
            runtime.unbind_session(1);
            assert!(runtime.take_output().is_none());
            assert!(session.retire_all().is_empty());
        }
    }
}

fn forward_rtc_outputs<F: FnMut(&Output)>(rtc: &mut Rtc, mut transmit: F, budget: Duration) {
    let deadline = Instant::now() + budget;
    while Instant::now() < deadline {
        match rtc.poll_output() {
            Ok(output @ Output::Transmit(_)) => transmit(&output),
            Ok(_) | Err(_) => break,
        }
    }
}

fn pump_hid_pending(
    hid_runtime: &HidRuntime,
    hid_session: &mut HidSession,
    input_codec: &mut NvstInputCodec,
    channels: NvstInputChannels,
    rtc: &mut Rtc,
    published_mask: &mut u16,
    timestamp_us: u64,
) -> bool {
    if hid_runtime.session_generation().is_none() {
        return true;
    }
    let (inventory, inventory_epoch) = hid_runtime.inventory_snapshot();
    let mut attaches = Vec::new();
    for item in hid_session.reconcile(&inventory) {
        match item {
            HidOutbound::Release { low_id, bytes } => {
                if let Some(command) = sony_report_command(low_id, &bytes)
                    && !channels.send_control_teardown(rtc, &command)
                {
                    return false;
                }
            }
            HidOutbound::Removal { low_id } => {
                if let Some(command) =
                    sony_device_change_command(SonyDeviceControl::Removal, low_id)
                    && !channels.send_control_teardown(rtc, &command)
                {
                    return false;
                }
            }
            HidOutbound::Attach { low_id } => attaches.push(low_id),
            HidOutbound::Report { .. } => {}
        }
    }
    let mask = hid_session.rich_slot_mask();
    hid_runtime.set_session_admission(mask, inventory_epoch);
    if mask != *published_mask {
        let retirement = input_codec.set_rich_slot_mask(mask, timestamp_us);
        let mut failed = false;
        for message in &retirement {
            if !channels.send_encoded(rtc, message).is_sent() {
                failed = true;
                break;
            }
        }
        if !failed {
            *published_mask = mask;
        } else {
            return false;
        }
    }
    for low_id in attaches {
        if let Some(command) = sony_device_change_command(SonyDeviceControl::Attach, low_id)
            && !channels.send_control(rtc, &command)
        {
            return false;
        }
    }
    let mut published = true;
    for item in hid_runtime.drain(DRAIN_PER_ITERATION) {
        let (slot, faulted, observed_at_us) = match item {
            IngressItem::Snapshot(snapshot) => {
                if let Some((low_id, bytes)) = hid_session.build_report(&snapshot)
                    && let Some(command) = sony_report_command(low_id, &bytes)
                    && !channels.send_control(rtc, &command)
                {
                    published = false;
                }
                continue;
            }
            IngressItem::Release {
                slot,
                observed_at_us,
                ..
            } => (slot, false, observed_at_us),
            IngressItem::Fault {
                slot,
                observed_at_us,
                ..
            } => (slot, true, observed_at_us),
        };
        hid_session.observe_slot(slot, observed_at_us);
        if let Some((low_id, bytes)) = hid_session.release_snapshot(slot)
            && let Some(command) = sony_report_command(low_id, &bytes)
            && !channels.send_control_teardown(rtc, &command)
        {
            published = false;
        }
        if faulted {
            eprintln!(
                "Sony source in slot {slot} overflowed its bounded mailbox and was neutralized"
            );
        }
    }
    published
}

fn store_sony_output(
    hid_session: &mut HidSession,
    hid_runtime: &HidRuntime,
    low_id: u8,
    operation: &[u8],
    haptics: &NvstHaptics,
) {
    let Some(rumble) = hid_session.take_output(operation, low_id) else {
        return;
    };
    if !hid_runtime.output_admitted(rumble.slot) {
        return;
    }
    haptics.store_sony(rumble);
}

fn run_nvst_webrtc_bundle(
    socket: UdpSocket,
    config: NvstVideoConfig,
    commands: CommandReceiver,
    outputs: NvstReceiverOutputs,
    transport_origin: Instant,
    setup: NvstWorkerSetup,
    mut send_keepalive: impl FnMut(&UdpSocket, &[u8], SocketAddr) -> std::io::Result<usize>,
) {
    let NvstWorkerSetup {
        rtc: Some(mut rtc),
        hid_runtime,
        upstream_ready,
    } = setup
    else {
        unreachable!("WebRTC bundle requires an RTC instance");
    };
    let NvstReceiverOutputs {
        media_consumer,
        event_sender,
        input_ready,
        microphone,
    } = outputs;
    let bundle_peer = config.bundle_peer();
    let local_port = socket.local_addr().map_or(0, |addr| addr.port());
    let ping_payload = config
        .bundle_natt_remote_username
        .clone()
        .unwrap_or_else(|| "PING".to_owned());
    log_udp_receiver_start(
        "bundle",
        &socket,
        bundle_peer,
        &config,
        ping_payload.as_bytes(),
    );
    let stun_credentials = config.stun_credentials.clone();
    let feedback = config.feedback();
    let audio_track = config.audio_track().cloned();
    // With a dedicated Mjolnir video socket the bundle only carries
    // control/audio keepalive traffic; the Mjolnir receiver owns the media
    // timeout, so the bundle must not raise a spurious media recovery.
    let unified_socket = config.unified_socket;
    let owns_media_timeout = config.mjolnir_udp_port.is_none();
    let mjolnir = config.carries_mjolnir_video();
    let hid_device_mask = config.hid_device_mask();
    let physical_local = socket.local_addr().ok().map_or_else(
        || bundle_peer,
        |local| routed_host_addr(Some(bundle_peer), local),
    );
    let receive_destination = logical_ice_addr(physical_local, 1);
    let receive_source = logical_ice_addr(bundle_peer, 2);
    let max_control_report_bytes = config.max_control_report_bytes;
    let mut receiver = NvstVideoReceiver::new(config);
    let mut video_delivery_gap = false;
    let mut datagram = vec![0_u8; 65_536];
    let mut inbound_datagrams = 0_u64;
    let mut outbound_datagrams = 0_u64;
    let mut keepalive = UdpKeepaliveState::default();
    let mut ice_responses = IceResponseTracker::default();
    let mut ice_ping_responses = 0;
    let mut last_hole_punch = Instant::now() - PING_INTERVAL_BEFORE_CONNECTION;
    let mut audio_streams = NvstAudioStreams::default();
    let mut dtls_ready = false;
    let mut microphone_generation = 0;
    let mut microphone_sequence = 0_u64;
    // RTCP-over-SCTP (`rtcp1`) feedback channel state.
    let mut sctp_started = false;
    let mut rtcp_channel: Option<ChannelId> = None;
    let mut rtcp_channel_open = false;
    let mut control_partial_open = false;
    let rtcp_sender_ssrc = RTCP_SENDER_SSRC;
    let mut last_rtcp_send = Instant::now() - SRTCP_RR_INTERVAL;
    let mut last_recovery_send = Instant::now();
    let mut last_keyframe_attempt = Instant::now() - IDR_RETRY_INTERVAL;
    let mut keyframe_attempts = 0_u64;
    let mut last_keyframe_attempt_log: Option<Instant> = None;
    let mut rtcp_reports_sent = 0_u64;
    let mut control_reports = ControlReportBatch::new(Instant::now(), max_control_report_bytes);
    let control_stats_origin = Instant::now();
    let mut last_control_stats_log = Instant::now();
    let mut frame_pacing_reports_sent = 0_u64;
    let mut sctp_started_at: Option<Instant> = None;
    let mut input_channels: Option<NvstInputChannels> = None;
    let mut hid_session = hid_runtime.as_ref().map(|_| {
        HidSession::new(SonyCapability {
            server_mask: hid_device_mask,
            ..SonyCapability::default()
        })
    });
    let mut hid_published_mask = 0_u16;
    let mut generic_session = hid_runtime
        .as_ref()
        .map(|runtime| GenericSession::new(runtime.session_generation().unwrap_or(0)));
    let mut generic_release_epoch = 0;
    let mut input_state = NvstInputChannelState::default();
    let mut input_codec = NvstInputCodec::default();
    let mut input_delivery = NvstInputDelivery::default();
    let mut last_input_types = Vec::new();
    let mut mouse_motion_packets = 0_u64;
    let mut cursor_capture = NvstCursorCapture::default();
    let mut control_keepalive_at = next_control_keepalive(Instant::now());
    let mut control_keepalive_health = ControlKeepaliveHealth::default();
    let mut server_control_diagnostics = ServerControlDiagnostics::default();
    let mut upstream_ready = upstream_ready;
    let mut upstream_allowed = upstream_ready.is_none();
    let mut pending_input_version = None;
    let mut audio_receiver = NvstAudioReceiver::default();
    let mut audio_jitter = audio_track
        .as_ref()
        .map(|track| AudioJitterBuffer::new(track.clock_rate_hz));
    let mut last_audio_jitter_log = Instant::now();
    let mut liveness = BundleLiveness::default();
    'bundle: loop {
        let now = Instant::now();
        if let Some(ready) = upstream_ready.as_ref() {
            match ready.try_recv() {
                Ok(()) => {
                    feedback.complete_play(now);
                    upstream_allowed = true;
                    upstream_ready = None;
                    control_keepalive_at = now;
                    if sctp_started {
                        sctp_started_at = Some(now);
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::UpstreamGateClosed),
                    );
                    break 'bundle;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if upstream_allowed
            && let Some(channels) = input_channels
            && let Some(version) = pending_input_version.take()
        {
            if !input_state.activation_sent() {
                cursor_capture.activate(now);
                let _ = event_sender.send(NvstReceiveEvent::CursorCapture(true));
            }
            finish_nvst_input_handshake(
                &mut input_state,
                channels,
                &mut rtc,
                transport_origin,
                &input_ready,
                &event_sender,
                version,
            );
        }
        for _ in 0..COMMANDS_PER_ITERATION {
            match commands.try_recv() {
                Ok(UdpReceiverCommand::Pause) => forward_optional(&event_sender, receiver.pause()),
                Ok(UdpReceiverCommand::Resume) => {
                    forward_optional(&event_sender, receiver.resume())
                }
                Ok(UdpReceiverCommand::Recover) => {
                    opennow_streamer_protocol::log::log_async(
                        "WARN",
                        "nvst-bundle",
                        &format!(
                            "recovery-snapshot {} inbound={inbound_datagrams} outbound={outbound_datagrams} dtls_ready={dtls_ready} sctp_started={sctp_started} input_ready={}",
                            liveness.snapshot(Instant::now()),
                            input_ready.load(Ordering::Acquire),
                        ),
                    );
                    forward_optional(&event_sender, receiver.recover())
                }
                Ok(UdpReceiverCommand::SendText { text, timestamp_us }) => {
                    let result = input_delivery.submit_text(text, timestamp_us, |message| {
                        let outcome = if upstream_allowed
                            && input_state.is_ready()
                            && let Some(channels) = input_channels
                        {
                            input_state.send_encoded(channels, &mut rtc, message)
                        } else {
                            classify_nvst_unready_input(&mut rtc, input_channels, message)
                        };
                        report_nvst_user_input(
                            message,
                            outcome,
                            &feedback.idle_warning_active,
                            &event_sender,
                        );
                        outcome
                    });
                    match result {
                        Ok(()) => {}
                        Err(NvstInputDeliveryError::Exhausted) => {
                            let _ = event_sender
                                .send(NvstReceiveEvent::TextRejected("paste-queue-full"));
                        }
                        Err(_) => {
                            input_ready.store(false, Ordering::Release);
                            let _ = event_sender.send(NvstReceiveEvent::InputUnavailable(
                                "text input channel closed",
                            ));
                            forward_optional(
                                &event_sender,
                                receiver.stop(NvstStopCause::InputDeliveryFailed),
                            );
                            break 'bundle;
                        }
                    }
                }
                Ok(UdpReceiverCommand::SendInput { bytes, reply }) => {
                    if upstream_allowed
                        && input_state.is_ready()
                        && let Some(channels) = input_channels
                    {
                        let input_types = native_input_types(&bytes);
                        let should_log = verbose_diagnostics_enabled()
                            && match input_types.as_ref() {
                                Ok(types) => {
                                    let only_motion = !types.is_empty()
                                        && types.iter().all(|input_type| {
                                            native_input_type_is_motion(*input_type)
                                        });
                                    if only_motion {
                                        mouse_motion_packets = mouse_motion_packets.wrapping_add(1);
                                    }
                                    let changed = *types != last_input_types;
                                    if changed {
                                        last_input_types.clone_from(types);
                                    }
                                    changed || !only_motion || mouse_motion_packets % 120 == 1
                                }
                                Err(_) => true,
                            };
                        if should_log {
                            match input_types.as_ref() {
                                Ok(types) => {
                                    let names = types
                                        .iter()
                                        .map(|input_type| {
                                            format!(
                                                "{}({input_type})",
                                                native_input_type_name(*input_type)
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .join(",");
                                    eprintln!(
                                        "NVST native input rx: events=[{names}] bytes={} raw={}",
                                        bytes.len(),
                                        diagnostic_hex(&bytes, 128),
                                    );
                                }
                                Err(error) => eprintln!(
                                    "NVST native input rx undecodable: error={error} bytes={} raw={}",
                                    bytes.len(),
                                    diagnostic_hex(&bytes, 128),
                                ),
                            }
                        }
                        let timestamp_us = transport_origin
                            .elapsed()
                            .as_micros()
                            .try_into()
                            .unwrap_or(u64::MAX);
                        if !send_nvst_captured_input(
                            &mut input_codec,
                            &mut input_delivery,
                            &bytes,
                            timestamp_us,
                            reply,
                            &input_ready,
                            &event_sender,
                            &feedback.idle_warning_active,
                            |message| {
                                if should_log {
                                    eprintln!(
                                        "NVST encoded input tx: route={:?} bytes={} raw={}",
                                        message.route,
                                        message.bytes.len(),
                                        diagnostic_hex(&message.bytes, 128),
                                    );
                                }
                                input_state.send_encoded(channels, &mut rtc, message)
                            },
                        ) {
                            forward_optional(
                                &event_sender,
                                receiver.stop(NvstStopCause::InputDeliveryFailed),
                            );
                            break 'bundle;
                        }
                    } else {
                        let timestamp_us = transport_origin
                            .elapsed()
                            .as_micros()
                            .try_into()
                            .unwrap_or(u64::MAX);
                        if !send_nvst_captured_input(
                            &mut input_codec,
                            &mut input_delivery,
                            &bytes,
                            timestamp_us,
                            reply,
                            &input_ready,
                            &event_sender,
                            &feedback.idle_warning_active,
                            |message| {
                                classify_nvst_unready_input(&mut rtc, input_channels, message)
                            },
                        ) {
                            forward_optional(
                                &event_sender,
                                receiver.stop(NvstStopCause::InputDeliveryFailed),
                            );
                            break 'bundle;
                        }
                    }
                }
                command @ (Ok(UdpReceiverCommand::Stop(_)) | Err(TryRecvError::Disconnected)) => {
                    let cause = match command {
                        Ok(UdpReceiverCommand::Stop(cause)) => cause,
                        _ => NvstStopCause::ControllerClosed,
                    };
                    if matches!(cause, NvstStopCause::InputDeliveryFailed) {
                        input_ready.store(false, Ordering::Release);
                        let _ = event_sender.send(NvstReceiveEvent::InputUnavailable(
                            "discrete input admission exhausted; stopping to prevent stuck input",
                        ));
                    }
                    opennow_streamer_protocol::log::log_async(
                        "INFO",
                        "nvst-bundle",
                        &format!(
                            "stop-snapshot {cause} {} inbound={inbound_datagrams} outbound={outbound_datagrams} dtls_ready={dtls_ready} sctp_started={sctp_started}",
                            liveness.snapshot(Instant::now()),
                        ),
                    );
                    forward_optional(&event_sender, receiver.stop(cause));
                    break 'bundle;
                }
                Err(TryRecvError::Empty) => break,
            }
        }

        if upstream_allowed
            && let Some(channels) = input_channels
            && input_delivery
                .flush(|message| {
                    let outcome = if input_state.is_ready() {
                        input_state.send_encoded(channels, &mut rtc, message)
                    } else {
                        classify_nvst_unready_input(&mut rtc, Some(channels), message)
                    };
                    report_nvst_user_input(
                        message,
                        outcome,
                        &feedback.idle_warning_active,
                        &event_sender,
                    );
                    outcome
                })
                .is_err()
        {
            input_ready.store(false, Ordering::Release);
            let _ = event_sender.send(NvstReceiveEvent::InputUnavailable(
                "discrete input delivery failed; stopping to prevent stuck input",
            ));
            forward_optional(
                &event_sender,
                receiver.stop(NvstStopCause::InputDeliveryFailed),
            );
            break 'bundle;
        }

        // Official first burst is three ICE Binding Requests, plus NATT
        // ping-string PING. After DTLS they keep pinging at 100ms.
        if upstream_allowed && input_state.control_is_open() && now >= control_keepalive_at {
            if let Some(channels) = input_channels {
                control_keepalive_health.record(channels.send_keepalive(&mut rtc, 0));
            }
            control_keepalive_at = next_control_keepalive(now);
        }
        if upstream_allowed
            && let Some(channels) = input_channels
            && cursor_capture.update(now, |command| match command {
                CursorCommand::Capture(enabled) => {
                    channels.send_mouse_cursor_capture(&mut rtc, enabled)
                }
                CursorCommand::Tracking => channels.send_remote_cursor_tracking(&mut rtc, true),
            })
        {
            let _ = event_sender.send(NvstReceiveEvent::CursorCapture(false));
        }
        if upstream_allowed
            && input_state.is_ready()
            && input_delivery.is_empty()
            && let (Some(hid_runtime), Some(hid_session), Some(channels)) =
                (hid_runtime.as_ref(), hid_session.as_mut(), input_channels)
        {
            let timestamp_us = now
                .duration_since(transport_origin)
                .as_micros()
                .try_into()
                .unwrap_or(u64::MAX);
            if !pump_hid_pending(
                hid_runtime,
                hid_session,
                &mut input_codec,
                channels,
                &mut rtc,
                &mut hid_published_mask,
                timestamp_us,
            ) {
                input_ready.store(false, Ordering::Release);
                let _ = event_sender.send(NvstReceiveEvent::InputUnavailable(
                    "sony hid output could not be queued; stopping to prevent stuck input",
                ));
                forward_optional(
                    &event_sender,
                    receiver.stop(NvstStopCause::HidOutputBlocked),
                );
                break 'bundle;
            }
        }
        if upstream_allowed
            && input_state.is_ready()
            && let (Some(runtime), Some(session), Some(channels)) = (
                hid_runtime.as_ref(),
                generic_session.as_mut(),
                input_channels,
            )
            && !pump_generic_hid_pending(
                &runtime.generic,
                session,
                &mut generic_release_epoch,
                |command, teardown| {
                    if teardown {
                        channels.send_control_teardown(&mut rtc, command)
                    } else {
                        channels.send_control(&mut rtc, command)
                    }
                },
            )
        {
            input_ready.store(false, Ordering::Release);
            let _ = event_sender.send(NvstReceiveEvent::InputUnavailable(
                "generic hid output could not be queued; stopping to prevent stuck input",
            ));
            forward_optional(
                &event_sender,
                receiver.stop(NvstStopCause::HidOutputBlocked),
            );
            break 'bundle;
        }
        if upstream_allowed && input_state.handshake_timed_out(sctp_started_at, now) {
            let _ = event_sender.send(NvstReceiveEvent::InputUnavailable(
                "input handshake timed out",
            ));
            input_ready.store(false, Ordering::Release);
            forward_optional(
                &event_sender,
                receiver.stop(NvstStopCause::InputDeliveryFailed),
            );
            break 'bundle;
        }
        let ping_interval = if dtls_ready {
            PING_INTERVAL_AFTER_CONNECTION
        } else {
            PING_INTERVAL_BEFORE_CONNECTION
        };
        if now.duration_since(last_hole_punch) >= ping_interval
            && let Some(credentials) = stun_credentials.as_ref()
        {
            let mut ice_bytes = 0_usize;
            if !dtls_ready {
                for _ in 0..3 {
                    let mut ice_tid = [0_u8; 12];
                    if getrandom::fill(&mut ice_tid).is_ok() {
                        let ice = build_stun_binding_request(credentials, &ice_tid);
                        ice_bytes = ice.len();
                        if let Err(error) = socket.send_to(&ice, bundle_peer) {
                            if udp_icmp_port_unreachable(&error) {
                                continue;
                            }
                            eprintln!("NVST ICE send failed: {error}");
                            forward_optional(
                                &event_sender,
                                receiver.stop(NvstStopCause::socket("bundle-ice-send", &error)),
                            );
                            break 'bundle;
                        }
                    }
                }
            }
            let mut natt_tid = [0_u8; 12];
            let natt = if getrandom::fill(&mut natt_tid).is_ok() {
                let natt = build_natt_hole_punch_request(
                    &credentials.local_username_fragment,
                    ping_payload.as_bytes(),
                    &credentials.remote_password,
                    &natt_tid,
                );
                let sent_at = Instant::now();
                let result = send_keepalive(&socket, &natt, bundle_peer);
                let sent = result.is_ok();
                if let Err(error) = keepalive.record_send(
                    result,
                    Some(natt_tid),
                    sent_at,
                    receiver.config.timeout,
                    "bundle-natt-send",
                    local_port,
                ) {
                    log_udp_error("bundle-natt-send", local_port, &error);
                    eprintln!("NVST NATT send failed: {error}");
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::socket("bundle-natt-send", &error)),
                    );
                    break 'bundle;
                }
                sent.then_some(natt)
            } else {
                None
            };
            if natt.is_some() && (keepalive.pings_sent == 1 || keepalive.pings_sent % 50 == 0) {
                eprintln!(
                    "NVST hole-punch ping={} dest={bundle_peer} iceBurst={} iceBytes={ice_bytes} nattBytes={} credentials=redacted",
                    keepalive.pings_sent,
                    if dtls_ready { 0 } else { 3 },
                    natt.as_ref().map_or(0, Vec::len),
                );
            }
            last_hole_punch = now;
        }

        if upstream_allowed
            && control_partial_open
            && let Some(channels) = input_channels
        {
            let mut writable = !control_reports.flush_due(now)
                || control_reports.flush(now, &feedback, |bytes| {
                    channels.send_partial_control(&mut rtc, bytes)
                });
            while writable {
                if !control_reports.fits(FRAME_ACK_RECORD_LEN) {
                    writable = control_reports.flush(now, &feedback, |bytes| {
                        channels.send_partial_control(&mut rtc, bytes)
                    });
                    if !writable {
                        break;
                    }
                }
                let Some(frame) = feedback.take_completed_frame() else {
                    break;
                };
                let ack = frame.command(transport_origin).encoded();
                control_reports.append_ack(frame, &ack, now);
                if !control_reports.fits(FRAME_ACK_RECORD_LEN) {
                    writable = control_reports.flush(now, &feedback, |bytes| {
                        channels.send_partial_control(&mut rtc, bytes)
                    });
                }
            }
            if writable
                && feedback.presentation().send_due(now, |report| {
                    channels.send_partial_control(&mut rtc, &frame_pacing_report(report).encoded())
                })
            {
                frame_pacing_reports_sent = frame_pacing_reports_sent.saturating_add(1);
            }
            if writable
                && control_reports.qos.is_none()
                && now.duration_since(control_reports.last_qos_send) >= QOS_REPORT_INTERVAL
            {
                let report = feedback.qos_report_at(
                    &control_reports.last_qos_report,
                    now.saturating_duration_since(transport_origin),
                    now,
                );
                let command = report.command().encoded();
                if !control_reports.fits(command.len()) {
                    writable = control_reports.flush(now, &feedback, |bytes| {
                        channels.send_partial_control(&mut rtc, bytes)
                    });
                }
                if writable {
                    control_reports.append_qos(report, &command, now);
                    let _ = control_reports.flush(now, &feedback, |bytes| {
                        channels.send_partial_control(&mut rtc, bytes)
                    });
                }
            }
        }

        if now.duration_since(last_control_stats_log) >= Duration::from_secs(10) {
            let input_stats = input_delivery.snapshot();
            opennow_streamer_protocol::log::log_async(
                "INFO",
                "nvst-input",
                &format!(
                    "pendingMessages={} pendingBytes={} pendingTextMessages={} pendingTextBytes={} deferredWrites={} droppedMotion={}",
                    input_stats.pending_messages,
                    input_stats.pending_bytes,
                    input_stats.pending_text_messages,
                    input_stats.pending_text_bytes,
                    input_stats.deferred_writes,
                    input_stats.dropped_motion,
                ),
            );
            opennow_streamer_protocol::log::log_async(
                "INFO",
                "nvst-control",
                &format!(
                    "keepaliveFailures={} keepaliveConsecutiveFailures={} keepaliveRecoveries={} unknownCommands={} lastUnknownCommand={:?} malformedCommands={} invalidStreamCommands={}",
                    control_keepalive_health.failures,
                    control_keepalive_health.consecutive_failures,
                    control_keepalive_health.recoveries,
                    server_control_diagnostics.unknown,
                    server_control_diagnostics.last_unknown,
                    server_control_diagnostics.malformed,
                    server_control_diagnostics.invalid_stream,
                ),
            );
            opennow_streamer_protocol::log::log_async(
                "INFO",
                "nvst-bundle",
                &format!(
                    "{} local_port={local_port} peer_port={} inbound={inbound_datagrams} outbound={outbound_datagrams} pings={} keepalive_deferred={} dtls_ready={dtls_ready} sctp_started={sctp_started} frame_ack={} pacing={frame_pacing_reports_sent} qos={} videoBytesAssembled={} qosBweKbps={} qosUtilPercent={} qosOwdUs={} qosJitterUs={}",
                    receiver.stats_line(control_stats_origin),
                    bundle_peer.port(),
                    keepalive.pings_sent,
                    keepalive.deferred_total,
                    control_reports.frame_acks_sent,
                    control_reports.qos_reports_sent,
                    feedback.completed_frame_bytes.load(Ordering::Acquire),
                    control_reports.last_qos_report.bandwidth.estimate_kbps,
                    control_reports
                        .last_qos_report
                        .bandwidth
                        .utilization_percent,
                    control_reports.last_qos_report.bandwidth.queue_delay_us,
                    control_reports.last_qos_report.bandwidth.jitter_us,
                ),
            );
            eprintln!(
                "NVST control-stats elapsed={:.1}s frameAck={} lastAck={:?} pacing={frame_pacing_reports_sent} qos={} assembledBytesAtLastQos={} qosBweKbps={} qosUtilPercent={} qosOwdUs={} qosJitterUs={}",
                now.saturating_duration_since(control_stats_origin)
                    .as_secs_f64(),
                control_reports.frame_acks_sent,
                control_reports.last_ack_frame,
                control_reports.qos_reports_sent,
                control_reports.last_qos_report.bytes_received,
                control_reports.last_qos_report.bandwidth.estimate_kbps,
                control_reports
                    .last_qos_report
                    .bandwidth
                    .utilization_percent,
                control_reports.last_qos_report.bandwidth.queue_delay_us,
                control_reports.last_qos_report.bandwidth.jitter_us,
            );
            eprintln!(
                "NVST frame-stage-timings {}",
                feedback.frame_stage_timings().log_line()
            );
            last_control_stats_log = now;
        }

        if upstream_allowed
            && uses_rtcp_video_feedback(mjolnir, rtcp_channel_open)
            && now.duration_since(last_rtcp_send) >= SRTCP_RR_INTERVAL
            && let Some(report_block) = feedback.report_snapshot(true)
        {
            let report = build_rtcp_receiver_report(rtcp_sender_ssrc, report_block);
            let admitted =
                input_channels.is_some_and(|channels| channels.send_rtcp(&mut rtc, &report));
            if admitted {
                rtcp_reports_sent += 1;
                if rtcp_reports_sent == 1 || rtcp_reports_sent % 10 == 0 {
                    eprintln!(
                        "NVST rtcp1 RR sent={rtcp_reports_sent} mediaSsrc={} highestSeq={}",
                        report_block.media_ssrc, report_block.highest_sequence,
                    );
                }
            }
            last_rtcp_send = now;
        }

        // Loss feedback cannot wait for the one-second Receiver Report cadence:
        // request retransmission while the reorder buffer still holds later
        // packets, then request a keyframe if bounded recovery was exhausted.
        if upstream_allowed
            && now.duration_since(last_recovery_send) >= RTCP_RECOVERY_INTERVAL
            && let Some((media_ssrc, _)) = feedback.stream_snapshot()
        {
            if let Some(channels) = input_channels {
                for _ in 0..MAX_NACK_REPORTS_PER_TICK {
                    if !send_pending_nack(
                        &feedback,
                        now,
                        &mut rtc,
                        channels,
                        mjolnir,
                        rtcp_sender_ssrc,
                        media_ssrc,
                    ) {
                        break;
                    }
                }
            }
            last_recovery_send = now;
        }

        if upstream_allowed
            && input_state.control_is_open()
            && let Some(channels) = input_channels
        {
            send_pending_frame_invalidation(&feedback, now, &mut rtc, channels);
        }

        // Do not gate control IDR on stream_snapshot(): it is needed most when
        // the server has not sent any video yet. Bound failed sends as well as
        // successful ones, and leave the request armed until a keyframe arrives.
        let (try_pli, try_idr) = feedback.keyframe_request_routes(
            now,
            last_keyframe_attempt,
            uses_rtcp_video_feedback(mjolnir, rtcp_channel_open),
            input_state.control_is_open(),
        );
        if upstream_allowed && (try_pli || try_idr) {
            let mut pli_queued = false;
            if try_pli && let Some((media_ssrc, _)) = feedback.stream_snapshot() {
                let pli = build_rtcp_pli(rtcp_sender_ssrc, media_ssrc);
                pli_queued =
                    input_channels.is_some_and(|channels| channels.send_rtcp(&mut rtc, &pli));
            }
            let idr_queued = try_idr
                && input_channels.is_some_and(|channels| {
                    channels.send_control(&mut rtc, &idr_request().encoded())
                });
            last_keyframe_attempt = now;
            keyframe_attempts = keyframe_attempts.saturating_add(1);
            if last_keyframe_attempt_log
                .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(10))
            {
                opennow_streamer_protocol::log::log_async(
                    "INFO",
                    "nvst-keyframe",
                    &format!(
                        "attempt={keyframe_attempts} pli_queued={pli_queued} idr_queued={idr_queued} stream_known={} awaiting_assembled_keyframe=true",
                        feedback.stream_snapshot().is_some()
                    ),
                );
                last_keyframe_attempt_log = Some(now);
            }
        } else if !feedback.keyframe_needed.load(Ordering::Acquire) {
            last_keyframe_attempt_log = None;
        }

        let mut microphone_queue = microphone.lock().unwrap_or_else(|error| error.into_inner());
        if upstream_allowed && microphone_generation != microphone_queue.generation {
            microphone_generation = microphone_queue.generation;
            rtc.direct_api().remove_stream_tx(Ssrc::from(1));
        }
        if upstream_allowed && dtls_ready {
            while let Some(frame) = microphone_queue.pop(Instant::now()) {
                rtc.direct_api()
                    .declare_stream_tx(Ssrc::from(1), None, Mid::from("2"), None)
                    .write_rtp(str0m::rtp::RtpWrite::new(
                        GFN_OPUS_PAYLOAD_TYPE.into(),
                        microphone_sequence.into(),
                        frame.timestamp,
                        frame.queued_at,
                        frame.payload,
                    ));
                microphone_sequence += 1;
            }
        }
        let timeout = loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(timeout)) => {
                    audio_streams.finish_poll(&mut rtc);
                    break timeout;
                }
                Ok(Output::Transmit(transmit)) => {
                    outbound_datagrams += 1;
                    liveness.last_outbound = Some(Instant::now());
                    let kind = if looks_like_stun(&transmit.contents) {
                        "stun"
                    } else if looks_like_dtls(&transmit.contents) {
                        "dtls"
                    } else {
                        "other"
                    };
                    if outbound_datagrams <= 8
                        || (verbose_diagnostics_enabled() && outbound_datagrams % 50 == 0)
                    {
                        eprintln!(
                            "NVST WebRTC outbound={outbound_datagrams} kind={kind} dest={} bytes={}",
                            bundle_peer,
                            transmit.contents.len()
                        );
                    }
                    if let Err(error) = socket.send_to(&transmit.contents, bundle_peer) {
                        if udp_icmp_port_unreachable(&error) {
                            continue;
                        }
                        if peek_rtp_ssrc(&transmit.contents) == Some(1) {
                            microphone_queue.close();
                            microphone_generation = microphone_queue.generation;
                            rtc.direct_api().remove_stream_tx(Ssrc::from(1));
                            let _ = event_sender
                                .send(NvstReceiveEvent::MicrophoneError(error.to_string()));
                            continue;
                        }
                        eprintln!("NVST WebRTC send failed: {error}");
                        forward_optional(
                            &event_sender,
                            receiver.stop(NvstStopCause::socket("bundle-webrtc-send", &error)),
                        );
                        break 'bundle;
                    }
                    ice_responses.sent(&transmit.contents);
                    // Official ICE-on WebRtcTransport skips setupDtls until a real
                    // inbound STUN. Do not synthesize Binding Success — that only
                    // unblocks str0m and sends ClientHello before GFN has a pair.
                }
                Ok(Output::Event(event)) => match event {
                    Event::PeerStats(stats) => feedback.update_ice_ping(
                        stats.selected_candidate_pair.as_ref(),
                        &mut ice_ping_responses,
                        Instant::now(),
                    ),
                    Event::IceConnectionStateChange(state) => {
                        liveness.ice_state = Some(state);
                        opennow_streamer_protocol::log::log_async(
                            "INFO",
                            "nvst-ice",
                            &format!("state={state:?}"),
                        );
                        eprintln!("NVST ICE state: {state:?}");
                        // Official GFN treats hole-punch / ICE receive failure as
                        // non-fatal. Media is gated on DTLS, not ICE success.
                    }
                    Event::Connected => {
                        dtls_ready = true;
                        feedback
                            .authenticated_transport_ready
                            .store(true, Ordering::Release);
                        let _ = event_sender.send(NvstReceiveEvent::TransportReady("dtls"));
                        eprintln!("NVST DTLS handshake complete; waiting for SRTP/Mjolnir");
                        if !sctp_started {
                            sctp_started = true;
                            sctp_started_at = Some(Instant::now());
                            rtc.direct_api().start_sctp(true);
                            let channels = NvstInputChannels::create(&mut rtc, !mjolnir);
                            rtcp_channel = channels.rtcp;
                            input_channels = Some(channels);
                            let _ = event_sender.send(NvstReceiveEvent::TransportReady("sctp"));
                            eprintln!(
                                "NVST SCTP started with {} data channels",
                                6 + usize::from(channels.cursor.is_some())
                                    + usize::from(channels.rtcp.is_some())
                            );
                        }
                    }
                    Event::ChannelOpen(id, label) => {
                        eprintln!("NVST data channel open: id={id:?} label={label}");
                        if let Some(channels) = input_channels {
                            if id == channels.control_reliable {
                                control_keepalive_at = Instant::now();
                            }
                            if id == channels.control_partial {
                                control_partial_open = true;
                            }
                            if let Some(version) = input_state.channel_opened(channels, id) {
                                pending_input_version = Some(version);
                            }
                        }
                        if Some(id) == rtcp_channel {
                            rtcp_channel_open = true;
                        }
                    }
                    Event::ChannelData(data) => {
                        liveness.last_channel_data = Some(Instant::now());
                        if let Some(channels) = input_channels
                            && channels.contains(data.id)
                        {
                            let label = channels.label(data.id);
                            if data.id == channels.control_reliable
                                || data.id == channels.control_partial
                            {
                                if feedback.receive_server_control(
                                    &data.data,
                                    &mut server_control_diagnostics,
                                    &event_sender,
                                ) {
                                    input_ready.store(false, Ordering::Release);
                                    break 'bundle;
                                }
                                feedback.haptics.receive(&data.data);
                            }
                            if data.id == channels.control_reliable
                                && let (Some(hid_session), Some(hid_runtime)) =
                                    (hid_session.as_mut(), hid_runtime.as_ref())
                            {
                                for_each_sony_output(&data.data, |low_id, operation| {
                                    store_sony_output(
                                        hid_session,
                                        hid_runtime,
                                        low_id,
                                        operation,
                                        &feedback.haptics,
                                    );
                                });
                            }
                            if data.id == channels.control_reliable
                                && let (Some(session), Some(runtime)) =
                                    (generic_session.as_mut(), hid_runtime.as_ref())
                            {
                                let mut queued = true;
                                for_each_generic_hid_message(&data.data, |message| {
                                    if queued {
                                        queued = store_generic_hid_message(
                                            session,
                                            &runtime.generic,
                                            message,
                                            |command, teardown| {
                                                if teardown {
                                                    channels
                                                        .send_control_teardown(&mut rtc, command)
                                                } else {
                                                    channels.send_control(&mut rtc, command)
                                                }
                                            },
                                        );
                                    }
                                });
                                if !queued {
                                    input_ready.store(false, Ordering::Release);
                                    forward_optional(
                                        &event_sender,
                                        receiver.stop(NvstStopCause::HidOutputBlocked),
                                    );
                                    break 'bundle;
                                }
                            }
                            let cursor_messages = if Some(data.id) == channels.cursor {
                                Vec::new()
                            } else {
                                server_cursor_messages(&data.data)
                            };
                            for message in cursor_messages {
                                cursor_capture.notify(Instant::now());
                                eprintln!(
                                    "NVST cursor wire rx: channel={label} id={:?} command=0x{:04x} offset={} cursorId={:?} position={:?} visible={:?} bytes={} raw={}",
                                    data.id,
                                    message.command,
                                    message.offset,
                                    message.cursor_id,
                                    message.position,
                                    message.visible,
                                    message.raw.len(),
                                    diagnostic_hex(&message.raw, 512),
                                );
                                if let Some(cursor) = message.normalized {
                                    eprintln!(
                                        "NVST cursor dispatch: source={label} type={} id={} bytes={} raw={}",
                                        cursor[0],
                                        cursor[1],
                                        cursor.len(),
                                        diagnostic_hex(&cursor, 512),
                                    );
                                    let _ = event_sender.send(NvstReceiveEvent::Cursor(cursor));
                                }
                            }

                            if Some(data.id) == channels.cursor {
                                if !valid_cursor_channel_message(&data.data) {
                                    eprintln!(
                                        "NVST malformed cursor-channel notification ignored: bytes={}",
                                        data.data.len(),
                                    );
                                    continue;
                                }
                                cursor_capture.notify(Instant::now());
                                eprintln!(
                                    "NVST cursor-channel raw rx: id={:?} bytes={} type={:?} cursorId={:?} raw={}",
                                    data.id,
                                    data.data.len(),
                                    data.data.first(),
                                    data.data.get(1),
                                    diagnostic_hex(&data.data, 512),
                                );
                                let _ =
                                    event_sender.send(NvstReceiveEvent::Cursor(data.data.to_vec()));
                                continue;
                            }

                            if verbose_diagnostics_enabled() {
                                eprintln!(
                                    "NVST data channel rx: channel={label} id={:?} bytes={} raw={}",
                                    data.id,
                                    data.data.len(),
                                    diagnostic_hex(&data.data, 128),
                                );
                            }
                        }
                        if let Some(channels) = input_channels
                            && let Some(version) =
                                input_state.channel_data(channels, data.id, &data.data)
                        {
                            pending_input_version = Some(version);
                        } else if Some(data.id) == rtcp_channel {
                            eprintln!(
                                "NVST rtcp1 inbound: id={:?} binary={} bytes={}",
                                data.id,
                                data.binary,
                                data.data.len(),
                            );
                        }
                    }
                    Event::ChannelClose(id) => {
                        liveness.channels_closed += 1;
                        opennow_streamer_protocol::log::log_async(
                            "WARN",
                            "nvst-sctp",
                            &format!(
                                "channel-close label={} {}",
                                input_channels.map_or("unknown", |channels| channels.label(id)),
                                liveness.snapshot(Instant::now()),
                            ),
                        );
                        if let Some(channels) = input_channels {
                            if id == channels.control_reliable {
                                cursor_capture.reset();
                            }
                            if input_state.channel_closed(channels, id) {
                                input_ready.store(false, Ordering::Release);
                                let reason = if id == channels.input_partial {
                                    "partially reliable input data channel closed"
                                } else {
                                    "reliable input data channel closed"
                                };
                                let _ =
                                    event_sender.send(NvstReceiveEvent::InputUnavailable(reason));
                                forward_optional(
                                    &event_sender,
                                    receiver.stop(NvstStopCause::InputDeliveryFailed),
                                );
                                break 'bundle;
                            }
                        }
                        if input_channels.is_some_and(|channels| id == channels.control_partial) {
                            control_partial_open = false;
                        }
                        if Some(id) == rtcp_channel {
                            rtcp_channel_open = false;
                            rtcp_channel = None;
                        }
                    }
                    Event::RtpPacket(packet) => {
                        let outer_payload_type = *packet.header.payload_type;
                        let is_audio = audio_track.as_ref().is_some_and(|audio| {
                            matches_audio_track(audio, outer_payload_type, *packet.header.ssrc)
                        });
                        if is_audio {
                            audio_streams.authenticated(&mut rtc, *packet.header.ssrc);
                            let received_at_us = packet
                                .timestamp
                                .saturating_duration_since(transport_origin)
                                .as_micros()
                                .try_into()
                                .unwrap_or(u64::MAX);
                            if let Some(jitter) = audio_jitter.as_mut() {
                                jitter.push(
                                    AudioPacket {
                                        header: packet.header,
                                        payload: packet.payload,
                                        received_at_us,
                                    },
                                    Instant::now(),
                                );
                            }
                        } else {
                            let received_at = Instant::now();
                            for event in receiver.process_mjolnir_payload(
                                *packet.header.ssrc,
                                packet.header.timestamp,
                                &packet.payload,
                                received_at,
                            ) {
                                if !forward_receive_event(
                                    &media_consumer,
                                    &event_sender,
                                    &feedback,
                                    transport_origin,
                                    received_at,
                                    &mut video_delivery_gap,
                                    event,
                                ) {
                                    forward_optional(
                                        &event_sender,
                                        receiver.stop(NvstStopCause::MediaConsumerClosed),
                                    );
                                    break 'bundle;
                                }
                            }
                        }
                    }
                    _ => {}
                },
                Err(error) => {
                    eprintln!("NVST WebRTC bundle failed: {error}");
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::webrtc("poll-output", &error)),
                    );
                    break 'bundle;
                }
            }
        };

        drop(microphone_queue);
        if let (Some(jitter), Some(track)) = (audio_jitter.as_mut(), audio_track.as_ref()) {
            while let Some(packet) = jitter.pop(Instant::now()) {
                let frames = match audio_receiver.depacketize(
                    track,
                    &packet.header,
                    packet.payload,
                    packet.received_at_us,
                ) {
                    Ok(frames) => frames,
                    Err(reason) => {
                        let _ = event_sender.send(NvstReceiveEvent::Dropped(reason));
                        continue;
                    }
                };
                for frame in frames {
                    match audio_receiver.deliver(&media_consumer, frame) {
                        Ok(()) | Err(TransportError::MediaConsumerBackpressured) => {}
                        Err(_) => {
                            let _ = event_sender.send(NvstReceiveEvent::Dropped(
                                NvstDropReason::MediaConsumerClosed,
                            ));
                            forward_optional(
                                &event_sender,
                                receiver.stop(NvstStopCause::MediaConsumerClosed),
                            );
                            break 'bundle;
                        }
                    }
                }
            }
            if last_audio_jitter_log.elapsed() >= Duration::from_secs(1) {
                opennow_streamer_protocol::log::log_async(
                    "INFO",
                    "audio-jitter",
                    &format!(
                        "target_ms={} queued={} stats={:?}",
                        jitter.target_ms(),
                        jitter.len(),
                        jitter.stats
                    ),
                );
                last_audio_jitter_log = Instant::now();
            }
        }
        let wait = timeout
            .saturating_duration_since(Instant::now())
            .min(CONTROL_RECEIVE_POLL_INTERVAL);
        if wait.is_zero() {
            if let Err(error) = rtc.handle_input(Input::Timeout(Instant::now())) {
                eprintln!("NVST WebRTC timer failed: {error}");
                forward_optional(
                    &event_sender,
                    receiver.stop(NvstStopCause::webrtc("timer", &error)),
                );
                break 'bundle;
            }
        } else {
            if let Err(error) = socket.set_read_timeout(Some(wait)) {
                eprintln!("NVST UDP timeout configuration failed: {error}");
                forward_optional(
                    &event_sender,
                    receiver.stop(NvstStopCause::socket("bundle-read-timeout", &error)),
                );
                break 'bundle;
            }
            match socket.recv_from(&mut datagram) {
                Ok((length, source)) => {
                    inbound_datagrams += 1;
                    liveness.last_inbound = Some(Instant::now());
                    if inbound_datagrams == 1 {
                        log_udp_first_inbound(
                            "bundle",
                            local_port,
                            source == bundle_peer,
                            source,
                            length,
                            transport_origin,
                        );
                    }
                    if inbound_datagrams == 1
                        || (verbose_diagnostics_enabled() && inbound_datagrams % 50 == 0)
                    {
                        eprintln!(
                            "NVST WebRTC inbound={inbound_datagrams} source={source} bytes={length} dtlsReady={dtls_ready}"
                        );
                    }
                    if source != bundle_peer {
                        continue;
                    }
                    liveness.last_peer_inbound = liveness.last_inbound;
                    feedback.record_socket_receive(StreamSocket::Bundle, true, dtls_ready, length);
                    if let Some(credentials) = stun_credentials.as_ref() {
                        let received_at = Instant::now();
                        if let Some(elapsed) = keepalive.ping_tracker.receive(
                            &datagram[..length],
                            source,
                            credentials,
                            received_at,
                        ) {
                            feedback.publish_ping(false, received_at, elapsed);
                        }
                    }
                    if datagram[..length] == *b"PING" {
                        if let Err(error) = socket.send_to(b"PONG", source)
                            && !udp_icmp_port_unreachable(&error)
                        {
                            eprintln!("NVST PONG send failed: {error}");
                            forward_optional(
                                &event_sender,
                                receiver.stop(NvstStopCause::socket("bundle-pong-send", &error)),
                            );
                            break 'bundle;
                        }
                        continue;
                    }
                    if looks_like_rtp(&datagram[..length])
                        && (!dtls_ready
                            || !audio_track.as_ref().is_some_and(|audio| {
                                audio_streams.admit(&mut rtc, audio, &datagram[..length])
                            }))
                    {
                        if unified_socket {
                            let received_at = Instant::now();
                            for event in
                                receiver.process_datagram(source, &datagram[..length], received_at)
                            {
                                if !forward_receive_event(
                                    &media_consumer,
                                    &event_sender,
                                    &feedback,
                                    transport_origin,
                                    received_at,
                                    &mut video_delivery_gap,
                                    event,
                                ) {
                                    forward_optional(
                                        &event_sender,
                                        receiver.stop(NvstStopCause::MediaConsumerClosed),
                                    );
                                    break 'bundle;
                                }
                            }
                        }
                        continue;
                    }
                    let destination = receive_destination;
                    let contents = match datagram[..length].try_into() {
                        Ok(value) => value,
                        Err(error) => {
                            eprintln!("NVST dropping oversized UDP packet: {error}");
                            continue;
                        }
                    };
                    if let Some(credentials) = stun_credentials.as_ref()
                        && !ice_responses.accept(&datagram[..length], &credentials.remote_password)
                    {
                        continue;
                    }
                    if let Err(error) = rtc.handle_input(Input::Receive(
                        Instant::now(),
                        Receive {
                            proto: RtcProtocol::Udp,
                            source: receive_source,
                            destination,
                            contents,
                        },
                    )) {
                        eprintln!("NVST WebRTC handle_input failed: {error}");
                        forward_optional(
                            &event_sender,
                            receiver.stop(NvstStopCause::webrtc("receive", &error)),
                        );
                        break 'bundle;
                    }
                }
                Err(error) if udp_receive_is_idle(&error) => {
                    if udp_icmp_port_unreachable(&error) {
                        liveness.port_unreachable += 1;
                        if liveness.port_unreachable == 1 {
                            log_udp_error("bundle-receive-port-unreachable", local_port, &error);
                        }
                        thread::sleep(CONTROL_RECEIVE_POLL_INTERVAL);
                    }
                    let _ = rtc.handle_input(Input::Timeout(Instant::now()));
                }
                Err(error) => {
                    log_udp_error("bundle-receive", local_port, &error);
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::socket("bundle-receive", &error)),
                    );
                    break 'bundle;
                }
            }
        }

        let now = Instant::now();
        if unified_socket {
            for event in receiver.poll_recovery(now) {
                if !forward_receive_event(
                    &media_consumer,
                    &event_sender,
                    &feedback,
                    transport_origin,
                    now,
                    &mut video_delivery_gap,
                    event,
                ) {
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::MediaConsumerClosed),
                    );
                    break 'bundle;
                }
            }
        }
        let timeout = if owns_media_timeout {
            receiver.poll_timeout(now)
        } else {
            None
        };
        if timeout.is_some() {
            eprintln!(
                "NVST WebRTC timeout counters: inbound={inbound_datagrams}, dtlsReady={dtls_ready}"
            );
        }
        let packets_stalled = timeout.is_some();
        forward_optional(&event_sender, timeout);
        if unified_socket && !packets_stalled {
            forward_frame_progress(&mut receiver, &event_sender, now);
        }
    }
    input_ready.store(false, Ordering::Release);
    let timestamp_us = transport_origin
        .elapsed()
        .as_micros()
        .try_into()
        .unwrap_or(u64::MAX);
    let neutral_input = input_delivery.take_neutral_input(timestamp_us);
    if let Some(channels) = input_channels {
        let mut neutral_queued = true;
        for message in neutral_input {
            neutral_queued &= channels.send_control_teardown(&mut rtc, &message.bytes);
        }
        if !neutral_queued {
            opennow_streamer_protocol::log::log_async(
                "WARN",
                "nvst-input",
                "input neutralization could not be fully queued on the closing reliable channel; session is terminal",
            );
        }
    }
    let mut shutdown_queued = true;
    if let (Some(hid_session), Some(channels)) = (hid_session.as_mut(), input_channels) {
        shutdown_queued &= queue_hid_shutdown(hid_session, channels, &mut rtc);
    }
    if let (Some(session), Some(channels)) = (generic_session.as_mut(), input_channels) {
        let actions = session.retire_all();
        shutdown_queued &= send_generic_hid_actions(session, actions, |command, _| {
            channels.send_control_teardown(&mut rtc, command)
        });
    }
    forward_rtc_outputs(
        &mut rtc,
        |output| {
            if let Output::Transmit(transmit) = output {
                let _ = socket.send_to(&transmit.contents, bundle_peer);
            }
        },
        SONY_SHUTDOWN_FLUSH_BUDGET,
    );
    if let Some(hid_runtime) = hid_runtime.as_ref()
        && let Some(generation) = hid_runtime.session_generation()
    {
        hid_runtime.unbind_session(generation);
    }
    if !shutdown_queued {
        input_ready.store(false, Ordering::Release);
        let _ = event_sender.send(NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(
            NvstStopCause::HidOutputBlocked,
        )));
    }
    rtc.disconnect();
}

fn run_nvst_udp_receiver(
    socket: UdpSocket,
    config: NvstVideoConfig,
    commands: CommandReceiver,
    outputs: NvstReceiverOutputs,
    transport_origin: Instant,
    setup: NvstWorkerSetup,
) {
    if setup.rtc.is_some() {
        run_nvst_webrtc_bundle(
            socket,
            config,
            commands,
            outputs,
            transport_origin,
            setup,
            |socket, packet, peer| socket.send_to(packet, peer),
        );
        return;
    }
    run_nvst_video_receiver(
        socket,
        config,
        commands,
        outputs,
        transport_origin,
        |socket, packet, peer| socket.send_to(packet, peer),
    );
}

fn run_nvst_video_receiver(
    socket: UdpSocket,
    config: NvstVideoConfig,
    commands: CommandReceiver,
    outputs: NvstReceiverOutputs,
    transport_origin: Instant,
    mut send_keepalive: impl FnMut(&UdpSocket, &[u8], SocketAddr) -> std::io::Result<usize>,
) {
    let local_port = socket.local_addr().map_or(0, |addr| addr.port());
    log_udp_receiver_start(
        "video",
        &socket,
        config.video_peer,
        &config,
        &config.ping_payload,
    );
    let NvstReceiverOutputs {
        media_consumer,
        event_sender,
        ..
    } = outputs;
    let feedback = config.feedback();
    let mut receiver = NvstVideoReceiver::new(config);
    let mut video_delivery_gap = false;
    let stun_credentials = receiver.config.stun_credentials.clone();
    let mut datagram = vec![0_u8; 65_536];
    let mut peer_seen = false;
    let mut last_ping = Instant::now() - PING_INTERVAL_BEFORE_CONNECTION;
    let mut keepalive = UdpKeepaliveState::default();
    let mut inbound_datagrams = 0_u64;
    let mut handled_stun = 0_u64;
    let mut invalid_stun = 0_u64;
    let mut non_stun = 0_u64;
    let mut wrong_source = 0_u64;
    let mut receiver_reports_sent = 0_u64;
    let stats_origin = Instant::now();
    let mut last_stats_log = Instant::now();
    let mut last_inbound_at = None;
    let mut port_unreachable = 0_u64;
    loop {
        for _ in 0..COMMANDS_PER_ITERATION {
            match commands.try_recv() {
                Ok(UdpReceiverCommand::Pause) => forward_optional(&event_sender, receiver.pause()),
                Ok(UdpReceiverCommand::Resume) => {
                    forward_optional(&event_sender, receiver.resume())
                }
                Ok(UdpReceiverCommand::Recover) => {
                    forward_optional(&event_sender, receiver.recover())
                }
                Ok(UdpReceiverCommand::SendText { .. }) => {}
                Ok(UdpReceiverCommand::SendInput { reply, .. }) => {
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(TransportError::InputNotReady));
                    }
                }
                command @ (Ok(UdpReceiverCommand::Stop(_)) | Err(TryRecvError::Disconnected)) => {
                    let cause = match command {
                        Ok(UdpReceiverCommand::Stop(cause)) => cause,
                        _ => NvstStopCause::ControllerClosed,
                    };
                    forward_optional(&event_sender, receiver.stop(cause));
                    return;
                }
                Err(TryRecvError::Empty) => break,
            }
        }

        let now = Instant::now();
        let ping_interval = if peer_seen {
            PING_INTERVAL_AFTER_CONNECTION
        } else {
            PING_INTERVAL_BEFORE_CONNECTION
        };
        if now.duration_since(last_ping) >= ping_interval {
            if let Some(credentials) = stun_credentials.as_ref() {
                // Ping version 6 is an authenticated STUN Binding request. The official
                // NattHolePunch::SendPing path does not prepend a legacy raw `PING`; doing so
                // can make the relay retain its legacy route instead of publishing Mjolnir.
                let mut transaction_id = [0_u8; 12];
                if let Err(error) = getrandom::fill(&mut transaction_id) {
                    eprintln!("NVST NATT transaction generation failed: {error}");
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::RandomnessUnavailable),
                    );
                    return;
                }
                let ping = build_natt_hole_punch_request(
                    &credentials.local_username_fragment,
                    &receiver.config.ping_payload,
                    &credentials.remote_password,
                    &transaction_id,
                );
                let sent_at = Instant::now();
                if let Err(error) = keepalive.record_send(
                    send_keepalive(&socket, &ping, receiver.config.video_peer),
                    Some(transaction_id),
                    sent_at,
                    receiver.config.timeout,
                    "video-natt-send",
                    local_port,
                ) {
                    log_udp_error("video-natt-send", local_port, &error);
                    eprintln!("NVST NATT send failed: {error}");
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::socket("video-natt-send", &error)),
                    );
                    return;
                }
            } else {
                if let Err(error) = keepalive.record_send(
                    send_keepalive(
                        &socket,
                        &receiver.config.ping_payload,
                        receiver.config.video_peer,
                    ),
                    None,
                    now,
                    receiver.config.timeout,
                    "video-ping-send",
                    local_port,
                ) {
                    log_udp_error("video-ping-send", local_port, &error);
                    eprintln!("NVST ping send failed: {error}");
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::socket("video-ping-send", &error)),
                    );
                    return;
                }
            }
            last_ping = now;
        }

        let inbound_before = inbound_datagrams;
        match socket.recv_from(&mut datagram) {
            Ok((length, source)) => 'datagram: {
                inbound_datagrams += 1;
                if inbound_datagrams == 1 {
                    log_udp_first_inbound(
                        "video",
                        local_port,
                        receiver.config.accepts_video_source(source),
                        source,
                        length,
                        transport_origin,
                    );
                    eprintln!(
                        "NVST raw-SRTP inbound first datagram: source={source} bytes={length} peer={}",
                        receiver.config.video_peer
                    );
                }
                let expected_source = receiver.config.accepts_video_source(source);
                let authenticated_before = receiver.last_authenticated_packet.is_some();
                feedback.record_socket_receive(
                    StreamSocket::Video,
                    expected_source,
                    authenticated_before,
                    length,
                );
                if !expected_source {
                    wrong_source += 1;
                }
                if expected_source && let Some(credentials) = stun_credentials.as_ref() {
                    let received_at = Instant::now();
                    if let Some(elapsed) = keepalive.ping_tracker.receive(
                        &datagram[..length],
                        source,
                        credentials,
                        received_at,
                    ) {
                        receiver
                            .config
                            .feedback()
                            .publish_ping(true, received_at, elapsed);
                    }
                    match handle_stun_datagram(&datagram[..length], source, credentials) {
                        StunDatagram::Handled(response) => {
                            handled_stun += 1;
                            peer_seen = true;
                            if let Some(response) = response
                                && let Err(error) = socket.send_to(&response, source)
                                && !udp_icmp_port_unreachable(&error)
                            {
                                eprintln!("NVST STUN response send failed: {error}");
                                forward_optional(
                                    &event_sender,
                                    receiver.stop(NvstStopCause::socket(
                                        "video-stun-response-send",
                                        &error,
                                    )),
                                );
                                return;
                            }
                            break 'datagram;
                        }
                        StunDatagram::Invalid => {
                            invalid_stun += 1;
                            break 'datagram;
                        }
                        StunDatagram::NotStun => non_stun += 1,
                    }
                }
                let received_at = Instant::now();
                let events = receiver.process_datagram(source, &datagram[..length], received_at);
                if !authenticated_before {
                    feedback.record_socket_receive(
                        StreamSocket::Video,
                        expected_source,
                        receiver.last_authenticated_packet.is_some(),
                        length,
                    );
                }
                for event in events {
                    if !forward_receive_event(
                        &media_consumer,
                        &event_sender,
                        &feedback,
                        transport_origin,
                        received_at,
                        &mut video_delivery_gap,
                        event,
                    ) {
                        forward_optional(
                            &event_sender,
                            receiver.stop(NvstStopCause::MediaConsumerClosed),
                        );
                        return;
                    }
                }
            }
            Err(error) if udp_receive_is_idle(&error) => {
                if udp_icmp_port_unreachable(&error) {
                    port_unreachable += 1;
                    if port_unreachable == 1 {
                        log_udp_error("video-receive-port-unreachable", local_port, &error);
                    }
                    thread::sleep(UDP_RECEIVE_POLL_INTERVAL);
                }
            }
            Err(error) => {
                log_udp_error("video-receive", local_port, &error);
                forward_optional(
                    &event_sender,
                    receiver.stop(NvstStopCause::socket("video-receive", &error)),
                );
                return;
            }
        }
        let now = Instant::now();
        if inbound_datagrams != inbound_before {
            last_inbound_at = Some(now);
        }
        if let Some(report) = receiver.poll_receiver_report(now) {
            if let Err(error) = socket.send_to(&report, receiver.config.video_peer) {
                if !udp_icmp_port_unreachable(&error) {
                    eprintln!("NVST receiver report send failed: {error}");
                    forward_optional(
                        &event_sender,
                        receiver.stop(NvstStopCause::socket("video-receiver-report-send", &error)),
                    );
                    return;
                }
            } else {
                receiver_reports_sent += 1;
            }
        }
        if now.duration_since(last_stats_log) >= Duration::from_secs(10) {
            last_stats_log = now;
            let pings_sent = keepalive.pings_sent;
            let keepalive_deferred = keepalive.deferred_total;
            opennow_streamer_protocol::log::log_async(
                "INFO",
                "nvst-video",
                &format!(
                    "{} local_port={local_port} peer_port={} inbound={inbound_datagrams} pings={pings_sent} keepalive_deferred={keepalive_deferred} rr={receiver_reports_sent} stun_ok={handled_stun} stun_invalid={invalid_stun} wrong_source={wrong_source}",
                    receiver.stats_line(stats_origin),
                    receiver.config.video_peer.port()
                ),
            );
            eprintln!(
                "NVST rx-stats {} inbound={inbound_datagrams} pings={pings_sent} rr={receiver_reports_sent}",
                receiver.stats_line(stats_origin),
            );
        }
        for event in receiver.poll_recovery(now) {
            if !forward_receive_event(
                &media_consumer,
                &event_sender,
                &feedback,
                transport_origin,
                now,
                &mut video_delivery_gap,
                event,
            ) {
                forward_optional(
                    &event_sender,
                    receiver.stop(NvstStopCause::MediaConsumerClosed),
                );
                return;
            }
        }
        let timeout = receiver.poll_timeout(now);
        if timeout.is_some() {
            let pings_sent = keepalive.pings_sent;
            opennow_streamer_protocol::log::log_async(
                "WARN",
                "nvst-video",
                &format!(
                    "media-timeout local_port={local_port} peer_port={} inbound={inbound_datagrams} rx_idle_ms={} port_unreachable={port_unreachable} pings={pings_sent} stun_ok={handled_stun} wrong_source={wrong_source} {} firewall_status=unknown",
                    receiver.config.video_peer.port(),
                    idle_ms(last_inbound_at, now),
                    receiver.stats_line(stats_origin)
                ),
            );
            eprintln!(
                "NVST transport timeout counters: pings={pings_sent}, inbound={inbound_datagrams}, stunHandled={handled_stun}, stunInvalid={invalid_stun}, nonStun={non_stun}, wrongSource={wrong_source}"
            );
            if inbound_datagrams == 0 {
                opennow_streamer_protocol::log::diagnostic(
                    "WARN",
                    "transport",
                    "NVST video UDP path received no datagrams; audio/control may still work. Check firewall/VPN routing and UDP port ownership. No video has reached SRTP authentication or decoding.",
                );
            }
        }
        let packets_stalled = timeout.is_some();
        forward_optional(&event_sender, timeout);
        if !packets_stalled {
            forward_frame_progress(&mut receiver, &event_sender, now);
        }
    }
}

fn forward_frame_progress(
    receiver: &mut NvstVideoReceiver,
    event_sender: &Sender<NvstReceiveEvent>,
    now: Instant,
) {
    if let Some(event) = receiver.poll_frame_progress(
        now,
        NvstFrameProgressPolicy {
            stall: receiver.config.timeout,
            keyframe_grace: receiver.config.timeout,
        },
    ) {
        match event {
            NvstFrameProgressEvent::KeyframeRequested {
                idle_for,
                last_assembled_frame_index,
            } => {
                opennow_streamer_protocol::log::log_async(
                    "WARN",
                    "nvst-video",
                    &format!("produced-frame stall idle_for={idle_for:?}; requested a keyframe"),
                );
                let _ = event_sender.send(NvstReceiveEvent::FrameProgressStall {
                    idle_for,
                    last_assembled_frame_index,
                    recovery_required: false,
                });
            }
            NvstFrameProgressEvent::RecoveryNeeded {
                idle_for,
                last_assembled_frame_index,
            } => {
                let _ = event_sender.send(NvstReceiveEvent::FrameProgressStall {
                    idle_for,
                    last_assembled_frame_index,
                    recovery_required: true,
                });
                let _ = event_sender.send(NvstReceiveEvent::RecoveryNeeded(
                    NvstRecovery::FrameProgress {
                        idle_for,
                        last_assembled_frame_index,
                    },
                ));
            }
        }
    }
}

fn forward_optional(sender: &Sender<NvstReceiveEvent>, event: Option<NvstReceiveEvent>) {
    if let Some(event) = event {
        let _ = sender.send(event);
    }
}

fn forward_receive_event(
    media_consumer: &MediaConsumer,
    event_sender: &Sender<NvstReceiveEvent>,
    feedback: &SharedNvstFeedback,
    transport_origin: Instant,
    delivered_at: Instant,
    delivery_gap: &mut bool,
    event: NvstReceiveEvent,
) -> bool {
    if let NvstReceiveEvent::Frame(frame) = event {
        let media_frame = EncodedMediaFrame {
            sender_timing: frame.sender_timing,
            mid: "nvst-video-0".to_owned(),
            codec: frame.codec.label().to_owned(),
            payload: Arc::from(frame.bytes),
            frame_index: Some(frame.frame_index),
            rtp_timestamp: u64::from(frame.timestamp),
            clock_rate_hz: 90_000,
            channels: None,
            received_at_us: transport_origin
                .elapsed()
                .as_micros()
                .try_into()
                .unwrap_or(u64::MAX),
            keyframe: frame.keyframe,
            contiguous: frame.contiguous && !*delivery_gap,
            ssrc: None,
        };
        let frame_index = frame.frame_index;
        feedback.publish_assembled_frame(frame_index, delivered_at);
        let (reason, keep_running) = match deliver_media_frame(media_consumer, media_frame) {
            Ok(()) => {
                *delivery_gap = false;
                return true;
            }
            Err(TransportError::MediaConsumerBackpressured) => {
                feedback.retire_undelivered_frame(frame_index);
                // This is loss AFTER assembly. Preserve it until a frame really
                // reaches the decoder; requesting an IDR alone leaves dependent
                // frames decoding against a missing reference in the meantime.
                *delivery_gap = true;
                (NvstDropReason::MediaConsumerBackpressured, true)
            }
            Err(TransportError::MediaConsumerClosed) => {
                feedback.retire_undelivered_frame(frame_index);
                (NvstDropReason::MediaConsumerClosed, false)
            }
            Err(_) => {
                feedback.retire_undelivered_frame(frame_index);
                (NvstDropReason::MediaConsumerClosed, false)
            }
        };
        let _ = event_sender.send(NvstReceiveEvent::Dropped(reason));
        return keep_running;
    }
    let _ = event_sender.send(event);
    true
}

#[cfg(test)]
mod tests {
    static PREFERRED_NVST_PORTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn stop_causes_report_operation_and_os_code_without_endpoints() {
        use super::NvstStopCause;

        let error = std::io::Error::from_raw_os_error(10054);
        let cause = NvstStopCause::socket("bundle-receive", &error);
        assert_eq!(
            cause.to_string(),
            format!(
                "cause=socket operation=bundle-receive kind={:?} os_code=10054",
                error.kind()
            )
        );
        let error = std::io::Error::new(
            std::io::ErrorKind::ConnectionAborted,
            "203.0.113.9:5004 private",
        );
        let cause = NvstStopCause::socket("video-ping-send", &error).to_string();
        assert_eq!(
            cause,
            "cause=socket operation=video-ping-send kind=ConnectionAborted os_code=none"
        );
        assert!(!cause.contains("203.0.113.9") && !cause.contains("private"));
        assert_eq!(
            NvstStopCause::webrtc(
                "receive",
                &str0m::RtcError::RemoteSdp("203.0.113.9 private".to_owned())
            )
            .to_string(),
            "cause=webrtc operation=receive error=sdp"
        );
        assert_eq!(
            NvstStopCause::InputDeliveryFailed.to_string(),
            "cause=input-delivery-failed"
        );
    }

    #[test]
    fn bundle_liveness_snapshot_reports_idle_ages_per_direction() {
        use super::BundleLiveness;
        use std::time::{Duration, Instant};

        let now = Instant::now() + Duration::from_secs(30);
        assert_eq!(
            BundleLiveness::default().snapshot(now),
            "rx_idle_ms=none peer_rx_idle_ms=none tx_idle_ms=none sctp_rx_idle_ms=none ice_state=none port_unreachable=0 channels_closed=0"
        );
        let liveness = BundleLiveness {
            last_inbound: Some(now - Duration::from_millis(2_100)),
            last_peer_inbound: Some(now - Duration::from_millis(2_100)),
            last_outbound: Some(now - Duration::from_millis(40)),
            last_channel_data: Some(now - Duration::from_millis(9_500)),
            ice_state: Some(str0m::IceConnectionState::Completed),
            port_unreachable: 3,
            channels_closed: 2,
        };
        assert_eq!(
            liveness.snapshot(now),
            "rx_idle_ms=2100 peer_rx_idle_ms=2100 tx_idle_ms=40 sctp_rx_idle_ms=9500 ice_state=Completed port_unreachable=3 channels_closed=2"
        );
    }

    #[test]
    fn stream_socket_receive_byte_counts_saturate_without_losing_updates() {
        use super::{NvstFeedbackState, StreamSocket};
        use std::sync::atomic::Ordering;

        let feedback = NvstFeedbackState::default();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let feedback = &feedback;
                scope.spawn(move || {
                    for _ in 0..1_000 {
                        feedback.record_socket_receive(StreamSocket::Bundle, true, true, 7);
                    }
                });
            }
        });
        assert_eq!(feedback.socket_receive_bytes(), 56_000);

        feedback
            .bundle_receive_bytes
            .store(u64::MAX - 1, Ordering::Relaxed);
        feedback.record_socket_receive(StreamSocket::Bundle, true, true, 0);
        assert_eq!(feedback.socket_receive_bytes(), u64::MAX - 1);
        feedback.record_socket_receive(StreamSocket::Bundle, true, true, 2);
        assert_eq!(feedback.socket_receive_bytes(), u64::MAX);
        feedback.record_socket_receive(StreamSocket::Bundle, true, true, 1);
        assert_eq!(feedback.socket_receive_bytes(), u64::MAX);
    }

    #[test]
    fn stream_socket_receive_counts_peer_datagram_lengths_once_across_sockets() {
        use super::{NvstFeedbackState, StreamSocket};

        let feedback = NvstFeedbackState::default();
        feedback.record_socket_receive(StreamSocket::Bundle, false, true, 99_000);
        feedback.record_socket_receive(StreamSocket::Bundle, true, false, 88_000);
        assert_eq!(feedback.socket_receive_bytes(), 0);

        let bundle_control = 1_300;
        let bundle_audio = 800;
        let video_data = 1_400;
        let video_fec = 300;
        let video_retransmission = 1_400;
        feedback.record_socket_receive(StreamSocket::Bundle, true, true, bundle_control);
        feedback.record_socket_receive(StreamSocket::Bundle, true, true, bundle_audio);
        feedback.record_socket_receive(StreamSocket::Video, true, true, video_data);
        feedback.record_socket_receive(StreamSocket::Video, true, true, video_fec);
        feedback.record_socket_receive(StreamSocket::Video, true, true, video_retransmission);
        feedback.record_socket_receive(StreamSocket::Video, false, true, 77_000);
        assert_eq!(feedback.socket_receive_bytes(), 5_200);
        assert_eq!(NvstFeedbackState::default().socket_receive_bytes(), 0);
    }

    #[test]
    fn continuous_motion_cannot_starve_network_keepalive_or_stop() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut config = config();
        config.video_peer = server.local_addr().unwrap();
        config.client_udp_port = client.local_addr().unwrap().port();
        let (media, _frames) = mpsc::sync_channel(1);
        let (events, _received) = mpsc::channel();
        let session = spawn_nvst_mjolnir_receiver(client, config, media, events).unwrap();
        session.input_ready.store(true, Ordering::Release);
        let control = session.control();
        let producer_control = control.clone();
        let (done, finished) = mpsc::sync_channel(1);
        let producer = thread::spawn(move || {
            let mut motion = vec![0; 22];
            motion[..4].copy_from_slice(&7_u32.to_le_bytes());
            while producer_control.queue_input(motion.clone(), true).is_ok() {}
            done.send(()).unwrap();
        });
        let mut packet = [0; 2048];
        server.recv_from(&mut packet).unwrap();
        server.recv_from(&mut packet).unwrap();
        let stopped_at = Instant::now();
        control.stop().unwrap();
        finished.recv_timeout(Duration::from_secs(1)).unwrap();
        producer.join().unwrap();
        session.stop();
        assert!(stopped_at.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn outer_input_admission_is_bounded_before_worker_drain() {
        let (commands, receiver) = command_queue();
        let control = NvstUdpReceiverControl {
            commands,
            input_ready: Arc::new(AtomicBool::new(true)),
            microphone: Arc::new(Mutex::new(MicrophoneQueue::new(false))),
        };
        let mut rejected = false;
        for _ in 0..257 {
            let mut key = vec![0; 18];
            key[..4].copy_from_slice(&3_u32.to_le_bytes());
            rejected |= control.queue_input(key, false).is_err();
        }
        assert!(
            rejected,
            "discrete overflow must settle instead of growing the queue"
        );
        drop(receiver);
    }

    #[test]
    fn outer_stop_preempts_queued_input() {
        let (commands, receiver) = command_queue();
        let control = NvstUdpReceiverControl {
            commands,
            input_ready: Arc::new(AtomicBool::new(true)),
            microphone: Arc::new(Mutex::new(MicrophoneQueue::new(false))),
        };
        control.queue_input(vec![0; 18], false).unwrap();
        control.stop().unwrap();
        assert!(matches!(
            receiver.try_recv(),
            Ok(UdpReceiverCommand::Stop(_))
        ));
    }

    #[test]
    fn typed_text_queue_preserves_order_reservation_and_readiness() {
        use opennow_streamer_protocol::text_input::{TextInputError, TextInputSlot};
        let (commands, receiver) = command_queue();
        let control = super::NvstUdpReceiverControl {
            commands,
            input_ready: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            microphone: std::sync::Arc::new(std::sync::Mutex::new(super::MicrophoneQueue::new(
                false,
            ))),
        };
        let slot = TextInputSlot::default();
        assert!(matches!(
            control.queue_text(slot.submit(b"paste").unwrap(), 42),
            Err(super::TransportError::InputNotReady)
        ));
        assert!(receiver.try_recv().is_err());
        control
            .input_ready
            .store(true, std::sync::atomic::Ordering::Release);
        control.queue_input(vec![1, 2], false).unwrap();
        control
            .queue_text(slot.submit("世界".as_bytes()).unwrap(), 42)
            .unwrap();
        control.queue_input(vec![3, 4], false).unwrap();
        assert_eq!(slot.submit(b"again"), Err(TextInputError::Busy));
        assert!(
            matches!(receiver.try_recv().unwrap(), super::UdpReceiverCommand::SendInput { bytes, .. } if bytes == [1, 2])
        );
        let super::UdpReceiverCommand::SendText { text, timestamp_us } =
            receiver.try_recv().unwrap()
        else {
            panic!("missing text command")
        };
        assert_eq!(text.as_str(), "世界");
        assert_eq!(timestamp_us, 42);
        slot.cancel();
        assert!(text.is_cancelled());
        drop(text);
        assert!(
            matches!(receiver.try_recv().unwrap(), super::UdpReceiverCommand::SendInput { bytes, .. } if bytes == [3, 4])
        );
        drop(receiver);
        assert!(matches!(
            control.queue_text(slot.submit(b"paste").unwrap(), 42),
            Err(super::TransportError::Closed)
        ));
        assert!(slot.submit(b"released").is_ok());
    }

    mod audio_tests {
        include!("nvst_audio_tests.rs");
    }

    mod input_lifecycle_tests {
        include!("nvst_input_lifecycle_tests.rs");
    }

    mod ping_tests {
        include!("nvst_ping_tests.rs");
    }
    mod recovery_tests {
        include!("nvst_recovery_tests.rs");
    }
    mod progress_tests {
        include!("nvst_progress_tests.rs");
    }
    mod qos_tests {
        include!("nvst_qos_tests.rs");
    }
    mod budget_tests {
        include!("nvst_budget_tests.rs");
    }
    mod server_control_tests {
        include!("nvst_server_control_tests.rs");
    }
    mod nack_tests {
        include!("nvst_nack_tests.rs");
    }

    mod sender_timing_tests {
        include!("nvst_sender_timing_tests.rs");
    }
    use super::*;
    use serde_json::json;

    const TEST_KEY: &str = "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F";
    const TEST_SALT: &str = "000102030405060708090A0B0C0D";
    const TEST_PEER: &str = "192.0.2.20";

    #[test]
    fn asynchronous_discrete_input_write_rejection_requests_terminal_shutdown() {
        for input_type in [3_u32, 4, 8, 9, 10] {
            let mut packet = vec![0; if input_type == 10 { 22 } else { 18 }];
            packet[..4].copy_from_slice(&input_type.to_le_bytes());
            let mut codec = NvstInputCodec::default();
            let mut delivery = NvstInputDelivery::default();
            let ready = AtomicBool::new(true);
            let (events, received) = mpsc::channel();
            let mut writes = 0;
            assert!(send_nvst_captured_input(
                &mut codec,
                &mut delivery,
                &packet,
                1,
                None,
                &ready,
                &events,
                &AtomicBool::new(false),
                |message| {
                    writes += 1;
                    assert_eq!(
                        message.route,
                        super::super::nvst_input::NvstInputRoute::ControlReliable
                    );
                    NvstInputWrite::Deferred
                },
            ));
            assert_eq!(writes, 1);
            assert!(ready.load(Ordering::Acquire));
            assert!(received.try_recv().is_err());
            let mut retry_writes = 0;
            delivery
                .flush(|_| {
                    retry_writes += 1;
                    NvstInputWrite::Sent
                })
                .unwrap();
            assert_eq!(retry_writes, 1);
        }
    }

    #[test]
    fn asynchronous_motion_write_rejection_remains_nonterminal() {
        for (input_type, length) in [(5_u32, 26), (7, 22)] {
            let mut packet = vec![0; length];
            packet[..4].copy_from_slice(&input_type.to_le_bytes());
            let ready = AtomicBool::new(true);
            let (events, received) = mpsc::channel();
            let mut writes = 0;
            assert!(send_nvst_captured_input(
                &mut NvstInputCodec::default(),
                &mut NvstInputDelivery::default(),
                &packet,
                1,
                None,
                &ready,
                &events,
                &AtomicBool::new(false),
                |_| {
                    writes += 1;
                    NvstInputWrite::Deferred
                },
            ));
            assert_eq!(writes, 1);
            assert!(ready.load(Ordering::Acquire));
            assert!(received.try_recv().is_err());
        }
    }

    #[test]
    fn synchronous_input_write_rejection_preserves_error_reply() {
        let mut packet = vec![0; 18];
        packet[..4].copy_from_slice(&4_u32.to_le_bytes());
        let ready = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        let (reply, result) = mpsc::sync_channel(1);
        assert!(!send_nvst_captured_input(
            &mut NvstInputCodec::default(),
            &mut NvstInputDelivery::default(),
            &packet,
            1,
            Some(reply),
            &ready,
            &events,
            &AtomicBool::new(false),
            |_| NvstInputWrite::Closed,
        ));
        assert!(matches!(
            result.try_recv().unwrap(),
            Err(TransportError::Closed)
        ));
        assert!(!ready.load(Ordering::Acquire));
        assert!(matches!(
            received.try_recv().unwrap(),
            NvstReceiveEvent::InputUnavailable(_)
        ));
    }

    #[test]
    fn asynchronous_discrete_input_success_keeps_session_ready() {
        let mut packet = vec![0; 18];
        packet[..4].copy_from_slice(&4_u32.to_le_bytes());
        let ready = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        let mut writes = 0;
        let warning = AtomicBool::new(true);
        assert!(send_nvst_captured_input(
            &mut NvstInputCodec::default(),
            &mut NvstInputDelivery::default(),
            &packet,
            1,
            None,
            &ready,
            &events,
            &warning,
            |_| {
                writes += 1;
                NvstInputWrite::Sent
            },
        ));
        assert_eq!(writes, 1);
        assert!(ready.load(Ordering::Acquire));
        assert!(!warning.load(Ordering::Acquire));
        assert!(matches!(
            received.try_recv().unwrap(),
            NvstReceiveEvent::UserInput
        ));
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn deferred_input_clears_idle_warning_only_when_it_is_written_and_only_once() {
        let mut packet = vec![0; 18];
        packet[..4].copy_from_slice(&4_u32.to_le_bytes());
        let mut delivery = NvstInputDelivery::default();
        let ready = AtomicBool::new(true);
        let warning = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        let (reply, result) = mpsc::sync_channel(1);
        assert!(send_nvst_captured_input(
            &mut NvstInputCodec::default(),
            &mut delivery,
            &packet,
            1,
            Some(reply),
            &ready,
            &events,
            &warning,
            |_| NvstInputWrite::Deferred,
        ));
        assert!(result.try_recv().unwrap().is_ok());
        assert!(warning.load(Ordering::Acquire));
        assert!(received.try_recv().is_err());
        delivery
            .flush(|message| {
                report_nvst_user_input(message, NvstInputWrite::Sent, &warning, &events);
                NvstInputWrite::Sent
            })
            .unwrap();
        assert!(!warning.load(Ordering::Acquire));
        assert!(matches!(
            received.try_recv().unwrap(),
            NvstReceiveEvent::UserInput
        ));
        assert!(send_nvst_captured_input(
            &mut NvstInputCodec::default(),
            &mut delivery,
            &packet,
            2,
            None,
            &ready,
            &events,
            &warning,
            |_| NvstInputWrite::Sent,
        ));
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn heartbeat_empty_gamepad_and_nonmeaningful_success_do_not_clear_idle_warning() {
        let warning = AtomicBool::new(true);
        let ready = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        let mut gamepad = vec![0; 38];
        gamepad[..4].copy_from_slice(&12_u32.to_le_bytes());
        let mut haptics = vec![0; 6];
        haptics[..4].copy_from_slice(&13_u32.to_le_bytes());
        let mut locks = vec![0; 5];
        locks[..4].copy_from_slice(&19_u32.to_le_bytes());
        for packet in [2_u32.to_le_bytes().to_vec(), gamepad, haptics, locks] {
            assert!(send_nvst_captured_input(
                &mut NvstInputCodec::default(),
                &mut NvstInputDelivery::default(),
                &packet,
                1,
                None,
                &ready,
                &events,
                &warning,
                |_| NvstInputWrite::Sent,
            ));
            assert!(warning.load(Ordering::Acquire));
            assert!(received.try_recv().is_err());
        }
    }

    #[test]
    fn exhausted_pending_input_requests_shutdown_even_with_a_synchronous_reply() {
        let mut packet = vec![0; 18];
        packet[..4].copy_from_slice(&4_u32.to_le_bytes());
        let mut delivery = NvstInputDelivery::default();
        let mut codec = NvstInputCodec::default();
        let ready = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        for _ in 0..256 {
            assert!(send_nvst_captured_input(
                &mut codec,
                &mut delivery,
                &packet,
                1,
                None,
                &ready,
                &events,
                &AtomicBool::new(false),
                |_| NvstInputWrite::Deferred,
            ));
        }
        let (reply, result) = mpsc::sync_channel(1);
        assert!(!send_nvst_captured_input(
            &mut codec,
            &mut delivery,
            &packet,
            1,
            Some(reply),
            &ready,
            &events,
            &AtomicBool::new(false),
            |_| NvstInputWrite::Deferred,
        ));
        assert!(matches!(
            result.try_recv().unwrap(),
            Err(TransportError::Closed)
        ));
        assert!(!ready.load(Ordering::Acquire));
        assert!(matches!(
            received.try_recv().unwrap(),
            NvstReceiveEvent::InputUnavailable(_)
        ));
    }

    #[test]
    fn motion_does_not_hide_a_closed_input_transport() {
        let mut motion = vec![0; 22];
        motion[..4].copy_from_slice(&7_u32.to_le_bytes());
        let ready = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        assert!(!send_nvst_captured_input(
            &mut NvstInputCodec::default(),
            &mut NvstInputDelivery::default(),
            &motion,
            1,
            None,
            &ready,
            &events,
            &AtomicBool::new(false),
            |_| NvstInputWrite::Closed,
        ));
        assert!(!ready.load(Ordering::Acquire));
        assert!(matches!(
            received.try_recv().unwrap(),
            NvstReceiveEvent::InputUnavailable(_)
        ));
    }

    #[test]
    fn asynchronous_malformed_input_requests_shutdown_without_channel_write() {
        let ready = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        assert!(!send_nvst_captured_input(
            &mut NvstInputCodec::default(),
            &mut NvstInputDelivery::default(),
            &[4, 0, 0, 0],
            1,
            None,
            &ready,
            &events,
            &AtomicBool::new(false),
            |_| panic!("malformed input must not reach the channel"),
        ));
        assert!(!ready.load(Ordering::Acquire));
        assert!(matches!(
            received.try_recv().unwrap(),
            NvstReceiveEvent::InputUnavailable(_)
        ));
    }

    #[test]
    fn input_write_rejection_restores_gamepad_codec_after_partial_batch() {
        let mut packet = vec![0; 38];
        packet[..4].copy_from_slice(&12_u32.to_le_bytes());
        packet[4..6].copy_from_slice(&26_u16.to_le_bytes());
        packet[8..10].copy_from_slice(&0x0101_u16.to_le_bytes());
        let expected = NvstInputCodec::default().encode(&packet, 1).unwrap();
        assert_eq!(expected.len(), 2);
        let mut codec = NvstInputCodec::default();
        let mut delivery = NvstInputDelivery::default();
        let ready = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        let mut writes = 0;
        assert!(send_nvst_captured_input(
            &mut codec,
            &mut delivery,
            &packet,
            1,
            None,
            &ready,
            &events,
            &AtomicBool::new(false),
            |_| {
                writes += 1;
                if writes == 1 {
                    NvstInputWrite::Sent
                } else {
                    NvstInputWrite::Deferred
                }
            },
        ));
        assert_eq!(writes, 2);
        assert!(ready.load(Ordering::Acquire));
        assert!(received.try_recv().is_err());
        let mut retried = Vec::new();
        delivery
            .flush(|message| {
                retried.push(message.clone());
                NvstInputWrite::Sent
            })
            .unwrap();
        assert_eq!(retried, expected[1..]);
        let next = codec.encode(&packet, 1).unwrap();
        assert_eq!(next.len(), 1);
        assert_ne!(next[0], expected[1]);
    }

    #[test]
    fn input_encoding_rejection_restores_gamepad_codec_after_partial_mutation() {
        let mut gamepad = vec![0; 38];
        gamepad[..4].copy_from_slice(&12_u32.to_le_bytes());
        gamepad[4..6].copy_from_slice(&26_u16.to_le_bytes());
        gamepad[8..10].copy_from_slice(&0x0101_u16.to_le_bytes());
        let expected = NvstInputCodec::default().encode(&gamepad, 1).unwrap();
        let mut packet = vec![0x23];
        packet.extend_from_slice(&1_u64.to_be_bytes());
        for event in [&gamepad[..], &4_u32.to_le_bytes()[..]] {
            packet.push(0x21);
            packet.extend_from_slice(&(event.len() as u16).to_be_bytes());
            packet.extend_from_slice(event);
        }
        let mut codec = NvstInputCodec::default();
        let ready = AtomicBool::new(true);
        let (events, received) = mpsc::channel();
        assert!(!send_nvst_captured_input(
            &mut codec,
            &mut NvstInputDelivery::default(),
            &packet,
            1,
            None,
            &ready,
            &events,
            &AtomicBool::new(false),
            |_| panic!("invalid batch must not reach the channel"),
        ));
        assert!(!ready.load(Ordering::Acquire));
        assert!(matches!(
            received.try_recv().unwrap(),
            NvstReceiveEvent::InputUnavailable(_)
        ));
        assert_eq!(codec.encode(&gamepad, 1).unwrap(), expected);
    }

    #[test]
    fn startup_keyframe_control_request_does_not_wait_for_video_ssrc() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        let previous = now - IDR_RETRY_INTERVAL;
        feedback.request_keyframe();
        assert_eq!(feedback.stream_snapshot(), None);
        assert_eq!(
            feedback.keyframe_request_routes(now, previous, false, false),
            (false, false)
        );
        assert!(feedback.keyframe_request_pending());
        assert_eq!(
            feedback.keyframe_request_routes(now, previous, true, false),
            (false, false)
        );
        assert_eq!(
            feedback.keyframe_request_routes(now, previous, false, true),
            (false, true)
        );
        assert_eq!(
            feedback.keyframe_request_routes(now, previous, true, true),
            (false, true)
        );
        feedback.publish_stream(7, 10, 90_000, now);
        assert_eq!(
            feedback.keyframe_request_routes(now, previous, true, true),
            (true, true)
        );
        assert_eq!(
            feedback.keyframe_request_routes(now, previous, true, false),
            (true, false)
        );
    }

    #[test]
    fn healthy_startup_does_not_request_idr() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        assert!(!feedback.keyframe_request_pending());
        assert_eq!(
            feedback.keyframe_request_routes(now, now - IDR_RETRY_INTERVAL, true, true,),
            (false, false)
        );
    }

    #[test]
    fn mjolnir_recovery_uses_control_idr_without_rtcp_pli() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        feedback.publish_stream(7, 10, 90_000, now);
        feedback.request_keyframe();
        let previous = now - IDR_RETRY_INTERVAL;
        assert_eq!(
            feedback.keyframe_request_routes(
                now,
                previous,
                uses_rtcp_video_feedback(true, true),
                true,
            ),
            (false, true)
        );
        assert_eq!(
            feedback.keyframe_request_routes(
                now,
                previous,
                uses_rtcp_video_feedback(false, true),
                true,
            ),
            (true, true)
        );
    }

    #[test]
    fn network_telemetry_preserves_rtcp_interval_and_reports_real_loss() {
        let feedback = NvstFeedbackState::default();
        assert_eq!(feedback.network_metrics(), None);
        let now = Instant::now();
        feedback.publish_stream(7, 100, 90_000, now);
        feedback.publish_stream(7, 102, 93_000, now + Duration::from_millis(40));
        let first = feedback.network_metrics().unwrap();
        assert!(first.0 > 0.0);
        assert!((first.1 - 100.0 / 3.0).abs() < 0.001);
        assert_eq!(feedback.network_metrics(), Some(first));
        let report = feedback.report_snapshot(true).unwrap();
        assert_eq!(report.cumulative_lost, 1);
        assert!(report.fraction_lost > 0);
    }

    fn network_counters(highest: u32, received: u32) -> NetworkCounters {
        NetworkCounters {
            ssrc: 7,
            base: 100,
            highest,
            received,
        }
    }

    #[test]
    fn recent_network_loss_recovers_on_the_next_healthy_interval() {
        let mut recent = RecentNetworkMetrics::default();
        let now = Instant::now();
        assert_eq!(recent.sample(now, network_counters(100, 1)), None);
        assert_eq!(
            recent.sample(now + Duration::from_secs(1), network_counters(110, 6)),
            Some(50.0)
        );
        for second in 2..=4 {
            assert_eq!(
                recent.sample(
                    now + Duration::from_secs(u64::from(second)),
                    network_counters(100 + second * 10, second * 10 - 4),
                ),
                Some(0.0)
            );
        }
    }

    #[test]
    fn recent_network_sampling_is_bounded_and_does_not_manufacture_intervals() {
        let mut recent = RecentNetworkMetrics::default();
        let now = Instant::now();
        for millis in 0..=10_000 {
            let result = recent.sample(
                now + Duration::from_millis(u64::from(millis)),
                network_counters(100 + millis, 1 + millis),
            );
            assert_eq!(result, (millis > 0 && millis % 1000 == 0).then_some(0.0));
            assert_eq!(
                recent.previous.unwrap().0,
                now + Duration::from_secs(u64::from(millis / 1000))
            );
        }
        let previous = recent.previous;
        for second in 10..=20 {
            assert_eq!(
                recent.sample(
                    now + Duration::from_secs(second),
                    network_counters(10_100, 10_001)
                ),
                None
            );
            assert_eq!(recent.previous, previous);
        }
        assert_eq!(
            recent.sample(
                now + Duration::from_secs(21),
                network_counters(10_110, 10_011)
            ),
            None
        );
        assert_eq!(recent.previous.unwrap().0, now + Duration::from_secs(21));
        assert_eq!(
            recent.sample(
                now + Duration::from_secs(22),
                network_counters(10_120, 10_021)
            ),
            Some(0.0)
        );
    }

    #[test]
    fn recent_network_sampling_rejects_stale_and_nonadvancing_times() {
        let mut recent = RecentNetworkMetrics::default();
        let now = Instant::now();
        assert_eq!(recent.sample(now, network_counters(100, 1)), None);
        assert_eq!(recent.sample(now, network_counters(110, 11)), None);
        assert_eq!(
            recent.sample(now - Duration::from_secs(1), network_counters(110, 11)),
            None
        );
        assert_eq!(recent.previous, Some((now, network_counters(100, 1))));
        assert_eq!(
            recent.sample(
                now + RECENT_NETWORK_MAX_SAMPLE_GAP + Duration::from_millis(1),
                network_counters(110, 11)
            ),
            None
        );
        assert_eq!(recent.previous.unwrap().1, network_counters(110, 11));
    }

    #[test]
    fn recent_network_loss_clamps_late_recovery_and_requires_traffic() {
        let mut recent = RecentNetworkMetrics::default();
        let now = Instant::now();
        assert_eq!(recent.sample(now, network_counters(110, 6)), None);
        assert_eq!(
            recent.sample(now + Duration::from_secs(1), network_counters(110, 11)),
            None
        );
        assert_eq!(
            recent.sample(now + Duration::from_secs(2), network_counters(120, 26)),
            Some(0.0)
        );
        let previous = recent.previous;
        assert_eq!(
            recent.sample(now + Duration::from_secs(3), network_counters(130, 26)),
            None
        );
        assert_eq!(recent.previous, previous);
    }

    #[test]
    fn recent_network_sampling_resets_on_stream_and_counter_epoch_changes() {
        let now = Instant::now();
        for replacement in [
            NetworkCounters {
                ssrc: 8,
                ..network_counters(120, 16)
            },
            NetworkCounters {
                base: 101,
                ..network_counters(120, 16)
            },
            network_counters(105, 16),
            network_counters(120, 2),
        ] {
            let mut recent = RecentNetworkMetrics::default();
            recent.sample(now, network_counters(100, 1));
            assert_eq!(
                recent.sample(now + Duration::from_secs(1), network_counters(110, 6)),
                Some(50.0)
            );
            assert_eq!(
                recent.sample(now + Duration::from_secs(2), replacement),
                None
            );
            assert_eq!(
                recent.previous,
                Some((now + Duration::from_secs(2), replacement))
            );
            assert_eq!(
                recent.sample(
                    now + Duration::from_secs(3),
                    NetworkCounters {
                        highest: replacement.highest + 10,
                        received: replacement.received + 10,
                        ..replacement
                    }
                ),
                Some(0.0)
            );
        }
    }

    #[test]
    fn recent_network_sampling_clears_unbound_and_invalid_counters() {
        let now = Instant::now();
        for invalid in [
            NetworkCounters {
                ssrc: 0,
                ..network_counters(110, 6)
            },
            NetworkCounters {
                base: u32::MAX,
                ..network_counters(110, 6)
            },
            network_counters(99, 6),
        ] {
            let mut recent = RecentNetworkMetrics::default();
            recent.sample(now, network_counters(100, 1));
            assert_eq!(recent.sample(now + Duration::from_secs(1), invalid), None);
            assert!(recent.previous.is_none());
        }
    }

    #[test]
    fn recent_network_telemetry_preserves_cumulative_metrics_and_rtcp_intervals() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        assert_eq!(feedback.recent_network_metrics(now), None);
        feedback.publish_stream(7, 100, 90_000, now);
        assert_eq!(feedback.recent_network_metrics(now), None);
        assert_eq!(feedback.report_snapshot(true).unwrap().fraction_lost, 0);
        feedback.publish_stream(7, 102, 93_000, now + Duration::from_secs(1));
        let recent = feedback
            .recent_network_metrics(now + Duration::from_secs(1))
            .unwrap();
        assert!(recent.0 > 0.0);
        assert_eq!(recent.1, 50.0);
        assert_eq!(*feedback.report_prior.lock().unwrap(), (1, 1));
        assert_eq!(
            feedback.recent_network_metrics(now + Duration::from_secs(1)),
            None
        );
        let cumulative = feedback.network_metrics().unwrap();
        assert_eq!(recent.0, cumulative.0);
        assert!((cumulative.1 - 100.0 / 3.0).abs() < 0.001);
        let report = feedback.report_snapshot(true).unwrap();
        assert_eq!(report.fraction_lost, 128);
        assert_eq!(report.cumulative_lost, 1);
        for second in 2..=4 {
            let at = now + Duration::from_secs(u64::from(second));
            feedback.publish_stream(7, 101 + second, 90_000 + second * 3_000, at);
            let recent = feedback.recent_network_metrics(at).unwrap();
            assert_eq!(recent.1, 0.0);
        }
        assert!(feedback.network_metrics().unwrap().1 > 0.0);
        assert_eq!(*feedback.report_prior.lock().unwrap(), (3, 2));
        assert_eq!(feedback.report_snapshot(true).unwrap().fraction_lost, 0);
    }

    #[test]
    fn keyframe_retries_are_bounded_and_stop_only_on_assembled_keyframe() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        feedback.request_keyframe();
        feedback.publish_stream(7, 10, 90_000, now);
        assert_eq!(
            feedback.keyframe_request_routes(now, now - IDR_RETRY_INTERVAL, true, true),
            (true, true)
        );
        // Queue success is not completion. The same cooldown applies if the
        // channel refused the write; neither outcome consumes the request.
        assert!(feedback.keyframe_request_pending());
        assert_eq!(
            feedback.keyframe_request_routes(now, now, true, true),
            (false, false)
        );
        assert_eq!(
            feedback.keyframe_request_routes(
                now + IDR_RETRY_INTERVAL - Duration::from_millis(1),
                now,
                true,
                true
            ),
            (false, false)
        );
        let retry_at = now + IDR_RETRY_INTERVAL;
        assert_eq!(
            feedback.keyframe_request_routes(retry_at, now, true, true),
            (true, true)
        );
        let mut frame = EncodedVideoAccessUnit {
            sender_timing: None,
            codec: NvstVideoCodec::H264,
            timestamp: 90_000,
            frame_index: 42,
            first_stream_packet_index: 10,
            frame_type: None,
            keyframe: false,
            contiguous: true,
            bytes: vec![0, 0, 0, 1, 0x41],
        };
        feedback.publish_completed_frame(&frame);
        assert!(feedback.keyframe_request_pending());
        frame.keyframe = true;
        frame.bytes[4] = 0x65;
        feedback.publish_completed_frame(&frame);
        assert!(!feedback.keyframe_request_pending());
        assert_eq!(
            feedback.keyframe_request_routes(retry_at, now, true, true),
            (false, false)
        );
        // Subsequent loss or decoder rejection must re-arm recovery.
        feedback.request_keyframe();
        assert_eq!(
            feedback.keyframe_request_routes(retry_at, now, true, true),
            (true, true)
        );
    }

    #[test]
    fn video_delivery_preserves_the_server_frame_index_for_feedback() {
        let (media_consumer, media_receiver) = std::sync::mpsc::sync_channel(1);
        let (event_sender, _event_receiver) = std::sync::mpsc::channel();
        let feedback: SharedNvstFeedback = Arc::new(NvstFeedbackState::default());
        assert!(forward_receive_event(
            &media_consumer,
            &event_sender,
            &feedback,
            Instant::now(),
            Instant::now(),
            &mut false,
            NvstReceiveEvent::Frame(EncodedVideoAccessUnit {
                sender_timing: None,
                codec: NvstVideoCodec::Av1,
                timestamp: 90_000,
                frame_index: 2_417,
                first_stream_packet_index: 90,
                frame_type: None,
                keyframe: false,
                contiguous: true,
                bytes: vec![0x12, 0],
            }),
        ));
        let delivered = media_receiver.recv().expect("video frame");
        assert_eq!(delivered.frame_index, Some(2_417));
        assert_eq!(feedback.frame_stage_timings().pending_deliveries, 1);
    }

    #[test]
    fn consumer_admission_before_the_assembly_call_returns_still_matches() {
        const FRAMES: u32 = 64;
        let (media_consumer, media_receiver) =
            std::sync::mpsc::sync_channel(usize::try_from(FRAMES).expect("frame count"));
        let (event_sender, _event_receiver) = std::sync::mpsc::channel();
        let feedback: SharedNvstFeedback = Arc::new(NvstFeedbackState::default());
        let consumer_feedback = Arc::clone(&feedback);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for _ in 0..FRAMES {
                    let frame: EncodedMediaFrame = media_receiver.recv().expect("video frame");
                    consumer_feedback.publish_accepted_frame(
                        frame.frame_index.expect("sender frame index"),
                        frame.payload.len() as u32,
                        Instant::now(),
                    );
                }
            });
            for frame_index in 1..=FRAMES {
                let mut delivery_gap = false;
                assert!(forward_receive_event(
                    &media_consumer,
                    &event_sender,
                    &feedback,
                    Instant::now(),
                    Instant::now(),
                    &mut delivery_gap,
                    NvstReceiveEvent::Frame(EncodedVideoAccessUnit {
                        sender_timing: None,
                        codec: NvstVideoCodec::H265,
                        timestamp: frame_index * 3_000,
                        frame_index,
                        first_stream_packet_index: frame_index,
                        frame_type: None,
                        keyframe: frame_index == 1,
                        contiguous: true,
                        bytes: vec![0, 0, 0, 1, 0x26],
                    }),
                ));
            }
        });
        let timings = feedback.frame_stage_timings();
        assert_eq!(
            timings.unmatched_admissions, 0,
            "an admission that lands before the assembly call returns must still match"
        );
        assert_eq!(timings.admitted_frames_total, u64::from(FRAMES));
        assert_eq!(timings.pending_deliveries, 0);
        let delivery = timings
            .delivery_to_admission
            .expect("every delivery produced a matched sample");
        assert!(delivery.max_ms >= 0.0);
    }

    #[test]
    fn transient_video_consumer_backpressure_does_not_stop_receiver() {
        let (media_consumer, media_receiver) = std::sync::mpsc::sync_channel(1);
        let (event_sender, event_receiver) = std::sync::mpsc::channel();
        let feedback: SharedNvstFeedback = Arc::new(NvstFeedbackState::default());
        let mut delivery_gap = false;
        let frame = |frame_index: u32| {
            NvstReceiveEvent::Frame(EncodedVideoAccessUnit {
                sender_timing: None,
                codec: NvstVideoCodec::H265,
                timestamp: frame_index * 3_000,
                frame_index,
                first_stream_packet_index: frame_index,
                frame_type: None,
                keyframe: true,
                contiguous: true,
                bytes: vec![0, 0, 0, 1, 0x26],
            })
        };

        assert!(forward_receive_event(
            &media_consumer,
            &event_sender,
            &feedback,
            Instant::now(),
            Instant::now(),
            &mut delivery_gap,
            frame(1),
        ));
        assert!(forward_receive_event(
            &media_consumer,
            &event_sender,
            &feedback,
            Instant::now(),
            Instant::now(),
            &mut delivery_gap,
            frame(2),
        ));
        assert!(matches!(
            event_receiver.recv().expect("backpressure event"),
            NvstReceiveEvent::Dropped(NvstDropReason::MediaConsumerBackpressured)
        ));
        assert!(delivery_gap);
        assert!(media_receiver.recv().unwrap().contiguous);
        let timings = feedback.frame_stage_timings();
        assert_eq!(
            timings.pending_deliveries, 1,
            "the delivered frame is still awaiting admission feedback"
        );
        assert_eq!(timings.assembled_frames_total, 2);
        assert_eq!(
            timings.undelivered_frames_total, 1,
            "an assembled frame the consumer refused is counted, not left pending"
        );
        assert!(forward_receive_event(
            &media_consumer,
            &event_sender,
            &feedback,
            Instant::now(),
            Instant::now(),
            &mut delivery_gap,
            frame(3),
        ));
        assert!(!media_receiver.recv().unwrap().contiguous);
        assert!(!delivery_gap);
        assert!(forward_receive_event(
            &media_consumer,
            &event_sender,
            &feedback,
            Instant::now(),
            Instant::now(),
            &mut delivery_gap,
            frame(4),
        ));
        assert!(media_receiver.recv().unwrap().contiguous);
    }

    fn legacy_handoff() -> Value {
        json!({
            "clientUdpPort": 49005,
            "videoPeerIp": TEST_PEER,
            "videoPeerPort": 5004,
            "srtpAesKeyHex": TEST_KEY,
            "srtpSaltHex": "00000000000000009ECA935E",
            "codec": "H264",
            "rtpPayloadType": 96,
            "rtpSsrc": 0x11223344u32,
            "reorderWindowPackets": 4,
            "maxAccessUnitBytes": 4096,
            "timeoutMs": 500
        })
    }

    fn config() -> NvstVideoConfig {
        NvstVideoConfig::from_legacy_handoff(&legacy_handoff(), None).expect("valid config")
    }

    #[test]
    fn recovery_policy_handoff_is_optional_typed_and_preserved() {
        assert_eq!(
            config().recovery_policy,
            crate::NvstRecoveryPolicy::default()
        );
        let mut handoff = legacy_handoff();
        handoff["recoveryPolicy"] = json!({"refPicInvalidation":false,"streamRecoveryType":2,"framesWithInvalidRefThreshold":4});
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
        assert_eq!(config.recovery_policy.ref_pic_invalidation, Some(false));
        assert_eq!(config.recovery_policy.stream_recovery_type, Some(2));
        handoff["recoveryPolicy"] = json!({"refPicInvalidation":"1"});
        assert!(NvstVideoConfig::from_legacy_handoff(&handoff, None).is_err());
    }

    #[test]
    fn readiness_requires_dtls_or_authenticated_peer_media() {
        let feedback = NvstFeedbackState::default();
        assert!(!feedback.authenticated_transport_ready());
        feedback.record_socket_receive(StreamSocket::Video, false, true, 10);
        feedback.record_socket_receive(StreamSocket::Video, true, false, 10);
        assert!(!feedback.authenticated_transport_ready());
        feedback.record_socket_receive(StreamSocket::Video, true, true, 10);
        assert!(feedback.authenticated_transport_ready());
        let feedback = NvstFeedbackState::default();
        feedback
            .authenticated_transport_ready
            .store(true, Ordering::Release);
        assert!(feedback.authenticated_transport_ready());
    }

    #[test]
    fn qos_handoff_rejects_versions_without_encoders_and_selects_v5_timings() {
        let mut handoff = legacy_handoff();
        assert!(
            !NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .qos_timings_v5
        );

        for (field, unsupported) in [
            ("qosFeedbackVersion", 6),
            ("qosTimingsVersion", 4),
            ("qosBlobStatsVersion", 8),
        ] {
            handoff[field] = serde_json::json!(unsupported);
            assert!(matches!(
                NvstVideoConfig::from_legacy_handoff(&handoff, None),
                Err(NvstConfigError::OutOfRange { field: rejected }) if rejected == field
            ));
            handoff.as_object_mut().unwrap().remove(field);
        }
        handoff["qosFeedbackVersion"] = serde_json::json!(7);
        handoff["qosTimingsVersion"] = serde_json::json!(5);
        handoff["qosBlobStatsVersion"] = serde_json::json!(9);
        assert!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .qos_timings_v5
        );
        assert!(
            !NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .frame_pacing_feedback
        );
        handoff["framePacingFeedbackMode"] = serde_json::json!(1);
        assert!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .frame_pacing_feedback
        );
        handoff["framePacingFeedbackMode"] = serde_json::json!(0);
        assert!(
            !NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .frame_pacing_feedback
        );
        handoff["framePacingFeedbackMode"] = serde_json::json!(2);
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::OutOfRange {
                field: "framePacingFeedbackMode"
            })
        ));
        handoff
            .as_object_mut()
            .unwrap()
            .remove("framePacingFeedbackMode");
        handoff["qosFeedbackVersion"] = serde_json::json!(8);
        handoff["qosTimingsVersion"] = serde_json::json!(6);
        handoff["qosBlobStatsVersion"] = serde_json::json!(10);
        assert!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .qos_timings_v5
        );
        handoff["qosBlobStatsVersion"] = serde_json::json!("9");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::InvalidFieldType {
                field: "qosBlobStatsVersion",
                ..
            })
        ));
    }

    #[test]
    fn qos_message_size_handoff_defaults_clamps_and_rejects_unusable_values() {
        let mut handoff = legacy_handoff();
        assert_eq!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .max_control_report_bytes,
            MAX_CONTROL_REPORT_BYTES
        );
        for (offered, selected) in [(106, 106), (212, 212), (1071, 1071), (4000, 1071)] {
            handoff["maxQosMessagesSize"] = serde_json::json!(offered);
            assert_eq!(
                NvstVideoConfig::from_legacy_handoff(&handoff, None)
                    .unwrap()
                    .max_control_report_bytes,
                selected
            );
        }
        for offered in [0, 56, 105] {
            handoff["maxQosMessagesSize"] = serde_json::json!(offered);
            assert!(matches!(
                NvstVideoConfig::from_legacy_handoff(&handoff, None),
                Err(NvstConfigError::OutOfRange {
                    field: "maxQosMessagesSize"
                })
            ));
        }
        handoff["maxQosMessagesSize"] = serde_json::json!("212");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::InvalidFieldType {
                field: "maxQosMessagesSize",
                ..
            })
        ));
    }

    fn peer() -> SocketAddr {
        SocketAddr::new(TEST_PEER.parse().expect("test IP"), 5004)
    }

    fn stun_credentials() -> NvstStunCredentials {
        NvstStunCredentials {
            local_username_fragment: "loc1".to_owned(),
            local_password: "local-password-value-01".to_owned(),
            remote_username_fragment: "remote01".to_owned(),
            remote_password: "remote-password-with-36-byte-value-001".to_owned(),
        }
    }

    fn build_plaintext_rtp_with_fec_blocks(
        sequence: u16,
        flags: u8,
        frame_index: u32,
        fec_current_block: u8,
        fec_last_block: u8,
        media: &[u8],
    ) -> Vec<u8> {
        let mut packet = vec![0x90, 0xe0];
        packet.extend_from_slice(&sequence.to_be_bytes());
        packet.extend_from_slice(&0x01020304u32.to_be_bytes());
        packet.extend_from_slice(&0x11223344u32.to_be_bytes());
        packet.extend_from_slice(&GS_VIDEO_EXTENSION_PROFILE.to_be_bytes());
        packet.extend_from_slice(&4_u16.to_be_bytes());
        packet.extend_from_slice(&(u32::from(sequence) << 8).to_le_bytes());
        packet.extend_from_slice(&frame_index.to_le_bytes());
        packet.push(flags);
        packet.extend_from_slice(&[
            0,
            0,
            (fec_current_block & 0x03) << 4 | (fec_last_block & 0x03) << 6,
        ]);
        packet.extend_from_slice(&[0; 4]);
        packet.extend_from_slice(media);
        packet
    }

    fn build_plaintext_rtp(sequence: u16, flags: u8, frame_index: u32, media: &[u8]) -> Vec<u8> {
        build_plaintext_rtp_with_fec_blocks(sequence, flags, frame_index, 0, 0, media)
    }

    fn test_srtp(config: &NvstVideoConfig) -> SrtpReceiver {
        SrtpReceiver::from_material(&config.srtp)
    }

    fn protect_for_test(crypto: &SrtpReceiver, mut packet: Vec<u8>, roc: u32) -> Vec<u8> {
        let header = RtpHeader::parse(&packet).expect("RTP header");
        let packet_index = (u64::from(roc) << 16) | u64::from(header.sequence_number);
        match &crypto.cipher {
            SrtpCipher::AeadAes128Gcm {
                encryption_key,
                session_salt,
                authentication_tag_len,
            } => {
                let iv = srtp_gcm_iv(*session_salt, header.ssrc, roc, header.sequence_number);
                protect_aes_gcm(
                    &mut packet,
                    header.payload_offset,
                    encryption_key,
                    &iv,
                    *authentication_tag_len,
                );
            }
            SrtpCipher::AeadAes256Gcm {
                encryption_key,
                session_salt,
                authentication_tag_len,
            } => {
                let iv = srtp_gcm_iv(*session_salt, header.ssrc, roc, header.sequence_number);
                protect_aes_gcm(
                    &mut packet,
                    header.payload_offset,
                    encryption_key,
                    &iv,
                    *authentication_tag_len,
                );
            }
            SrtpCipher::AesCm128HmacSha1 {
                encryption_key,
                authentication_key,
                session_salt,
                authentication_tag_len,
            } => {
                let iv = srtp_aes_cm_iv(session_salt, header.ssrc, packet_index);
                let mut cipher = Aes128Ctr::new(encryption_key.into(), (&iv).into());
                cipher.apply_keystream(&mut packet[header.payload_offset..]);
                let mut mac = HmacSha1::new_from_slice(authentication_key).expect("fixed key");
                mac.update(&packet);
                mac.update(&roc.to_be_bytes());
                packet.extend_from_slice(&mac.finalize().into_bytes()[..*authentication_tag_len]);
            }
            SrtpCipher::AesCm256HmacSha1 {
                encryption_key,
                authentication_key,
                session_salt,
                authentication_tag_len,
            } => {
                let iv = srtp_aes_cm_iv(session_salt, header.ssrc, packet_index);
                let mut cipher = Aes256Ctr::new(encryption_key.into(), (&iv).into());
                cipher.apply_keystream(&mut packet[header.payload_offset..]);
                let mut mac = HmacSha1::new_from_slice(authentication_key).expect("fixed key");
                mac.update(&packet);
                mac.update(&roc.to_be_bytes());
                packet.extend_from_slice(&mac.finalize().into_bytes()[..*authentication_tag_len]);
            }
        }
        packet
    }

    #[test]
    fn legacy_schema_defaults_to_aes_256_gcm_8_with_explicit_salt() {
        let config = config();
        assert_eq!(config.video_peer(), peer());
        assert_eq!(config.bundle_peer(), peer());
        assert_eq!(config.srtp_profile(), NvstSrtpProfile::AeadAes256Gcm8);
        let NvstSrtpMaterial::AeadAes256Gcm { master_salt, .. } = config.srtp else {
            panic!("legacy handoff must choose AES-256-GCM");
        };
        assert_eq!(
            master_salt,
            decode_fixed_hex::<12>("00000000000000009ECA935E", NvstConfigError::InvalidSrtpSalt)
                .expect("salt"),
        );
    }

    #[test]
    fn handoff_carries_the_negotiated_hid_device_mask() {
        let mut handoff = legacy_handoff();
        assert_eq!(config().hid_device_mask(), 0);
        handoff["hidDeviceMask"] = json!(0x5);
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).expect("valid config");
        assert_eq!(config.hid_device_mask(), 0x5);
        handoff["hidDeviceMask"] = json!(u32::MAX);
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).expect("valid config");
        assert_eq!(config.hid_device_mask(), u32::MAX);
        handoff["hidDeviceMask"] = json!(-1);
        assert!(NvstVideoConfig::from_legacy_handoff(&handoff, None).is_err());
        handoff["hidDeviceMask"] = json!(u64::from(u32::MAX) + 1);
        assert!(NvstVideoConfig::from_legacy_handoff(&handoff, None).is_err());
        handoff["hidDeviceMask"] = json!("5");
        assert!(NvstVideoConfig::from_legacy_handoff(&handoff, None).is_err());
    }

    #[test]
    fn handoff_uses_distinct_routable_bundle_peer_when_supplied() {
        let mut handoff = legacy_handoff();
        handoff["videoPeerIp"] = json!("169.254.0.21");
        handoff["bundlePeerIp"] = json!("198.51.100.20");
        handoff["bundlePeerPort"] = json!(5006);
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).expect("valid peers");
        assert_eq!(config.video_peer(), "169.254.0.21:5004".parse().unwrap());
        assert_eq!(config.bundle_peer(), "198.51.100.20:5006".parse().unwrap());
    }

    #[test]
    fn handoff_accepts_only_explicit_standard_opus_track_metadata() {
        let mut handoff = legacy_handoff();
        handoff["audioTrack"] = json!({
            "payloadType": 97,
            "codec": "opus",
            "clockRateHz": 48_000,
            "channels": 2,
            "mid": "audio-main",
            "ssrc": 424242,
        });
        let config =
            NvstVideoConfig::from_legacy_handoff(&handoff, None).expect("standard Opus track");
        let audio = config.audio_track().expect("audio track");
        assert_eq!(audio.payload_type, 97);
        assert_eq!(audio.clock_rate_hz, 48_000);
        assert_eq!(audio.channels, 2);
        assert_eq!(audio.mid, "audio-main");
        assert!(matches_audio_track(audio, 97, 424242));
        assert!(!matches_audio_track(audio, 96, 424242));
        assert!(!matches_audio_track(audio, 97, 7));

        handoff["audioTrack"]["codec"] = json!("proprietary");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::InvalidAudioTrack)
        ));
    }

    #[test]
    fn red_pt63_routes_to_negotiated_opus_pt111_and_extracts_the_primary_block() {
        let track = NvstAudioTrack {
            payload_type: GFN_OPUS_PAYLOAD_TYPE,
            clock_rate_hz: 48_000,
            channels: 2,
            mid: "audio".to_owned(),
            ssrc: Some(42),
        };
        assert!(matches_audio_track(&track, GFN_OPUS_PAYLOAD_TYPE, 42));
        assert!(matches_audio_track(&track, GFN_RED_PAYLOAD_TYPE, 42));
        assert!(!matches_audio_track(&track, GFN_RED_PAYLOAD_TYPE, 7));

        let red_payload = [
            0x80 | GFN_OPUS_PAYLOAD_TYPE,
            0x0f,
            0x00,
            0x03,
            GFN_OPUS_PAYLOAD_TYPE,
            0x11,
            0x22,
            0x33,
            0xf8,
            0xff,
        ];
        assert_eq!(
            extract_red_opus_primary(&red_payload),
            Some(&[0xf8, 0xff][..])
        );
        let red = parse_red_opus(&red_payload).expect("RED payload");
        assert_eq!(
            red.redundant,
            [RedOpusBlock {
                timestamp_offset: 960,
                payload: &[0x11, 0x22, 0x33],
            }]
        );
        assert_eq!(red.primary, &[0xf8, 0xff]);
    }

    #[test]
    fn red_primary_extraction_rejects_malformed_or_unbounded_payloads() {
        assert_eq!(extract_red_opus_primary(&[]), None);
        assert_eq!(extract_red_opus_primary(&[110, 0xf8]), None);
        assert_eq!(extract_red_opus_primary(&[GFN_OPUS_PAYLOAD_TYPE]), None);

        let mut too_many_blocks = Vec::new();
        for _ in 0..=MAX_REDUNDANT_AUDIO_BLOCKS {
            too_many_blocks.extend_from_slice(&[0x80 | GFN_OPUS_PAYLOAD_TYPE, 0, 0, 0]);
        }
        too_many_blocks.extend_from_slice(&[GFN_OPUS_PAYLOAD_TYPE, 0xf8]);
        assert_eq!(extract_red_opus_primary(&too_many_blocks), None);

        let mut oversized_primary = vec![GFN_OPUS_PAYLOAD_TYPE];
        oversized_primary.resize(MAX_OPUS_PACKET_BYTES + 2, 0xf8);
        assert_eq!(extract_red_opus_primary(&oversized_primary), None);
    }

    #[test]
    fn ping_version_six_requires_all_ice_credentials() {
        let mut handoff = legacy_handoff();
        handoff["pingVersion"] = json!(6);
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::MissingField("localIceUsernameFragment"))
        ));

        handoff["localIceUsernameFragment"] = json!("loc1");
        handoff["localIcePassword"] = json!("local-password-value-01");
        handoff["remoteIceUsernameFragment"] = json!("remote01");
        handoff["remoteIcePassword"] = json!("remote-password-with-36-byte-value-001");
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None)
            .expect("complete version-six credentials");
        assert_eq!(config.ping_version, Some(6));
        assert!(config.stun_credentials.is_some());
        assert!(!format!("{config:?}").contains("local-password-value-01"));
    }

    #[test]
    fn bundle_natt_identity_is_optional_bounded_and_role_specific() {
        let mut handoff = legacy_handoff();
        handoff["pingVersion"] = json!(6);
        handoff["localIceUsernameFragment"] = json!("loc1");
        handoff["localIcePassword"] = json!("local-password-value-01");
        handoff["remoteIceUsernameFragment"] = json!("remote01");
        handoff["remoteIcePassword"] = json!("remote-password-with-36-byte-value-001");
        let previous = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
        assert_eq!(previous.bundle_natt_remote_username, None);
        assert_eq!(previous.ping_payload, b"PING");

        handoff["bundleNattRemoteUsername"] = json!("server47999");
        let negotiated = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
        assert_eq!(
            negotiated.bundle_natt_remote_username.as_deref(),
            Some("server47999")
        );
        assert_eq!(negotiated.ping_payload, previous.ping_payload);
        assert!(!format!("{negotiated:?}").contains("server47999"));
        for invalid in [
            json!(""),
            json!("server:47999"),
            json!("server\n47999"),
            json!("a".repeat(MAX_ICE_CREDENTIAL_BYTES + 1)),
        ] {
            handoff["bundleNattRemoteUsername"] = invalid;
            assert!(matches!(
                NvstVideoConfig::from_legacy_handoff(&handoff, None),
                Err(NvstConfigError::OutOfRange {
                    field: "bundleNattRemoteUsername"
                })
            ));
        }
        handoff["bundleNattRemoteUsername"] = json!(123);
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::InvalidFieldType {
                field: "bundleNattRemoteUsername",
                ..
            })
        ));
        handoff["bundleNattRemoteUsername"] = json!("server47999");
        handoff["pingVersion"] = json!(5);
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::OutOfRange {
                field: "bundleNattRemoteUsername"
            })
        ));
    }

    #[test]
    fn negotiated_bundle_natt_identity_reaches_udp_without_replacing_video_identity() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let bundle = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut remote = create_nvst_bundle_rtc(&server).unwrap();
        let mut config = config();
        config.client_udp_port = bundle.local_addr().unwrap().port();
        config.video_peer = server.local_addr().unwrap();
        config.remote_dtls_fingerprint =
            Some(nvst_local_bundle_identity(&mut remote).dtls_fingerprint);
        config.stun_credentials = Some(stun_credentials());
        config.ping_payload = b"video47998".to_vec();
        config.bundle_natt_remote_username = Some("server47999".to_owned());
        let (media_consumer, _media_receiver) = mpsc::sync_channel(1);
        let (event_sender, _event_receiver) = mpsc::channel();
        let session = spawn_nvst_udp_receiver_with_socket(
            config,
            media_consumer,
            event_sender,
            Some(bundle),
            None,
            Arc::new(HidRuntime::new()),
            None,
        )
        .unwrap();
        let mut datagram = [0_u8; 2048];
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            assert!(Instant::now() < deadline, "negotiated bundle NATT probe");
            let (length, _) = server.recv_from(&mut datagram).unwrap();
            let (_, username) =
                find_stun_attribute(&datagram[..length], STUN_ATTR_USERNAME).unwrap();
            if username == b"remote01:loc1" {
                continue;
            }
            assert_eq!(username, b"server47999:loc1");
            assert!(valid_stun_fingerprint(&datagram[..length]));
            assert!(valid_stun_message_integrity(
                &datagram[..length],
                stun_credentials().remote_password.as_bytes()
            ));
            break;
        }
        session.stop();
    }

    #[test]
    fn microphone_requires_explicit_bundle_negotiation_and_dtls() {
        let mut handoff = legacy_handoff();
        assert!(
            !NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .microphone_available()
        );
        handoff["microphoneOnBundle"] = json!(true);
        assert!(
            !NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .microphone_available()
        );
        handoff["pingVersion"] = json!(6);
        handoff["localIceUsernameFragment"] = json!("loc1");
        handoff["localIcePassword"] = json!("local-password-value-01");
        handoff["remoteIceUsernameFragment"] = json!("remote01");
        handoff["remoteIcePassword"] = json!("remote-password-with-36-byte-value-001");
        handoff["remoteDtlsFingerprint"] = json!("AA:BB");
        assert!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .microphone_available()
        );
        handoff["microphoneOnBundle"] = json!(false);
        assert!(
            !NvstVideoConfig::from_legacy_handoff(&handoff, None)
                .unwrap()
                .microphone_available()
        );
    }

    #[test]
    fn microphone_direct_rtp_preserves_downlink_and_sequence_rollover() {
        fn exchange(
            from: &mut Rtc,
            to: &mut Rtc,
            now: Instant,
            received: &mut Vec<str0m::rtp::RtpPacket>,
        ) {
            loop {
                match from.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(packet) => {
                        to.handle_input(Input::Receive(
                            now,
                            Receive {
                                proto: packet.proto,
                                source: packet.source,
                                destination: packet.destination,
                                contents: packet.contents.as_ref().try_into().unwrap(),
                            },
                        ))
                        .unwrap();
                    }
                    Output::Event(Event::RtpPacket(packet)) => received.push(packet),
                    _ => {}
                }
            }
        }

        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut local = create_nvst_bundle_rtc(&socket).unwrap();
        let mut remote = create_nvst_bundle_rtc(&socket).unwrap();
        let local_candidate = Candidate::host("192.0.2.1:1000".parse().unwrap(), "udp").unwrap();
        let remote_candidate = Candidate::host("192.0.2.2:2000".parse().unwrap(), "udp").unwrap();
        local.add_local_candidate(local_candidate.clone());
        local.add_remote_candidate(remote_candidate.clone());
        remote.add_local_candidate(remote_candidate);
        remote.add_remote_candidate(local_candidate);
        let local_identity = local.direct_api().local_dtls_fingerprint().clone();
        let remote_identity = remote.direct_api().local_dtls_fingerprint().clone();
        let local_ice = local.direct_api().local_ice_credentials();
        let remote_ice = remote.direct_api().local_ice_credentials();
        local.direct_api().set_remote_fingerprint(remote_identity);
        remote.direct_api().set_remote_fingerprint(local_identity);
        local.direct_api().set_remote_ice_credentials(remote_ice);
        remote.direct_api().set_remote_ice_credentials(local_ice);
        local.direct_api().set_ice_controlling(true);
        remote.direct_api().set_ice_controlling(false);
        local.direct_api().start_dtls(true).unwrap();
        remote.direct_api().start_dtls(false).unwrap();
        for rtc in [&mut local, &mut remote] {
            rtc.direct_api()
                .declare_media(Mid::from("0"), MediaKind::Audio);
            rtc.direct_api()
                .declare_media(Mid::from("2"), MediaKind::Audio);
        }
        local
            .direct_api()
            .expect_stream_rx(1.into(), None, Mid::from("0"), None);
        remote
            .direct_api()
            .expect_stream_rx(1.into(), None, Mid::from("2"), None);
        let origin = Instant::now();
        let mut microphone_packets = Vec::new();
        let mut downlink_packets = Vec::new();
        for tick in 0..2000 {
            let now = origin + Duration::from_millis(tick);
            local.handle_input(Input::Timeout(now)).unwrap();
            remote.handle_input(Input::Timeout(now)).unwrap();
            if tick == 1250 {
                local
                    .direct_api()
                    .stream_tx(&Ssrc::from(1))
                    .unwrap()
                    .write_rtp(str0m::rtp::RtpWrite::new(
                        111.into(),
                        65536_u64.into(),
                        0,
                        now,
                        vec![0x00],
                    ));
                local.direct_api().remove_stream_tx(1.into());
            }
            if tick == 1000 || tick == 1500 {
                assert!(local.is_connected() && remote.is_connected());
                let sequence = if tick == 1000 { 65535_u64 } else { 65537_u64 };
                let timestamp = if tick == 1000 { u32::MAX - 959 } else { 0 };
                local.direct_api().remove_stream_tx(1.into());
                local
                    .direct_api()
                    .declare_stream_tx(1.into(), None, Mid::from("2"), None)
                    .write_rtp(str0m::rtp::RtpWrite::new(
                        111.into(),
                        sequence.into(),
                        timestamp,
                        now,
                        vec![0xf8, 0xff, 0xfe],
                    ));
                remote
                    .direct_api()
                    .declare_stream_tx(1.into(), None, Mid::from("0"), None)
                    .write_rtp(str0m::rtp::RtpWrite::new(
                        111.into(),
                        sequence.into(),
                        timestamp,
                        now,
                        vec![0xf8, 0xff, 0xfe],
                    ));
            }
            exchange(&mut local, &mut remote, now, &mut downlink_packets);
            exchange(&mut remote, &mut local, now, &mut microphone_packets);
        }
        for packets in [&microphone_packets, &downlink_packets] {
            assert_eq!(packets.len(), 2);
            assert_eq!(packets[0].header.sequence_number, 65535);
            assert_eq!(packets[1].header.sequence_number, 1);
            assert_eq!(packets[0].header.timestamp, u32::MAX - 959);
            assert_eq!(packets[1].header.timestamp, 0);
            for packet in packets {
                assert_eq!(*packet.header.ssrc, 1);
                assert_eq!(*packet.header.payload_type, 111);
                assert_eq!(packet.payload.as_ref(), &[0xf8, 0xff, 0xfe]);
            }
        }
    }

    #[test]
    fn reserved_bundle_socket_binds_unspecified_ipv4() {
        let socket = reserve_nvst_udp_socket().expect("reserve");
        let addr = socket.local_addr().expect("local");
        assert!(
            addr.ip().is_unspecified(),
            "official binds 0.0.0.0, advertised NIC IPv4 is separate"
        );
        assert_ne!(addr.port(), 0);
    }

    #[test]
    fn reserved_nvst_pair_places_bundle_immediately_after_video() {
        let _ports = PREFERRED_NVST_PORTS.lock().unwrap();
        let (bundle, video) = reserve_nvst_socket_pair().expect("reserve pair");
        let bundle_addr = bundle.local_addr().expect("bundle address");
        let video_addr = video.local_addr().expect("video address");

        assert!(bundle_addr.ip().is_unspecified());
        assert!(video_addr.ip().is_unspecified());
        assert_eq!(bundle_addr.port(), video_addr.port() + 1);
    }

    #[test]
    fn udp_receive_keeps_timeouts_and_windows_port_unreachable_alive() {
        let timeout = std::io::Error::new(std::io::ErrorKind::TimedOut, "poll");
        let interrupted = std::io::Error::new(std::io::ErrorKind::Interrupted, "signal");
        let reset = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "icmp");
        let refused = std::io::Error::new(std::io::ErrorKind::ConnectionRefused, "fatal");
        assert!(udp_receive_is_idle(&timeout));
        assert!(udp_receive_is_idle(&interrupted));
        assert!(udp_receive_is_idle(&reset));
        assert!(!udp_receive_is_idle(&refused));
        assert_eq!(reset.kind(), std::io::ErrorKind::ConnectionReset);
    }

    #[test]
    fn nvst_udp_socket_survives_a_ping_to_a_closed_peer() {
        let socket = bind_nvst_udp_socket(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0).expect("bind");
        socket
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("timeout");
        let closed = {
            let probe = UdpSocket::bind("127.0.0.1:0").expect("probe");
            let port = probe.local_addr().expect("probe address").port();
            drop(probe);
            SocketAddr::from(([127, 0, 0, 1], port))
        };
        socket.send_to(b"ping", closed).expect("send");
        let mut buffer = [0_u8; 64];
        let error = socket
            .recv_from(&mut buffer)
            .expect_err("closed peer has no datagram");
        assert!(
            matches!(
                error.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ),
            "ICMP port unreachable must not reset the NVST UDP socket: {error}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_udp_reservation_rejects_port_sharing() {
        let owner = reserve_nvst_mjolnir_udp_socket().unwrap();
        let address = owner.local_addr().unwrap();
        let contender = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).unwrap();
        contender.set_reuse_address(true).unwrap();
        assert!(
            contender.bind(&address.into()).is_err(),
            "a sharing socket must not steal the reserved port"
        );
        assert!(bind_nvst_udp_socket(address.ip(), address.port()).is_err());
    }

    #[test]
    fn icmp_port_unreachable_is_an_idle_udp_receive() {
        let reset =
            std::io::Error::new(std::io::ErrorKind::ConnectionReset, "icmp port unreachable");
        assert!(udp_icmp_port_unreachable(&reset));
        assert!(udp_receive_is_idle(&reset));
        assert!(udp_receive_is_idle(&std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timeout",
        )));
        assert!(udp_receive_is_idle(&std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "would block",
        )));
        assert!(!udp_receive_is_idle(&std::io::Error::new(
            std::io::ErrorKind::ConnectionAborted,
            "aborted",
        )));
        assert!(!udp_icmp_port_unreachable(&std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timeout",
        )));
    }

    fn spawn_video_with_keepalive_fault(
        socket: UdpSocket,
        config: NvstVideoConfig,
        media_consumer: MediaConsumer,
        event_sender: Sender<NvstReceiveEvent>,
        send_keepalive: impl FnMut(&UdpSocket, &[u8], SocketAddr) -> std::io::Result<usize>
        + Send
        + 'static,
    ) -> NvstUdpReceiverSession {
        socket
            .set_read_timeout(Some(UDP_RECEIVE_POLL_INTERVAL))
            .unwrap();
        let (commands, receiver) = command_queue();
        let input_ready = Arc::new(AtomicBool::new(false));
        let microphone = Arc::new(Mutex::new(MicrophoneQueue::new(false)));
        let outputs = NvstReceiverOutputs {
            media_consumer,
            event_sender,
            input_ready: input_ready.clone(),
            microphone: microphone.clone(),
        };
        let join = thread::spawn(move || {
            run_nvst_video_receiver(
                socket,
                config,
                receiver,
                outputs,
                Instant::now(),
                send_keepalive,
            );
        });
        NvstUdpReceiverSession {
            commands,
            join: Some(join),
            input_ready,
            microphone,
        }
    }

    fn spawn_bundle_with_keepalive_fault(
        socket: UdpSocket,
        mut config: NvstVideoConfig,
        media_consumer: MediaConsumer,
        event_sender: Sender<NvstReceiveEvent>,
        send_keepalive: impl FnMut(&UdpSocket, &[u8], SocketAddr) -> std::io::Result<usize>
        + Send
        + 'static,
    ) -> NvstUdpReceiverSession {
        let mut remote = create_nvst_bundle_rtc(&socket).unwrap();
        config.remote_dtls_fingerprint =
            Some(nvst_local_bundle_identity(&mut remote).dtls_fingerprint);
        let rtc =
            prepare_nvst_webrtc_bundle(&socket, &config, create_nvst_bundle_rtc(&socket).unwrap())
                .unwrap();
        let (commands, receiver) = command_queue();
        let input_ready = Arc::new(AtomicBool::new(false));
        let microphone = Arc::new(Mutex::new(MicrophoneQueue::new(false)));
        let outputs = NvstReceiverOutputs {
            media_consumer,
            event_sender,
            input_ready: input_ready.clone(),
            microphone: microphone.clone(),
        };
        let join = thread::spawn(move || {
            run_nvst_webrtc_bundle(
                socket,
                config,
                receiver,
                outputs,
                Instant::now(),
                NvstWorkerSetup {
                    rtc: Some(rtc),
                    hid_runtime: None,
                    upstream_ready: None,
                },
                send_keepalive,
            );
        });
        NvstUdpReceiverSession {
            commands,
            join: Some(join),
            input_ready,
            microphone,
        }
    }

    #[test]
    fn bundle_keepalive_single_resource_failure_preserves_receive_and_cadence() {
        for error in [
            std::io::Error::from_raw_os_error(10055),
            std::io::Error::from(std::io::ErrorKind::Interrupted),
            std::io::Error::from(std::io::ErrorKind::WouldBlock),
        ] {
            let server = UdpSocket::bind("127.0.0.1:0").unwrap();
            server
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            let client_address = client.local_addr().unwrap();
            let mut config = config();
            config.video_peer = server.local_addr().unwrap();
            config.stun_credentials = Some(stun_credentials());
            config.unified_socket = true;
            let packet = protect_for_test(
                &test_srtp(&config),
                build_plaintext_rtp(
                    1,
                    FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                    42,
                    &[0, 0, 1, 0x65],
                ),
                0,
            );
            server.send_to(&packet, client_address).unwrap();
            let (media_consumer, media_receiver) = mpsc::sync_channel(1);
            let (event_sender, event_receiver) = mpsc::channel();
            let attempts = Arc::new(Mutex::new(Vec::new()));
            let worker_attempts = attempts.clone();
            let mut first_error = Some(error);
            let session = spawn_bundle_with_keepalive_fault(
                client,
                config,
                media_consumer,
                event_sender,
                move |socket, packet, peer| {
                    worker_attempts.lock().unwrap().push(Instant::now());
                    if let Some(error) = first_error.take() {
                        Err(error)
                    } else {
                        socket.send_to(packet, peer)
                    }
                },
            );
            let frame = media_receiver.recv_timeout(Duration::from_secs(2));
            assert!(
                frame.is_ok(),
                "failed bundle keepalive must not discard video: {frame:?}; events={:?}",
                event_receiver.try_iter().collect::<Vec<_>>()
            );
            assert_eq!(frame.unwrap().frame_index, Some(42));
            let mut datagram = [0; 2048];
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                assert!(Instant::now() < deadline, "next scheduled NATT succeeds");
                let (length, source) = server.recv_from(&mut datagram).unwrap();
                assert_eq!(source, client_address);
                let packet = &datagram[..length];
                if find_stun_attribute(packet, STUN_ATTR_USERNAME)
                    .is_some_and(|(_, username)| username == b"PING:loc1")
                {
                    assert!(valid_stun_fingerprint(packet));
                    assert!(valid_stun_message_integrity(
                        packet,
                        stun_credentials().remote_password.as_bytes()
                    ));
                    break;
                }
            }
            assert!(!event_receiver.try_iter().any(|event| matches!(
                event,
                NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(_))
            )));
            session.stop();
            let attempts = attempts.lock().unwrap();
            assert!(attempts.len() >= 2);
            assert!(
                attempts[1].duration_since(attempts[0])
                    >= PING_INTERVAL_BEFORE_CONNECTION - CONTROL_RECEIVE_POLL_INTERVAL
            );
        }
    }

    #[test]
    fn bundle_keepalive_persistent_resource_failure_stops_despite_inbound_control() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client_address = client.local_addr().unwrap();
        let mut config = config();
        config.video_peer = server.local_addr().unwrap();
        config.stun_credentials = Some(stun_credentials());
        config.mjolnir_udp_port = Some(49005);
        config.timeout = MIN_TIMEOUT;
        let budget = config.timeout;
        let (media_consumer, _media_receiver) = mpsc::sync_channel(1);
        let (event_sender, event_receiver) = mpsc::channel();
        let attempts = Arc::new(Mutex::new(Vec::new()));
        let worker_attempts = attempts.clone();
        let inbound = server.try_clone().unwrap();
        let session = spawn_bundle_with_keepalive_fault(
            client,
            config,
            media_consumer,
            event_sender,
            move |_, _, _| {
                inbound.send_to(b"PING", client_address).unwrap();
                worker_attempts.lock().unwrap().push(Instant::now());
                Err(std::io::Error::from_raw_os_error(10055))
            },
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut pongs = 0;
        let mut datagram = [0; 2048];
        loop {
            assert!(Instant::now() < deadline, "persistent failures must stop");
            if let Ok((length, _)) = server.recv_from(&mut datagram)
                && &datagram[..length] == b"PONG"
            {
                pongs += 1;
            }
            if let Ok(event) = event_receiver.try_recv() {
                assert!(
                    matches!(
                        event,
                        NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(
                            NvstStopCause::Socket {
                                operation: "bundle-natt-send",
                                os_code: Some(10055),
                                ..
                            }
                        ))
                    ),
                    "unexpected event: {event:?}"
                );
                break;
            }
        }
        session.stop();
        assert!(pongs > 0, "control receive must continue while sends defer");
        let attempts = attempts.lock().unwrap();
        assert!(attempts.len() > 1);
        assert!(attempts.last().unwrap().duration_since(attempts[0]) >= budget);
        assert!(
            attempts
                .windows(2)
                .all(|pair| pair[1].duration_since(pair[0])
                    >= PING_INTERVAL_BEFORE_CONNECTION - CONTROL_RECEIVE_POLL_INTERVAL)
        );
    }

    #[test]
    fn bundle_keepalive_permanent_send_failures_remain_terminal() {
        for error in [
            std::io::Error::from_raw_os_error(10051),
            std::io::Error::from_raw_os_error(10065),
            std::io::Error::from_raw_os_error(10022),
            std::io::Error::from_raw_os_error(10038),
            std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            std::io::Error::from(std::io::ErrorKind::ConnectionAborted),
            std::io::Error::from(std::io::ErrorKind::TimedOut),
        ] {
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            let mut config = config();
            config.video_peer = client.local_addr().unwrap();
            config.stun_credentials = Some(stun_credentials());
            let code = error.raw_os_error();
            let kind = error.kind();
            let (media_consumer, _media_receiver) = mpsc::sync_channel(1);
            let (event_sender, event_receiver) = mpsc::channel();
            let mut error = Some(error);
            let session = spawn_bundle_with_keepalive_fault(
                client,
                config,
                media_consumer,
                event_sender,
                move |_, _, _| Err(error.take().expect("permanent failure must not retry")),
            );
            let event = event_receiver.recv_timeout(Duration::from_secs(2)).unwrap();
            session.stop();
            assert!(
                matches!(event, NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(NvstStopCause::Socket { operation: "bundle-natt-send", kind: actual_kind, os_code, })) if actual_kind == kind && os_code == code),
                "unexpected event: {event:?}"
            );
        }
    }

    #[test]
    fn video_keepalive_single_resource_failure_preserves_receive_and_cadence() {
        for (error, authenticated_ping) in [
            (std::io::Error::from_raw_os_error(10055), true),
            (std::io::Error::from(std::io::ErrorKind::Interrupted), true),
            (std::io::Error::from(std::io::ErrorKind::WouldBlock), true),
            (std::io::Error::from_raw_os_error(10055), false),
            (std::io::Error::from(std::io::ErrorKind::Interrupted), false),
            (std::io::Error::from(std::io::ErrorKind::WouldBlock), false),
        ] {
            let server = UdpSocket::bind("127.0.0.1:0").unwrap();
            server
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            let client_address = client.local_addr().unwrap();
            let mut config = config();
            config.video_peer = server.local_addr().unwrap();
            config.stun_credentials = authenticated_ping.then(stun_credentials);
            let ping_payload = config.ping_payload.clone();
            let packet = protect_for_test(
                &test_srtp(&config),
                build_plaintext_rtp(
                    1,
                    FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                    42,
                    &[0, 0, 1, 0x65],
                ),
                0,
            );
            server.send_to(&packet, client_address).unwrap();
            let (media_consumer, media_receiver) = mpsc::sync_channel(1);
            let (event_sender, event_receiver) = mpsc::channel();
            let attempts = Arc::new(Mutex::new(Vec::new()));
            let worker_attempts = attempts.clone();
            let mut first_error = Some(error);
            let session = spawn_video_with_keepalive_fault(
                client,
                config,
                media_consumer,
                event_sender,
                move |socket, packet, peer| {
                    worker_attempts.lock().unwrap().push(Instant::now());
                    if let Some(error) = first_error.take() {
                        Err(error)
                    } else {
                        socket.send_to(packet, peer)
                    }
                },
            );
            let frame = media_receiver.recv_timeout(Duration::from_secs(2));
            assert!(
                frame.is_ok(),
                "a failed keepalive must not discard queued video: {frame:?}; events={:?}",
                event_receiver.try_iter().collect::<Vec<_>>()
            );
            assert_eq!(frame.unwrap().frame_index, Some(42));
            let mut datagram = [0; 512];
            let deadline = Instant::now() + Duration::from_secs(2);
            let (length, source) = loop {
                assert!(
                    Instant::now() < deadline,
                    "next scheduled keepalive succeeds"
                );
                let received = server
                    .recv_from(&mut datagram)
                    .expect("next scheduled keepalive succeeds");
                if (authenticated_ping && looks_like_stun(&datagram[..received.0]))
                    || (!authenticated_ping && datagram[..received.0] == ping_payload)
                {
                    break received;
                }
            };
            assert_eq!(source, client_address);
            if authenticated_ping {
                assert!(valid_stun_fingerprint(&datagram[..length]));
            } else {
                assert_eq!(datagram[..length], ping_payload);
            }
            session.stop();
            let attempts = attempts.lock().unwrap();
            assert!(attempts.len() >= 2);
            assert!(
                attempts[1].duration_since(attempts[0])
                    >= PING_INTERVAL_BEFORE_CONNECTION - UDP_RECEIVE_POLL_INTERVAL
            );
        }
    }

    #[test]
    fn video_keepalive_persistent_resource_failure_stops_despite_inbound_video() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client_address = client.local_addr().unwrap();
        let mut config = config();
        config.video_peer = server.local_addr().unwrap();
        config.stun_credentials = Some(stun_credentials());
        config.timeout = MIN_TIMEOUT;
        let budget = config.timeout;
        let srtp = test_srtp(&config);
        let binding = build_authenticated_stun_packet(
            STUN_BINDING_REQUEST,
            &[0x11; 12],
            stun_credentials().local_password.as_bytes(),
            &[(STUN_ATTR_USERNAME, b"loc1:remote01".to_vec())],
        );
        server.send_to(&binding, client_address).unwrap();
        let (media_consumer, media_receiver) = mpsc::sync_channel(64);
        let (event_sender, event_receiver) = mpsc::channel();
        let attempts = Arc::new(Mutex::new(Vec::new()));
        let worker_attempts = attempts.clone();
        let mut sequence = 1;
        let session = spawn_video_with_keepalive_fault(
            client,
            config,
            media_consumer,
            event_sender,
            move |_, _, _| {
                let packet = protect_for_test(
                    &srtp,
                    build_plaintext_rtp(
                        sequence,
                        FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                        u32::from(sequence),
                        &[0, 0, 1, 0x65],
                    ),
                    0,
                );
                server.send_to(&packet, client_address).unwrap();
                sequence += 1;
                worker_attempts.lock().unwrap().push(Instant::now());
                Err(std::io::Error::from_raw_os_error(10055))
            },
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        thread::sleep(budget + PING_INTERVAL_AFTER_CONNECTION);
        let mut frames = 0;
        loop {
            assert!(
                Instant::now() < deadline,
                "persistent failures must terminate"
            );
            if let Ok(event) = event_receiver.recv_timeout(PING_INTERVAL_BEFORE_CONNECTION) {
                assert!(
                    matches!(
                        event,
                        NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(
                            NvstStopCause::Socket {
                                operation: "video-natt-send",
                                os_code: Some(10055),
                                ..
                            }
                        ))
                    ),
                    "unexpected event: {event:?}"
                );
                break;
            }
            for frame in media_receiver.try_iter() {
                frames += 1;
                assert_eq!(frame.frame_index, Some(frames));
            }
        }
        session.stop();
        for frame in media_receiver.try_iter() {
            frames += 1;
            assert_eq!(frame.frame_index, Some(frames));
        }
        let attempts = attempts.lock().unwrap();
        assert!(
            frames > 0,
            "receive must continue during deferred keepalives"
        );
        assert!(attempts.len() > 1);
        assert!(attempts.last().unwrap().duration_since(attempts[0]) >= budget);
        assert!(
            attempts
                .windows(2)
                .all(|pair| pair[1].duration_since(pair[0])
                    >= PING_INTERVAL_AFTER_CONNECTION - UDP_RECEIVE_POLL_INTERVAL)
        );
    }

    #[test]
    fn video_keepalive_permanent_send_failures_remain_terminal() {
        for error in [
            std::io::Error::from_raw_os_error(10051),
            std::io::Error::from_raw_os_error(10065),
            std::io::Error::from_raw_os_error(10022),
            std::io::Error::from_raw_os_error(10038),
            std::io::Error::from_raw_os_error(1),
            std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            std::io::Error::from(std::io::ErrorKind::ConnectionAborted),
            std::io::Error::from(std::io::ErrorKind::TimedOut),
        ] {
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            let mut config = config();
            config.stun_credentials = Some(stun_credentials());
            let code = error.raw_os_error();
            let kind = error.kind();
            let (media_consumer, _media_receiver) = mpsc::sync_channel(1);
            let (event_sender, event_receiver) = mpsc::channel();
            let mut error = Some(error);
            let session = spawn_video_with_keepalive_fault(
                client,
                config,
                media_consumer,
                event_sender,
                move |_, _, _| Err(error.take().expect("permanent failure must not retry")),
            );
            let event = event_receiver.recv_timeout(Duration::from_secs(2)).unwrap();
            session.stop();
            assert!(
                matches!(event, NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(NvstStopCause::Socket { operation: "video-natt-send", kind: actual_kind, os_code, })) if actual_kind == kind && os_code == code)
            );
        }
    }

    #[test]
    fn video_keepalive_records_only_successful_sends_and_resets_failure_budget() {
        let origin = Instant::now();
        let budget = MIN_TIMEOUT;
        let mut state = UdpKeepaliveState::default();
        for (index, error) in [
            std::io::Error::from_raw_os_error(10055),
            std::io::Error::from(std::io::ErrorKind::Interrupted),
            std::io::Error::from(std::io::ErrorKind::WouldBlock),
            std::io::Error::from(std::io::ErrorKind::ConnectionReset),
        ]
        .into_iter()
        .enumerate()
        {
            state
                .record_send(
                    Err(error),
                    Some([index as u8; 12]),
                    origin,
                    budget,
                    "video-natt-send",
                    0,
                )
                .unwrap();
            assert_eq!(state.pings_sent, 0);
            assert!(state.ping_tracker.pending.is_empty());
        }
        assert_eq!(state.first_failure, Some(origin));
        assert_eq!(state.failed_attempts, 4);
        assert_eq!(state.deferred_total, 3);
        let sent_at = origin + budget - Duration::from_millis(1);
        state
            .record_send(
                Ok(128),
                Some([9; 12]),
                sent_at,
                budget,
                "video-natt-send",
                0,
            )
            .unwrap();
        assert_eq!(state.first_failure, None);
        assert_eq!(state.failed_attempts, 0);
        assert_eq!(state.pings_sent, 1);
        assert_eq!(
            state
                .ping_tracker
                .pending
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            vec![([9; 12], sent_at)]
        );
        let new_failure = origin + budget;
        state
            .record_send(
                Err(std::io::Error::from_raw_os_error(10055)),
                Some([10; 12]),
                new_failure,
                budget,
                "video-natt-send",
                0,
            )
            .unwrap();
        assert_eq!(state.first_failure, Some(new_failure));
        assert!(
            state
                .record_send(
                    Err(std::io::Error::from_raw_os_error(10055)),
                    Some([11; 12]),
                    new_failure + budget,
                    budget,
                    "video-natt-send",
                    0
                )
                .is_err()
        );
        assert_eq!(state.pings_sent, 1);
        assert_eq!(state.ping_tracker.pending.len(), 1);
    }

    #[test]
    fn video_keepalive_icmp_errors_do_not_create_tracking_or_extend_resource_deadline() {
        let origin = Instant::now();
        let mut state = UdpKeepaliveState::default();
        state
            .record_send(
                Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset)),
                Some([1; 12]),
                origin,
                MIN_TIMEOUT,
                "video-natt-send",
                0,
            )
            .unwrap();
        assert_eq!(state.first_failure, None);
        assert_eq!(state.failed_attempts, 0);
        assert_eq!(state.pings_sent, 0);
        assert!(state.ping_tracker.pending.is_empty());
        state
            .record_send(
                Err(std::io::Error::from_raw_os_error(10055)),
                Some([2; 12]),
                origin,
                MIN_TIMEOUT,
                "video-natt-send",
                0,
            )
            .unwrap();
        assert!(
            state
                .record_send(
                    Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset)),
                    Some([3; 12]),
                    origin + MIN_TIMEOUT,
                    MIN_TIMEOUT,
                    "video-natt-send",
                    0
                )
                .is_err()
        );
        assert!(state.ping_tracker.pending.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_ping_to_a_closed_udp_port_does_not_reset_the_socket() {
        let socket = bind_nvst_udp_socket(IpAddr::V4(Ipv4Addr::LOCALHOST), 0).expect("bind");
        socket
            .set_read_timeout(Some(Duration::from_millis(200)))
            .expect("timeout");
        let closed_port = {
            let ephemeral = UdpSocket::bind("127.0.0.1:0").expect("ephemeral");
            let port = ephemeral.local_addr().expect("ephemeral addr").port();
            drop(ephemeral);
            port
        };
        socket
            .send_to(b"PING", SocketAddr::from(([127, 0, 0, 1], closed_port)))
            .expect("ping closed port");
        let mut buffer = [0_u8; 64];
        let error = socket
            .recv_from(&mut buffer)
            .expect_err("closed peer produces no datagram");
        assert!(
            matches!(
                error.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ),
            "ICMP port unreachable must not surface as {error}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn occupied_video_port_selects_distinct_retained_pair() {
        let _ports = PREFERRED_NVST_PORTS.lock().unwrap();
        let (occupied_bundle, occupied_video) = reserve_nvst_socket_pair().unwrap();
        let video_port = occupied_video.local_addr().unwrap().port();
        let bundle_port = occupied_bundle.local_addr().unwrap().port();
        let (bundle, video) = reserve_nvst_socket_pair_preferred(video_port, bundle_port).unwrap();
        assert_ne!(video.local_addr().unwrap().port(), video_port);
        assert_ne!(bundle.local_addr().unwrap().port(), bundle_port);
        assert_eq!(
            bundle.local_addr().unwrap().port(),
            video.local_addr().unwrap().port() + 1
        );
        assert!(UdpSocket::bind(video.local_addr().unwrap()).is_err());
        assert!(UdpSocket::bind(bundle.local_addr().unwrap()).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn occupied_bundle_releases_partial_video_reservation() {
        let _ports = PREFERRED_NVST_PORTS.lock().unwrap();
        let (occupied_bundle, available_video) = reserve_nvst_socket_pair().unwrap();
        let address = available_video.local_addr().unwrap();
        let bundle_port = occupied_bundle.local_addr().unwrap().port();
        drop(available_video);
        let (bundle, video) =
            reserve_nvst_socket_pair_preferred(address.port(), bundle_port).unwrap();
        assert_ne!(bundle.local_addr().unwrap().port(), bundle_port);
        assert_ne!(video.local_addr().unwrap().port(), address.port());
        let reclaimed = bind_nvst_udp_socket(address.ip(), address.port())
            .expect("failed pair must release video reservation");
        assert_eq!(reclaimed.local_addr().unwrap(), address);
    }

    #[test]
    fn nvst_unicast_socket_cannot_share_an_existing_port() {
        let owner = reserve_nvst_mjolnir_udp_socket().unwrap();
        let address = owner.local_addr().unwrap();
        assert!(bind_nvst_udp_socket(address.ip(), address.port()).is_err());
        let competitor = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).unwrap();
        competitor.set_reuse_address(true).unwrap();
        assert!(competitor.bind(&address.into()).is_err());
    }

    #[test]
    fn nvst_pair_falls_back_when_either_preferred_port_is_occupied() {
        let _ports = PREFERRED_NVST_PORTS.lock().unwrap();
        let (bundle, video) = reserve_nvst_socket_pair().unwrap();
        let preferred = video.local_addr().unwrap().port();
        let (other_bundle, other_video) = reserve_nvst_socket_pair_from(preferred).unwrap();
        assert_ne!(other_video.local_addr().unwrap().port(), preferred);
        assert_eq!(
            other_bundle.local_addr().unwrap().port(),
            other_video.local_addr().unwrap().port() + 1
        );
        drop(video);
        let (third_bundle, third_video) = reserve_nvst_socket_pair_from(preferred).unwrap();
        assert_ne!(third_video.local_addr().unwrap().port(), preferred);
        assert_eq!(
            third_bundle.local_addr().unwrap().port(),
            third_video.local_addr().unwrap().port() + 1
        );
        // The failed pair attempt must release its first socket.
        assert!(bind_nvst_udp_socket(IpAddr::V4(Ipv4Addr::UNSPECIFIED), preferred).is_ok());
        drop(bundle);
    }

    #[test]
    fn advertised_media_address_uses_the_requested_peer_route() {
        let _ports = PREFERRED_NVST_PORTS.lock().unwrap();
        // No packets or Internet access: UDP connect only asks the OS for a route.
        let bundle = ReservedNvstBundle::reserve().unwrap();
        assert_eq!(
            bundle
                .advertised_local_address_for("127.0.0.1:5004".parse().unwrap())
                .unwrap(),
            "127.0.0.1"
        );
    }

    #[test]
    fn video_packet_sizing_reserves_wire_overhead_on_tunnel_routes() {
        for (address, mtu, expected) in [
            ("192.0.2.1", Some(1500), 1280),
            ("192.0.2.1", Some(1280), 1216),
            ("192.0.2.1", Some(1200), 1136),
            ("192.0.2.1", None, 1280),
            ("2001:db8::1", Some(1280), 1200),
            ("2001:db8::1", None, 1280),
            ("127.0.0.1", Some(65536), 1280),
        ] {
            let peer = address.parse().unwrap();
            let packet_size = video_packet_size_for_vpn_mtu(peer, mtu).unwrap();
            assert_eq!(packet_size, expected);
            let ip_header_bytes = if peer.is_ipv4() { 20 } else { 40 };
            if let Some(mtu) = mtu {
                assert!(packet_size + 16 + 16 + 8 + ip_header_bytes <= mtu);
            }
        }
        for mtu in [0, 59, 60, 300] {
            assert!(
                video_packet_size_for_vpn_mtu("192.0.2.1".parse().unwrap(), Some(mtu)).is_err()
            );
        }
    }

    #[test]
    fn measured_datagram_sizes_map_to_wire_budget_packet_sizes() {
        for (address, datagram_size, expected) in [
            ("192.0.2.1", 1_340_usize, Some(1_280)),
            ("192.0.2.1", 1_300, Some(1_264)),
            ("192.0.2.1", 1_216, Some(1_184)),
            ("2001:db8::1", 1_340, Some(1_280)),
            ("2001:db8::1", 1_300, Some(1_264)),
            ("192.0.2.1", 300, Some(256)),
            ("192.0.2.1", 65_535, Some(1_280)),
            ("192.0.2.1", 0, None),
            ("2001:db8::1", 0, None),
        ] {
            let peer: IpAddr = address.parse().unwrap();
            assert_eq!(
                measured_video_packet_size(datagram_size, peer),
                expected,
                "{address} {datagram_size}"
            );
        }
    }

    #[test]
    fn measured_datagrams_never_exceed_the_route_derived_packet_size() {
        for peer in ["192.0.2.1", "2001:db8::1"] {
            let peer: IpAddr = peer.parse().unwrap();
            let route_derived = video_packet_size_for_vpn_mtu(peer, Some(1_500)).unwrap();
            for datagram_size in [320_usize, 700, 1_000, 1_216, 1_300, 1_340, 1_400] {
                let measured = measured_video_packet_size(datagram_size, peer);
                assert_eq!(
                    measured,
                    Some(((datagram_size - 32) / 16 * 16).min(1_280)),
                    "{peer} {datagram_size}"
                );
                assert!(measured.unwrap() <= route_derived);
            }
        }
    }

    #[test]
    fn tunnel_packet_size_is_preserved_by_the_handoff_and_fec_receiver() {
        let mut handoff = legacy_handoff();
        let packet_size = video_packet_size_for_vpn_mtu(peer().ip(), Some(1280)).unwrap();
        handoff["packetSize"] = serde_json::json!(packet_size);
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
        assert_eq!(config.video_packet_size, packet_size);
        let receiver = NvstVideoReceiver::new(config.clone());
        assert_eq!(receiver.fec_reorder.shard_len, packet_size + 16);
        let plaintext = build_plaintext_rtp(1, FLAG_SOF | FLAG_EOF, 1, &vec![0; packet_size - 16]);
        assert_eq!(plaintext.len(), receiver.fec_reorder.shard_len);
        let encrypted = protect_for_test(&test_srtp(&config), plaintext, 0);
        assert!(encrypted.len() + 20 + 8 <= 1280);
    }

    #[test]
    fn link_local_interfaces_use_distinct_logical_ice_addresses() {
        let local: SocketAddr = "169.254.0.21:49000".parse().unwrap();
        let remote: SocketAddr = "169.254.0.22:5006".parse().unwrap();
        assert_eq!(
            logical_ice_addr(local, 1),
            "127.0.0.1:49000".parse().unwrap()
        );
        assert_eq!(
            logical_ice_addr(remote, 2),
            "127.0.0.2:5006".parse().unwrap()
        );
        assert!(Candidate::host(logical_ice_addr(local, 1), "udp").is_ok());
        assert!(Candidate::host(logical_ice_addr(remote, 2), "udp").is_ok());
    }

    #[test]
    fn natt_hole_punch_uses_setup_ping_payload_not_v2_ufrag() {
        let credentials = stun_credentials();
        let packet = build_natt_hole_punch_request(
            &credentials.local_username_fragment,
            b"srv1",
            &credentials.remote_password,
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        );
        let (_, username) = find_stun_attribute(&packet, STUN_ATTR_USERNAME).expect("USERNAME");
        assert_eq!(username, b"srv1:loc1");
        assert_ne!(
            username,
            format!(
                "{}:{}",
                credentials.remote_username_fragment, credentials.local_username_fragment
            )
            .as_bytes()
        );
        assert!(valid_stun_fingerprint(&packet));
        assert!(valid_stun_message_integrity(
            &packet,
            credentials.remote_password.as_bytes()
        ));
    }

    #[test]
    fn version_six_binding_request_matches_known_answer() {
        let packet = build_stun_binding_request(
            &stun_credentials(),
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        );
        assert_eq!(
            packet,
            hex_bytes(
                "000100342112A442000102030405060708090A0B0006000D72656D6F746530313A6C6F633100000000080014B276DC1C7949494C7EF7EB226BE8BB5E0EE5AABD802800045A8349EF"
            ),
        );
        assert!(valid_stun_fingerprint(&packet));
        assert!(valid_stun_message_integrity(
            &packet,
            b"remote-password-with-36-byte-value-001"
        ));
    }

    #[test]
    fn version_six_validates_requests_and_builds_authenticated_responses() {
        let credentials = stun_credentials();
        let transaction_id = [0x11; 12];
        let request = build_authenticated_stun_packet(
            STUN_BINDING_REQUEST,
            &transaction_id,
            credentials.local_password.as_bytes(),
            &[(STUN_ATTR_USERNAME, b"loc1:remote01".to_vec())],
        );
        let source: SocketAddr = "192.0.2.20:5004".parse().expect("source");
        let StunDatagram::Handled(Some(response)) =
            handle_stun_datagram(&request, source, &credentials)
        else {
            panic!("authenticated binding request must produce a response");
        };
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            STUN_BINDING_SUCCESS_RESPONSE
        );
        assert_eq!(&response[8..20], &transaction_id);
        assert!(valid_stun_fingerprint(&response));
        assert!(valid_stun_message_integrity(
            &response,
            credentials.local_password.as_bytes()
        ));
        let (_, mapped) = find_stun_attribute(&response, STUN_ATTR_XOR_MAPPED_ADDRESS)
            .expect("XOR-MAPPED-ADDRESS");
        assert_eq!(mapped[1], 1);
        assert_eq!(
            u16::from_be_bytes([mapped[2], mapped[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16),
            5004
        );

        let mut tampered = request;
        tampered[24] ^= 1;
        assert!(matches!(
            handle_stun_datagram(&tampered, source, &credentials),
            StunDatagram::Invalid
        ));
    }

    #[test]
    fn gfn_local_ice_credentials_match_official_lengths() {
        let creds = generate_gfn_local_ice_credentials().expect("OS randomness");
        assert_eq!(creds.ufrag.len(), 4);
        assert_eq!(creds.pass.len(), 22);
    }

    #[test]
    fn synthesized_ice_success_matches_the_request_transaction() {
        let credentials = stun_credentials();
        let transaction_id = [7_u8; 12];
        let mapped = "192.168.1.104:54454".parse().expect("mapped");
        let response =
            synthesize_ice_binding_success(&transaction_id, mapped, &credentials.remote_password);
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            STUN_BINDING_SUCCESS_RESPONSE
        );
        assert_eq!(&response[8..20], &transaction_id);
        assert!(valid_stun_fingerprint(&response));
        assert!(valid_stun_message_integrity(
            &response,
            credentials.remote_password.as_bytes()
        ));
    }

    #[test]
    fn legacy_gcm_key_derivation_matches_known_answer() {
        let config = config();
        let receiver = test_srtp(&config);
        let SrtpCipher::AeadAes256Gcm {
            encryption_key,
            session_salt,
            ..
        } = receiver.cipher
        else {
            panic!("legacy handoff must derive an AES-256-GCM session");
        };
        assert_eq!(
            encryption_key,
            decode_fixed_hex::<32>(
                "0E44A0B0E7F1BDBB298CBEE52C9F8AC1C37726768C946F59BDAAA099608CBF66",
                NvstConfigError::InvalidAesKey,
            )
            .expect("key"),
        );
        assert_eq!(
            session_salt,
            decode_fixed_hex::<12>("78B9D97B7FFB37CAD539A29D", NvstConfigError::InvalidSrtpSalt)
                .expect("salt"),
        );
    }

    #[test]
    fn parses_valid_legacy_nvst_and_rejects_invalid_handoffs() {
        let context = json!({ "nvstVideo": legacy_handoff() });
        assert!(parse_nvst_video_handoff(&context).unwrap().is_some());
        let configured = parse_nvst_video_handoff(&json!({
            "nvstVideo": legacy_handoff(),
            "settings": { "fps": 60 },
            "session": { "negotiatedStreamProfile": { "fps": 120 } }
        }))
        .expect("valid NVST context")
        .expect("NVST handoff");
        assert_eq!(configured.feedback().pacing_feedback_mode(), 1);
        let capped = parse_nvst_video_handoff(&json!({
            "nvstVideo": legacy_handoff(),
            "settings": { "fps": 360 }
        }))
        .expect("valid high-FPS NVST context")
        .expect("NVST handoff");
        assert_eq!(capped.feedback().pacing_feedback_mode(), 1);
        assert!(matches!(
            parse_nvst_video_handoff(&json!({ "nvstTransport": { "tracks": [] } })),
            Err(NvstConfigError::MissingNvstVideoHandoff)
        ));

        let mut missing_gcm_salt = legacy_handoff();
        missing_gcm_salt
            .as_object_mut()
            .expect("handoff object")
            .remove("srtpSaltHex");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&missing_gcm_salt, None),
            Err(NvstConfigError::MissingField("srtpSaltHex"))
        ));

        let mut invalid = legacy_handoff();
        invalid["codec"] = json!("VP9");
        let context = json!({ "nvstVideo": invalid });
        assert!(matches!(
            parse_nvst_video_handoff(&context),
            Err(NvstConfigError::UnsupportedCodec(_))
        ));

        let mut missing_cm_salt = legacy_handoff();
        missing_cm_salt
            .as_object_mut()
            .expect("handoff object")
            .remove("srtpSaltHex");
        missing_cm_salt["srtpProfile"] = json!("AES_CM_128_HMAC_SHA1_80");
        missing_cm_salt["srtpAesKeyHex"] = json!("000102030405060708090A0B0C0D0E0F");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&missing_cm_salt, None),
            Err(NvstConfigError::MissingField("srtpSaltHex"))
        ));
        missing_cm_salt["srtpSaltHex"] = json!(TEST_SALT);
        let explicit_cm = NvstVideoConfig::from_legacy_handoff(&missing_cm_salt, None)
            .expect("explicit AES-CM profile");
        assert_eq!(
            explicit_cm.srtp_profile(),
            NvstSrtpProfile::AesCm128HmacSha1_80
        );

        let mut gcm_128 = legacy_handoff();
        gcm_128["srtpProfile"] = json!("AEAD_AES_128_GCM");
        gcm_128["srtpAesKeyHex"] = json!("000102030405060708090A0B0C0D0E0F");
        gcm_128["srtpSaltHex"] = json!("00000000000000009ECA935E");
        assert_eq!(
            NvstVideoConfig::from_legacy_handoff(&gcm_128, None)
                .expect("explicit AES-128-GCM profile")
                .srtp_profile(),
            NvstSrtpProfile::AeadAes128Gcm
        );

        let mut cm_32 = gcm_128;
        cm_32["srtpProfile"] = json!("AES_CM_128_HMAC_SHA1_32");
        cm_32["srtpSaltHex"] = json!(TEST_SALT);
        assert_eq!(
            NvstVideoConfig::from_legacy_handoff(&cm_32, None)
                .expect("explicit AES-CM-32 profile")
                .srtp_profile(),
            NvstSrtpProfile::AesCm128HmacSha1_32
        );
    }

    #[test]
    fn rejects_invalid_peer_and_secret_material() {
        let mut handoff = legacy_handoff();
        handoff["videoPeerIp"] = json!("0.0.0.0");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::InvalidPeerIp(_))
        ));
        let mut handoff = legacy_handoff();
        handoff["srtpAesKeyHex"] = json!("not-a-key");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::InvalidAesKey)
        ));

        let mut aes_128 = legacy_handoff();
        aes_128["srtpProfile"] = json!("AEAD_AES_128_GCM");
        aes_128["srtpAesKeyHex"] = json!("000102030405060708090A0B0C0D0E0G");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&aes_128, None),
            Err(NvstConfigError::InvalidAesKey)
        ));
    }

    #[test]
    fn srtp_aes_cm_hmac_sha1_known_answer_unprotects_packet_when_explicitly_selected() {
        let key = decode_fixed_hex::<16>(
            "000102030405060708090A0B0C0D0E0F",
            NvstConfigError::InvalidAesKey,
        )
        .expect("key");
        let salt =
            decode_fixed_hex::<14>(TEST_SALT, NvstConfigError::InvalidSrtpSalt).expect("salt");
        let material = NvstSrtpMaterial::AesCm128HmacSha1 {
            master_key: key,
            master_salt: salt,
            authentication_tag_len: SRTP_AES_CM_HMAC_SHA1_80_TAG_LEN,
        };
        let crypto = SrtpReceiver::from_material(&material);
        // Frozen plaintext so the crypto known-answer vector stays independent of
        // the RTP packet-layout helper: 12-byte header + 16-byte inline metadata
        // + 6 bytes of media.
        let plaintext =
            hex_bytes("80E01234010203041122334434120000070000000700000000000000000000016588");
        let protected = protect_for_test(&crypto, plaintext.clone(), 0);
        assert_eq!(
            protected,
            hex_bytes(
                "80E01234010203041122334408BA995FCB62EA430BE6EDEF8D4DE06268F0D6D702702082DDFADA13AE83402B"
            ),
            "independent AES-CTR/HMAC known-answer vector",
        );
        let mut receiver = SrtpReceiver::from_material(&material);
        let unprotected = receiver.unprotect(&protected).expect("authenticated SRTP");
        assert_eq!(unprotected.plaintext, plaintext);
        assert_eq!(unprotected.index, 0x1234);

        let mut tampered = protected;
        let last = tampered.last_mut().expect("authentication tag");
        *last ^= 0x01;
        let mut receiver = SrtpReceiver::from_material(&material);
        assert!(matches!(
            receiver.unprotect(&tampered),
            Err(NvstDropReason::AuthenticationFailed)
        ));
    }

    #[test]
    fn srtp_aead_aes_256_gcm_rfc_known_answer_unprotects_and_rejects_tampering_and_replay() {
        let session_key =
            decode_fixed_hex::<32>(TEST_KEY, NvstConfigError::InvalidAesKey).expect("key");
        let session_salt =
            decode_fixed_hex::<12>("517569642070726F2071756F", NvstConfigError::InvalidSrtpSalt)
                .expect("salt");
        let mut receiver = SrtpReceiver {
            cipher: SrtpCipher::AeadAes256Gcm {
                encryption_key: session_key,
                session_salt,
                authentication_tag_len: SRTP_AEAD_AES_GCM_TAG_LEN,
            },
            replay: ReplayWindow::default(),
        };
        let protected = hex_bytes(
            "8040F17B8041F8D35501A0B232B1DE78A822FE12EF9F78FA332E33AAB18012389A58E2F3B50B2A0276FFAE0F1BA63799B87B7AA3DB36DFFFD6B0F9BB7878D7A76C13",
        );
        let expected = hex_bytes(
            "8040F17B8041F8D35501A0B247616C6C696120657374206F6D6E69732064697669736120696E207061727465732074726573",
        );
        let unprotected = receiver.unprotect(&protected).expect("RFC 7714 packet");
        assert_eq!(unprotected.plaintext, expected);
        assert!(matches!(
            receiver.unprotect(&protected),
            Err(NvstDropReason::ReplayRejected)
        ));

        let mut tampered = protected;
        tampered[20] ^= 0x01;
        let mut receiver = SrtpReceiver {
            cipher: SrtpCipher::AeadAes256Gcm {
                encryption_key: session_key,
                session_salt,
                authentication_tag_len: SRTP_AEAD_AES_GCM_TAG_LEN,
            },
            replay: ReplayWindow::default(),
        };
        assert!(matches!(
            receiver.unprotect(&tampered),
            Err(NvstDropReason::AuthenticationFailed)
        ));
    }

    #[test]
    fn srtp_aead_aes_128_gcm_rfc_known_answer_unprotects_and_rejects_tampering_and_replay() {
        let session_key = decode_fixed_hex::<16>(
            "000102030405060708090A0B0C0D0E0F",
            NvstConfigError::InvalidAesKey,
        )
        .expect("key");
        let session_salt =
            decode_fixed_hex::<12>("517569642070726F2071756F", NvstConfigError::InvalidSrtpSalt)
                .expect("salt");
        let mut receiver = SrtpReceiver {
            cipher: SrtpCipher::AeadAes128Gcm {
                encryption_key: session_key,
                session_salt,
                authentication_tag_len: SRTP_AEAD_AES_GCM_TAG_LEN,
            },
            replay: ReplayWindow::default(),
        };
        let protected = hex_bytes(
            "8040F17B8041F8D35501A0B2F24DE3A3FB34DE6CACBA861C9D7E4BCABE633BD50D294E6F42A5F47A51C7D19B36DE3ADF8833899D7F27BEB16A9152CF765EE4390CCE",
        );
        let expected = hex_bytes(
            "8040F17B8041F8D35501A0B247616C6C696120657374206F6D6E69732064697669736120696E207061727465732074726573",
        );
        let unprotected = receiver.unprotect(&protected).expect("RFC 7714 packet");
        assert_eq!(unprotected.plaintext, expected);
        assert!(matches!(
            receiver.unprotect(&protected),
            Err(NvstDropReason::ReplayRejected)
        ));

        let mut tampered = protected;
        tampered[20] ^= 0x01;
        let mut receiver = SrtpReceiver {
            cipher: SrtpCipher::AeadAes128Gcm {
                encryption_key: session_key,
                session_salt,
                authentication_tag_len: SRTP_AEAD_AES_GCM_TAG_LEN,
            },
            replay: ReplayWindow::default(),
        };
        assert!(matches!(
            receiver.unprotect(&tampered),
            Err(NvstDropReason::AuthenticationFailed)
        ));
    }

    #[test]
    fn parses_rtp_extensions_and_padding_after_srtp_unprotect() {
        let mut packet = vec![0xb0, 0x60, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1];
        packet.extend_from_slice(&[0xbe, 0xde, 0, 1, 0xaa, 0xbb, 0xcc, 0xdd]);
        packet.extend_from_slice(&[1, 2, 3, 4, 2, 2]);
        let header = RtpHeader::parse(&packet).expect("extension parsed");
        assert_eq!(header.payload_offset, 20);
        assert_eq!(
            header.payload(&packet).expect("padding removed"),
            &[1, 2, 3, 4]
        );
    }

    #[test]
    fn gs_extension_requires_exactly_four_words() {
        let exact = build_plaintext_rtp(1, FLAG_SOF, 7, &[0, 0, 1, 0x65]);
        assert!(RtpHeader::parse(&exact).is_ok());

        let mut oversized = exact.clone();
        oversized[14..16].copy_from_slice(&5_u16.to_be_bytes());
        oversized.splice(32..32, [0_u8; 4]);
        assert!(matches!(
            RtpHeader::parse(&oversized),
            Err(RtpParseError::InvalidExtensionLength)
        ));

        let mut truncated = exact;
        truncated[14..16].copy_from_slice(&5_u16.to_be_bytes());
        assert!(matches!(
            RtpHeader::parse(&truncated),
            Err(RtpParseError::InvalidExtensionLength)
        ));
    }

    #[test]
    fn parses_the_wire_stream_packet_index_as_a_24_bit_value() {
        let packet = build_plaintext_rtp(1, FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA, 7, &[]);
        // Point the packet index at a 24-bit value to verify the wire shift.
        let mut packet = packet;
        packet[16..20].copy_from_slice(&(0x12_34_56_u32 << 8).to_le_bytes());

        let header = RtpHeader::parse(&packet).expect("RTP header");
        let payload = header.payload(&packet).expect("payload");
        let (video, media) = NvVideoPacket::parse(&header, payload).expect("NV video header");
        assert_eq!(video.stream_packet_index, 0x12_34_56);
        assert_eq!(video.frame_index, 7);
        assert!(!video.is_fec);
        assert!(media.is_empty());
    }

    #[test]
    fn classifies_fec_packets_from_the_extension_group_coordinates() {
        let mut packet = build_plaintext_rtp(3, FLAG_CONTAINS_PIC_DATA, 7, &[0xaa]);
        // FecId=3, SrcPkts=3 with the FEC-group marker bits set => correction packet.
        packet[28..32].copy_from_slice(&0x00c0_3420_u32.to_le_bytes());
        let header = RtpHeader::parse(&packet).expect("RTP header");
        let payload = header.payload(&packet).expect("payload");
        let (video, _) = NvVideoPacket::parse(&header, payload).expect("NV video header");
        assert!(video.is_fec);

        // Source packet: FecId=2 < SrcPkts=3.
        let mut packet = build_plaintext_rtp(2, FLAG_CONTAINS_PIC_DATA, 7, &[0xaa]);
        packet[28..32].copy_from_slice(&0x00c0_2420_u32.to_le_bytes());
        let header = RtpHeader::parse(&packet).expect("RTP header");
        let payload = header.payload(&packet).expect("payload");
        let (video, _) = NvVideoPacket::parse(&header, payload).expect("NV video header");
        assert!(!video.is_fec);
    }

    #[test]
    fn strips_the_gamestream_frame_header_before_annex_b_video() {
        let header = NvVideoPacket {
            stream_packet_index: 1,
            frame_index: 9,
            flags: FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let mut payload = vec![0x01, 0, 0, 2, 0, 0, 0, 0];
        payload.extend_from_slice(&[
            0, 0, 1, 0x67, 0xaa, 0, 0, 0, 1, 0x68, 0xbb, 0, 0, 1, 0x65, 0xcc,
        ]);

        let mut assembler = VideoAccessUnitAssembler::new(NvstVideoCodec::H264, 4096);
        let frame = assembler
            .push(header, 90_000, &payload)
            .expect("valid frame")
            .expect("complete frame");

        assert_eq!(
            frame.bytes,
            [
                0, 0, 0, 1, 0x67, 0xaa, 0, 0, 0, 1, 0x68, 0xbb, 0, 0, 1, 0x65, 0xcc,
            ]
        );
        assert!(frame.keyframe);
    }

    #[test]
    fn assembles_h265_annex_b_and_detects_irap_keyframes() {
        let header = NvVideoPacket {
            stream_packet_index: 1,
            frame_index: 10,
            flags: FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let mut payload = vec![0x01, 0, 0, 2, 0, 0, 0, 0];
        payload.extend_from_slice(&[0, 0, 0, 1, 19 << 1, 1, 0xaa]);
        let mut assembler = VideoAccessUnitAssembler::new(NvstVideoCodec::H265, 4096);

        let frame = assembler
            .push(header, 90_000, &payload)
            .expect("valid H.265 frame")
            .expect("complete frame");

        assert_eq!(frame.codec, NvstVideoCodec::H265);
        assert_eq!(frame.bytes, [0, 0, 0, 1, 19 << 1, 1, 0xaa]);
        assert!(frame.keyframe);
    }

    #[test]
    fn assembles_av1_payload_after_the_gamestream_frame_header() {
        let header = NvVideoPacket {
            stream_packet_index: 1,
            frame_index: 11,
            flags: FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let payload = [0x01, 0, 0, 2, 11, 0, 0, 0, 0x12, 0x34, 0x56];
        let mut assembler = VideoAccessUnitAssembler::new(NvstVideoCodec::Av1, 4096);

        let frame = assembler
            .push(header, 90_000, &payload)
            .expect("valid AV1 frame")
            .expect("complete frame");

        assert_eq!(frame.codec, NvstVideoCodec::Av1);
        assert_eq!(frame.bytes, [0x12, 0x34, 0x56]);
        assert!(frame.keyframe);
    }

    #[test]
    fn strips_the_gfn_cloud_extended_av1_frame_header() {
        let header = NvVideoPacket {
            stream_packet_index: 1,
            frame_index: 12,
            flags: FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let mut payload = vec![0_u8; GFN_EXTENDED_FRAME_HEADER_BYTES];
        payload[0] = 0x81;
        payload[3] = 2;
        payload[16..20].copy_from_slice(&3_u32.to_le_bytes());
        // A temporal-unit length byte is not necessarily a valid OBU header.
        payload.extend_from_slice(&[0x81, 0x01, 0x12]);
        let mut assembler = VideoAccessUnitAssembler::new(NvstVideoCodec::Av1, 4096);

        let frame = assembler
            .push(header, 90_000, &payload)
            .expect("valid extended AV1 frame")
            .expect("complete frame");

        assert_eq!(frame.bytes, [0x81, 0x01, 0x12]);
        assert!(frame.keyframe);
    }

    #[test]
    fn trims_gfn_cloud_av1_padding_to_the_advertised_access_unit_size() {
        let header = NvVideoPacket {
            stream_packet_index: 1,
            frame_index: 13,
            flags: FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let mut payload = vec![0_u8; GFN_EXTENDED_FRAME_HEADER_BYTES];
        payload[0] = 0x81;
        payload[3] = 2;
        payload[16..20].copy_from_slice(&5_u32.to_le_bytes());
        payload.extend_from_slice(&[0x12, 0x00, 0x32, 0x01, 0xaa, 0, 0, 0]);
        let mut assembler = VideoAccessUnitAssembler::new(NvstVideoCodec::Av1, 4096);

        let frame = assembler
            .push(header, 90_000, &payload)
            .expect("valid padded AV1 frame")
            .expect("complete frame");

        assert_eq!(frame.bytes, [0x12, 0x00, 0x32, 0x01, 0xaa]);
        assert!(frame.keyframe);
    }

    #[test]
    fn trims_av1_fec_padding_from_the_final_packet() {
        let first = NvVideoPacket {
            stream_packet_index: 1,
            frame_index: 12,
            flags: FLAG_SOF | FLAG_CONTAINS_PIC_DATA,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let last = NvVideoPacket {
            stream_packet_index: 2,
            frame_index: 12,
            flags: FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let first_payload = [0x01, 0, 0, 2, 3, 0, 0, 0, 0x12, 0x00];
        let padded_last_payload = [0x32, 0x01, 0xaa, 0, 0, 0, 0];
        let mut assembler = VideoAccessUnitAssembler::new(NvstVideoCodec::Av1, 4096);

        assert!(
            assembler
                .push(first, 90_000, &first_payload)
                .expect("valid AV1 first packet")
                .is_none()
        );
        let frame = assembler
            .push(last, 90_000, &padded_last_payload)
            .expect("valid AV1 final packet")
            .expect("complete frame");

        assert_eq!(frame.bytes, [0x12, 0x00, 0x32, 0x01, 0xaa]);
        assert!(frame.keyframe);
    }

    #[test]
    fn parses_all_supported_nvst_video_codec_names() {
        assert_eq!(
            NvstVideoCodec::parse("AVC").expect("AVC"),
            NvstVideoCodec::H264
        );
        assert_eq!(
            NvstVideoCodec::parse("HEVC").expect("HEVC"),
            NvstVideoCodec::H265
        );
        assert_eq!(
            NvstVideoCodec::parse("AV1").expect("AV1"),
            NvstVideoCodec::Av1
        );
    }

    #[test]
    fn annex_b_scanner_returns_the_earliest_mixed_width_start_code() {
        assert_eq!(
            find_annex_b_start_code(&[0, 0, 1, 0x67, 0, 0, 0, 1, 0x68]),
            Some((0, 3))
        );
        assert_eq!(
            find_annex_b_start_code(&[0, 0, 0, 1, 0x67, 0, 0, 1, 0x68]),
            Some((0, 4))
        );
    }

    #[test]
    fn strips_a_terminal_access_unit_delimiter_before_decoder_submission() {
        let mut bytes = vec![0, 0, 0, 1, 0x65, 0xaa, 0, 0, 0, 1, 0x09, 0xf0];
        strip_trailing_access_unit_delimiter(NvstVideoCodec::H264, &mut bytes);
        assert_eq!(bytes, [0, 0, 0, 1, 0x65, 0xaa]);

        let mut bytes = vec![0, 0, 0, 1, 0x09, 0xf0, 0, 0, 1, 0x61, 0xbb];
        strip_trailing_access_unit_delimiter(NvstVideoCodec::H264, &mut bytes);
        assert_eq!(bytes, [0, 0, 0, 1, 0x09, 0xf0, 0, 0, 1, 0x61, 0xbb]);
    }

    #[test]
    fn annex_b_terminal_start_code_does_not_panic() {
        for codec in [NvstVideoCodec::H264, NvstVideoCodec::H265] {
            for suffix in [&[0, 0, 1][..], &[0, 0, 0, 1][..]] {
                let mut bytes = vec![0, 0, 1, 0x61, 0xaa];
                bytes.extend_from_slice(suffix);
                let expected = bytes.clone();
                strip_trailing_access_unit_delimiter(codec, &mut bytes);
                assert_eq!(bytes, expected);
                assert!(!video_access_unit_is_keyframe(codec, &bytes, false));
            }
        }
    }

    #[test]
    fn assembles_a_single_packet_frame_without_the_picture_data_flag() {
        let header = NvVideoPacket {
            stream_packet_index: 25,
            frame_index: 12,
            flags: FLAG_SOF | FLAG_EOF,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let mut assembler = VideoAccessUnitAssembler::new(NvstVideoCodec::H264, 4096);
        let frame = assembler
            .push(
                header,
                90_000,
                &[0x01, 0x08, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0x61, 0xaa],
            )
            .expect("source packet")
            .expect("complete frame");
        assert_eq!(frame.bytes, [0, 0, 0, 1, 0x61, 0xaa]);
    }

    #[test]
    fn rejects_a_start_packet_without_nearby_annex_b_video() {
        let header = NvVideoPacket {
            stream_packet_index: 1,
            frame_index: 9,
            flags: FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            fec_current_block: 0,
            fec_last_block: 0,
            is_fec: false,
        };
        let payload = vec![0x81; MAX_GS_FRAME_HEADER_BYTES + 8];
        let mut assembler = VideoAccessUnitAssembler::new(NvstVideoCodec::H264, 4096);

        assert!(matches!(
            assembler.push(header, 90_000, &payload),
            Err(NvstDropReason::MissingAnnexBStartCode)
        ));
    }

    #[test]
    fn receiver_reorders_authenticated_packets_and_emits_annex_b_frame() {
        let config = config();
        let feedback = config.feedback();
        let crypto = test_srtp(&config);
        let first = protect_for_test(
            &crypto,
            build_plaintext_rtp(
                10,
                FLAG_SOF | FLAG_CONTAINS_PIC_DATA,
                9,
                &[0, 0, 0, 1, 0x65],
            ),
            0,
        );
        let middle = protect_for_test(
            &crypto,
            build_plaintext_rtp(11, FLAG_CONTAINS_PIC_DATA, 9, &[0xaa]),
            0,
        );
        let last = protect_for_test(
            &crypto,
            build_plaintext_rtp(12, FLAG_EOF | FLAG_CONTAINS_PIC_DATA, 9, &[0xbb]),
            0,
        );
        let mut receiver = NvstVideoReceiver::new(config);
        let origin = Instant::now();
        assert!(
            receiver
                .process_datagram(peer(), &first, origin + Duration::from_millis(5))
                .is_empty()
        );
        assert!(
            receiver
                .process_datagram(peer(), &last, origin + Duration::from_millis(13))
                .is_empty()
        );
        let events = receiver.process_datagram(peer(), &middle, origin + Duration::from_millis(11));
        assert_eq!(events.len(), 1);
        let NvstReceiveEvent::Frame(frame) = &events[0] else {
            panic!("expected frame, got {events:?}");
        };
        assert_eq!(frame.frame_index, 9);
        assert!(frame.keyframe);
        assert_eq!(frame.bytes, [0, 0, 0, 1, 0x65, 0xaa, 0xbb]);
        assert_eq!(feedback.take_nack(Instant::now(), None), None);
        assert_eq!(feedback.completed_frame_snapshot(), (frame.frame_index, 7));
        assert!(feedback.take_completed_frame().is_none());
        feedback.publish_accepted_frame(frame.frame_index, 7, origin + Duration::from_millis(30));
        let pending_ack = feedback
            .take_completed_frame()
            .expect("accepted frame acknowledgment");
        assert_eq!(pending_ack.frame_number, 9);
        assert_eq!(pending_ack.bytes, 7);
        let ack = pending_ack.command(origin);
        assert_eq!(&ack.payload[12..20], &5.0_f64.to_le_bytes());
        assert_eq!(&ack.payload[56..60], &[0; 4]);
        assert_eq!(&ack.payload[72..76], &7_u32.to_le_bytes());
    }

    #[test]
    fn accepted_frame_queue_discards_stale_feedback_and_preserves_sequence_numbers() {
        let feedback = NvstFeedbackState::default();
        for frame_number in 1..=u32::try_from(MAX_PENDING_FRAME_ACKS + 2).unwrap() {
            feedback.publish_accepted_frame(frame_number, frame_number, Instant::now());
        }

        let first = feedback.take_completed_frame().expect("newest queue head");
        assert_eq!(first.frame_number, 3);
        assert_eq!(first.bytes, 3);

        let mut last = first;
        while let Some(frame) = feedback.take_completed_frame() {
            last = frame;
        }
        assert_eq!(last.frame_number, 514);
        assert_eq!(last.bytes, 514);
    }

    #[test]
    fn frame_ack_timing_ignores_unauthenticated_packets_and_unknown_frames() {
        let config = config();
        let feedback = config.feedback();
        let crypto = test_srtp(&config);
        let packet = protect_for_test(
            &crypto,
            build_plaintext_rtp(10, FLAG_SOF | FLAG_EOF, 42, &[0, 0, 0, 1, 0x65, 0xaa]),
            0,
        );
        let mut invalid = packet.clone();
        *invalid.last_mut().unwrap() ^= 1;
        let mut receiver = NvstVideoReceiver::new(config);
        let origin = Instant::now();
        assert!(matches!(
            receiver.process_datagram(peer(), &invalid, origin + Duration::from_millis(1))[..],
            [NvstReceiveEvent::Dropped(_)]
        ));
        let events = receiver.process_datagram(peer(), &packet, origin + Duration::from_millis(7));
        assert!(matches!(events[..], [NvstReceiveEvent::Frame(_)]));
        feedback.publish_accepted_frame(42, 6, origin + Duration::from_millis(20));
        let ack = feedback.take_completed_frame().unwrap().command(origin);
        assert_eq!(&ack.payload[12..20], &7.0_f64.to_le_bytes());
        assert_eq!(&ack.payload[56..60], &[0; 4]);

        feedback.publish_accepted_frame(43, 6, origin + Duration::from_millis(21));
        let unknown = feedback.take_completed_frame().unwrap().command(origin);
        assert_eq!(&unknown.payload[12..20], &[0; 8]);
        assert_eq!(&unknown.payload[56..60], &[0; 4]);
    }

    #[test]
    fn frame_ack_packet_timing_is_bounded_and_retired_on_drop() {
        let feedback = NvstFeedbackState::default();
        let origin = Instant::now();
        for frame in 0..=MAX_PENDING_FRAME_ACKS as u32 {
            feedback.record_frame_packet(frame, origin + Duration::from_millis(u64::from(frame)));
        }
        let timings = feedback.frame_packet_timings.lock().unwrap();
        assert_eq!(timings.len(), MAX_PENDING_FRAME_ACKS);
        assert_eq!(timings.front().unwrap().frame_number, 1);
        drop(timings);
        feedback.complete_frame_packets(1);
        feedback.retire_undelivered_frame(1);
        assert!(
            feedback
                .frame_packet_timings
                .lock()
                .unwrap()
                .iter()
                .all(|entry| entry.frame_number != 1)
        );
    }

    #[test]
    fn control_report_batch_concatenates_existing_records_within_1071_bytes() {
        let now = Instant::now();
        let feedback = NvstFeedbackState::default();
        let mut batch = ControlReportBatch::new(now, MAX_CONTROL_REPORT_BYTES);
        let mut expected = Vec::new();
        for number in 1..=9 {
            let frame = CompletedFrameFeedback {
                frame_number: number,
                bytes: number,
                accepted_at: now,
                assembled_at: None,
                packet_timing: None,
            };
            let record = frame_ack(number, Some(12.0), number).encoded();
            assert_eq!(record.len(), FRAME_ACK_RECORD_LEN);
            batch.append_ack(frame, &record, now);
            expected.extend_from_slice(&record);
        }
        let report = feedback.qos_report(&QosReport::default(), Duration::from_millis(50));
        let qos_record = report.command().encoded();
        assert!(batch.fits(qos_record.len()));
        batch.append_qos(report, &qos_record, now);
        expected.extend_from_slice(&qos_record);
        assert!(expected.len() <= MAX_CONTROL_REPORT_BYTES);
        assert!(!batch.fits(FRAME_ACK_RECORD_LEN));
        assert!(batch.flush(now, &feedback, |bytes| bytes == expected));
        assert_eq!(batch.frame_acks_sent, 9);
        assert_eq!(batch.qos_reports_sent, 1);
        assert_eq!(batch.last_ack_frame, Some(9));
        assert_eq!(batch.last_qos_report.sequence, 1);
        assert!(batch.bytes.is_empty());
    }

    #[test]
    fn full_control_batch_flushes_before_collecting_another_ack() {
        let now = Instant::now();
        let feedback = NvstFeedbackState::default();
        let mut batch = ControlReportBatch::new(now, MAX_CONTROL_REPORT_BYTES);
        for number in 1..=10 {
            let frame = CompletedFrameFeedback {
                frame_number: number,
                bytes: 1,
                accepted_at: now,
                assembled_at: None,
                packet_timing: None,
            };
            batch.append_ack(frame, &frame_ack(number, Some(0.0), 1).encoded(), now);
        }
        assert_eq!(batch.bytes.len(), 10 * FRAME_ACK_RECORD_LEN);
        assert!(!batch.fits(FRAME_ACK_RECORD_LEN));
        assert!(!batch.fits(QosReport::default().command().encoded().len()));
        assert!(batch.flush(now, &feedback, |bytes| bytes.len() == 1_060));
        assert!(batch.fits(FRAME_ACK_RECORD_LEN));
        assert_eq!(batch.frame_acks_sent, 10);
    }

    #[test]
    fn lower_control_cap_flushes_at_boundary_and_preserves_failed_batch_for_retry() {
        let now = Instant::now();
        let feedback = NvstFeedbackState::default();
        let mut batch = ControlReportBatch::new(now, 2 * FRAME_ACK_RECORD_LEN);
        for number in 1..=2 {
            batch.append_ack(
                CompletedFrameFeedback {
                    frame_number: number,
                    bytes: 1,
                    accepted_at: now,
                    assembled_at: None,
                    packet_timing: None,
                },
                &frame_ack(number, Some(0.0), 1).encoded(),
                now,
            );
        }
        assert_eq!(batch.bytes.len(), batch.max_bytes);
        assert!(!batch.fits(FRAME_ACK_RECORD_LEN));
        let pending = batch.bytes.clone();
        assert!(!batch.flush(now, &feedback, |bytes| {
            assert_eq!(bytes, pending);
            false
        }));
        assert_eq!(batch.bytes, pending);
        assert_eq!(batch.frames.len(), 2);
        assert_eq!(batch.frame_acks_sent, 0);
        assert!(batch.flush(now, &feedback, |bytes| {
            assert_eq!(bytes, pending);
            true
        }));
        assert_eq!(batch.frame_acks_sent, 2);
        assert_eq!(batch.last_ack_frame, Some(2));
        assert!(batch.fits(FRAME_ACK_RECORD_LEN));

        let mut minimum = ControlReportBatch::new(now, MIN_CONTROL_REPORT_BYTES);
        let record = frame_ack(3, Some(0.0), 1).encoded();
        assert!(minimum.fits(record.len()));
        minimum.append_ack(
            CompletedFrameFeedback {
                frame_number: 3,
                bytes: 1,
                accepted_at: now,
                assembled_at: None,
                packet_timing: None,
            },
            &record,
            now,
        );
        assert!(!minimum.fits(1));
        assert!(minimum.flush(now, &feedback, |bytes| bytes == record));
        assert_eq!(minimum.last_ack_frame, Some(3));

        let report = feedback.qos_report(&minimum.last_qos_report, QOS_REPORT_INTERVAL);
        let qos_bytes = report.command().encoded();
        assert!(minimum.fits(qos_bytes.len()));
        minimum.append_qos(report, &qos_bytes, now + QOS_REPORT_INTERVAL);
        assert!(
            !minimum.flush(now + QOS_REPORT_INTERVAL, &feedback, |bytes| {
                assert_eq!(bytes, qos_bytes);
                false
            })
        );
        assert_eq!(minimum.qos_reports_sent, 0);
        assert_eq!(minimum.last_qos_report.sequence, 0);
        assert_eq!(minimum.bytes, qos_bytes);
        assert!(
            minimum.flush(now + QOS_REPORT_INTERVAL, &feedback, |bytes| {
                assert_eq!(bytes, qos_bytes);
                true
            })
        );
        assert_eq!(minimum.qos_reports_sent, 1);
        assert_eq!(minimum.last_qos_report.sequence, 1);
    }

    #[test]
    fn failed_control_batch_retries_without_committing_ack_or_qos() {
        let now = Instant::now();
        let feedback = NvstFeedbackState::default();
        let mut batch = ControlReportBatch::new(now, MAX_CONTROL_REPORT_BYTES);
        let frame = CompletedFrameFeedback {
            frame_number: 42,
            bytes: 7,
            accepted_at: now,
            assembled_at: None,
            packet_timing: None,
        };
        let ack = frame_ack(42, Some(0.0), 7).encoded();
        batch.append_ack(frame, &ack, now);
        assert!(!batch.flush_due(now + QOS_REPORT_INTERVAL - Duration::from_nanos(1)));
        assert!(batch.flush_due(now + QOS_REPORT_INTERVAL));
        let qos = feedback.qos_report(&batch.last_qos_report, QOS_REPORT_INTERVAL);
        let qos_bytes = qos.command().encoded();
        batch.append_qos(qos, &qos_bytes, now + QOS_REPORT_INTERVAL);
        let mut expected = ack;
        expected.extend_from_slice(&qos_bytes);
        assert!(!batch.flush(now + QOS_REPORT_INTERVAL, &feedback, |bytes| {
            assert_eq!(bytes, expected);
            false
        }));
        assert_eq!(batch.frame_acks_sent, 0);
        assert_eq!(batch.qos_reports_sent, 0);
        assert_eq!(batch.last_qos_report.sequence, 0);
        assert!(batch.flush_due(now + QOS_REPORT_INTERVAL));
        assert!(batch.flush(
            now + QOS_REPORT_INTERVAL + Duration::from_millis(1),
            &feedback,
            |bytes| {
                assert_eq!(bytes, expected);
                true
            }
        ));
        assert_eq!(batch.frame_acks_sent, 1);
        assert_eq!(batch.qos_reports_sent, 1);
        assert_eq!(batch.last_qos_report.sequence, 1);
        assert_eq!(
            batch.last_qos_send,
            now + QOS_REPORT_INTERVAL + Duration::from_millis(1)
        );
        assert!(!batch.flush_due(batch.last_qos_send));
        assert_eq!(
            feedback
                .qos_report(&batch.last_qos_report, QOS_REPORT_INTERVAL * 2)
                .sequence,
            2
        );
    }

    #[test]
    fn failed_batch_stays_bounded_while_new_frame_queue_evicts_oldest() {
        let now = Instant::now();
        let feedback = NvstFeedbackState::default();
        let mut batch = ControlReportBatch::new(now, MAX_CONTROL_REPORT_BYTES);
        feedback.publish_accepted_frame(1, 1, now);
        let first = feedback.take_completed_frame().unwrap();
        batch.append_ack(first, &frame_ack(1, Some(0.0), 1).encoded(), now);
        assert!(!batch.flush(now, &feedback, |_| false));
        for number in 2..=u32::try_from(MAX_PENDING_FRAME_ACKS + 3).unwrap() {
            feedback.publish_accepted_frame(number, 1, now);
        }
        assert_eq!(batch.frames.len(), 1);
        assert_eq!(batch.bytes.len(), FRAME_ACK_RECORD_LEN);
        assert_eq!(feedback.take_completed_frame().unwrap().frame_number, 4);
        assert!(batch.flush(now, &feedback, |_| true));
        assert_eq!(batch.last_ack_frame, Some(1));
    }

    #[test]
    fn continuous_rtp_with_a_gs_index_gap_discards_the_frame_and_requests_pli() {
        let config = config();
        let feedback = config.feedback();
        let crypto = test_srtp(&config);
        let first = protect_for_test(
            &crypto,
            build_plaintext_rtp(10, FLAG_SOF, 9, &[0, 0, 1, 0x65]),
            0,
        );
        let mut skipped_gs_index = build_plaintext_rtp(11, FLAG_EOF, 9, &[0xaa]);
        skipped_gs_index[16..20].copy_from_slice(&(12_u32 << 8).to_le_bytes());
        let skipped_gs_index = protect_for_test(&crypto, skipped_gs_index, 0);
        let mut receiver = NvstVideoReceiver::new(config);

        assert!(
            receiver
                .process_datagram(peer(), &first, Instant::now())
                .is_empty()
        );
        assert_eq!(
            receiver.process_datagram(peer(), &skipped_gs_index, Instant::now()),
            [NvstReceiveEvent::Dropped(
                NvstDropReason::FrameDiscontinuity
            )]
        );
        assert!(feedback.keyframe_request_pending());
    }

    #[test]
    fn a_new_frame_start_recovers_after_a_gs_index_gap() {
        let config = config();
        let crypto = test_srtp(&config);
        let first = protect_for_test(
            &crypto,
            build_plaintext_rtp(
                10,
                FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                9,
                &[0, 0, 1, 0x65],
            ),
            0,
        );
        let mut next_frame = build_plaintext_rtp(
            11,
            FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            10,
            &[0, 0, 1, 0x65],
        );
        next_frame[16..20].copy_from_slice(&(30_u32 << 8).to_le_bytes());
        let next_frame = protect_for_test(&crypto, next_frame, 0);
        let mut receiver = NvstVideoReceiver::new(config);

        assert!(
            receiver
                .process_datagram(peer(), &first, Instant::now())
                .iter()
                .any(|event| matches!(event, NvstReceiveEvent::Frame(_)))
        );
        assert!(
            receiver
                .process_datagram(peer(), &next_frame, Instant::now())
                .iter()
                .any(|event| matches!(event, NvstReceiveEvent::Frame(_)))
        );
    }

    #[test]
    fn a_new_sof_after_missing_eof_marks_the_reference_chain_discontinuous() {
        let config = config();
        let feedback = config.feedback();
        let crypto = test_srtp(&config);
        let incomplete = protect_for_test(
            &crypto,
            build_plaintext_rtp(
                10,
                FLAG_SOF | FLAG_CONTAINS_PIC_DATA,
                9,
                &[0, 0, 1, 0x41, 0xaa],
            ),
            0,
        );
        let following = protect_for_test(
            &crypto,
            build_plaintext_rtp(
                11,
                FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                10,
                &[0, 0, 1, 0x41, 0xbb],
            ),
            0,
        );
        let mut receiver = NvstVideoReceiver::new(config);

        assert!(
            receiver
                .process_datagram(peer(), &incomplete, Instant::now())
                .is_empty()
        );
        let events = receiver.process_datagram(peer(), &following, Instant::now());
        assert!(events.iter().any(|event| matches!(
            event,
            NvstReceiveEvent::Dropped(NvstDropReason::FrameDiscontinuity)
        )));
        let frame = events
            .iter()
            .find_map(|event| match event {
                NvstReceiveEvent::Frame(frame) => Some(frame),
                _ => None,
            })
            .expect("following frame");
        assert!(!frame.contiguous);
        assert!(feedback.keyframe_request_pending());
    }

    #[test]
    fn fec_repair_packets_are_not_forwarded_as_video_payload() {
        let config = config();
        let crypto = test_srtp(&config);
        let first = protect_for_test(
            &crypto,
            build_plaintext_rtp(10, FLAG_SOF, 9, &[0, 0, 1, 0x65]),
            0,
        );
        let mut repair = build_plaintext_rtp(11, FLAG_CONTAINS_PIC_DATA, 9, &[0xee]);
        repair[28..32].copy_from_slice(&0x00c0_3420_u32.to_le_bytes());
        let repair = protect_for_test(&crypto, repair, 0);
        let mut receiver = NvstVideoReceiver::new(config);

        assert!(
            receiver
                .process_datagram(peer(), &first, Instant::now())
                .is_empty()
        );
        assert!(
            receiver
                .process_datagram(peer(), &repair, Instant::now())
                .is_empty(),
            "a parity shard must stay in the FEC buffer rather than reaching H.264 assembly",
        );
    }

    #[test]
    fn authenticated_packet_without_gs_metadata_discards_reassembly_and_requests_pli() {
        let config = config();
        let feedback = config.feedback();
        let crypto = test_srtp(&config);
        let first = protect_for_test(
            &crypto,
            build_plaintext_rtp(10, FLAG_SOF, 9, &[0, 0, 1, 0x65]),
            0,
        );
        let mut missing_gs = build_plaintext_rtp(11, FLAG_EOF, 9, &[0xaa]);
        missing_gs[12..14].copy_from_slice(&0xbede_u16.to_be_bytes());
        let missing_gs = protect_for_test(&crypto, missing_gs, 0);
        let mut receiver = NvstVideoReceiver::new(config);

        assert!(
            receiver
                .process_datagram(peer(), &first, Instant::now())
                .is_empty()
        );
        assert_eq!(
            receiver.process_datagram(peer(), &missing_gs, Instant::now()),
            [NvstReceiveEvent::Dropped(NvstDropReason::MalformedRtp(
                RtpParseError::MissingNvVideoHeader
            ))]
        );
        assert!(feedback.keyframe_request_pending());
    }

    #[test]
    fn receiver_assembles_one_frame_across_multiple_fec_blocks() {
        let config = config();
        let crypto = test_srtp(&config);
        let block_zero_start = protect_for_test(
            &crypto,
            build_plaintext_rtp_with_fec_blocks(
                20,
                FLAG_SOF | FLAG_CONTAINS_PIC_DATA,
                9,
                0,
                1,
                &[0, 0, 0, 1, 0x65],
            ),
            0,
        );
        let block_zero_end = protect_for_test(
            &crypto,
            build_plaintext_rtp_with_fec_blocks(
                21,
                FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                9,
                0,
                1,
                &[0xaa],
            ),
            0,
        );
        let block_one_start = protect_for_test(
            &crypto,
            build_plaintext_rtp_with_fec_blocks(
                22,
                FLAG_SOF | FLAG_CONTAINS_PIC_DATA,
                9,
                1,
                1,
                &[0xbb],
            ),
            0,
        );
        let block_one_end = protect_for_test(
            &crypto,
            build_plaintext_rtp_with_fec_blocks(
                23,
                FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                9,
                1,
                1,
                &[0xcc],
            ),
            0,
        );
        let mut receiver = NvstVideoReceiver::new(config);
        for packet in [&block_zero_start, &block_zero_end, &block_one_start] {
            assert!(
                receiver
                    .process_datagram(peer(), packet, Instant::now())
                    .is_empty()
            );
        }
        let events = receiver.process_datagram(peer(), &block_one_end, Instant::now());
        let [NvstReceiveEvent::Frame(frame)] = events.as_slice() else {
            panic!("expected one complete frame, got {events:?}");
        };
        assert_eq!(frame.frame_index, 9);
        assert!(frame.keyframe);
        assert_eq!(frame.bytes, [0, 0, 0, 1, 0x65, 0xaa, 0xbb, 0xcc]);
    }

    #[test]
    fn receiver_rejects_wrong_peer_and_duplicate_authenticated_packet() {
        let config = config();
        let crypto = test_srtp(&config);
        let packet = protect_for_test(
            &crypto,
            build_plaintext_rtp(
                1,
                FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                1,
                &[0, 0, 1, 0x65],
            ),
            0,
        );
        let mut receiver = NvstVideoReceiver::new(config);
        let wrong_peer = SocketAddr::new("192.0.2.21".parse().expect("IP"), 5004);
        assert!(matches!(
            receiver
                .process_datagram(wrong_peer, &packet, Instant::now())
                .as_slice(),
            [NvstReceiveEvent::Dropped(
                NvstDropReason::UnexpectedSource { .. }
            )]
        ));
        assert!(matches!(
            receiver
                .process_datagram(peer(), &packet, Instant::now())
                .as_slice(),
            [NvstReceiveEvent::Frame(_)]
        ));
        assert!(matches!(
            receiver
                .process_datagram(peer(), &packet, Instant::now())
                .as_slice(),
            [NvstReceiveEvent::Dropped(NvstDropReason::ReplayRejected)]
        ));
    }

    #[test]
    fn replay_window_accepts_late_unseen_packets_across_the_full_reorder_window() {
        let mut replay = ReplayWindow::default();
        replay.check(10).expect("first packet");
        replay.commit(10);
        replay.check(1_500).expect("new highest packet");
        replay.commit(1_500);

        // This packet is far beyond the old 64-entry filter but is still inside the bounded
        // 2,048-packet reorder/NACK envelope and has never been authenticated before.
        replay.check(11).expect("late retransmission");
        replay.commit(11);
        assert_eq!(replay.check(11), Err(NvstDropReason::ReplayRejected));

        replay.check(2_058).expect("advance to replay edge");
        replay.commit(2_058);
        assert_eq!(replay.check(10), Err(NvstDropReason::ReplayRejected));
        assert_eq!(replay.check(11), Err(NvstDropReason::ReplayRejected));
        replay
            .check(12)
            .expect("old unseen packet inside replay edge");
        assert_eq!(replay.check(2_057), Ok(()));
    }

    #[test]
    fn replay_window_shift_preserves_seen_bits_across_word_boundaries() {
        let mut replay = ReplayWindow::default();
        for index in [100, 99, 63, 1] {
            replay.check(index).expect("unseen packet");
            replay.commit(index);
        }
        replay.check(165).expect("advance across a bitmap word");
        replay.commit(165);
        for index in [100, 99, 63, 1, 165] {
            assert_eq!(replay.check(index), Err(NvstDropReason::ReplayRejected));
        }
        replay
            .check(98)
            .expect("nearby unseen packet remains admissible");
    }

    #[test]
    fn fec_block_reconstructs_a_missing_shard_inside_a_multiblock_frame() {
        let base_index = 4_000_u64;
        let mut data = (0..3_u16)
            .map(|offset| {
                // This is block 1 of 0..=2, so neither its first nor last shard carries the
                // whole-frame SOF/EOF markers.
                let mut packet = build_plaintext_rtp_with_fec_blocks(
                    (base_index as u16).wrapping_add(offset),
                    FLAG_CONTAINS_PIC_DATA,
                    77,
                    1,
                    2,
                    &[offset as u8; 32],
                );
                let fec_word = (33_u32 << 4) | (u32::from(offset) << 12) | (3_u32 << 22);
                let extension_start = RtpHeader::parse(&packet)
                    .expect("RTP header")
                    .payload_offset
                    - NV_VIDEO_PACKET_LEN;
                packet[extension_start + 12..extension_start + 16]
                    .copy_from_slice(&fec_word.to_le_bytes());
                packet
            })
            .collect::<Vec<_>>();
        let expected_middle = data[1].clone();
        let mut parity = vec![0; data[0].len()];
        for (data_index, shard) in data.iter().enumerate() {
            let coefficient =
                nvst_cauchy_coefficient(data_index, 0, 1).expect("Cauchy parity coefficient");
            gf256_axpy(&mut parity, shard, coefficient);
        }
        // Parity is transported inside its own parseable RTP envelope. These bytes are not part
        // of the useful recovered NV payload and must be restored before strict RTP parsing.
        parity[..16].copy_from_slice(&data[0][..16]);
        parity[2..4].copy_from_slice(&(base_index as u16 + 3).to_be_bytes());
        // NVIDIA's fecInfo bytes are transport metadata and are not guaranteed to reconstruct
        // to the original data-shard value. Moonlight deliberately excludes them from its
        // recovered-packet checks. Model that cloud behavior while keeping the encoded video
        // bytes themselves recoverable.
        let fec_info_start = RtpHeader::parse(&expected_middle)
            .expect("RTP header")
            .payload_offset;
        parity[fec_info_start - 4..fec_info_start].fill(0xa5);
        data.push(parity);

        let layout = |shard_index| FecPacketLayout {
            frame_index: 77,
            block_index: 1,
            last_block_index: 2,
            shard_index,
            data_shards: 3,
            parity_shards: 1,
        };
        let packet = |shard_index: usize, plaintext: Vec<u8>| RtpPacket {
            index: base_index + shard_index as u64,
            header: RtpHeader::parse(&expected_middle).expect("template header"),
            plaintext,
            origin: RtpPacketOrigin::Authenticated,
        };
        let mut block = FecBlock::new(layout(0), base_index, Instant::now());
        assert_eq!(block.insert(layout(0), packet(0, data[0].clone())), None);
        assert_eq!(block.insert(layout(2), packet(2, data[2].clone())), None);
        assert_eq!(block.insert(layout(3), packet(3, data[3].clone())), None);
        assert!(block.has_enough_shards());

        let (repaired, repaired_count) = block.finish(expected_middle.len()).expect("FEC repair");
        assert_eq!(repaired_count, 1);
        assert_eq!(repaired.len(), 3);
        assert_eq!(repaired[1].index, base_index + 1);
        assert_eq!(
            &repaired[1].plaintext[..fec_info_start - 4],
            &expected_middle[..fec_info_start - 4]
        );
        assert_ne!(
            &repaired[1].plaintext[fec_info_start - 4..fec_info_start],
            &expected_middle[fec_info_start - 4..fec_info_start]
        );
        assert_eq!(
            &repaired[1].plaintext[fec_info_start..],
            &expected_middle[fec_info_start..]
        );

        let mut reorder = FecReorderBuffer::new(data[0].len() - NVST_FEC_RTP_HEADER_ALLOWANCE);
        assert!(
            reorder
                .push(packet(0, data[0].clone()), layout(0), Instant::now())
                .ready
                .is_empty()
        );
        assert!(
            reorder
                .push(packet(1, data[1].clone()), layout(1), Instant::now())
                .ready
                .is_empty()
        );
        assert_eq!(
            reorder
                .push(packet(2, data[2].clone()), layout(2), Instant::now())
                .ready
                .len(),
            3
        );
        let late_parity = reorder.push(packet(3, data[3].clone()), layout(3), Instant::now());
        assert!(late_parity.ready.is_empty());
        assert!(late_parity.recovery.is_none());
    }

    #[test]
    fn fec_block_reconstructs_single_data_shard_from_parity_only() {
        let base_index = 17_392_u64;
        let mut data = build_plaintext_rtp_with_fec_blocks(
            base_index as u16,
            FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
            1_466,
            0,
            0,
            &[0, 0, 0, 1, 0x65, 0x88, 0x84, 0x21],
        );
        let extension_start = RtpHeader::parse(&data)
            .expect("data RTP header")
            .payload_offset
            - NV_VIDEO_PACKET_LEN;
        let fec_word = (data.len() as u32) | (1_u32 << 22) | (2_u32 << 26);
        data[extension_start + 12..extension_start + 16].copy_from_slice(&fec_word.to_le_bytes());

        let mut parity = Vec::new();
        for parity_index in 0..2 {
            let coefficient = nvst_cauchy_coefficient(0, parity_index, 2)
                .expect("single-data Cauchy coefficient");
            let mut shard = vec![0_u8; data.len()];
            gf256_axpy(&mut shard, &data, coefficient);
            // A parity shard is carried in its own valid RTP envelope. FEC recovery restores
            // these bytes from the received template before parsing the recovered data packet.
            shard[..extension_start].copy_from_slice(&data[..extension_start]);
            shard[2..4]
                .copy_from_slice(&(base_index as u16 + 1 + parity_index as u16).to_be_bytes());
            parity.push(shard);
        }

        let layout = |shard_index| FecPacketLayout {
            frame_index: 1_466,
            block_index: 0,
            last_block_index: 0,
            shard_index,
            data_shards: 1,
            parity_shards: 2,
        };
        let packet = |shard_index: usize, plaintext: Vec<u8>| RtpPacket {
            index: base_index + shard_index as u64,
            header: RtpHeader::parse(&plaintext).expect("parity RTP header"),
            plaintext,
            origin: RtpPacketOrigin::Authenticated,
        };
        let mut block = FecBlock::new(layout(0), base_index, Instant::now());
        assert_eq!(block.insert(layout(1), packet(1, parity[0].clone())), None);
        assert!(block.has_enough_shards());

        let (repaired, repaired_count) = block.finish(data.len()).expect("parity-only FEC repair");
        assert_eq!(repaired_count, 1);
        assert_eq!(repaired.len(), 1);
        assert_eq!(repaired[0].index, base_index);
        assert_eq!(repaired[0].header.sequence_number, base_index as u16);
        assert_eq!(
            &repaired[0].plaintext[extension_start..],
            &data[extension_start..]
        );
    }

    #[test]
    fn nvst_cauchy_fec_reconstructs_multiple_missing_data_shards() {
        let data = (0..5_usize)
            .map(|shard| {
                (0..97_usize)
                    .map(|byte| (shard * 41 + byte * 17) as u8)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut shards = data.iter().cloned().map(Some).collect::<Vec<_>>();
        for parity_index in 0..2 {
            let mut parity = vec![0_u8; data[0].len()];
            for (data_index, source) in data.iter().enumerate() {
                let coefficient = nvst_cauchy_coefficient(data_index, parity_index, 2)
                    .expect("Cauchy coefficient");
                gf256_axpy(&mut parity, source, coefficient);
            }
            shards.push(Some(parity));
        }
        shards[1] = None;
        shards[3] = None;

        reconstruct_nvst_cauchy_data(&mut shards, 5, 2, data[0].len()).expect("two-shard repair");
        assert_eq!(shards[1].as_deref(), Some(data[1].as_slice()));
        assert_eq!(shards[3].as_deref(), Some(data[3].as_slice()));
    }

    #[test]
    fn fec_reorder_retains_following_blocks_while_a_retransmission_is_pending() {
        fn packet(index: u64) -> RtpPacket {
            let mut plaintext = vec![0_u8; RTP_FIXED_HEADER_LEN];
            plaintext[0] = 0x80;
            plaintext[1] = 96;
            plaintext[2..4].copy_from_slice(&(index as u16).to_be_bytes());
            plaintext[4..8].copy_from_slice(&90_000_u32.to_be_bytes());
            plaintext[8..12].copy_from_slice(&1_u32.to_be_bytes());
            RtpPacket {
                index,
                header: RtpHeader::parse(&plaintext).expect("RTP header"),
                plaintext,
                origin: RtpPacketOrigin::Authenticated,
            }
        }
        fn layout(block_index: u8, shard_index: usize) -> FecPacketLayout {
            FecPacketLayout {
                frame_index: 7,
                block_index,
                last_block_index: 1,
                shard_index,
                data_shards: 2,
                parity_shards: 1,
            }
        }

        let started = Instant::now();
        let mut reorder = FecReorderBuffer::new(48);
        let first = packet(100);
        let first_buffer = first.plaintext.as_ptr();
        assert!(reorder.push(first, layout(0, 0), started).ready.is_empty());

        let successor = reorder.push(
            packet(103),
            layout(1, 0),
            started + Duration::from_millis(1),
        );
        assert_eq!(successor.nack, Some((101, 101)));
        assert!(successor.ready.is_empty());
        assert!(successor.recovery.is_none());

        let retransmitted = reorder.push(
            packet(101),
            layout(0, 1),
            started + Duration::from_millis(20),
        );
        assert_eq!(
            retransmitted
                .ready
                .iter()
                .map(|packet| packet.index)
                .collect::<Vec<_>>(),
            [100, 101]
        );
        assert!(retransmitted.recovery.is_none());
        assert_eq!(
            retransmitted.ready[0].plaintext.as_ptr(),
            first_buffer,
            "a healthy completed block must retain the original packet allocation"
        );
        assert_eq!(reorder.blocks.len(), 1, "the successor stays buffered");
    }

    #[test]
    fn reorder_nack_excludes_packets_already_buffered_after_the_gap() {
        let config = config();
        let feedback = Arc::clone(&config.feedback);
        let crypto = test_srtp(&config);
        let packets = [1_u16, 3, 4].map(|sequence| {
            protect_for_test(
                &crypto,
                build_plaintext_rtp(
                    sequence,
                    FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                    u32::from(sequence),
                    &[0, 0, 1, 0x65],
                ),
                0,
            )
        });
        let mut receiver = NvstVideoReceiver::new(config);
        for packet in &packets {
            let _ = receiver.process_datagram(peer(), packet, Instant::now());
        }
        assert_eq!(feedback.take_nack(Instant::now(), None), Some((2, 2)));
        assert_eq!(feedback.take_nack(Instant::now(), None), None);
    }

    #[test]
    fn reorder_gap_uses_mjolnir_dequeue_deadline_instead_of_filling_the_window() {
        fn packet(index: u64) -> RtpPacket {
            RtpPacket {
                index,
                header: RtpHeader {
                    payload_type: 96,
                    sequence_number: index as u16,
                    timestamp: 90_000,
                    ssrc: 1,
                    payload_offset: RTP_FIXED_HEADER_LEN,
                    has_padding: false,
                    gs_video_header: None,
                },
                plaintext: vec![0; RTP_FIXED_HEADER_LEN],
                origin: RtpPacketOrigin::Authenticated,
            }
        }

        let started = Instant::now();
        let mut reorder = RtpReorderBuffer::new(DEFAULT_REORDER_WINDOW);
        assert_eq!(reorder.push(packet(1), started).ready.len(), 1);

        let gap_started = started + Duration::from_millis(1);
        let waiting = reorder.push(packet(3), gap_started);
        assert_eq!(waiting.nack, Some((2, 2)));
        assert!(waiting.ready.is_empty());
        assert!(waiting.recovery.is_none());

        let still_waiting = reorder.push(
            packet(4),
            gap_started + MJOLNIR_REORDER_DEQUEUE_TIMEOUT - Duration::from_millis(1),
        );
        assert_eq!(still_waiting.nack, Some((2, 2)));
        assert!(still_waiting.ready.is_empty());
        assert!(still_waiting.recovery.is_none());

        let recovered = reorder.push(packet(5), gap_started + MJOLNIR_REORDER_DEQUEUE_TIMEOUT);
        assert_eq!(
            recovered.recovery,
            Some(NvstRecovery::PacketGap {
                first_missing_index: 2,
                last_missing_index: 2,
            })
        );
        assert_eq!(
            recovered
                .ready
                .iter()
                .map(|packet| packet.index)
                .collect::<Vec<_>>(),
            [3, 4, 5]
        );
        assert_eq!(recovered.nack, None);
    }

    #[test]
    fn gaps_require_recovery_and_never_emit_an_incomplete_frame() {
        let config = config();
        let crypto = test_srtp(&config);
        let first = protect_for_test(
            &crypto,
            build_plaintext_rtp(1, FLAG_SOF | FLAG_CONTAINS_PIC_DATA, 1, &[0, 0, 1, 0x65]),
            0,
        );
        let far = protect_for_test(
            &crypto,
            build_plaintext_rtp(6, FLAG_EOF | FLAG_CONTAINS_PIC_DATA, 1, &[0xaa]),
            0,
        );
        let mut receiver = NvstVideoReceiver::new(config);
        let _ = receiver.process_datagram(peer(), &first, Instant::now());
        let events = receiver.process_datagram(peer(), &far, Instant::now());
        assert!(events.iter().any(|event| matches!(
            event,
            NvstReceiveEvent::RecoveryNeeded(NvstRecovery::PacketGap { .. })
        )));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, NvstReceiveEvent::Frame(_)))
        );

        let fresh = protect_for_test(
            &crypto,
            build_plaintext_rtp(
                7,
                FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                2,
                &[0, 0, 1, 0x65, 0xbb],
            ),
            0,
        );
        let fresh_events = receiver.process_datagram(peer(), &fresh, Instant::now());
        let Some(NvstReceiveEvent::Frame(frame)) = fresh_events
            .iter()
            .find(|event| matches!(event, NvstReceiveEvent::Frame(_)))
        else {
            panic!("expected a fresh frame after the gap, got {fresh_events:?}");
        };
        assert!(!frame.contiguous);
    }

    #[test]
    fn generic_nack_encodes_wrapping_sequence_range() {
        let packet = build_rtcp_nack(0x0102_0304, 0x0506_0708, 65_534, 65_536);
        assert_eq!(
            packet,
            [0x81, 205, 0, 3, 1, 2, 3, 4, 5, 6, 7, 8, 0xff, 0xfe, 0, 3,]
        );
    }

    #[test]
    fn picture_loss_indication_uses_rfc_4585_psfb_layout() {
        assert_eq!(
            build_rtcp_pli(0x0102_0304, 0x0506_0708),
            [0x81, 206, 0, 2, 1, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn raw_srtcp_gcm8_matches_the_macforce_pr66_layout() {
        let key = decode_fixed_hex::<32>(
            "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F",
            NvstConfigError::InvalidAesKey,
        )
        .expect("key");
        let salt =
            decode_fixed_hex::<12>("A0A1A2A3A4A5A6A7A8A9AAAB", NvstConfigError::InvalidSrtpSalt)
                .expect("salt");
        let packet = protect_srtcp_receiver_report_gcm(
            RtcpReportBlock {
                media_ssrc: 0x1122_3344,
                fraction_lost: 0x55,
                cumulative_lost: -2,
                highest_sequence: 0x0102_0304,
                jitter: 0x0506_0708,
            },
            0x0123_4567,
            &key,
            &salt,
            SRTP_AEAD_AES_GCM_8_TAG_LEN,
        );

        assert_eq!(
            packet,
            hex_bytes(
                "81C900074F4E4F57ECBBE4F812433B089B30BF8BA442E7BB3C3C706A5BC548980601CFF1E416E06F81234567"
            )
        );
        assert_eq!(&packet[..8], &[0x81, 201, 0, 7, b'O', b'N', b'O', b'W']);
        assert_eq!(&packet[packet.len() - 4..], &0x8123_4567_u32.to_be_bytes());
    }

    #[test]
    fn receiver_report_tracks_loss_interval_and_late_recovery() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        feedback.publish_stream(7, 10, 1_000, now);
        feedback.publish_stream(7, 12, 2_800, now + Duration::from_millis(20));

        let report = feedback.report_snapshot(true).expect("report");
        assert_eq!(report.media_ssrc, 7);
        assert_eq!(report.highest_sequence, 12);
        assert_eq!(report.cumulative_lost, 1);
        assert_eq!(report.fraction_lost, 85);
        assert_eq!(report.jitter, 0);

        feedback.publish_stream(7, 12, 1_900, now + Duration::from_millis(10));
        let recovered = feedback.report_snapshot(true).expect("report");
        assert_eq!(recovered.cumulative_lost, 0);
        assert_eq!(recovered.fraction_lost, 0);
    }

    #[test]
    fn raw_receiver_report_advances_interval_loss_counters() {
        let config = config();
        let feedback = config.feedback();
        let crypto = test_srtp(&config);
        let first = protect_for_test(
            &crypto,
            build_plaintext_rtp(10, FLAG_SOF | FLAG_EOF, 1, &[0, 0, 1, 0x65]),
            0,
        );
        let later = protect_for_test(
            &crypto,
            build_plaintext_rtp(12, FLAG_SOF | FLAG_EOF, 2, &[0, 0, 1, 0x65]),
            0,
        );
        let now = Instant::now();
        let mut receiver = NvstVideoReceiver::new(config);
        let _ = receiver.process_datagram(peer(), &first, now);
        let _ = receiver.process_datagram(peer(), &later, now + Duration::from_millis(20));

        assert!(receiver.poll_receiver_report(now).is_some());
        assert_eq!(
            *feedback
                .report_prior
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            (3, 2)
        );
    }

    #[test]
    fn raw_receiver_report_is_disabled_when_rtcp_is_on_sctp() {
        let mut handoff = legacy_handoff();
        handoff["rtcpOnSctp"] = json!(true);
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).expect("valid config");
        assert!(config.rtcp_on_sctp());
        let crypto = test_srtp(&config);
        let packet = protect_for_test(
            &crypto,
            build_plaintext_rtp(10, FLAG_SOF | FLAG_EOF, 1, &[0, 0, 1, 0x65]),
            0,
        );
        let now = Instant::now();
        let mut receiver = NvstVideoReceiver::new(config);
        let _ = receiver.process_datagram(peer(), &packet, now);

        assert!(receiver.poll_receiver_report(now).is_none());
    }

    #[test]
    fn negotiated_rtcp_flag_does_not_strand_bundle_loss_feedback() {
        for rtcp_on_sctp in [false, true] {
            let mut handoff = legacy_handoff();
            handoff["rtcpOnSctp"] = json!(rtcp_on_sctp);
            let config =
                NvstVideoConfig::from_legacy_handoff(&handoff, None).expect("valid config");
            assert_eq!(config.rtcp_on_sctp(), rtcp_on_sctp);
            let mut rtc = Rtc::new(Instant::now());
            let channels = NvstInputChannels::create(&mut rtc, config.mjolnir_udp_port.is_none());
            assert!(channels.rtcp.is_some());

            handoff["mjolnirUdpPort"] = json!(49006);
            let config =
                NvstVideoConfig::from_legacy_handoff(&handoff, None).expect("valid config");
            let mut rtc = Rtc::new(Instant::now());
            let channels = NvstInputChannels::create(&mut rtc, config.mjolnir_udp_port.is_none());
            assert!(channels.rtcp.is_none());
            assert!(channels.cursor.is_none());
        }
    }

    #[test]
    fn duplicate_rtp_timestamps_do_not_inflate_interarrival_jitter() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        feedback.publish_stream(7, 10, 1_000, now);
        feedback.publish_stream(7, 11, 1_000, now + Duration::from_millis(10));
        feedback.publish_stream(7, 12, 2_800, now + Duration::from_millis(20));

        assert_eq!(feedback.report_snapshot(false).expect("report").jitter, 0);
    }

    #[test]
    fn rtp_classifier_does_not_bind_rtcp_or_dtls_as_media_streams() {
        let rtcp = build_rtcp_receiver_report(
            1,
            RtcpReportBlock {
                media_ssrc: 2,
                fraction_lost: 0,
                cumulative_lost: 0,
                highest_sequence: 3,
                jitter: 0,
            },
        );
        assert!(looks_like_rtcp(&rtcp));
        assert!(!looks_like_rtp(&rtcp));
        assert_eq!(peek_rtp_ssrc(&rtcp), None);

        let mut dtls = vec![0_u8; RTP_FIXED_HEADER_LEN];
        dtls[0] = 23;
        assert!(looks_like_dtls(&dtls));
        assert!(!looks_like_rtp(&dtls));
    }

    #[test]
    fn generic_nack_is_bounded() {
        let packet = build_rtcp_nack(1, 2, 10, 10_000);
        assert_eq!(packet.len(), 12 + MAX_NACK_FCI_ENTRIES * 4);
        assert_eq!(
            &packet[2..4],
            &(2_u16 + MAX_NACK_FCI_ENTRIES as u16).to_be_bytes()
        );
        assert_eq!(&packet[packet.len() - 4..], &[0, 61, 0x0f, 0xff]);
    }

    #[test]
    fn pending_nack_ranges_are_chunked_without_discarding_tail() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        feedback.request_nack(10, 100, now);
        feedback.resolve_nack(12);
        assert_eq!(feedback.take_nack(now, None), Some((10, 11)));
        assert_eq!(feedback.take_nack(now, None), Some((13, 76)));
        assert_eq!(feedback.take_nack(now, None), Some((77, 100)));
        assert_eq!(feedback.take_nack(now, None), None);

        feedback.clear_nacks();
        feedback.request_nack(10, 100, now);
        assert_eq!(feedback.take_nack(now, None), Some((10, 73)));
        assert_eq!(feedback.take_nack(now, None), Some((74, 100)));
        assert_eq!(feedback.take_nack(now, None), None);
    }

    #[test]
    fn sent_nacks_remain_outstanding_for_resolution_without_immediate_resend() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        feedback.request_nack(41, 41, now);
        assert!(!feedback.resolve_nack(41));

        feedback.request_nack(42, 42, now);

        assert_eq!(feedback.take_nack(now, None), Some((42, 42)));
        feedback.request_nack(42, 42, now + Duration::from_millis(1));
        assert_eq!(
            feedback.take_nack(now + NACK_RETRY_INTERVAL / 2, None),
            None
        );
        assert!(feedback.resolve_nack(42));
        assert_eq!(feedback.take_nack(now + NACK_RETRY_INTERVAL, None), None);
    }

    #[test]
    fn nack_retries_are_bounded_and_expire() {
        let feedback = NvstFeedbackState::default();
        let now = Instant::now();
        feedback.request_nack(7, 7, now);

        for attempt in 0..MAX_NACK_ATTEMPTS {
            assert_eq!(
                feedback.take_nack(now + NACK_RETRY_INTERVAL * u32::from(attempt), None),
                Some((7, 7))
            );
        }
        assert_eq!(
            feedback.take_nack(now + NACK_RETRY_INTERVAL * 4, None),
            None
        );
        assert_eq!(feedback.take_nack(now + NACK_TRACKING_TIMEOUT, None), None);
    }

    #[test]
    fn pause_timeout_recovery_and_stop_fail_closed() {
        let mut receiver = NvstVideoReceiver::new(config());
        assert_eq!(
            receiver.pause(),
            Some(NvstReceiveEvent::Lifecycle(NvstReceiverState::Paused))
        );
        assert!(matches!(
            receiver
                .process_datagram(peer(), &[], Instant::now())
                .as_slice(),
            [NvstReceiveEvent::Dropped(NvstDropReason::Paused)]
        ));
        assert_eq!(
            receiver.resume(),
            Some(NvstReceiveEvent::Lifecycle(NvstReceiverState::Running))
        );
        receiver.last_authenticated_packet = Some(Instant::now() - Duration::from_secs(1));
        assert!(matches!(
            receiver.poll_timeout(Instant::now()),
            Some(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::Timeout { .. }
            ))
        ));
        assert_eq!(receiver.state(), NvstReceiverState::RecoveryRequired);
        assert_eq!(
            receiver.recover(),
            Some(NvstReceiveEvent::Lifecycle(NvstReceiverState::Running))
        );
        assert_eq!(
            receiver.stop(NvstStopCause::Requested),
            Some(NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(
                NvstStopCause::Requested
            )))
        );
        assert_eq!(receiver.stop(NvstStopCause::MediaConsumerClosed), None);
        assert_eq!(
            receiver.state(),
            NvstReceiverState::Stopped(NvstStopCause::Requested),
            "the first stop cause must survive later teardown paths"
        );
        assert!(matches!(
            receiver
                .process_datagram(peer(), &[], Instant::now())
                .as_slice(),
            [NvstReceiveEvent::Dropped(NvstDropReason::Stopped)]
        ));
    }

    #[test]
    fn startup_without_authenticated_packets_times_out() {
        let mut receiver = NvstVideoReceiver::new(config());
        let feedback = receiver.config.feedback();
        let origin = receiver.timeout_origin;
        let deadline = origin + receiver.config.startup_timeout;

        assert!(!feedback.keyframe_request_pending());
        assert_eq!(
            feedback.keyframe_request_routes(deadline, origin, true, true),
            (false, false)
        );
        assert_eq!(
            receiver.poll_frame_progress(
                deadline,
                NvstFrameProgressPolicy {
                    stall: receiver.config.timeout,
                    keyframe_grace: receiver.config.timeout,
                },
            ),
            None
        );
        assert_eq!(
            receiver.poll_timeout(deadline - Duration::from_millis(1)),
            None
        );

        assert!(matches!(
            receiver.poll_timeout(deadline),
            Some(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::Timeout { .. }
            ))
        ));
        assert_eq!(receiver.state(), NvstReceiverState::RecoveryRequired);
        assert!(!feedback.keyframe_request_pending());
    }

    #[test]
    fn recovery_and_resume_start_a_fresh_media_timeout() {
        for paused in [false, true] {
            let mut receiver = NvstVideoReceiver::new(config());
            receiver.last_authenticated_packet = Some(Instant::now() - Duration::from_secs(1));
            if paused {
                receiver.pause().expect("pause running receiver");
                receiver.resume().expect("resume paused receiver");
            } else {
                receiver
                    .poll_timeout(Instant::now())
                    .expect("initial timeout");
                receiver.recover().expect("recover timed out receiver");
            }
            assert_eq!(receiver.poll_timeout(Instant::now()), None);
            assert!(matches!(
                receiver.poll_timeout(receiver.timeout_origin + receiver.config.timeout),
                Some(NvstReceiveEvent::RecoveryNeeded(
                    NvstRecovery::Timeout { .. }
                ))
            ));
        }
    }

    #[test]
    fn startup_timeout_is_optional_and_bounded_by_idle_timeout_and_maximum() {
        assert_eq!(config().startup_timeout, config().timeout);
        for milliseconds in [500, 60_000, 90_000] {
            let mut handoff = legacy_handoff();
            handoff["startupTimeoutMs"] = json!(milliseconds);
            let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
            assert_eq!(config.startup_timeout, Duration::from_millis(milliseconds));
        }
        for invalid in [
            json!(0),
            json!(499),
            json!(90_001),
            json!(-1),
            json!("60000"),
        ] {
            let mut handoff = legacy_handoff();
            handoff["startupTimeoutMs"] = invalid;
            assert!(NvstVideoConfig::from_legacy_handoff(&handoff, None).is_err());
        }
    }

    #[test]
    fn startup_grace_waits_for_firewall_without_spending_recovery_budget() {
        let mut config = config();
        config.startup_timeout = Duration::from_secs(60);
        let mut receiver = NvstVideoReceiver::new(config);
        let origin = receiver.timeout_origin;

        for seconds in [8, 16, 30, 59] {
            assert_eq!(
                receiver.poll_timeout(origin + Duration::from_secs(seconds)),
                None
            );
            assert_eq!(receiver.state(), NvstReceiverState::Running);
        }
        assert!(matches!(
            receiver.poll_timeout(origin + Duration::from_secs(60)),
            Some(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::Timeout { .. }
            ))
        ));
        assert_eq!(
            receiver.poll_timeout(origin + Duration::from_secs(61)),
            None
        );
        receiver
            .recover()
            .expect("bounded recovery after startup grace");
        assert!(matches!(
            receiver.poll_timeout(receiver.timeout_origin + receiver.config.timeout),
            Some(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::Timeout { .. }
            ))
        ));
    }

    #[test]
    fn authenticated_video_ends_startup_grace_and_keeps_idle_recovery_short() {
        let mut config = config();
        config.startup_timeout = Duration::from_secs(60);
        let packet = protect_for_test(
            &test_srtp(&config),
            build_plaintext_rtp(
                1,
                FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                1,
                &[0, 0, 1, 0x65],
            ),
            0,
        );
        let mut receiver = NvstVideoReceiver::new(config);
        let received_at = receiver.timeout_origin + Duration::from_secs(30);
        assert_eq!(receiver.poll_timeout(received_at), None);
        let events = receiver.process_datagram(peer(), &packet, received_at);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, NvstReceiveEvent::Frame(_)))
        );
        assert_eq!(receiver.poll_timeout(received_at), None);
        assert!(matches!(
            receiver.poll_timeout(received_at + receiver.config.timeout),
            Some(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::Timeout { .. }
            ))
        ));
        receiver.recover().expect("recover established stream");
        assert!(matches!(
            receiver.poll_timeout(receiver.timeout_origin + receiver.config.timeout),
            Some(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::Timeout { .. }
            ))
        ));
    }

    #[test]
    fn invalid_datagrams_do_not_extend_or_end_startup_grace() {
        let mut config = config();
        config.startup_timeout = Duration::from_secs(60);
        let mut receiver = NvstVideoReceiver::new(config);
        let origin = receiver.timeout_origin;
        for seconds in [8, 16, 30, 59] {
            let now = origin + Duration::from_secs(seconds);
            assert!(matches!(
                receiver.process_datagram(peer(), &[], now).as_slice(),
                [NvstReceiveEvent::Dropped(_)]
            ));
            assert_eq!(receiver.poll_timeout(now), None);
        }
        assert!(matches!(
            receiver.poll_timeout(origin + Duration::from_secs(60)),
            Some(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::Timeout { .. }
            ))
        ));
    }

    #[test]
    fn resume_does_not_regrant_startup_grace() {
        let mut config = config();
        config.startup_timeout = Duration::from_secs(60);
        let mut receiver = NvstVideoReceiver::new(config);
        receiver.pause().expect("pause during startup");
        receiver.resume().expect("resume during startup");
        assert!(matches!(
            receiver.poll_timeout(receiver.timeout_origin + receiver.config.timeout),
            Some(NvstReceiveEvent::RecoveryNeeded(
                NvstRecovery::Timeout { .. }
            ))
        ));
    }

    #[test]
    fn video_peer_range_handoff_is_bounded_and_defaults_to_one_port() {
        let mut handoff = legacy_handoff();
        let single = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
        assert_eq!(single.video_peer_ports(), 5004..=5004);
        for end in [5004, 5005, 5019] {
            handoff["videoPeerPortEnd"] = json!(end);
            let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
            assert_eq!(config.video_peer_ports(), 5004..=end);
        }
        for invalid in [
            json!(0),
            json!(5003),
            json!(5020),
            json!(65536),
            json!(-1),
            json!("5005"),
        ] {
            handoff["videoPeerPortEnd"] = invalid;
            assert!(NvstVideoConfig::from_legacy_handoff(&handoff, None).is_err());
        }
        handoff["videoPeerPort"] = json!(65535);
        handoff["videoPeerPortEnd"] = json!(65535);
        assert!(NvstVideoConfig::from_legacy_handoff(&handoff, None).is_ok());
    }

    #[test]
    fn video_peer_range_preserves_source_authentication_and_replay_checks() {
        let mut handoff = legacy_handoff();
        handoff["videoPeerPortEnd"] = json!(5005);
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
        let packet = protect_for_test(
            &test_srtp(&config),
            build_plaintext_rtp(
                1,
                FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                1,
                &[0, 0, 1, 0x65],
            ),
            0,
        );
        let mut receiver = NvstVideoReceiver::new(config);
        for source in [
            SocketAddr::new(peer().ip(), 5003),
            SocketAddr::new(peer().ip(), 5006),
            "192.0.2.21:5005".parse().unwrap(),
        ] {
            assert!(matches!(
                receiver
                    .process_datagram(source, &packet, Instant::now())
                    .as_slice(),
                [NvstReceiveEvent::Dropped(
                    NvstDropReason::UnexpectedSource { .. }
                )]
            ));
        }
        let alternate = SocketAddr::new(peer().ip(), 5005);
        let mut corrupted = packet.clone();
        *corrupted.last_mut().unwrap() ^= 1;
        assert!(matches!(
            receiver
                .process_datagram(alternate, &corrupted, Instant::now())
                .as_slice(),
            [NvstReceiveEvent::Dropped(
                NvstDropReason::AuthenticationFailed
            )]
        ));
        assert!(matches!(
            receiver
                .process_datagram(alternate, &packet, Instant::now())
                .as_slice(),
            [NvstReceiveEvent::Frame(_)]
        ));
        assert!(matches!(
            receiver
                .process_datagram(peer(), &packet, Instant::now())
                .as_slice(),
            [NvstReceiveEvent::Dropped(NvstDropReason::ReplayRejected)]
        ));
    }

    #[test]
    fn mjolnir_punches_negotiated_ports_before_receiving_video_at_normal_and_vpn_sizes() {
        let _ports = PREFERRED_NVST_PORTS.lock().unwrap();
        for packet_size in [1280, 1232] {
            for use_second_port in [false, true] {
                let (second, first) = reserve_nvst_socket_pair().expect("server port pair");
                let first_port = first.local_addr().unwrap().port();
                let second_port = second.local_addr().unwrap().port();
                let server = if use_second_port { &second } else { &first };
                first
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                server
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let client = UdpSocket::bind("127.0.0.1:0").unwrap();
                let mut handoff = legacy_handoff();
                handoff["clientUdpPort"] = json!(client.local_addr().unwrap().port());
                handoff["videoPeerIp"] = json!("127.0.0.1");
                handoff["videoPeerPort"] = json!(first_port);
                if use_second_port {
                    handoff["videoPeerPortEnd"] = json!(second_port);
                }
                handoff["packetSize"] = json!(packet_size);
                let mut config = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
                config.stun_credentials = Some(stun_credentials());
                config.ping_payload = b"setup-ping".to_vec();
                let feedback = config.feedback();
                let packet = protect_for_test(
                    &test_srtp(&config),
                    build_plaintext_rtp(
                        1,
                        FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                        42,
                        &[0, 0, 1, 0x65],
                    ),
                    0,
                );
                let (media_consumer, media_receiver) = mpsc::sync_channel(1);
                let (event_sender, _event_receiver) = mpsc::channel();
                let session =
                    spawn_nvst_mjolnir_receiver(client, config, media_consumer, event_sender)
                        .unwrap();
                let mut datagram = [0_u8; 512];
                let (length, client_address) = first
                    .recv_from(&mut datagram)
                    .expect("NAT probe to first server port");
                let (_, username) =
                    find_stun_attribute(&datagram[..length], STUN_ATTR_USERNAME).unwrap();
                assert_eq!(username, b"setup-ping:loc1");
                assert!(valid_stun_fingerprint(&datagram[..length]));
                assert!(valid_stun_message_integrity(
                    &datagram[..length],
                    stun_credentials().remote_password.as_bytes()
                ));
                let transaction_id = [0x11; 12];
                let request = build_authenticated_stun_packet(
                    STUN_BINDING_REQUEST,
                    &transaction_id,
                    stun_credentials().local_password.as_bytes(),
                    &[(STUN_ATTR_USERNAME, b"loc1:remote01".to_vec())],
                );
                server.send_to(&request, client_address).unwrap();
                let deadline = Instant::now() + Duration::from_secs(2);
                loop {
                    assert!(Instant::now() < deadline, "STUN reply from negotiated port");
                    let (length, source) = server.recv_from(&mut datagram).unwrap();
                    assert_eq!(source, client_address);
                    if datagram[..2] == STUN_BINDING_SUCCESS_RESPONSE.to_be_bytes() {
                        assert_eq!(&datagram[8..20], &transaction_id);
                        assert!(valid_stun_fingerprint(&datagram[..length]));
                        assert!(valid_stun_message_integrity(
                            &datagram[..length],
                            stun_credentials().local_password.as_bytes()
                        ));
                        break;
                    }
                }
                server.send_to(&packet, client_address).unwrap();
                let frame = media_receiver
                    .recv_timeout(Duration::from_secs(2))
                    .expect("authenticated video from punched port");
                assert_eq!(frame.frame_index, Some(42));
                assert!(frame.keyframe);
                session.stop();
                assert_eq!(feedback.socket_receive_bytes(), packet.len() as u64);
            }
        }
    }

    #[test]
    fn bundle_keepalives_do_not_claim_the_video_routing_identity() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let bundle = UdpSocket::bind("127.0.0.1:0").unwrap();
        let video = UdpSocket::bind("127.0.0.1:0").unwrap();
        let bundle_address = bundle.local_addr().unwrap();
        let video_address = video.local_addr().unwrap();
        let mut remote = create_nvst_bundle_rtc(&server).unwrap();
        let mut config = config();
        config.client_udp_port = bundle_address.port();
        config.mjolnir_udp_port = Some(video_address.port());
        config.video_peer = server.local_addr().unwrap();
        config.remote_dtls_fingerprint =
            Some(nvst_local_bundle_identity(&mut remote).dtls_fingerprint);
        config.stun_credentials = Some(stun_credentials());
        config.ping_payload = b"setup-ping".to_vec();
        let packet = protect_for_test(
            &test_srtp(&config),
            build_plaintext_rtp(
                1,
                FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                42,
                &[0, 0, 1, 0x65],
            ),
            0,
        );
        let (media_consumer, media_receiver) = mpsc::sync_channel(1);
        let (event_sender, _event_receiver) = mpsc::channel();
        let bundle_session = spawn_nvst_udp_receiver_with_socket(
            config.clone(),
            media_consumer.clone(),
            event_sender.clone(),
            Some(bundle),
            None,
            Arc::new(HidRuntime::new()),
            None,
        )
        .unwrap();
        let video_session =
            spawn_nvst_mjolnir_receiver(video, config, media_consumer, event_sender).unwrap();
        let mut datagram = [0_u8; 2048];
        let mut bundle_keepalives = 0;
        let mut bundle_ice_checks = 0;
        let mut video_keepalives = 0;
        let deadline = Instant::now() + Duration::from_secs(2);
        while bundle_keepalives < 3 || bundle_ice_checks < 3 || video_keepalives < 3 {
            assert!(
                Instant::now() < deadline,
                "both socket roles must send probes"
            );
            let (length, source) = server.recv_from(&mut datagram).unwrap();
            let packet = &datagram[..length];
            assert!(valid_stun_fingerprint(packet));
            assert!(valid_stun_message_integrity(
                packet,
                stun_credentials().remote_password.as_bytes()
            ));
            let (_, username) = find_stun_attribute(packet, STUN_ATTR_USERNAME).unwrap();
            if source == video_address {
                assert_eq!(username, b"setup-ping:loc1");
                video_keepalives += 1;
            } else {
                assert_eq!(source, bundle_address);
                assert_ne!(username, b"setup-ping:loc1", "bundle must not claim video");
                match username {
                    b"remote01:loc1" => bundle_ice_checks += 1,
                    b"PING:loc1" => bundle_keepalives += 1,
                    _ => panic!("unexpected bundle probe identity"),
                }
            }
        }
        server.send_to(&packet, video_address).unwrap();
        let frame = media_receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(frame.frame_index, Some(42));
        assert!(frame.keyframe);
        video_session.stop();
        bundle_session.stop();
    }

    fn unified_bundle_frame(unified_socket: bool) -> Option<u32> {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let bundle = UdpSocket::bind("127.0.0.1:0").unwrap();
        let bundle_address = bundle.local_addr().unwrap();
        let mut remote = create_nvst_bundle_rtc(&server).unwrap();
        let mut config = config();
        config.client_udp_port = bundle_address.port();
        config.mjolnir_udp_port = None;
        config.unified_socket = unified_socket;
        config.video_peer = server.local_addr().unwrap();
        config.remote_dtls_fingerprint =
            Some(nvst_local_bundle_identity(&mut remote).dtls_fingerprint);
        config.stun_credentials = Some(stun_credentials());
        let packet = protect_for_test(
            &test_srtp(&config),
            build_plaintext_rtp(
                1,
                FLAG_SOF | FLAG_EOF | FLAG_CONTAINS_PIC_DATA,
                42,
                &[0, 0, 1, 0x65],
            ),
            0,
        );
        let (media_consumer, media_receiver) = mpsc::sync_channel(1);
        let (event_sender, _event_receiver) = mpsc::channel();
        let bundle_session = spawn_nvst_udp_receiver_with_socket(
            config,
            media_consumer,
            event_sender,
            Some(bundle),
            None,
            Arc::new(HidRuntime::new()),
            None,
        )
        .unwrap();
        server.send_to(&packet, bundle_address).unwrap();
        let frame = media_receiver
            .recv_timeout(Duration::from_millis(500))
            .ok()
            .and_then(|frame| frame.frame_index);
        bundle_session.stop();
        frame
    }

    #[test]
    fn unified_socket_bundle_demuxes_raw_mjolnir_video() {
        assert_eq!(unified_bundle_frame(true), Some(42));
        assert_eq!(unified_bundle_frame(false), None);
    }

    #[test]
    fn unified_socket_handoff_rejects_a_dedicated_video_socket() {
        let mut handoff = legacy_handoff();
        handoff["unifiedSocket"] = json!(true);
        handoff["mjolnirUdpPort"] = json!(49005);
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::OutOfRange {
                field: "unifiedSocket"
            })
        ));
        handoff["mjolnirUdpPort"] = Value::Null;
        let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
        assert!(config.unified_socket);
        assert_eq!(config.mjolnir_udp_port(), None);
        assert!(config.carries_mjolnir_video());
        handoff["unifiedSocket"] = json!(false);
        let bundle_only = NvstVideoConfig::from_legacy_handoff(&handoff, None).unwrap();
        assert!(!bundle_only.carries_mjolnir_video());
        handoff["unifiedSocket"] = json!(true);
        handoff["unifiedSocket"] = json!("yes");
        assert!(matches!(
            NvstVideoConfig::from_legacy_handoff(&handoff, None),
            Err(NvstConfigError::InvalidFieldType {
                field: "unifiedSocket",
                ..
            })
        ));
    }

    fn play_gate_loopback(accept_play: bool) {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server
            .set_read_timeout(Some(Duration::from_millis(10)))
            .unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client_addr = client.local_addr().unwrap();
        let server_addr = server.local_addr().unwrap();
        let mut client_rtc = create_nvst_bundle_rtc(&client).unwrap();
        let mut server_rtc = create_nvst_bundle_rtc(&server).unwrap();
        let client_identity = nvst_local_bundle_identity(&mut client_rtc);
        let server_identity = nvst_local_bundle_identity(&mut server_rtc);
        let credentials = stun_credentials();
        server_rtc
            .add_local_candidate(Candidate::host(logical_ice_addr(server_addr, 2), "udp").unwrap());
        server_rtc.add_remote_candidate(
            Candidate::host(logical_ice_addr(client_addr, 1), "udp").unwrap(),
        );
        {
            let mut api = server_rtc.direct_api();
            api.set_ice_controlling(false);
            api.set_local_ice_credentials(IceCreds {
                ufrag: credentials.remote_username_fragment.clone(),
                pass: credentials.remote_password.clone(),
            });
            api.set_remote_ice_credentials(IceCreds {
                ufrag: credentials.local_username_fragment.clone(),
                pass: credentials.local_password.clone(),
            });
            api.set_remote_fingerprint(
                parse_nvst_fingerprint(&client_identity.dtls_fingerprint).unwrap(),
            );
            api.start_dtls(false).unwrap();
        }
        let mut config = config();
        config.client_udp_port = client_addr.port();
        config.video_peer = server_addr;
        config.remote_dtls_fingerprint = Some(server_identity.dtls_fingerprint);
        config.stun_credentials = Some(credentials);
        let feedback = config.feedback();
        assert!(!feedback.authenticated_transport_ready());
        let (media_consumer, _media_receiver) = mpsc::sync_channel(1);
        let (event_sender, event_receiver) = mpsc::channel();
        let (play_sender, play_receiver) = mpsc::sync_channel(1);
        let session = spawn_nvst_udp_receiver_with_socket(
            config,
            media_consumer,
            event_sender,
            Some(client),
            Some(client_rtc),
            Arc::new(HidRuntime::new()),
            Some(play_receiver),
        )
        .unwrap();

        let mut version_sent = false;
        let mut app_messages = Vec::new();
        let mut input_ready = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut packet = [0_u8; 65_536];
        while Instant::now() < deadline {
            let now = Instant::now();
            if let Ok((length, source)) = server.recv_from(&mut packet) {
                assert_eq!(source, client_addr);
                if !looks_like_stun(&packet[..length])
                    || find_stun_attribute(&packet[..length], STUN_ATTR_PRIORITY).is_some()
                {
                    server_rtc
                        .handle_input(Input::Receive(
                            now,
                            Receive {
                                proto: RtcProtocol::Udp,
                                source: logical_ice_addr(client_addr, 1),
                                destination: logical_ice_addr(server_addr, 2),
                                contents: packet[..length].try_into().unwrap(),
                            },
                        ))
                        .unwrap();
                }
            }
            server_rtc.handle_input(Input::Timeout(now)).unwrap();
            loop {
                match server_rtc.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(transmit) => {
                        server.send_to(&transmit.contents, client_addr).unwrap();
                    }
                    Output::Event(Event::Connected) => server_rtc.direct_api().start_sctp(false),
                    Output::Event(Event::ChannelOpen(id, label))
                        if label == "control_channel_reliable" =>
                    {
                        version_sent = server_rtc
                            .channel(id)
                            .unwrap()
                            .write(true, &[0x0e, 0x02, 0x02, 0x00])
                            .unwrap();
                    }
                    Output::Event(Event::ChannelData(data)) => app_messages.push(data.data),
                    _ => {}
                }
            }
            while let Ok(event) = event_receiver.try_recv() {
                if matches!(event, NvstReceiveEvent::InputReady(2)) {
                    input_ready = true;
                }
            }
            if version_sent {
                break;
            }
        }
        assert!(version_sent, "SCTP version exchange must precede PLAY");
        assert!(
            feedback.authenticated_transport_ready(),
            "DTLS readiness must precede PLAY"
        );
        assert!(
            feedback.video_timeout_origin(Instant::now()).is_none(),
            "DTLS readiness must not start the video watchdog before PLAY"
        );
        let until = Instant::now() + Duration::from_millis(300);
        while Instant::now() < until {
            let now = Instant::now();
            if let Ok((length, _)) = server.recv_from(&mut packet) {
                if !looks_like_stun(&packet[..length]) && !looks_like_dtls(&packet[..length]) {
                    server_rtc
                        .handle_input(Input::Receive(
                            now,
                            Receive {
                                proto: RtcProtocol::Udp,
                                source: logical_ice_addr(client_addr, 1),
                                destination: logical_ice_addr(server_addr, 2),
                                contents: packet[..length].try_into().unwrap(),
                            },
                        ))
                        .unwrap();
                }
            }
            server_rtc.handle_input(Input::Timeout(now)).unwrap();
            loop {
                match server_rtc.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(transmit) => {
                        server.send_to(&transmit.contents, client_addr).unwrap();
                    }
                    Output::Event(Event::ChannelData(data)) => app_messages.push(data.data),
                    _ => {}
                }
            }
            while let Ok(event) = event_receiver.try_recv() {
                assert!(!matches!(event, NvstReceiveEvent::InputReady(_)));
            }
        }
        assert!(app_messages.is_empty(), "application data preceded PLAY");
        assert!(!input_ready, "input-ready event preceded PLAY");
        assert!(!session.input_ready.load(Ordering::Acquire));
        if accept_play {
            play_sender.try_send(()).unwrap();
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until && (!input_ready || app_messages.is_empty()) {
                let now = Instant::now();
                if let Ok((length, _)) = server.recv_from(&mut packet)
                    && !looks_like_stun(&packet[..length])
                {
                    server_rtc
                        .handle_input(Input::Receive(
                            now,
                            Receive {
                                proto: RtcProtocol::Udp,
                                source: logical_ice_addr(client_addr, 1),
                                destination: logical_ice_addr(server_addr, 2),
                                contents: packet[..length].try_into().unwrap(),
                            },
                        ))
                        .unwrap();
                }
                server_rtc.handle_input(Input::Timeout(now)).unwrap();
                loop {
                    match server_rtc.poll_output().unwrap() {
                        Output::Timeout(_) => break,
                        Output::Transmit(transmit) => {
                            server.send_to(&transmit.contents, client_addr).unwrap();
                        }
                        Output::Event(Event::ChannelData(data)) => app_messages.push(data.data),
                        _ => {}
                    }
                }
                while let Ok(event) = event_receiver.try_recv() {
                    input_ready |= matches!(event, NvstReceiveEvent::InputReady(2));
                }
            }
            assert!(input_ready, "accepted PLAY must publish input readiness");
            assert!(
                feedback.video_timeout_origin(Instant::now()).is_some(),
                "accepted PLAY must start the shared video watchdog clock"
            );
            assert!(
                !app_messages.is_empty(),
                "accepted PLAY must send activation"
            );
        } else {
            drop(play_sender);
            let until = Instant::now() + Duration::from_secs(1);
            let mut stopped = false;
            while Instant::now() < until {
                if let Ok(event) = event_receiver.recv_timeout(Duration::from_millis(50)) {
                    stopped |= matches!(
                        event,
                        NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(
                            NvstStopCause::UpstreamGateClosed
                        ))
                    );
                    assert!(!matches!(event, NvstReceiveEvent::InputReady(_)));
                    if stopped {
                        break;
                    }
                }
            }
            assert!(stopped, "failed PLAY must stop the bundle worker");
            assert!(!session.input_ready.load(Ordering::Acquire));
            assert!(app_messages.is_empty());
        }
        session.stop();
    }

    #[test]
    fn delayed_play_gates_sctp_application_messages_and_input_activation() {
        play_gate_loopback(true);
    }

    #[test]
    fn failed_play_closes_the_gate_without_input_activation() {
        play_gate_loopback(false);
    }

    #[test]
    fn udp_receiver_repeats_the_negotiated_ping_before_media_arrives() {
        let server = UdpSocket::bind("127.0.0.1:0").expect("server socket");
        server
            .set_read_timeout(Some(Duration::from_millis(250)))
            .expect("server timeout");
        let client_reservation = UdpSocket::bind("127.0.0.1:0").expect("client reservation");
        let client_port = client_reservation
            .local_addr()
            .expect("client address")
            .port();
        let mut config = config();
        config.client_udp_port = client_port;
        config.video_peer = server.local_addr().expect("server address");
        config.ping_payload = b"negotiated-ping".to_vec();
        let (media_consumer, _media_receiver) = mpsc::sync_channel(1);
        let (event_sender, _event_receiver) = mpsc::channel();
        // Keep the reservation alive: parallel socket tests can otherwise claim
        // this ephemeral port between the probe and the receiver's bind.
        let session = spawn_nvst_udp_receiver_with_socket(
            config,
            media_consumer,
            event_sender,
            Some(client_reservation),
            None,
            Arc::new(HidRuntime::new()),
            None,
        )
        .expect("UDP receiver");

        let mut datagram = [0_u8; 64];
        let (first_len, _) = server.recv_from(&mut datagram).expect("first ping");
        assert_eq!(&datagram[..first_len], b"negotiated-ping");
        let (second_len, _) = server.recv_from(&mut datagram).expect("repeated ping");
        assert_eq!(&datagram[..second_len], b"negotiated-ping");

        session.stop();
    }

    #[test]
    fn mjolnir_receiver_sends_only_version_six_stun_with_the_setup_identity() {
        let server = UdpSocket::bind("127.0.0.1:0").expect("server socket");
        server
            .set_read_timeout(Some(Duration::from_millis(250)))
            .expect("server timeout");
        let client = UdpSocket::bind("127.0.0.1:0").expect("client socket");

        let mut config = config();
        config.client_udp_port = client.local_addr().expect("client address").port();
        config.video_peer = server.local_addr().expect("server address");
        config.ping_payload = b"setup-ping".to_vec();
        config.stun_credentials = Some(stun_credentials());
        let (media_consumer, _media_receiver) = mpsc::sync_channel(1);
        let (event_sender, _event_receiver) = mpsc::channel();
        let session = spawn_nvst_mjolnir_receiver(client, config, media_consumer, event_sender)
            .expect("Mjolnir receiver");

        let mut datagram = [0_u8; 512];
        let (setup_len, _) = server
            .recv_from(&mut datagram)
            .expect("SETUP identity probe");
        let (_, setup_username) =
            find_stun_attribute(&datagram[..setup_len], STUN_ATTR_USERNAME).expect("USERNAME");
        assert_eq!(setup_username, b"setup-ping:loc1");

        let (repeated_len, _) = server
            .recv_from(&mut datagram)
            .expect("repeated SETUP identity probe");
        let (_, repeated_username) =
            find_stun_attribute(&datagram[..repeated_len], STUN_ATTR_USERNAME).expect("USERNAME");
        assert_eq!(repeated_username, b"setup-ping:loc1");

        session.stop();
    }

    #[test]
    fn video_natt_targets_first_port_while_media_accepts_the_range() {
        for authenticated in [false, true] {
            let (first, second) = (0..64)
                .find_map(|_| {
                    let first = UdpSocket::bind("127.0.0.1:0").ok()?;
                    let next = first.local_addr().ok()?.port().checked_add(1)?;
                    let second = UdpSocket::bind(("127.0.0.1", next)).ok()?;
                    Some((first, second))
                })
                .expect("consecutive UDP ports");
            first
                .set_read_timeout(Some(Duration::from_millis(250)))
                .unwrap();
            second
                .set_read_timeout(Some(Duration::from_millis(100)))
                .unwrap();
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            let mut config = config();
            config.client_udp_port = client.local_addr().unwrap().port();
            config.video_peer = first.local_addr().unwrap();
            config.video_peer_port_end = Some(second.local_addr().unwrap().port());
            config.ping_payload = b"setup-ping".to_vec();
            config.stun_credentials = authenticated.then(stun_credentials);
            assert!(config.accepts_video_source(second.local_addr().unwrap()));
            let (media_consumer, _media_receiver) = mpsc::sync_channel(1);
            let (event_sender, _event_receiver) = mpsc::channel();
            let session =
                spawn_nvst_mjolnir_receiver(client, config, media_consumer, event_sender).unwrap();

            let mut datagram = [0_u8; 512];
            let (length, _) = first.recv_from(&mut datagram).expect("first port NATT");
            if authenticated {
                let (_, username) = find_stun_attribute(&datagram[..length], STUN_ATTR_USERNAME)
                    .expect("NATT identity");
                assert_eq!(username, b"setup-ping:loc1");
            } else {
                assert_eq!(&datagram[..length], b"setup-ping");
            }
            assert!(
                second.recv_from(&mut datagram).is_err(),
                "no NATT to later ports"
            );
            session.stop();
        }
    }

    #[test]
    fn h264_frame_queue_is_bounded_and_prefers_current_frames() {
        let mut queue = BoundedFrameQueue::new(2);
        for frame_index in 1..=3 {
            queue.push(EncodedVideoAccessUnit {
                sender_timing: None,
                codec: NvstVideoCodec::H264,
                timestamp: frame_index,
                frame_index,
                first_stream_packet_index: frame_index,
                frame_type: None,
                keyframe: false,
                contiguous: true,
                bytes: vec![frame_index as u8],
            });
        }
        assert_eq!(queue.dropped_frames(), 1);
        assert_eq!(queue.pop().expect("frame").frame_index, 2);
        assert_eq!(queue.pop().expect("frame").frame_index, 3);
    }

    fn hex_bytes(value: &str) -> Vec<u8> {
        value
            .as_bytes()
            .chunks(2)
            .map(|chunk| {
                u8::from_str_radix(std::str::from_utf8(chunk).expect("hex"), 16).expect("hex")
            })
            .collect()
    }
}

/// In-process bounded queue for callers that drive `NvstVideoReceiver` directly rather than
/// using the UDP worker. It drops the oldest frame to keep interactive latency bounded.
#[derive(Debug)]
pub struct BoundedFrameQueue {
    frames: VecDeque<EncodedVideoAccessUnit>,
    capacity: usize,
    dropped_frames: u64,
}

impl BoundedFrameQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            frames: VecDeque::with_capacity(capacity),
            capacity: capacity.max(1),
            dropped_frames: 0,
        }
    }

    pub fn push(&mut self, frame: EncodedVideoAccessUnit) {
        if self.frames.len() == self.capacity {
            let _ = self.frames.pop_front();
            self.dropped_frames += 1;
        }
        self.frames.push_back(frame);
    }

    pub fn pop(&mut self) -> Option<EncodedVideoAccessUnit> {
        self.frames.pop_front()
    }

    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }
}
