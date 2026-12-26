//! The WebRTC compatibility session, compared in two ways.
//!
//! `offers` runs a file of offers, candidates, host names and input packets through the transport and
//! prints each result. `serve` plays a server for a client program, steering it over standard input as
//! `live.rs` does; `connect` is the Rust client. `../peer.blood` holds the Blood side of both.

use super::*;
use crate::generate::Rng;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write as _};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use str0m::change::SdpAnswer;
use str0m::channel::ChannelId;
use str0m::media::MediaTime;

fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn bytes_of(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).expect("hex")).collect()
}

fn codec_of(value: &Value) -> NegotiatedVideoCodec {
    match value["codec"].as_str() {
        Some("H265Main") => NegotiatedVideoCodec::H265Main,
        Some("H265Main10") => NegotiatedVideoCodec::H265Main10,
        _ => NegotiatedVideoCodec::H264,
    }
}

fn session_of(value: &Value) -> Session {
    serde_json::from_value(value["session"].clone()).expect("session")
}

fn endpoint_of(value: &Value) -> Option<SocketAddr> {
    value["endpoint"].as_str().map(|text| text.parse().unwrap())
}

fn refusal(error: &TransportError) -> String {
    format!("refused {} {}", error.code(), hex(error.to_string()))
}

/// Prints the result of every case in `file`, one JSON object per line.
pub fn offers(file: &str) {
    crate::go_live();
    opennow_streamer_protocol::log::set_log_file(&format!("{file}.log")).expect("log");
    for line in std::fs::read_to_string(file).expect("cases").lines() {
        let case: Value = serde_json::from_str(line).expect("case");
        let text = case["text"].as_str().unwrap_or_default();
        match case["kind"].as_str().unwrap() {
            "host" => println!("{}", resolve_host(text).map_or_else(|e| refusal(&e), |ip| format!("{ip} {}", diagnostics::address_class(ip)))),
            "candidate" => println!(
                "{}",
                parse_candidate(text, endpoint_of(&case))
                    .map_or_else(|e| refusal(&e), |found| found.map_or("none".to_owned(), |c| hex(c.to_sdp_string())))
            ),
            "target" => println!("{}", candidate_target(text).map_or_else(|e| refusal(&e), |(mid, index)| format!("{} {index}", hex(mid)))),
            "input" => {
                let bytes = bytes_of(text);
                let checked = input::validate_packet(&bytes).map_or_else(|e| refusal(&e), |kind| kind.to_string());
                println!("{checked}");
            }
            _ => {
                println!("summary {}", diagnostics::sdp_summary(text));
                match normalize_offer(text, media_endpoint(&session_of(&case)).unwrap_or(None)) {
                    Ok(normalized) => println!("normalized {}", hex(normalized)),
                    Err(error) => println!("{}", refusal(&error)),
                }
                let (events, _events) = mpsc::sync_channel(8);
                let (media, _media) = mpsc::sync_channel(8);
                match negotiate(text, &session_of(&case), codec_of(&case), 300, events, media) {
                    Ok(started) => {
                        println!(
                            "answer {} {} {} {} {}",
                            hex(&started.answer_sdp),
                            hex(started.video_mid.to_string()),
                            hex(&started.local_candidate.candidate),
                            hex(started.local_candidate.sdp_mid.unwrap()),
                            started.local_candidate.sdp_m_line_index.unwrap()
                        );
                        started.session.stop();
                    }
                    Err(error) => println!("{}", refusal(&error)),
                }
            }
        }
    }
}

struct Offer {
    codec: NegotiatedVideoCodec,
    profile: Option<u32>,
    extra: Option<(MediaKind, Direction)>,
    lite: bool,
}

