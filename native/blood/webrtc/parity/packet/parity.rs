//! Built into a copy of str0m by run.sh. Answers the same lines as packet.blood.
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use super::payload_parity::Payloader;
use super::*;
use crate::format::{CodecSpec, FormatParams};
use crate::media::ToPayload;
use crate::rtp_::{AbsCaptureTime, ExtensionValues, Frequency, MediaTime, Pt, RtpHeader, SeqNo, VideoOrientation};

/// Stands in for `streams::RtpWrite`, whose fields are private.
pub(crate) struct RtpWrite {
    pt: Pt,
    seq_no: SeqNo,
    time: u32,
    wallclock: Instant,
    payload: Vec<u8>,
    marker: bool,
    ext_vals: ExtensionValues,
    nackable: bool,
}

impl RtpWrite {
    pub fn new(pt: Pt, seq_no: SeqNo, time: u32, wallclock: Instant, payload: Vec<u8>) -> Self {
        RtpWrite { pt, seq_no, time, wallclock, payload, marker: false, ext_vals: ExtensionValues::default(), nackable: false }
    }
    pub fn marker(self, marker: bool) -> Self {
        RtpWrite { marker, ..self }
    }
    pub fn ext_vals(self, ext_vals: ExtensionValues) -> Self {
        RtpWrite { ext_vals, ..self }
    }
    pub fn nackable(self, nackable: bool) -> Self {
        RtpWrite { nackable, ..self }
    }
}

/// Stands in for `streams::StreamTx` and keeps what the payloader writes.
pub(crate) struct StreamTx {
    seq_no: SeqNo,
    written: Vec<RtpWrite>,
}

impl StreamTx {
    pub fn next_seq_no(&mut self) -> SeqNo {
        self.seq_no.inc()
    }
    pub fn last_packet(&self) -> Option<&[u8]> {
        self.written.last().map(|w| w.payload.as_slice())
    }
    pub fn write_rtp(&mut self, write: RtpWrite) {
        self.written.push(write)
    }
}

#[derive(Debug)]
struct TestDepack;

impl Depacketizer for TestDepack {
    fn out_size_hint(&self, packets_size: usize) -> Option<usize> {
        Some(packets_size)
    }
    fn depacketize(&mut self, packet: &[u8], out: &mut Vec<u8>, _: &mut CodecExtra) -> Result<(), PacketError> {
        if packet.len() > 1 && packet[1] == 7 {
            return Err(PacketError::ErrShortPacket);
        }
        out.extend_from_slice(packet);
        Ok(())
    }
    fn is_partition_head(&self, packet: &[u8]) -> bool {
        packet.first() == Some(&1)
    }
    fn is_partition_tail(&self, _: bool, packet: &[u8]) -> bool {
        packet.contains(&9)
    }
}

fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    if data.is_empty() {
        return "-".into();
    }
    data.iter().flat_map(|b| [DIGITS[(b >> 4) as usize] as char, DIGITS[(b & 15) as usize] as char]).collect()
}

fn from_hex(text: &str) -> Vec<u8> {
    let nibble = |c: u8| (c as char).to_digit(16).unwrap() as u8;
    text.as_bytes().chunks_exact(2).map(|c| nibble(c[0]) << 4 | nibble(c[1])).collect()
}

fn number(text: &str) -> u64 {
    text.parse().unwrap()
}

fn flag(b: bool) -> char {
    if b { '1' } else { '0' }
}

fn extra(e: &CodecExtra) -> String {
    match e {
        CodecExtra::None => "none".into(),
        CodecExtra::H264(e) => format!("h264 {}", e.is_keyframe),
        CodecExtra::H265(e) => format!("h265 {}", e.is_keyframe),
        _ => unreachable!(),
    }
}

fn codec(name: &str) -> Codec {
    match name {
        "h264" | "avc" => Codec::H264,
        "h265" | "h265d" => Codec::H265,
        "opus" => Codec::Opus,
        _ => Codec::PCMU,
    }
}

