//! The Rust end of `run.py`: OpenNOW's str0m connected to the Blood stack. Arguments: `sdp|direct`,
//! `first|second`, directory for the offer and answer, own port, peer port, percent of datagrams to
//! drop in each direction (which also turns on reordering), seed. `stack.blood` is its twin.
use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use str0m::change::{SdpAnswer, SdpOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, KeyframeRequestKind, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::rtp::RtpWrite;
use str0m::{Candidate, Event, IceCreds, Input, Output, Rtc, RtcConfig};

const COUNT: usize = 300;

struct Link {
    state: u64,
    loss: u64,
    held: Option<Vec<u8>>,
}

impl Link {
    fn next(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state % 100
    }

    fn pass(&mut self, packet: Vec<u8>, connected: bool) -> Vec<Vec<u8>> {
        // str0m does not resend a lost DTLS flight, see `../dtls`; only STUN is dropped before that.
        if self.loss == 0 || (!connected && packet[0] > 3) {
            let mut out = vec![packet];
            out.extend(self.held.take());
            return out;
        }
        if self.next() < self.loss {
            return vec![];
        }
        if self.held.is_none() && self.next() < 10 {
            self.held = Some(packet);
            return vec![];
        }
        let mut out = vec![packet];
        out.extend(self.held.take());
        out
    }
}

/// Which of the `COUNT` items sent arrived, and how.
#[derive(Default)]
struct Tally {
    seen: Vec<u32>,
    bad: u32,
    swapped: u32,
    last: usize,
}

impl Tally {
    fn add(&mut self, n: usize, good: bool) {
        self.seen.resize(COUNT, 0);
        if !good || n >= COUNT {
            self.bad += 1;
            return;
        }
        self.seen[n] += 1;
        if n < self.last {
            self.swapped += 1;
        }
        self.last = n;
    }

    fn total(&self) -> usize {
        self.seen.iter().filter(|n| **n > 0).count()
    }

    fn print(&self, name: &str) {
        let got = self.total();
        let twice = self.seen.iter().filter(|n| **n > 1).count();
        println!("{name} got {got} twice {twice} bad {} swapped {}", self.bad, self.swapped);
    }
}

fn number(bytes: &[u8]) -> usize {
    if bytes.len() < 2 { COUNT } else { (bytes[0] as usize - 1) * 100 + bytes[1] as usize - 1 }
}

fn body(n: usize, len: usize) -> Vec<u8> {
    let mut v: Vec<u8> = (0..len).map(|i| ((i * 7 + n) % 251 + 1) as u8).collect();
    v[0] = (n / 100 + 1) as u8;
    v[1] = (n % 100 + 1) as u8;
    v
}

fn video(n: usize) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, if n % 100 == 0 { 0x65 } else { 0x41 }];
    v.extend(body(n, 200 + n * 37 % 4000));
    v
}

fn audio(n: usize) -> Vec<u8> { body(n, 3 + n % 160) }
fn message(n: usize) -> Vec<u8> { body(n, 2 + n * 53 % 3000) }

fn put(path: &Path, text: &str) {
    let part = path.with_extension("part");
    std::fs::write(&part, text).unwrap();
    std::fs::rename(part, path).unwrap();
}