fn peer_config(offer: &Offer) -> RtcConfig {
    let mut config = RtcConfig::new().clear_codecs().enable_opus(true).set_ice_lite(offer.lite);
    if offer.codec != NegotiatedVideoCodec::H264 {
        for (payload, profile, tier) in [(100_u8, 1, 0), (102, 2, 0), (104, 2, 1)] {
            config.codec_config().add_h265(payload.into(), Some((payload + 1).into()), profile, tier, 153);
        }
    } else if let Some(profile) = offer.profile {
        config.codec_config().add_h264(96.into(), Some(97.into()), true, profile);
        return config;
    }
    config.enable_h264(true)
}

/// Damages an SDP in one of the ways servers and middleboxes might. Candidates get known addresses only,
/// so no packet leaves for a random one.
fn damage(rng: &mut Rng, sdp: &str) -> String {
    let mut lines: Vec<String> = sdp.lines().map(str::to_owned).collect();
    for _ in 0..1 + rng.below(3) {
        if lines.is_empty() {
            break;
        }
        let at = rng.below(lines.len() as u64) as usize;
        match rng.below(12) {
            0 => drop(lines.remove(at)),
            1 => lines.insert(at, lines[at].clone()),
            2 => {
                let other = rng.below(lines.len() as u64) as usize;
                lines.swap(at, other);
            }
            3 => lines.truncate(at + 1),
            4 if !lines[at].starts_with("a=candidate") => {
                let mut bytes = lines[at].clone().into_bytes();
                if !bytes.is_empty() {
                    let byte = rng.below(bytes.len() as u64) as usize;
                    bytes[byte] = b' ' + rng.below(95) as u8;
                }
                lines[at] = String::from_utf8(bytes).unwrap();
            }
            5 => {
                let direction = rng.pick(&["sendonly", "recvonly", "inactive", "sendrecv"]);
                for line in &mut lines {
                    if ["a=sendonly", "a=recvonly", "a=inactive", "a=sendrecv"].contains(&line.as_str()) && rng.chance(2) {
                        *line = format!("a={direction}");
                    }
                }
            }
            6 => {
                let role = rng.pick(&["active", "passive", "actpass", "holdconn", " actpass "]);
                for line in &mut lines {
                    if line.starts_with("a=setup:") {
                        *line = format!("a=setup:{role}");
                    }
                }
            }
            7 => lines.insert(at, format!("a={}", candidate(rng))),
            8 => {
                let directions = ["a=sendonly", "a=recvonly", "a=inactive", "a=sendrecv"];
                lines.retain(|line| !directions.contains(&line.as_str()));
                if rng.chance(2) {
                    lines.insert(4.min(lines.len()), (*rng.pick(&directions)).to_owned());
                }
            }
            9 => {
                let sections: Vec<usize> = (0..lines.len()).filter(|&at| lines[at].starts_with("m=")).collect();
                if !sections.is_empty() {
                    let from = *rng.pick(&sections);
                    let to = sections.iter().copied().find(|&next| next > from).unwrap_or(lines.len());
                    if rng.chance(2) {
                        lines.drain(from..to);
                    } else {
                        let mut copy = lines[from..to].to_vec();
                        if rng.chance(2) {
                            for line in &mut copy {
                                if line.starts_with("a=mid:") {
                                    *line = "a=mid:copy".to_owned();
                                }
                            }
                        }
                        lines.splice(to..to, copy);
                    }
                }
            }
            10 => {
                let sections: Vec<usize> = (0..lines.len()).filter(|&at| lines[at].starts_with("m=")).collect();
                if !sections.is_empty() {
                    let at = *rng.pick(&sections);
                    let mut words: Vec<String> = lines[at].split(' ').map(str::to_owned).collect();
                    match rng.below(4) {
                        0 if words.len() > 1 => words[1] = "0".to_owned(),
                        1 if words.len() > 3 => drop(words.pop()),
                        2 => words[0] = (*rng.pick(&["m=video", "m=audio", "m=application", "m=text"])).to_owned(),
                        _ => words.push(rng.below(130).to_string()),
                    }
                    lines[at] = words.join(" ");
                }
            }
            _ => lines.insert(at, (*rng.pick(&["a=ice-lite", "a=unknown:thing", "", "b=AS:100", "a=extmap-allow-mixed", "a=mid:x", "é"])).to_owned()),
        }
    }
    let mut out = lines.join(if rng.chance(4) { "\n" } else { "\r\n" });
    if !rng.chance(5) {
        out += "\r\n";
    }
    out
}

