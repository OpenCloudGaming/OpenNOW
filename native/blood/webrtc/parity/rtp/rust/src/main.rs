//! The Rust side of the RTP parity check: one answer per input line, as `rtp.blood` gives them.
//! `run.py` builds it against a copy of the vendored str0m whose private items are public.
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::io::{Read, Write as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant, SystemTime};

use str0m::config::KeyingMaterial;
use str0m::crypto::{dtls::SrtpProfile, from_feature_flags};
use str0m::rtp_::*;
use str0m::util::{already_happened, epoch_to_beginning};

fn hex(s: &str) -> Vec<u8> {
    if s == "-" {
        return vec![];
    }
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
}

fn text(b: &[u8]) -> String {
    if b.is_empty() {
        return "-".into();
    }
    b.iter().fold(String::new(), |mut s, x| {
        write!(s, "{x:02x}").unwrap();
        s
    })
}

fn num<T: std::str::FromStr>(s: &str) -> T {
    s.parse().ok().unwrap()
}

fn opt(s: &str) -> Option<u64> {
    if s == "-" { None } else { Some(num(s)) }
}

fn show<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map(|v| v.to_string()).unwrap_or("-".into())
}

fn base() -> Instant {
    already_happened() + Duration::from_secs(10_000_000)
}

fn since_epoch(t: SystemTime) -> u128 {
    t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()
}

/// To the nearest second, so that what is written does not depend on how NTP times are rounded.
fn whole(t: SystemTime) -> SystemTime {
    let secs = (since_epoch(t) + 500_000_000) / 1_000_000_000;
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs as u64)
}

fn map(s: &str) -> ExtensionMap {
    match s {
        "std" => return ExtensionMap::standard(),
        "none" => return ExtensionMap::empty(),
        _ => {}
    }
    let mut m = ExtensionMap::empty();
    for part in s.split(',') {
        let (id, uri) = part.split_once('=').unwrap();
        m.set(num(id), Extension::from_sdp_uri(uri));
    }
    m
}

fn media(v: Option<MediaTime>) -> String {
    show(v.map(|v| format!("{}/{}", v.numer(), v.denom())))
}

fn header(h: &RtpHeader) -> String {
    let e = &h.ext_vals;
    let orientation = e.video_orientation.map(|v| match v {
        VideoOrientation::Deg0 => 0,
        VideoOrientation::Deg90 => 90,
        VideoOrientation::Deg180 => 180,
        VideoOrientation::Deg270 => 270,
    });
    let timing = e.video_timing.map(|v| {
        format!("{}:{}:{}:{}:{}", v.flags, v.encode_start, v.encode_finish, v.packetize_complete, v.last_left_pacer)
    });
    let csrc: Vec<_> = h.csrc[..h.csrc_count].iter().map(|v| v.to_string()).collect();
    format!(
        "v{} p{} x{} m{} pt{} seq{} ts{} ssrc{} csrc[{}] len{} level={} voice={} orient={} content={} toffset={} send={} ntp={} offset={} cc={} min={} max={} timing={} rid={} rrid={} mid={} mark={}",
        h.version, h.has_padding, h.has_extension, h.marker, *h.payload_type, h.sequence_number, h.timestamp, *h.ssrc,
        csrc.join(","), h.header_len, show(e.audio_level), show(e.voice_activity), show(orientation),
        show(e.video_content_type), show(e.tx_time_offs),
        show(e.abs_send_time.map(|t| (t - already_happened()).as_nanos())),
        show(e.abs_capture_time.map(|t| since_epoch(t.capture_time))),
        show(e.abs_capture_time.and_then(|t| t.clock_offset)), show(e.transport_cc), media(e.play_delay_min),
        media(e.play_delay_max), show(timing), show(e.rid), show(e.rid_repair), show(e.mid), show(e.frame_mark),
    )
}

fn report(r: &ReceptionReport) -> String {
    format!(
        "({} {} {} {} {} {} {})",
        *r.ssrc, r.fraction_lost, r.packets_lost, r.max_seq, r.jitter, r.last_sr_time, r.last_sr_delay
    )
}

fn reports(l: &ReportList<ReceptionReport>) -> String {
    l.iter().map(report).collect()
}

fn sender_info(i: &SenderInfo) -> String {
    format!(
        "ssrc{} ntp={} rtp{}/{} {} {}",
        *i.ssrc, since_epoch(i.ntp_time), i.rtp_time.numer(), i.rtp_time.denom(), i.sender_packet_count, i.sender_octet_count
    )
}

fn nacks(l: &ReportList<NackEntry>) -> String {
    l.iter().map(|n| format!("({} {})", n.pid, n.blp)).collect()
}