fn spec(name: &str) -> CodecSpec {
    let codec = codec(name);
    CodecSpec {
        codec,
        clock_rate: match codec {
            Codec::Opus => Frequency::FORTY_EIGHT_KHZ,
            Codec::PCMU => Frequency::EIGHT_KHZ,
            _ => Frequency::NINETY_KHZ,
        },
        channels: None,
        format: FormatParams { sprop_max_don_diff: (name == "h265d").then_some(1), ..Default::default() },
    }
}

fn depacketizer(name: &str) -> CodecDepacketizer {
    if name == "test" {
        return CodecDepacketizer::Boxed(Box::new(TestDepack));
    }
    let mut d = CodecDepacketizer::from(codec(name));
    match &mut d {
        CodecDepacketizer::H264(h) => h.is_avc = name == "avc",
        CodecDepacketizer::H265(h) => h.with_donl(name == "h265d"),
        _ => {}
    }
    d
}

fn unpack(d: &mut CodecDepacketizer, packet: &[u8], e: &mut CodecExtra, out: &mut String) {
    let mut data = Vec::new();
    out.push(' ');
    if let Err(e) = d.depacketize(packet, &mut data, e) {
        *out += &format!("[{e}]");
    }
    *out += &hex(&data);
}

fn answer_pack(words: &[&str], out: &mut String) {
    let mut p = CodecPacketizer::from(codec(words[1]));
    if let CodecPacketizer::H265(h) = &mut p {
        h.with_donl(words[1] == "h265d");
    }
    let mut d = depacketizer(words[1]);
    let mut e = CodecExtra::None;
    for word in &words[3..] {
        let packets = p.packetize(number(words[2]) as usize, &from_hex(word)).unwrap();
        *out += &format!(" | {}", packets.len());
        out.push(flag(p.is_marker(&[], None, false)));
        out.push(flag(p.is_marker(&[], None, true)));
        for packet in packets {
            out.push(' ');
            *out += &hex(&packet);
            unpack(&mut d, &packet, &mut e, out);
        }
        *out += &extra(&e);
    }
}

fn answer_depack(words: &[&str], out: &mut String) {
    let mut d = depacketizer(words[1]);
    let mut e = CodecExtra::None;
    for word in &words[2..] {
        let packet = from_hex(word);
        *out += " | ";
        out.push(flag(d.is_partition_head(&packet)));
        out.push(flag(d.is_partition_tail(false, &packet)));
        out.push(flag(d.is_partition_tail(true, &packet)));
        out.push(flag(detect_h264_keyframe(&packet)));
        out.push(flag(detect_h265_keyframe(&packet)));
        *out += &format!(" {}", d.out_size_hint(packet.len()).unwrap());
        unpack(&mut d, &packet, &mut e, out);
        *out += &extra(&e);
    }
}

enum Op {
    Pop,
    Padding(RtpMeta),
    Push(RtpMeta, Arc<[u8]>),
}

fn read_op(text: &str, start: Instant) -> Op {
    let f: Vec<&str> = text.split(',').collect();
    if f[0] == "o" {
        return Op::Pop;
    }
    let mut meta = RtpMeta {
        received: start + Duration::from_nanos(number(f[3])),
        time: MediaTime::from_90khz(number(f[2])),
        seq_no: number(f[1]).into(),
        header: RtpHeader { sequence_number: number(f[1]) as u16, timestamp: number(f[2]) as u32, ..Default::default() },
        last_sender_info: None,
    };
    if f[0] == "x" {
        return Op::Padding(meta);
    }
    meta.header.marker = f[4] == "1";
    Op::Push(meta, from_hex(f[5]).into())
}

fn frame(d: &Depacketized, start: Instant, out: &mut String) {
    *out += &format!(" {}/{}", d.time.numer(), d.time.denom());
    out.push(flag(d.contiguous));
    out.push(flag(d.start_of_talkspurt()));
    let seqs = d.seq_range();
    *out += &format!(" {}..{} {}", **seqs.start(), **seqs.end(), (d.first_network_time() - start).as_nanos());
    for meta in &d.meta {
        *out += &format!(",{}", *meta.seq_no);
    }
    *out += &format!(" {} {}", extra(&d.codec_extra), hex(&d.data));
}