fn address(rng: &mut Rng) -> &'static str {
    rng.pick(&["127.0.0.1", "10.0.0.9", "192.168.1.4", "172.20.0.1", "169.254.7.7", "0.0.0.0", "192.0.2.42", "203.0.113.8", "224.0.0.9", "::1", "fd00::9", "fe80::1", "2001:db8::7", "abc.local", "999.1.1.1", "01.2.3.4"])
}

fn candidate(rng: &mut Rng) -> String {
    let kind = *rng.pick(&["host", "host", "srflx", "relay", "prflx", "odd"]);
    let mut text = format!(
        "candidate:{} {} {} {} {} {} typ {kind}",
        rng.below(1 << 32),
        rng.pick(&["1", "1", "1", "2", "x"]),
        rng.pick(&["udp", "udp", "UDP", "tcp", "sctp"]),
        rng.pick(&["2130706431", "1", "4294967295", "4294967296", "-1"]),
        address(rng),
        rng.pick(&["9", "5555", "65535", "65536", "0", "port"]),
    );
    if kind != "host" && !rng.chance(4) {
        text += &format!(" raddr {} rport {}", address(rng), rng.below(70_000));
    }
    for (rare, extra) in [(3, " generation 0"), (4, " ufrag abcd"), (5, " tcptype active"), (9, " network-cost 999")] {
        if rng.chance(rare) {
            text += extra;
        }
    }
    match rng.below(14) {
        0 => text.replace(' ', "  "),
        1 => text.rsplit_once(' ').unwrap().0.to_owned(),
        2 => format!("a={text}\r\n"),
        3 => format!(" {text}\t"),
        4 => text.replacen("candidate:", "candidat:", 1),
        _ => text,
    }
}