fn status(s: PacketStatus) -> u8 {
    s.into()
}

fn twcc(t: &Twcc) -> String {
    let mut s = format!(
        "twcc {} {} {} {} {} {} ",
        *t.sender_ssrc, *t.ssrc, t.base_seq, t.status_count, t.reference_time, t.feedback_count
    );
    for c in &t.chunks {
        match c {
            PacketChunk::Run(st, n) => write!(s, "R{}:{n}", status(*st)),
            PacketChunk::VectorSingle(v, n) => write!(s, "S{v}:{n}"),
            PacketChunk::VectorDouble(v, n) => write!(s, "D{v}:{n}"),
        }
        .unwrap();
    }
    for d in &t.delta {
        match d {
            Delta::Small(v) => write!(s, "s{v}"),
            Delta::Large(v) => write!(s, "l{v}"),
        }
        .unwrap();
    }
    s
}

fn remb(r: &Remb) -> String {
    format!("remb {} {} {:?}", *r.sender_ssrc, r.bitrate.to_bits(), r.ssrcs).replace(' ', "_")
}

fn sdes(s: &Sdes) -> String {
    let mut o = format!("({}", *s.ssrc);
    for (k, v) in s.values.iter() {
        write!(o, " {}={}", *k as u8, text(v.as_bytes())).unwrap();
    }
    o + ")"
}

fn rtcp(r: &Rtcp) -> String {
    match r {
        Rtcp::SenderReport(v) => format!("sr {} {}", sender_info(&v.sender_info), reports(&v.reports)),
        Rtcp::ReceiverReport(v) => format!("rr {} {}", *v.sender_ssrc, reports(&v.reports)),
        Rtcp::ExtendedReport(v) => {
            let mut s = format!("xr {}", *v.ssrc);
            for b in &v.blocks {
                match b {
                    ReportBlock::Rrtr(b) => write!(s, " rrtr ntp={}", since_epoch(b.ntp_time)).unwrap(),
                    ReportBlock::Dlrr(b) => {
                        s.push_str(" dlrr");
                        for i in &b.items {
                            write!(s, " ({} {} {})", *i.ssrc, i.last_rr_time, i.last_rr_delay).unwrap();
                        }
                    }
                }
            }
            s
        }
        Rtcp::SourceDescription(v) => format!("sdes {}", v.reports.iter().map(sdes).collect::<String>()),
        Rtcp::Goodbye(v) => format!("bye{}", v.reports.iter().map(|s| format!(" {}", **s)).collect::<String>()),
        Rtcp::Nack(v) => format!("nack {} {} {}", *v.sender_ssrc, *v.ssrc, nacks(&v.reports)),
        Rtcp::Pli(v) => format!("pli {} {}", *v.sender_ssrc, *v.ssrc),
        Rtcp::Fir(v) => format!(
            "fir {} {}",
            *v.sender_ssrc,
            v.reports.iter().map(|e| format!("({} {})", *e.ssrc, e.seq_no)).collect::<String>()
        ),
        Rtcp::Twcc(v) => twcc(v),
        Rtcp::Remb(v) => remb(v),
        Rtcp::AppSpecificFeedback(v) => format!("app {} {} {}", *v.sender_ssrc, *v.media_ssrc, text(&v.payload)),
    }
}

fn feedback(f: &RtcpFb) -> String {
    let what = match f {
        RtcpFb::SenderInfo(v) => format!("info {}", sender_info(v)),
        RtcpFb::ReceptionReport(v) => format!("report {}", report(v)),
        RtcpFb::DlrrItem(v) => format!("dlrr {} {}", v.last_rr_time, v.last_rr_delay),
        RtcpFb::Rrtr((v, _)) => format!("rrtr ntp={}", since_epoch(v.ntp_time)),
        RtcpFb::SourceDescription(v) => sdes(v),
        RtcpFb::Goodbye(_) => "bye".into(),
        RtcpFb::Nack(_, v) => format!("nack {}", nacks(v)),
        RtcpFb::Pli(_) => "pli".into(),
        RtcpFb::Fir(v) => format!("fir {}", v.seq_no),
        RtcpFb::Twcc(v) => twcc(v),
        RtcpFb::Remb(v) => remb(v),
        RtcpFb::AppSpecificFeedback(v) => format!("app {}", text(&v.payload)),
    };
    format!("<{} {} {what}>", *f.ssrc(), f.is_for_rx())
}

#[derive(Default)]
struct State {
    tx: Option<SrtpContext>,
    rx: Option<SrtpContext>,
}

