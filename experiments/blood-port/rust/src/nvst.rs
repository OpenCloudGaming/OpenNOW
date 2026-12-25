//! The plaintext video receive path: shipped functions from `nvst.rs` behind the same driver as
//! `blood/nvst/path.blood`.
//!
//!     nvst parity CASES        print every event for every trace in CASES
//!     nvst bench TRACE N       time N passes over the first trace in TRACE

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::hint::black_box;
use std::io::Write as _;
use std::net::SocketAddr;
#[cfg(not(feature = "same-shape"))]
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[allow(dead_code, unused_macros, clippy::all)]
mod shipped {
    use super::*;

    // The first-payload and deferred-repair diagnostics are off on both sides.
    macro_rules! eprintln {
        ($($arg:tt)*) => {
            if false {
                std::eprintln!($($arg)*)
            }
        };
    }

    impl NvstVideoCodec {
        const fn label(self) -> &'static str {
            match self {
                Self::H264 => "H264",
                Self::H265 => "H265",
                Self::Av1 => "AV1",
            }
        }
    }

    #[cfg(feature = "same-shape")]
    struct Gf256Tables {
        exponent: [u8; 512],
        logarithm: [u8; 256],
    }

    #[cfg(feature = "same-shape")]
    fn gf256_tables() -> &'static Gf256Tables {
        const fn build() -> Gf256Tables {
            let mut exponent = [0_u8; 512];
            let mut logarithm = [0_u8; 256];
            let mut value = 1_u16;
            let mut power = 0;
            while power < 255 {
                exponent[power] = value as u8;
                logarithm[value as usize] = power as u8;
                value <<= 1;
                if value & 0x100 != 0 {
                    value ^= 0x11d;
                }
                power += 1;
            }
            while power < 512 {
                exponent[power] = exponent[power - 255];
                power += 1;
            }
            Gf256Tables { exponent, logarithm }
        }
        static TABLES: Gf256Tables = build();
        &TABLES
    }

    #[cfg(feature = "same-shape")]
    fn find_annex_b_start_code(bytes: &[u8]) -> Option<(usize, usize)> {
        let mut at = 0;
        while at + 3 <= bytes.len() {
            if bytes[at] == 0 && bytes[at + 1] == 0 {
                if bytes[at + 2] == 1 {
                    return Some((at, 3));
                }
                if bytes[at + 2] == 0 && at + 3 < bytes.len() && bytes[at + 3] == 1 {
                    return Some((at, 4));
                }
            }
            at += 1;
        }
        None
    }

    include!(concat!(env!("OUT_DIR"), "/nvst_items.rs"));

    pub enum Event {
        Frame(EncodedVideoAccessUnit),
        Dropped(NvstDropReason),
        Recovery(u64, u64),
        Nack(u64, u64),
    }

    pub struct VideoPath {
        reorder: RtpReorderBuffer,
        fec_reorder: FecReorderBuffer,
        assembler: VideoAccessUnitAssembler,
        last_stream_packet_index: Option<u32>,
        pub fec_repaired: u64,
    }

    impl VideoPath {
        pub fn new(codec: NvstVideoCodec, packet_size: usize, window: usize, max_au: usize) -> Self {
            Self {
                reorder: RtpReorderBuffer::new(window),
                fec_reorder: FecReorderBuffer::new(packet_size),
                assembler: VideoAccessUnitAssembler::new(codec, max_au),
                last_stream_packet_index: None,
                fec_repaired: 0,
            }
        }

        pub fn push(&mut self, index: u64, datagram: &[u8], now: Instant, events: &mut Vec<Event>) {
            let header = match RtpHeader::parse(datagram) {
                Ok(header) => header,
                Err(error) => {
                    events.push(Event::Dropped(NvstDropReason::MalformedRtp(error)));
                    return;
                }
            };
            let packet = RtpPacket {
                index,
                header,
                plaintext: datagram.to_vec(),
                origin: RtpPacketOrigin::Authenticated,
            };
            if let Some(layout) = FecPacketLayout::from_packet(&packet) {
                let result = self.fec_reorder.push(packet, layout, now);
                if layout.shard_index < layout.data_shards
                    && matches!(result.dropped, Some(NvstDropReason::Unsupported(_)))
                {
                    self.invalidate_picture();
                }
                self.consume_fec_result(result, now, events);
            } else {
                let result = self.reorder.push(packet, now);
                self.consume_reorder_result(result, events);
            }
        }

        pub fn poll(&mut self, now: Instant, events: &mut Vec<Event>) {
            let plain = self.reorder.poll_deadline(now);
            self.consume_reorder_result(plain, events);
            let fec = self.fec_reorder.poll_deadline(now);
            self.consume_fec_result(fec, now, events);
        }

        fn invalidate_picture(&mut self) {
            self.assembler.reset();
            self.last_stream_packet_index = None;
        }

        fn consume_fec_result(&mut self, mut result: ReorderResult, now: Instant, events: &mut Vec<Event>) {
            loop {
                let progressed = result.recovery.is_some() || !result.ready.is_empty();
                self.consume_reorder_result(result, events);
                if !progressed {
                    return;
                }
                result = self.fec_reorder.poll_deadline(now);
            }
        }

        fn consume_reorder_result(&mut self, result: ReorderResult, events: &mut Vec<Event>) {
            self.fec_repaired += result.fec_repaired as u64;
            for (first, last) in result.nack.into_iter().chain(result.later_nacks) {
                events.push(Event::Nack(first, last));
            }
            if let Some(reason) = result.dropped {
                events.push(Event::Dropped(reason));
            }
            if let Some(NvstRecovery::PacketGap { first_missing_index, last_missing_index }) = result.recovery {
                self.invalidate_picture();
                events.push(Event::Recovery(first_missing_index, last_missing_index));
            }
            for packet in result.ready {
                match self.assemble(&packet, events) {
                    Ok(Some(unit)) => events.push(Event::Frame(unit)),
                    Ok(None) => {}
                    Err(reason) => {
                        self.invalidate_picture();
                        events.push(Event::Dropped(reason));
                    }
                }
            }
        }

        fn assemble(
            &mut self,
            packet: &RtpPacket,
            events: &mut Vec<Event>,
        ) -> Result<Option<EncodedVideoAccessUnit>, NvstDropReason> {
            let payload = packet.header.payload(&packet.plaintext).map_err(NvstDropReason::MalformedRtp)?;
            let (mut video, media) =
                NvVideoPacket::parse(&packet.header, payload).map_err(NvstDropReason::MalformedRtp)?;
            if packet.origin == RtpPacketOrigin::RecoveredData {
                video.is_fec = false;
            }
            if video.is_fec {
                events.push(Event::Dropped(NvstDropReason::Unsupported(NvstUnsupportedFeature::FecRepair)));
                return Ok(None);
            }
            let start = video.is_start_of_frame();
            if start && self.assembler.current_frame.is_some_and(|current| current != video.frame_index) {
                self.invalidate_picture();
                events.push(Event::Dropped(NvstDropReason::FrameDiscontinuity));
            }
            if !start
                && self.assembler.current_frame == Some(video.frame_index)
                && self.last_stream_packet_index.is_some_and(|last| {
                    last.wrapping_add(1) & STREAM_PACKET_INDEX_MASK != video.stream_packet_index
                })
            {
                return Err(NvstDropReason::FrameDiscontinuity);
            }
            self.last_stream_packet_index = Some(video.stream_packet_index);
            self.assembler.push(video, packet.header.timestamp, media)
        }
    }
}