pub fn write_offers(directory: &str, seed: u64) {
    fastrand::seed(seed);
    let mut rng = Rng(seed ^ 0x9e37);
    let mut out = std::io::BufWriter::new(std::fs::File::create(format!("{directory}/offers.cases")).unwrap());
    let rng = &mut rng;
    for _ in 0..1500 {
        let codecs = [NegotiatedVideoCodec::H264, NegotiatedVideoCodec::H265Main, NegotiatedVideoCodec::H265Main10];
        let directions = [Direction::SendOnly, Direction::SendOnly, Direction::SendRecv, Direction::RecvOnly, Direction::Inactive];
        let offer = Offer {
            codec: *rng.pick(&codecs),
            profile: rng.chance(3).then(|| *rng.pick(&[0x64_0032, 0x42_e01f, 0x4d_0028, 0x42_002a, 0x64_002a])),
            extra: None,
            lite: rng.chance(4),
        };
        let mut rtc = peer_config(&offer).build(Instant::now());
        for port in 0..rng.below(3) {
            rtc.add_local_candidate(Candidate::host(SocketAddr::new([127, 0, 0, 1].into(), 40_000 + port as u16), "udp").unwrap());
        }
        let mut changes = rtc.sdp_api();
        for _ in 0..rng.below(2) {
            changes.add_media(*rng.pick(&[MediaKind::Audio, MediaKind::Video]), *rng.pick(&directions), None, None, None);
        }
        changes.add_media(MediaKind::Video, *rng.pick(&directions[..3]), None, None, None);
        if !rng.chance(8) {
            changes.add_media(MediaKind::Audio, *rng.pick(&directions), None, None, None);
        }
        if !rng.chance(12) {
            changes.add_channel("data".to_owned());
        }
        let mut sdp = changes.apply().unwrap().0.to_sdp_string();
        if !rng.chance(3) {
            sdp = damage(rng, &sdp);
        }
        let mut session = json!({"sessionId": "s", "serverIp": if rng.chance(12) { *rng.pick(&["192-0-2-9.host.example", "nowhere.example", "", "::1"]) } else { "127.0.0.1" }});
        if !rng.chance(3) {
            session["mediaConnectionInfo"] = json!({
                "ip": if rng.chance(12) { *rng.pick(&["192.0.2.42", "nowhere.example"]) } else { *rng.pick(&["127.0.0.1", "127-0-0-1.host.example"]) },
                "port": if rng.chance(12) { *rng.pick(&[0, 65_536]) } else { *rng.pick(&[4444, 65_535]) }, "usage": *rng.pick(&[2, 14, 15, 15, 17, 3]),
            });
        }
        if rng.chance(20) {
            session["iceTransportPolicy"] = (*rng.pick(&["relay", "all"])).into();
        }
        let codec = if rng.chance(8) { *rng.pick(&codecs) } else { offer.codec };
        writeln!(out, "{}", json!({"kind": "offer", "text": sdp, "session": session, "codec": format!("{codec:?}")})).unwrap();
        writeln!(out, "{}", json!({"kind": "target", "text": sdp})).unwrap();
    }
    for _ in 0..4000 {
        let endpoint = (!rng.chance(3)).then_some(*rng.pick(&["192.0.2.42:4444", "[2001:db8::1]:9"]));
        writeln!(out, "{}", json!({"kind": "candidate", "text": candidate(rng), "endpoint": endpoint})).unwrap();
    }
    for _ in 0..500 {
        let label: Vec<String> = (0..3 + rng.below(3)).map(|_| rng.pick(&["1", "255", "256", "0", "01", "+7", "x", "", "-1", "77"]).to_string()).collect();
        let host = if rng.chance(2) { format!("{}.example.com", label.join("-")) } else { label.join(".") };
        writeln!(out, "{}", json!({"kind": "host", "text": host})).unwrap();
        let kind = rng.below(22) as u32;
        let length = *rng.pick(&[0, 3, 4, 5, 6, 18, 18, 22, 26, 38]);
        let mut packet = vec![0; length];
        for (byte, value) in packet.iter_mut().zip(kind.to_le_bytes()) {
            *byte = value;
        }
        writeln!(out, "{}", json!({"kind": "input", "text": hex(packet)})).unwrap();
    }
}