fn profile(s: &str) -> SrtpProfile {
    match s {
        "1" => SrtpProfile::AES128_CM_SHA1_80,
        "7" => SrtpProfile::AEAD_AES_128_GCM,
        _ => SrtpProfile::AEAD_AES_256_GCM,
    }
}

fn answer(state: &mut State, line: &str) -> String {
    let a: Vec<&str> = line.split(' ').collect();
    match a[0] {
        // Parse a header, set its send time against `now`, and write it again under another map.
        "H" => {
            let buf = hex(a[4]);
            let Some(mut h) = RtpHeader::parse(&buf, &map(a[1])) else { return "none".into() };
            let mut s = header(&h);
            if let Some(now) = opt(a[3]) {
                let now = already_happened() + (Duration::from_nanos(now) - epoch_to_beginning());
                h.ext_vals.update_absolute_send_time(now);
                let sent = h.ext_vals.abs_send_time.map(|t| (epoch_to_beginning() + (t - already_happened())).as_nanos());
                write!(s, " sent={}", show(sent)).unwrap();
            }
            if let Some(t) = &mut h.ext_vals.abs_capture_time {
                t.capture_time = whole(t.capture_time);
            }
            let mut out = vec![0; 4096];
            let n = h.write_to(&mut out, &map(a[2]));
            write!(s, " wrote={}", text(&out[..n])).unwrap();
            let body = RtpHeader::unpad_payload(&buf[h.header_len..]);
            write!(s, " unpad={}", show(body.map(|b| b.len()))).unwrap();
            let mut original = 0;
            let used = RtpHeader::read_original_sequence_number(&buf[h.header_len..], &mut original);
            write!(s, " rtx={}", show((used == 2).then_some(original))).unwrap();
            s
        }
        // Read a datagram, name what it holds, and write it again into datagrams of a size.
        "C" => {
            let max = num(a[1]);
            let mut q = VecDeque::new();
            for d in &a[2..] {
                Rtcp::read_packet(&hex(d), &mut q);
            }
            let mut s: String = q.iter().map(|r| format!("[{}]", rtcp(r))).collect();
            for f in RtcpFb::from_rtcp(q.clone()) {
                s += &feedback(&f);
            }
            for r in &mut q {
                match r {
                    Rtcp::SenderReport(v) => v.sender_info.ntp_time = whole(v.sender_info.ntp_time),
                    Rtcp::ExtendedReport(v) => {
                        for b in &mut v.blocks {
                            if let ReportBlock::Rrtr(b) = b {
                                b.ntp_time = whole(b.ntp_time);
                            }
                        }
                    }
                    _ => {}
                }
            }
            loop {
                let mut out = vec![0; max];
                let n = Rtcp::write_packet(&mut q, &mut out, |_| {});
                write!(s, " wrote={}", text(&out[..n])).unwrap();
                if n == 0 {
                    break;
                }
            }
            format!("{s} left={}", q.len())
        }
        "X" => {
            let (p, v): (_, u64) = (opt(a[1]), num(a[2]));
            format!(
                "{} {} {} {} {}",
                extend_u7(p, v as u8), extend_u8(p, v as u8), extend_u15(p, v as u16), extend_u16(p, v as u16), extend_u32(p, v as u32)
            )
        }
        "N" => {
            let e = NackEntry { pid: num(a[2]), blp: num(a[3]) };
            let near: SeqNo = num::<u64>(a[1]).into();
            e.into_iter(near).map(|s| format!("{} ", *s)).collect()
        }
        // Remap one map onto others, one after the other.
        "M" => {
            let mut m = map(a[1]);
            for other in &a[3..] {
                let other = map(other);
                let audio = a[2] == "audio";
                m.remap(&other.iter_by_media_type(audio).collect::<Vec<_>>());
            }
            let list = |audio| -> String {
                m.cloned_with_type(audio).iter().map(|(i, e)| format!("{i}={},", e.as_uri())).collect()
            };
            format!("{} | {}", list(true), list(false))
        }
        "T" => {
            let mut r = TwccRecvRegister::new(num(a[1]));
            let mut s = String::new();
            for op in &a[2..] {
                match op.as_bytes()[0] {
                    b'u' => {
                        let (seq, at) = op[1..].split_once(':').unwrap();
                        r.update_seq(num::<u64>(seq).into(), base() + Duration::from_micros(num(at)));
                    }
                    b'b' => {
                        let t = r.build_report(num(&op[1..]));
                        s += &show(t.map(|t| {
                            let mut b = vec![0; 20_000];
                            let n = Rtcp::Twcc(t.clone()).write_to(&mut b);
                            format!("[{} {}]", twcc(&t), text(&b[..n]))
                        }));
                    }
                    _ => s += &show(r.loss().map(|l| l.to_bits())),
                }
                write!(s, " {} {} ", r.has_unreported(), show(r.max_seq().map(|v| *v))).unwrap();
            }
            s
        }
        "S" => {
            let mut r = TwccSendRegister::new(num(a[1]));
            let mut s = String::new();
            for op in &a[2..] {
                let (x, y) = op[1..].split_once(':').unwrap();
                match op.as_bytes()[0] {
                    b'r' => r.register_seq(TwccPacketId::new(num::<u64>(x)), base() + Duration::from_micros(num(y)), 0),
                    b'a' => {
                        let now = base() + Duration::from_micros(num(x));
                        let Ok(t) = Twcc::try_from(&hex(y)[..]) else {
                            s += "bad ";
                            continue;
                        };
                        match r.apply_report(t, now) {
                            None => s += "no ",
                            Some(records) => {
                                for x in records {
                                    let at = x.remote_recv_time().map(|t| match t.checked_duration_since(base()) {
                                        Some(d) => d.as_nanos() as i128,
                                        None => -((base() - t).as_nanos() as i128),
                                    });
                                    write!(s, "{}@{} ", *x.seq(), show(at)).unwrap();
                                }
                                s += "ok ";
                            }
                        }
                    }
                    _ => {
                        let loss = r.loss(Duration::from_micros(num(x)), base() + Duration::from_micros(num(y)));
                        write!(s, "{} {} ", show(loss.map(|l| l.to_bits())), show(r.rtt().map(|d| d.as_nanos()))).unwrap();
                    }
                }
            }
            s
        }
        "K" => {
            let crypto = from_feature_flags();
            let mat = KeyingMaterial::new(&hex(a[3]));
            state.tx = Some(SrtpContext::new(&crypto, profile(a[1]), &mat, a[2] == "1"));
            state.rx = Some(SrtpContext::new(&crypto, profile(a[1]), &mat, a[2] == "1"));
            "keys".into()
        }
        "R" | "U" => {
            let buf = hex(a[2]);
            let index = num(a[1]);
            let Some(h) = RtpHeader::parse(&buf, &ExtensionMap::standard()) else { return "none".into() };
            if a[0] == "R" {
                text(&state.tx.as_mut().unwrap().protect_rtp(&buf, &h, index))
            } else {
                show(state.rx.as_mut().unwrap().unprotect_rtp(&buf, &h, index).map(|b| format!("open:{}", text(b))))
            }
        }
        "V" => text(&state.tx.as_mut().unwrap().protect_rtcp(&hex(a[1]))),
        "Q" => show(state.rx.as_mut().unwrap().unprotect_rtcp(&hex(a[1])).map(|b| format!("open:{}", text(&b)))),
        _ => unreachable!(),
    }
}