fn take(path: &Path) -> String {
    let started = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            return text;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "no {}", path.display());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn identity(rtc: &mut Rtc) -> String {
    let api = rtc.direct_api();
    let creds = api.local_ice_credentials();
    format!("{}\n{}\n{}", creds.ufrag, creds.pass, api.local_dtls_fingerprint())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let direct = args[1] == "direct";
    let first = args[2] == "first";
    let dir = PathBuf::from(&args[3]);
    let own: SocketAddr = format!("127.0.0.1:{}", args[4]).parse().unwrap();
    let peer: SocketAddr = format!("127.0.0.1:{}", args[5]).parse().unwrap();
    let loss = args[6].parse().unwrap();
    let seed: u64 = args[7].parse().unwrap();
    let mut out_link = Link { state: seed * 2 + 1, loss, held: None };
    let mut in_link = Link { state: seed * 7 + 3, loss, held: None };
    let socket = UdpSocket::bind(own).unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
    str0m::crypto::from_feature_flags().install_process_default();

    let mut rtc = RtcConfig::new()
        .set_rtp_mode(direct)
        .set_stats_interval(Some(Duration::from_millis(500)))
        .build(Instant::now());
    rtc.add_local_candidate(Candidate::host(own, "udp").unwrap());
    let ordered = ChannelConfig { label: "ordered".into(), ..Default::default() };
    let loose = ChannelConfig {
        label: "loose".into(),
        ordered: false,
        reliability: Reliability::MaxRetransmits { retransmits: 0 },
        ..Default::default()
    };
    let mut video_mid = Mid::from("v");
    let mut audio_mid = Mid::from("a");
    let mut channels: Vec<(ChannelId, String)> = vec![];
    if direct {
        rtc.add_remote_candidate(Candidate::host(peer, "udp").unwrap());
        put(&dir.join(&args[2]), &identity(&mut rtc));
        let text = take(&dir.join(if first { "second" } else { "first" }));
        let lines: Vec<&str> = text.lines().collect();
        let mut api = rtc.direct_api();
        api.set_ice_controlling(first);
        api.set_remote_ice_credentials(IceCreds { ufrag: lines[0].into(), pass: lines[1].into() });
        api.set_remote_fingerprint(lines[2].parse().unwrap());
        api.declare_media(video_mid, MediaKind::Video);
        let (tx, rx) = if first { (1000, 2000) } else { (2000, 1000) };
        api.declare_stream_tx(tx.into(), Some((tx + 1).into()), video_mid, None);
        api.expect_stream_rx(rx.into(), Some((rx + 1).into()), video_mid, None);
        api.start_dtls(first).unwrap();
        api.start_sctp(first);
        if first {
            api.create_data_channel(ordered);
            api.create_data_channel(loose);
        }
    } else if first {
        let mut api = rtc.sdp_api();
        audio_mid = api.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        video_mid = api.add_media(MediaKind::Video, Direction::SendRecv, Some("s".into()), Some("t".into()), None);
        api.add_channel_with_config(ordered);
        api.add_channel_with_config(loose);
        let (offer, pending) = api.apply().unwrap();
        put(&dir.join("offer"), &offer.to_sdp_string());
        let answer = SdpAnswer::from_sdp_string(&take(&dir.join("answer"))).unwrap();
        rtc.sdp_api().accept_answer(pending, answer).unwrap();
        rtc.add_remote_candidate(Candidate::host(peer, "udp").unwrap());
    } else {
        let offer = SdpOffer::from_sdp_string(&take(&dir.join("offer"))).unwrap();
        let answer = rtc.sdp_api().accept_offer(offer).unwrap();
        put(&dir.join("answer"), &answer.to_sdp_string());
        rtc.add_remote_candidate(Candidate::host(peer, "udp").unwrap());
    }

    let mut buf = vec![0; 4096];
    let (mut videos, mut audios, mut messages, mut looses) =
        (Tally::default(), Tally::default(), Tally::default(), Tally::default());
    let (mut connected, mut closed, mut changed, mut reported, mut keyframes, mut rtts) = (false, false, false, false, 0, 0);
    let (mut sent_media, mut sent_messages, mut step) = (0, 0, 0);
    let mut began: Option<Instant> = None;
    let mut ended: Option<Instant> = None;
    let mut took = 0;
    let started = Instant::now();
    let mut pending = None;
    let mut arrived = VecDeque::new();
    while started.elapsed() < Duration::from_secs(100) && rtc.is_alive() {
        let next = loop {
            match rtc.poll_output().unwrap() {
                Output::Timeout(at) => break at,
                Output::Transmit(t) => {
                    assert!(t.source == own && t.destination == peer);
                    for p in out_link.pass(t.contents.to_vec(), connected) {
                        socket.send_to(&p, peer).unwrap();
                    }
                }
                Output::Event(e) => match e {
                    Event::Connected => connected = true,
                    Event::MediaAdded(m) => {
                        if m.kind == MediaKind::Video { video_mid = m.mid } else { audio_mid = m.mid }
                    }
                    Event::MediaChanged(m) => changed |= m.mid == audio_mid && m.direction == Direction::Inactive,
                    Event::ChannelOpen(id, label) => channels.push((id, label)),
                    Event::ChannelData(d) => {
                        let n = number(&d.data);
                        let is_ordered = channels.iter().any(|c| c.0 == d.id && c.1 == "ordered");
                        if is_ordered {
                            messages.add(n, d.data == message(n) && d.binary == (n % 2 == 0));
                        } else {
                            looses.add(n, d.data == body(n, 100));
                        }
                    }
                    Event::MediaData(d) if d.mid == video_mid => {
                        let n = if d.data.len() < 7 { COUNT } else { number(&d.data[5..]) };
                        videos.add(n, d.data[..] == video(n) && d.is_keyframe() == (n % 100 == 0)
                            && d.time.rebase(Frequency::NINETY_KHZ).numer() % (1 << 32) == n as u64 * 900);
                    }
                    Event::MediaData(d) => {
                        let n = number(&d.data);
                        audios.add(n, d.data[..] == audio(n));
                    }
                    Event::RtpPacket(p) => {
                        let n = number(&p.payload);
                        videos.add(n, p.payload[..] == body(n, 200 + n % 900) && *p.seq_no == n as u64 + 65400
                            && p.header.timestamp == n as u32 * 900 && p.header.marker == (n % 3 == 0));
                    }
                    Event::KeyframeRequest(k) => keyframes += (k.mid == video_mid) as u32,
                    Event::MediaEgressStats(s) if s.mid == video_mid => {
                        reported |= s.remote.is_some();
                        rtts += s.rtt.is_some() as u32;
                    }
                    Event::Closed => closed = true,
                    _ => {}
                },
            }
        };
        let now = Instant::now();
        if next <= now {
            rtc.handle_input(Input::Timeout(now)).unwrap();
        }

        if began.is_none() && connected && channels.len() == 2 {
            began = Some(now);
        }
        if let Some(began) = began {
            let due = (now - began).as_millis() as usize / 10;
            if sent_media < COUNT.min(due) {
                let n = sent_media;
                if direct {
                    let ssrc = if first { 1000 } else { 2000 };
                    let write = RtpWrite::new(108.into(), (n as u64 + 65400).into(), n as u32 * 900, now, body(n, 200 + n % 900))
                        .marker(n % 3 == 0)
                        .nackable(true);
                    rtc.direct_api().stream_tx(&ssrc.into()).unwrap().write_rtp(write);
                } else {
                    let writer = rtc.writer(video_mid).unwrap();
                    let pt = writer.payload_params().find(|p| p.spec().codec == Codec::H264).unwrap().pt();
                    writer.write(pt, now, MediaTime::from_90khz(n as u64 * 900), video(n)).unwrap();
                    let writer = rtc.writer(audio_mid).unwrap();
                    let pt = writer.payload_params().find(|p| p.spec().codec == Codec::Opus).unwrap().pt();
                    writer.write(pt, now, MediaTime::new(n as u64 * 480, Frequency::FORTY_EIGHT_KHZ), audio(n)).unwrap();
                    if n == 150 {
                        rtc.writer(video_mid).unwrap().request_keyframe(None, KeyframeRequestKind::Pli).unwrap();
                    }
                }
                let id = channels.iter().find(|c| c.1 == "loose").unwrap().0;
                rtc.channel(id).unwrap().write(true, &body(n, 100)).unwrap();
                sent_media += 1;
            }
            if sent_messages < COUNT.min(due) {
                let id = channels.iter().find(|c| c.1 == "ordered").unwrap().0;
                if rtc.channel(id).unwrap().write(sent_messages % 2 == 0, &message(sent_messages)).unwrap() {
                    sent_messages += 1;
                }
            }
            if took == 0 && messages.total() == COUNT {
                took = (now - began).as_millis();
            }
            if step == 0 && due > COUNT + 200 && sent_messages == COUNT && messages.total() == COUNT {
                put(&dir.join(format!("{}-done", args[2])), "");
                step = 1;
            }
        }
        let is_there = |name: &str| dir.join(name).exists();
        if step == 1 && is_there(if first { "second-done" } else { "first-done" }) {
            out_link.loss = 0;
            in_link.loss = 0;
            step = if direct { 4 } else { 2 };
        }
        if step == 2 && first {
            let mut api = rtc.sdp_api();
            api.set_direction(audio_mid, Direction::Inactive);
            let (offer, p) = api.apply().unwrap();
            pending = Some(p);
            put(&dir.join("offer2"), &offer.to_sdp_string());
            step = 3;
        }
        if step == 3 && is_there("answer2") {
            let answer = SdpAnswer::from_sdp_string(&take(&dir.join("answer2"))).unwrap();
            rtc.sdp_api().accept_answer(pending.take().unwrap(), answer).unwrap();
            changed = true;
            step = 4;
        }
        if step == 2 && !first && is_there("offer2") {
            let offer = SdpOffer::from_sdp_string(&take(&dir.join("offer2"))).unwrap();
            let answer = rtc.sdp_api().accept_offer(offer).unwrap();
            put(&dir.join("answer2"), &answer.to_sdp_string());
            step = 4;
        }
        if step == 4 {
            ended = Some(now);
            step = 5;
        }
        if let Some(at) = ended {
            if step == 5 && first && now - at > Duration::from_millis(300) {
                rtc.close().unwrap();
                step = 6;
            }
            if closed || now - at > Duration::from_secs(3) {
                break;
            }
        }

        // One packet per turn: str0m keeps a single RTP packet for `poll_output` and a second overwrites it.
        if arrived.is_empty() {
            if let Ok((n, _)) = socket.recv_from(&mut buf) {
                arrived.extend(in_link.pass(buf[..n].to_vec(), connected));
            }
        }
        if let Some(p) = arrived.pop_front() {
            let input = Receive { proto: Protocol::Udp, source: peer, destination: own, contents: p[..].try_into().unwrap() };
            rtc.handle_input(Input::Receive(Instant::now(), input)).unwrap();
        }
    }
    videos.print("video");
    audios.print("audio");
    messages.print("ordered");
    looses.print("loose");
    println!("connected {connected} reported {reported} keyframes {keyframes} changed {changed} closed {closed} step {step} rtts {rtts} took {took}");
}