/// Runs the shipped Rust client on the offer in `file`.
pub fn connect(file: &str) {
    crate::go_live();
    opennow_streamer_protocol::log::set_log_file(&format!("{file}.log")).expect("log");
    let case: Value = serde_json::from_slice(&std::fs::read(file).expect("offer")).expect("JSON");
    let (events, reported) = mpsc::sync_channel(4096);
    let (media, frames) = mpsc::sync_channel(case["capacity"].as_u64().unwrap() as usize);
    let started = negotiate(case["offer"].as_str().unwrap(), &session_of(&case), codec_of(&case), 300, events, media).expect("an answer");
    println!("answer {} {}", hex(&started.answer_sdp), hex(&started.local_candidate.candidate));
    let mut session = Some(started.session);
    let control = session.as_ref().unwrap().control();
    for line in std::io::stdin().lines() {
        let line = line.expect("command");
        let (command, argument) = line.split_once(' ').unwrap_or((&line, ""));
        let failure = match command {
            "poll" => Ok(()),
            "input" => control.send_input(bytes_of(argument), false),
            "partial" => control.send_input(bytes_of(argument), true),
            "keyframe" => control.request_keyframe(argument),
            "flush" => control.flush_input(Duration::from_millis(150)),
            "candidate" => session.as_ref().unwrap().add_remote_candidate(&IceCandidate {
                candidate: String::from_utf8(bytes_of(argument)).unwrap(),
                sdp_mid: None,
                sdp_m_line_index: None,
                username_fragment: None,
            }),
            "stop" => {
                session.take().unwrap().stop();
                Ok(())
            }
            other => panic!("unknown command {other}"),
        };
        let mut out = String::new();
        if let Err(error) = failure {
            out += &format!("error {} {error}\n", error.code());
        }
        while let Ok(event) = reported.try_recv() {
            out += &match event {
                TransportEvent::Connected => "event connected\n".to_owned(),
                TransportEvent::Disconnected(reason) => format!("event disconnected {reason}\n"),
                TransportEvent::InputReady(version) => format!("event input-ready {version}\n"),
                TransportEvent::InputUnavailable(reason) => format!("event input-unavailable {reason}\n"),
                TransportEvent::Log(line) => format!("event log {line}\n"),
                TransportEvent::Stats(stats) => format!(
                    "stats {} {} {} {}\n",
                    stats.ping_ms.is_some(),
                    stats.jitter_ms.is_some(),
                    stats.packet_loss_percent.map_or("none", |loss| if loss == 0.0 { "zero" } else { "some" }),
                    stats.socket_receive_bytes.is_some_and(|bytes| bytes > 0)
                ),
            };
        }
        while let Ok(frame) = frames.try_recv() {
            out += &format!(
                "{} {} {} {} {} {:?} {} {} {:?} {:?} {}\n",
                if frame.channels.is_some() { "audio" } else { "video" },
                frame.mid,
                frame.codec,
                frame.rtp_timestamp,
                frame.clock_rate_hz,
                frame.channels,
                frame.keyframe,
                frame.contiguous,
                frame.ssrc,
                frame.frame_index,
                hex(&frame.payload)
            );
        }
        println!("{out}.");
    }
}

struct Server {
    rtc: Rtc,
    socket: UdpSocket,
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    peer: SocketAddr,
    video: Mid,
    audio: Mid,
    channels: BTreeMap<String, ChannelId>,
    /// What to say when the input channel opens.
    greetings: Vec<Vec<u8>>,
    /// Whether the client is asked for its frames and events all the time.
    polling: bool,
    deaf: bool,
    rtp: usize,
    lost: Vec<usize>,
    repairs: Vec<u8>,
    timestamp: u64,
    lines: Vec<String>,
    log: std::path::PathBuf,
    origin: Instant,
}