/// Times header parsing, and parsing with opening, over the `K` and `U` lines of the input.
fn bench(input: &str, rounds: usize) {
    let mut state = State::default();
    let mut packets = vec![];
    for line in input.lines() {
        if line.starts_with('K') {
            answer(&mut state, line);
        } else if let Some(rest) = line.strip_prefix("U ") {
            let (index, buf) = rest.split_once(' ').unwrap();
            packets.push((num::<u64>(index), hex(buf)));
        }
    }
    let exts = ExtensionMap::standard();
    let count = (rounds * packets.len()) as f64;
    let mut sum = 0u64;
    let start = Instant::now();
    for _ in 0..rounds {
        for (_, b) in &packets {
            let h = RtpHeader::parse(std::hint::black_box(b), &exts).unwrap();
            sum += h.header_len as u64 + h.ext_vals.transport_cc.unwrap_or(0) as u64;
        }
    }
    let parse = start.elapsed().as_nanos() as f64 / count;
    let rx = state.rx.as_mut().unwrap();
    let start = Instant::now();
    for _ in 0..rounds {
        for (index, b) in &packets {
            let h = RtpHeader::parse(std::hint::black_box(b), &exts).unwrap();
            sum += rx.unprotect_rtp(b, &h, *index).unwrap()[0] as u64;
        }
    }
    let open = start.elapsed().as_nanos() as f64 / count;
    println!("parse_ns {parse:.1} open_ns {open:.1} sum {sum}");
}

fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "bench") {
        return bench(&input, num(&args[1]));
    }
    std::panic::set_hook(Box::new(|_| {}));
    let mut state = State::default();
    let mut out = String::new();
    for line in input.lines() {
        let r = catch_unwind(AssertUnwindSafe(|| answer(&mut state, line)));
        out += &r.unwrap_or("panic".into());
        out.push('\n');
    }
    std::io::stdout().write_all(out.as_bytes()).unwrap();
}