use shipped::*;

struct Record {
    index: u64,
    at_ns: u64,
    /// `None` is a timer poll.
    datagram: Option<std::ops::Range<usize>>,
}

struct Trace {
    codec: NvstVideoCodec,
    max_au: usize,
    packet_size: usize,
    window: usize,
    records: Vec<Record>,
}

fn read_trace(bytes: &[u8], at: &mut usize) -> Trace {
    let u32_at = |at: &mut usize| {
        let value = u32::from_le_bytes(bytes[*at..*at + 4].try_into().unwrap());
        *at += 4;
        value
    };
    let codec = match u32_at(at) {
        0 => NvstVideoCodec::H264,
        1 => NvstVideoCodec::H265,
        _ => NvstVideoCodec::Av1,
    };
    let max_au = u32_at(at) as usize;
    let packet_size = u32_at(at) as usize;
    let window = u32_at(at) as usize;
    let count = u32_at(at);
    let mut records = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let index = u64::from_le_bytes(bytes[*at..*at + 8].try_into().unwrap());
        let at_ns = u64::from_le_bytes(bytes[*at + 8..*at + 16].try_into().unwrap());
        *at += 16;
        let len = u32_at(at);
        let datagram = (len != u32::MAX).then(|| {
            let start = *at;
            *at += len as usize;
            start..*at
        });
        records.push(Record { index, at_ns, datagram });
    }
    Trace { codec, max_au, packet_size, window, records }
}