impl Server {
    fn start(program: &str, scenario: &str, seed: u64) -> Self {
        fastrand::seed(seed);
        let codec = match scenario {
            "hevc" => NegotiatedVideoCodec::H265Main,
            "hevc10" => NegotiatedVideoCodec::H265Main10,
            _ => NegotiatedVideoCodec::H264,
        };
        let offer = Offer {
            codec,
            profile: (scenario == "high").then_some(0x64_0032),
            extra: (scenario == "microphone").then_some((MediaKind::Audio, Direction::RecvOnly)),
            lite: scenario == "lite",
        };
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
        let address = socket.local_addr().unwrap();
        let mut rtc = peer_config(&offer).build(Instant::now());
        if offer.lite {
            rtc.direct_api().start_dtls(false).unwrap();
        }
        rtc.add_local_candidate(Candidate::host(address, "udp").unwrap());
        let mut changes = rtc.sdp_api();
        if let Some((kind, direction)) = offer.extra {
            changes.add_media(kind, direction, None, None, None);
        }
        let video = changes.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
        let audio = changes.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
        changes.add_channel("server-bootstrap".to_owned());
        let (made, pending) = changes.apply().unwrap();
        let mut sdp = made.to_sdp_string();
        if scenario == "trickle" {
            sdp = sdp.lines().filter(|line| !line.contains("candidate")).map(|line| format!("{line}\r\n")).collect();
        }
        let case = json!({
            "offer": sdp, "codec": format!("{codec:?}"), "capacity": if scenario == "overload" { 4 } else { 512 },
            "session": {"sessionId": "s", "serverIp": "127.0.0.1", "mediaConnectionInfo": {"ip": "127.0.0.1", "port": address.port(), "usage": 15}},
        });
        let file = std::env::temp_dir().join(format!("opennow-peer-{}.json", std::process::id()));
        std::fs::write(&file, case.to_string()).unwrap();
        let mut child =
            Command::new(program).args(["peer", file.to_str().unwrap()]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("client");
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        std::fs::remove_file(&file).unwrap();
        let words: Vec<&str> = line.split_whitespace().collect();
        let text = |at: usize| String::from_utf8(bytes_of(words[at])).unwrap();
        rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&text(1)).unwrap()).unwrap();
        let peer = Candidate::from_sdp_string(&text(2)).unwrap().addr();
        let mut server = Self {
            rtc,
            socket,
            input: child.stdin.take(),
            output,
            child,
            peer,
            video,
            audio,
            channels: BTreeMap::new(),
            greetings: vec![match scenario {
                "legacy" => vec![0x0e, 2],
                "odd" => vec![0x0e, 3],
                _ => vec![0x0e, 2, 3, 0],
            }],
            polling: true,
            deaf: false,
            rtp: 0,
            lost: Vec::new(),
            repairs: Vec::new(),
            timestamp: 90_000,
            lines: Vec::new(),
            log: file.with_extension("json.log"),
            origin: Instant::now(),
        };
        match scenario {
            "late" => server.greetings.insert(0, vec![0x0d, 2]),
            "mute" => server.greetings.clear(),
            "absent" => server.deaf = true,
            _ => {}
        }
        if scenario == "trickle" {
            server.run(200);
            server.ask(&format!("candidate {}", hex("end-of-candidates")));
            let found = Candidate::host(address, "udp").unwrap().to_sdp_string();
            server.ask(&format!("candidate {}", hex(found)));
        }
        server
    }

    fn note(&mut self, line: String) {
        self.lines.push(format!("{} {line}", self.origin.elapsed().as_millis()));
    }

    fn ask(&mut self, command: &str) {
        writeln!(self.input.as_mut().unwrap(), "{command}").expect("client input");
        loop {
            let mut line = String::new();
            assert!(self.output.read_line(&mut line).expect("client output") > 0, "the client ended early");
            match line.trim_end() {
                "." => return,
                line => self.note(line.to_owned()),
            }
        }
    }

    fn withholds(&mut self, packet: &[u8]) -> bool {
        if packet.len() < 12 || packet[0] & 0xc0 != 0x80 || (192..=223).contains(&packet[1]) {
            return false;
        }
        if self.repairs.contains(&(packet[1] & 0x7f)) {
            return true;
        }
        self.rtp += 1;
        self.lost.contains(&self.rtp)
    }

    fn serve(&mut self) {
        let mut packet = [0_u8; 65_536];
        let received = crate::receive(&self.socket, &mut packet);
        if self.polling {
            self.ask("poll");
        }
        if self.deaf {
            return;
        }
        let now = Instant::now();
        if let Ok((length, source)) = received {
            let destination = self.socket.local_addr().unwrap();
            let contents = (&packet[..length]).try_into().unwrap();
            self.rtc.handle_input(Input::Receive(now, Receive { proto: Protocol::Udp, source, destination, contents })).unwrap();
        }
        self.rtc.handle_input(Input::Timeout(now)).unwrap();
        loop {
            match self.rtc.poll_output().unwrap() {
                Output::Timeout(_) => break,
                Output::Transmit(transmit) => {
                    if !self.withholds(&transmit.contents) {
                        let _ = self.socket.send_to(&transmit.contents, transmit.destination);
                    }
                }
                Output::Event(Event::ChannelOpen(id, label)) => {
                    let config = self.rtc.channel(id).and_then(|channel| channel.config().map(|c| format!("{} {:?}", c.ordered, c.reliability)));
                    self.note(format!("open {label} {}", config.unwrap_or_default()));
                    if label == "input_channel_v1" {
                        for greeting in self.greetings.clone() {
                            self.rtc.channel(id).unwrap().write(true, &greeting).unwrap();
                        }
                    }
                    self.channels.insert(label, id);
                }
                Output::Event(Event::ChannelData(data)) => {
                    let label = self.channels.iter().find(|(_, id)| **id == data.id).map_or("?", |(label, _)| label).to_owned();
                    self.note(format!("data {label} {} {}", data.binary, hex(&data.data)));
                }
                Output::Event(Event::ChannelClose(_)) => self.note("close".to_owned()),
                Output::Event(Event::KeyframeRequest(request)) => self.note(format!("keyframe {:?}", request.kind)),
                _ => {}
            }
        }
    }

    fn run(&mut self, millis: u64) {
        let until = Instant::now() + Duration::from_millis(millis);
        while Instant::now() < until {
            self.serve();
        }
    }

    fn until(&mut self, seconds: u64, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while !self.lines.iter().any(|line| line.contains(text)) {
            if Instant::now() > deadline {
                self.note(format!("NEVER {text}"));
                return;
            }
            self.serve();
        }
    }

    fn write(&mut self, mid: Mid, time: MediaTime, data: Vec<u8>) {
        let writer = self.rtc.writer(mid).unwrap();
        let params = *writer.payload_params().find(|params| mid == self.audio || params.spec().codec != Codec::Opus).unwrap();
        writer.write(params.pt(), Instant::now(), time, data).unwrap();
    }

    /// Sends a frame of `length` bytes and serves for eight milliseconds.
    fn frame(&mut self, rng: &mut Rng, keyframe: bool, length: usize) {
        let hevc = self.rtc.writer(self.video).unwrap().payload_params().any(|params| params.spec().codec == Codec::H265);
        let mut data: Vec<u8> = match (hevc, keyframe) {
            (true, true) => vec![0, 0, 0, 1, 0x26, 1],
            (true, false) => vec![0, 0, 0, 1, 2, 1],
            (false, true) => vec![0, 0, 0, 1, 0x67, 0x42, 0, 0x1f, 0xac, 0xd9, 0x40, 0, 0, 0, 1, 0x68, 0xce, 6, 0xe2, 0, 0, 0, 1, 0x65, 0x88],
            (false, false) => vec![0, 0, 0, 1, 0x41, 0x88],
        };
        data.extend((0..length).map(|_| 1 + rng.below(255) as u8));
        self.timestamp += 1_500;
        self.write(self.video, MediaTime::from_90khz(self.timestamp), data);
        self.run(8);
    }

    fn finish(mut self) {
        self.note("section end".to_owned());
        self.ask("stop");
        self.run(200);
        drop(self.input.take());
        assert!(self.child.wait().unwrap().success(), "the client failed");
        eprint!("{}", std::fs::read_to_string(&self.log).unwrap());
        std::fs::remove_file(&self.log).unwrap();
        for line in self.lines {
            println!("{line}");
        }
    }
}