fn answer_buffer(words: &[&str], out: &mut String) {
    let start = Instant::now();
    let mut buf = DepacketizingBuffer::new(depacketizer(words[1]), number(words[2]) as usize);
    for word in &words[3..] {
        match read_op(word, start) {
            Op::Padding(meta) => buf.push_padding(meta),
            Op::Push(meta, data) => buf.push(meta, data),
            Op::Pop => {
                *out += " |";
                while let Some(result) = buf.pop() {
                    match result {
                        Ok(d) => frame(&d, start, out),
                        Err(e) => *out += &format!(" [{e}]"),
                    }
                }
            }
        }
    }
}

fn answer_payload(words: &[&str], out: &mut String) {
    let start = Instant::now();
    let audio = words[3] == "1";
    let mut p = Payloader::new(spec(words[1]), Vp9PacketizerMode::default());
    let mut stream = StreamTx { seq_no: number(words[6]).into(), written: vec![] };
    for (i, word) in words.iter().enumerate().skip(7) {
        let sample = ToPayload {
            pt: Pt::new_with_value(96),
            rid: None,
            wallclock: start + Duration::from_nanos(i as u64),
            rtp_time: MediaTime::from_micros(number(words[5]) + i as u64 * 8_333),
            start_of_talk_spurt: words[4] == "1",
            data: from_hex(word).into(),
            ext_vals: ExtensionValues {
                audio_level: Some(-3),
                video_orientation: Some(VideoOrientation::Deg90),
                video_content_type: Some(1),
                abs_capture_time: Some(AbsCaptureTime { capture_time: SystemTime::UNIX_EPOCH, clock_offset: None }),
                ..Default::default()
            },
        };
        p.push_sample(sample, number(words[2]) as usize, audio, &mut stream).unwrap();
        *out += " |";
        for w in stream.written.drain(..) {
            *out += &format!(" {} {} {} {} ", *w.pt, *w.seq_no, w.time, (w.wallclock - start).as_nanos());
            for bit in [
                w.marker,
                w.nackable,
                w.ext_vals.audio_level.is_some(),
                w.ext_vals.video_orientation.is_some(),
                w.ext_vals.video_content_type.is_some(),
                w.ext_vals.abs_capture_time.is_some(),
            ] {
                out.push(flag(bit));
            }
            out.push(' ');
            *out += &hex(&w.payload);
        }
    }
}

fn bench(words: &[&str], passes: u64, out: &mut String) {
    let base = Instant::now();
    for _ in 0..passes {
        let ops: Vec<Op> = words[3..].iter().map(|w| read_op(w, base)).collect();
        let mut buf = DepacketizingBuffer::new(depacketizer(words[1]), number(words[2]) as usize);
        let (mut frames, mut bytes) = (0, 0);
        let start = Instant::now();
        for op in ops {
            if let Op::Push(meta, data) = op {
                buf.push(meta, data);
            }
            while let Some(d) = buf.pop() {
                frames += 1;
                bytes += d.unwrap().data.len();
            }
        }
        let ns = start.elapsed().as_nanos();
        *out += &format!("{} {frames} {bytes} {ns}\n", words[1]);
    }
}

/// Answers the cases on stdin, or times them when `passes` is above 0.
pub fn run(passes: u64) {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let mut out = String::new();
    for line in input.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        if passes > 0 {
            bench(&words, passes, &mut out);
            continue;
        }
        match words[0] {
            "pack" => answer_pack(&words, &mut out),
            "depack" => answer_depack(&words, &mut out),
            "buffer" => answer_buffer(&words, &mut out),
            _ => answer_payload(&words, &mut out),
        }
        out.push('\n');
    }
    std::io::stdout().write_all(out.as_bytes()).unwrap();
}