fn run(trace: &Trace, bytes: &[u8], origin: Instant, mut each: impl FnMut(&Event)) -> u64 {
    let mut path = VideoPath::new(trace.codec, trace.packet_size, trace.window, trace.max_au);
    let mut events = Vec::new();
    for record in &trace.records {
        let now = origin + Duration::from_nanos(record.at_ns);
        match &record.datagram {
            Some(range) => path.push(record.index, &bytes[range.clone()], now, &mut events),
            None => path.poll(now, &mut events),
        }
        for event in &events {
            each(event);
        }
        events.clear();
    }
    path.fec_repaired
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn rtp_error(error: &RtpParseError) -> &'static str {
    match error {
        RtpParseError::TooShort => "TooShort",
        RtpParseError::InvalidVersion => "InvalidVersion",
        RtpParseError::InvalidCsrcLength => "InvalidCsrcLength",
        RtpParseError::InvalidExtensionLength => "InvalidExtensionLength",
        RtpParseError::InvalidPadding => "InvalidPadding",
        RtpParseError::MissingNvVideoHeader => "MissingNvVideoHeader",
        RtpParseError::MissingAuthenticationTag => unreachable!(),
    }
}

fn describe(event: &Event, out: &mut String) {
    let optional = |value: Option<u64>| value.map_or_else(|| "-".to_owned(), |value| value.to_string());
    match event {
        Event::Nack(first, last) => writeln!(out, "N {first} {last}"),
        Event::Recovery(first, last) => writeln!(out, "R {first} {last}"),
        Event::Frame(unit) => {
            let kind = match unit.frame_type {
                None => "-".to_owned(),
                Some(NvstFrameType::P) => "P".into(),
                Some(NvstFrameType::I) => "I".into(),
                Some(NvstFrameType::Header) => "Header".into(),
                Some(NvstFrameType::IntraRefresh) => "IntraRefresh".into(),
                Some(NvstFrameType::RefPicI) => "RefPicI".into(),
                Some(NvstFrameType::NonRefP) => "NonRefP".into(),
                Some(NvstFrameType::Unknown(value)) => format!("Unknown{value}"),
            };
            writeln!(
                out,
                "F {} {} {} {kind} {} {} {} {} {} {:016x}",
                unit.timestamp,
                unit.frame_index,
                unit.first_stream_packet_index,
                optional(unit.sender_timing.map(|timing| timing.capture_time_us.into())),
                optional(unit.sender_timing.and_then(|timing| timing.sender_paced).map(u64::from)),
                optional(unit.sender_timing.and_then(|timing| timing.presentation_time_us)),
                unit.keyframe,
                unit.bytes.len(),
                fnv1a(&unit.bytes),
            )
        }
        Event::Dropped(reason) => match reason {
            NvstDropReason::MalformedRtp(error) => writeln!(out, "D MalformedRtp {}", rtp_error(error)),
            NvstDropReason::StaleRtpPacket { index } => writeln!(out, "D StaleRtpPacket {index}"),
            NvstDropReason::DuplicateRtpPacket { index } => writeln!(out, "D DuplicateRtpPacket {index}"),
            NvstDropReason::Unsupported(_) => writeln!(out, "D FecRepair"),
            NvstDropReason::AwaitingStartOfFrame => writeln!(out, "D AwaitingStartOfFrame"),
            NvstDropReason::FrameDiscontinuity => writeln!(out, "D FrameDiscontinuity"),
            NvstDropReason::MalformedFrameHeader => writeln!(out, "D MalformedFrameHeader"),
            NvstDropReason::MissingAnnexBStartCode => writeln!(out, "D MissingAnnexBStartCode"),
            NvstDropReason::InvalidLastPacketPayloadLength { reported, frame_header_size, available } => {
                writeln!(out, "D InvalidLastPacketPayloadLength {reported} {frame_header_size} {available}")
            }
            NvstDropReason::AccessUnitTooLarge { limit } => writeln!(out, "D AccessUnitTooLarge {limit}"),
            other => unreachable!("{other:?} is outside the slice"),
        },
    }
    .unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&args[1]).expect("input file");
    let origin = Instant::now();
    if args[0] == "parity" {
        let mut out = String::new();
        let (mut at, mut case) = (0, 0);
        while at < bytes.len() {
            let trace = read_trace(&bytes, &mut at);
            writeln!(out, "T {case}").unwrap();
            let repaired = run(&trace, &bytes, origin, |event| describe(event, &mut out));
            writeln!(out, "E {repaired}").unwrap();
            case += 1;
        }
        std::io::stdout().write_all(out.as_bytes()).unwrap();
        return;
    }
    let trace = read_trace(&bytes, &mut 0);
    let samples: usize = args[2].parse().expect("sample count");
    for _ in 0..samples {
        let (mut frames, mut media, mut mix) = (0_u64, 0_u64, 0_u64);
        let start = Instant::now();
        let repaired = run(&trace, &bytes, origin, |event| {
            if let Event::Frame(unit) = event {
                let unit = black_box(unit);
                frames += 1;
                media += unit.bytes.len() as u64;
                mix ^= u64::from(unit.bytes[unit.bytes.len() / 2]) << (frames % 56);
            }
        });
        let elapsed = start.elapsed().as_nanos();
        println!("{elapsed} {frames} {media} {repaired} {mix}");
    }
}