fn input_packet(rng: &mut Rng, sound: bool) -> Vec<u8> {
    let (kind, length) = *rng.pick(&[(2_u32, 4), (3, 18), (4, 18), (5, 26), (7, 22), (8, 18), (9, 18), (10, 22), (12, 38), (13, 6), (19, 5)]);
    let length = if sound { length } else { *rng.pick(&[0, 3, length, length + 1, 5000]) };
    let kind = if sound { kind } else { *rng.pick(&[kind, 0, 6, 77]) };
    let mut packet: Vec<u8> = (0..length).map(|_| rng.below(256) as u8).collect();
    for (byte, value) in packet.iter_mut().zip(kind.to_le_bytes()) {
        *byte = value;
    }
    packet
}

pub fn serve(program: &str, scenario: &str, seed: u64) {
    crate::go_live();
    install_crypto();
    let rng = &mut Rng(seed);
    let mut server = Server::start(program, scenario, seed);
    match scenario {
        "absent" | "mute" => {
            if scenario == "mute" {
                server.until(10, "event connected");
                server.ask("input 030000000000000000000000000000000000");
            }
            server.until(25, "event disconnected");
            return server.finish();
        }
        _ => server.until(10, "event input-ready"),
    }
    match scenario {
        "malformed" => {
            for _ in 0..60 {
                let packet = input_packet(rng, false);
                server.ask(&format!("{} {}", if rng.chance(6) { "partial" } else { "input" }, hex(packet)));
                server.run(3);
            }
            for mid in ["", "seventeen-letters", "é", "none"] {
                server.ask(&format!("keyframe {mid}"));
                server.run(20);
            }
        }
        "candidates" => {
            for _ in 0..70 {
                let text = format!("candidate:1 1 udp 1 127.0.0.1 {} typ host", 20_000 + rng.below(1000));
                server.ask(&format!("candidate {}", hex(text)));
                // Long enough for either client to take each one before the next, also on Windows.
                server.run(25);
            }
            server.until(5, "event disconnected");
        }
        "silence" => {
            server.frame(rng, true, 3_000);
            server.run(1_200);
            server.deaf = true;
            server.until(60, "event disconnected");
        }
        "close" => {
            let id = server.channels[*rng.pick(&["input_channel_v1", "input_channel_partially_reliable"])];
            server.rtc.direct_api().close_data_channel(id);
            server.until(5, "event disconnected");
            server.ask("input 030000000000000000000000000000000000");
            server.ask("flush");
        }
        "overload" => {
            for _ in 0..3 {
                server.frame(rng, true, 500);
                // Still in the client's queue, it would take the place of one of the frames below.
                server.until(5, &format!(" {} 90000 ", server.timestamp));
                server.polling = false;
                for _ in 0..10 {
                    server.frame(rng, false, 500);
                }
                server.run(100);
                server.polling = true;
                server.run(20);
                for _ in 0..5 {
                    server.frame(rng, false, 500);
                }
                // Dropped frames are reported once a second.
                server.run(1_200);
            }
            server.frame(rng, true, 500);
        }
        "loss" => {
            server.frame(rng, true, 5_000);
            for n in 0..60 {
                if n % 6 == 2 {
                    server.lost.push(server.rtp + 2);
                }
                server.frame(rng, false, 5_000);
            }
            server.run(300);
            let writer = server.rtc.writer(server.video).unwrap();
            server.repairs = writer.payload_params().filter_map(|params| params.resend()).map(|pt| *pt).collect();
            server.lost.push(server.rtp + 1);
            for _ in 0..NACK_REPAIRABLE_FRAMES {
                server.frame(rng, false, 100);
            }
            server.run(100);
            server.frame(rng, true, 3_000);
            for _ in 0..10 {
                server.frame(rng, false, 3_000);
            }
        }
        _ => {
            for n in 0..150_u64 {
                let packet = input_packet(rng, true);
                server.ask(&format!("input {}", hex(packet)));
                if rng.chance(10) {
                    server.ask("flush");
                }
                server.frame(rng, n % 50 == 0, 200 + rng_length(n));
                server.write(server.audio, MediaTime::new(n * 960, Frequency::FORTY_EIGHT_KHZ), vec![0xf8, n as u8, 1]);
            }
            // The request makes the client drop every frame that is still on its way.
            server.until(5, &format!(" {} 90000 ", server.timestamp));
            let mid = server.video.to_string();
            server.ask(&format!("keyframe {mid}"));
            server.run(1_300);
            server.frame(rng, false, 500);
            server.frame(rng, true, 500);
            server.run(1_200);
        }
    }
    server.run(100);
    server.finish();
}

fn rng_length(n: u64) -> usize {
    (n as usize * 997) % 9_000
}
