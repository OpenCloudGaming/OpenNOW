//! One real session over local sockets. `serve` is the server: it runs a client program, plays a session
//! with it and prints all it received. `connect` is the Rust client; `../live.blood` is the Blood one.
//!
//! The server steers the client over its standard input, one command per line. The client answers each
//! with what happened since the last one and a line with a dot.

use super::*;
use crate::generate::{self, Rng, Stream};
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin, ChildStdout, Command as Process, Stdio};
use opennow_streamer_protocol::text_input::TextInputSlot;
use std::sync::mpsc::SyncSender;

const FRAME_INTERVAL: Duration = Duration::from_millis(16);
const STUN_PRIORITY: u16 = 0x0024;
const LOCAL: (&str, &str) = ("loc1", "local-password-value-01");
const REMOTE: (&str, &str) = ("remote01", "remote-password-with-36-byte-value-001");

fn bytes_of(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).expect("hex")).collect()
}

fn describe_live(event: &NvstReceiveEvent) -> String {
    match event {
        NvstReceiveEvent::TransportReady(stage) => format!("ready {stage}"),
        NvstReceiveEvent::InputReady(version) => format!("input-ready {version}"),
        NvstReceiveEvent::InputUnavailable(reason) => format!("input-unavailable {reason}"),
        NvstReceiveEvent::UserInput => "user-input".to_owned(),
        NvstReceiveEvent::TextRejected(reason) => format!("text-rejected {reason}"),
        NvstReceiveEvent::SessionTimer(timer) => {
            format!("timer {} {} {}", timer.timer_type, timer.seconds_left, timer.active)
        }
        NvstReceiveEvent::ServerTermination(end) => format!(
            "termination {} {:?} {} {} {}",
            end.wire_code, end.shutdown_reason, end.reason, end.session_alive, end.extended_code
        ),
        NvstReceiveEvent::MicrophoneError(message) => format!("microphone-error {message}"),
        NvstReceiveEvent::Cursor(message) => format!("cursor {}", hex(message)),
        NvstReceiveEvent::CursorCapture(captured) => format!("cursor-capture {captured}"),
        NvstReceiveEvent::RecoveryNeeded(NvstRecovery::Timeout { .. }) => "recovery timeout".to_owned(),
        NvstReceiveEvent::RecoveryNeeded(NvstRecovery::FrameProgress { last_assembled_frame_index, .. }) => {
            format!("recovery progress {last_assembled_frame_index:?}")
        }
        NvstReceiveEvent::FrameProgressStall { last_assembled_frame_index, recovery_required, .. } => {
            format!("stall {last_assembled_frame_index:?} {recovery_required}")
        }
        NvstReceiveEvent::Lifecycle(NvstReceiverState::Stopped(cause)) => format!("stopped {cause}"),
        other => {
            let mut out = String::new();
            describe(other, &mut out);
            out.trim_end().to_owned()
        }
    }
}

/// Does what the decoder and the window do with a frame.
fn show(feedback: &NvstFeedbackState, index: u32, bytes: u32, rtp_timestamp: u64) {
    let now = Instant::now();
    feedback.publish_accepted_frame(index, bytes, now);
    let presentation = feedback.presentation();
    presentation.admit(1, index, rtp_timestamp, 90_000, now);
    let sample = crate::presentation_timing::PresentationSample {
        generation: 1,
        scene_epoch: presentation.config().scene_epoch,
        presentation_time_ns: rtp_timestamp * 10_000_000 / 90_000 * 100,
        render_duration_ns: 1,
        vsync_interval_ns: 8_333_333,
        completion_kind: 3,
        valid_fields: 15,
        ..Default::default()
    };
    presentation.submit(sample, Instant::now());
}

/// Runs the shipped Rust client on the handoff in `file`.
pub fn connect(file: &str) {
    crate::go_live();
    opennow_streamer_protocol::log::set_log_file(&format!("{file}.log")).expect("log");
    let handoff: Value = serde_json::from_slice(&std::fs::read(file).expect("handoff")).expect("JSON");
    let config = NvstVideoConfig::from_legacy_handoff(&handoff, None).expect("a valid handoff");
    let socket = bind_nvst_udp(IpAddr::V4(Ipv4Addr::LOCALHOST), 0).expect("socket");
    let video = bind_nvst_udp(IpAddr::V4(Ipv4Addr::LOCALHOST), 0).expect("video socket");
    let mut rtc = create_nvst_bundle_rtc(&socket).expect("rtc");
    println!(
        "local {} {} {}",
        socket.local_addr().unwrap().port(),
        video.local_addr().unwrap().port(),
        nvst_local_bundle_identity(&mut rtc).dtls_fingerprint,
    );
    let feedback = config.feedback();
    config.bind_presentation(Arc::new(crate::presentation_timing::PresentationTimingState::default()));
    feedback.activate_presentation(1, 120, false, true);
    let (media, frames) = mpsc::sync_channel(256);
    let (events, reported) = mpsc::channel();
    let (play, gate) = mpsc::sync_channel(1);
    let mut play: Option<SyncSender<()>> = Some(play);
    let mut sessions = vec![
        spawn_nvst_udp_receiver_with_socket(
            config.clone(),
            media.clone(),
            events.clone(),
            Some(socket),
            Some(rtc),
            Arc::new(HidRuntime::new()),
            Some(gate),
        )
        .expect("session"),
    ];
    if config.mjolnir_udp_port().is_some() {
        sessions.push(spawn_nvst_mjolnir_receiver(video, config, media.clone(), events.clone()).expect("video"));
    }
    drop((media, events));
    let control = sessions[0].control();
    for line in std::io::stdin().lines() {
        let line = line.expect("command");
        let mut words = line.split(' ');
        let (command, argument) = (words.next().unwrap(), words.next().unwrap_or_default());
        let failure = match command {
            "poll" => None,
            "play" => play.as_ref().and_then(|play| play.try_send(()).err()).map(|error| error.to_string()),
            "refuse" => {
                play = None;
                None
            }
            "input" => control.queue_input(bytes_of(argument), false).err().map(|error| error.to_string()),
            "send" => control.send_input(bytes_of(argument), false).err().map(|error| error.to_string()),
            "text" => {
                let text = TextInputSlot::default().submit(&bytes_of(argument)).expect("text");
                control.queue_text(text, 0).err().map(|error| error.to_string())
            }
            "microphone" => control.set_microphone_enabled(argument == "on").err().map(|error| error.to_string()),
            "opus" => {
                let timestamp = words.next().unwrap().parse().unwrap();
                control.send_microphone_opus(bytes_of(argument), timestamp).err().map(|error| error.to_string())
            }
            "pause" => control.pause().err().map(|error| error.to_string()),
            "resume" => control.resume().err().map(|error| error.to_string()),
            "recover" => control.recover().err().map(|error| error.to_string()),
            "stop" => {
                sessions.drain(..).rev().for_each(NvstUdpReceiverSession::stop);
                None
            }
            other => panic!("unknown command {other}"),
        };
        let mut out = String::new();
        if let Some(error) = failure {
            writeln!(out, "error {error}").unwrap();
        }
        while let Ok(event) = reported.try_recv() {
            writeln!(out, "event {}", describe_live(&event)).unwrap();
        }
        while let Ok(frame) = frames.try_recv() {
            writeln!(
                out,
                "{} {} {:?} {} {} {:?} {} {} {:?} {} {:016x}",
                if frame.codec == "opus" { "audio" } else { "video" },
                frame.mid,
                frame.frame_index,
                frame.rtp_timestamp,
                frame.clock_rate_hz,
                frame.channels,
                frame.keyframe,
                frame.contiguous,
                frame.ssrc,
                frame.payload.len(),
                fnv1a(&frame.payload),
            )
            .unwrap();
            if let Some(index) = frame.frame_index {
                show(&feedback, index, frame.payload.len() as u32, frame.rtp_timestamp);
            }
        }
        let (rumbles, count) = feedback.haptics.take();
        for rumble in rumbles.iter().take(count).flatten() {
            writeln!(
                out,
                "rumble {} {} {} {} {:?}",
                rumble.controller_id, rumble.low_frequency, rumble.high_frequency, rumble.duration_ms, rumble.source_incarnation
            )
            .unwrap();
        }
        println!("{out}.");
    }
}

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Client {
    fn line(&mut self) -> String {
        let mut line = String::new();
        assert!(self.output.read_line(&mut line).expect("client output") > 0, "the client ended early");
        line.trim_end().to_owned()
    }

    fn ask(&mut self, command: &str) -> Vec<String> {
        writeln!(self.input, "{command}").expect("client input");
        let mut lines = Vec::new();
        loop {
            match self.line().as_str() {
                "." => return lines,
                line => lines.push(line.to_owned()),
            }
        }
    }
}

struct Server {
    socket: UdpSocket,
    rtc: Rtc,
    client: Client,
    peer: SocketAddr,
    video_peer: SocketAddr,
    handoff: Value,
    channels: BTreeMap<String, ChannelId>,
    greet: bool,
    lines: Vec<String>,
    video: Stream,
    deaf: bool,
    layout: &'static str,
    origin: Instant,
    log: std::path::PathBuf,
}

impl Server {
    fn start(program: &str, layout: &'static str, timeout_ms: u64) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
        let mut rtc = create_nvst_bundle_rtc(&socket).unwrap();
        let address = socket.local_addr().unwrap();
        let mut handoff = serde_json::json!({
            "clientUdpPort": 49005, "videoPeerIp": "127.0.0.1", "videoPeerPort": address.port(),
            "srtpAesKeyHex": generate::KEY, "srtpSaltHex": generate::GCM_SALT, "codec": "H265", "packetSize": 1280,
            "timeoutMs": timeout_ms, "pingVersion": 6, "pingPayload": "setup-ping",
            "localIceUsernameFragment": LOCAL.0, "localIcePassword": LOCAL.1,
            "remoteIceUsernameFragment": REMOTE.0, "remoteIcePassword": REMOTE.1,
            "remoteDtlsFingerprint": nvst_local_bundle_identity(&mut rtc).dtls_fingerprint,
            "audioTrack": {"payloadType": 111, "codec": "opus", "clockRateHz": 48000, "channels": 2, "mid": "0"},
            "microphoneOnBundle": true, "qosFeedbackVersion": 7, "qosTimingsVersion": 5, "qosBlobStatsVersion": 9,
            "framePacingFeedbackMode": 1, "presentationEstimator": {
                "jitterMode": 1, "jitterN": 16, "jitterStddevsX1000": 2000, "jitterOutlierUs": 50000, "jitterMinAdvanceUs": 0,
                "jitterMaxAdvanceUs": 20000, "renderMode": 1, "renderN": 16, "renderStddevsX1000": 2000, "renderMinTimeUs": 1,
                "renderMaxTimeUs": 20000,
            },
        });
        match layout {
            "unified" => handoff["unifiedSocket"] = true.into(),
            "dedicated" => handoff["mjolnirUdpPort"] = address.port().into(),
            _ => handoff["rtcpOnSctp"] = true.into(),
        }
        let file = std::env::temp_dir().join(format!("opennow-live-{}.json", std::process::id()));
        std::fs::write(&file, handoff.to_string()).unwrap();
        let mut child = Process::new(program)
            .args(["connect", file.to_str().unwrap()])
            .env("OPENNOW_NVST_TRACE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("client");
        let mut client =
            Client { input: child.stdin.take().unwrap(), output: BufReader::new(child.stdout.take().unwrap()), child };
        let hello = client.line();
        std::fs::remove_file(&file).unwrap();
        let words: Vec<&str> = hello.splitn(4, ' ').collect();
        let at = |port: &str| SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port.parse().unwrap());
        let (peer, video_peer) = (at(words[1]), at(words[2]));
        rtc.add_local_candidate(Candidate::host(address, "udp").unwrap());
        rtc.add_remote_candidate(Candidate::host(peer, "udp").unwrap());
        let creds = |(ufrag, pass): (&str, &str)| IceCreds { ufrag: ufrag.to_owned(), pass: pass.to_owned() };
        let mut api = rtc.direct_api();
        api.set_ice_controlling(false);
        api.set_local_ice_credentials(creds(REMOTE));
        api.set_remote_ice_credentials(creds(LOCAL));
        api.set_remote_fingerprint(parse_nvst_fingerprint(words[3]).unwrap());
        api.declare_media(Mid::from("0"), MediaKind::Audio);
        api.declare_media(Mid::from("2"), MediaKind::Audio);
        api.expect_stream_rx(Ssrc::from(1), None, Mid::from("2"), None);
        api.declare_stream_tx(Ssrc::from(42), None, Mid::from("0"), None);
        api.start_dtls(false).unwrap();
        Self {
            socket,
            rtc,
            client,
            peer,
            video_peer: if layout == "dedicated" { video_peer } else { peer },
            handoff,
            channels: BTreeMap::new(),
            greet: true,
            lines: Vec::new(),
            video: Stream { index: 10, stream_packet_index: 1, frame: 1, blocks: 0, packet_size: 1280 },
            deaf: false,
            layout,
            origin: Instant::now(),
            log: file.with_extension("json.log"),
        }
    }

    fn note(&mut self, line: String) {
        self.lines.push(format!("{} {line}", self.origin.elapsed().as_millis()));
    }

    fn ask(&mut self, command: &str) {
        for line in self.client.ask(command) {
            self.note(line);
        }
    }

    fn section(&mut self, name: &str) {
        self.note(format!("section {name}"));
    }

    fn serve(&mut self) {
        let mut packet = [0_u8; 65_536];
        let received = crate::receive(&self.socket, &mut packet);
        self.ask("poll");
        if self.deaf {
            return;
        }
        let now = Instant::now();
        if let Ok((length, source)) = received {
            let bytes = &packet[..length];
            if source == self.peer && (!looks_like_stun(bytes) || find_stun_attribute(bytes, STUN_PRIORITY).is_some()) {
                let destination = self.socket.local_addr().unwrap();
                let contents = bytes.try_into().unwrap();
                self.rtc
                    .handle_input(Input::Receive(now, Receive { proto: RtcProtocol::Udp, source, destination, contents }))
                    .unwrap();
            } else if looks_like_stun(bytes) {
                let name = find_stun_attribute(bytes, STUN_ATTR_USERNAME).unwrap_or_default().1.to_vec();
                let from = if source == self.peer { "bundle" } else { "video" };
                self.note(format!("ping {from} {}", String::from_utf8_lossy(&name)));
            }
        }
        self.rtc.handle_input(Input::Timeout(now)).unwrap();
        loop {
            match self.rtc.poll_output().unwrap() {
                Output::Timeout(_) => break,
                Output::Transmit(transmit) => {
                    self.socket.send_to(&transmit.contents, self.peer).unwrap();
                }
                Output::Event(Event::Connected) => self.rtc.direct_api().start_sctp(false),
                Output::Event(Event::ChannelOpen(id, label)) => {
                    let config = self.rtc.channel(id).and_then(|channel| channel.config().map(|config| format!("{} {:?}", config.ordered, config.reliability)));
                    self.note(format!("open {label} {}", config.unwrap_or_default()));
                    if self.greet && label == "control_channel_reliable" {
                        self.rtc.channel(id).unwrap().write(true, &[0x0e, 0x02, 0x02, 0x00]).unwrap();
                    }
                    self.channels.insert(label, id);
                }
                Output::Event(Event::ChannelData(data)) => {
                    let label = self.channels.iter().find(|(_, id)| **id == data.id).map_or("?", |(label, _)| label).to_owned();
                    self.note(format!("data {label} {}", hex(&data.data)));
                }
                Output::Event(Event::ChannelClose(id)) => {
                    let label = self.channels.iter().find(|(_, open)| **open == id).map_or("?", |(label, _)| label).to_owned();
                    self.note(format!("close {label}"));
                }
                Output::Event(Event::RtpPacket(packet)) => self.note(format!(
                    "rtp {} {} {} {} {}",
                    *packet.header.ssrc,
                    *packet.header.payload_type,
                    packet.header.sequence_number,
                    packet.header.timestamp,
                    hex(&packet.payload)
                )),
                _ => {}
            }
        }
    }

    fn run(&mut self, millis: u64) {
        self.run_until(Instant::now() + Duration::from_millis(millis));
    }

    fn run_until(&mut self, until: Instant) {
        while Instant::now() < until {
            self.serve();
        }
    }

    /// Serves until some line since `from` contains `text`.
    fn until(&mut self, from: usize, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !self.lines[from..].iter().any(|line| line.contains(text)) {
            if Instant::now() > deadline {
                self.note(format!("NEVER {text}"));
                return;
            }
            self.serve();
        }
    }

    /// Leaves out empty messages. sctp-proto never sends them, and then nothing after one arrives on an ordered channel.
    fn tell(&mut self, label: &str, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let id = self.channels[label];
        assert!(self.rtc.channel(id).unwrap().write(true, bytes).unwrap());
    }

    fn connect(&mut self) {
        self.section("connect");
        self.until(0, "open input_channel_partially_reliable");
        self.run(150);
        self.section("play");
        self.ask("play");
        self.until(0, "input-ready");
        self.run(100);
    }

    /// Sends one frame, leaving out the packets `lost` names.
    fn frame(&mut self, rng: &mut Rng, keyframe: bool, len: usize, lost: impl Fn(usize) -> bool) {
        let number = self.video.frame;
        let nal = if keyframe { 19 << 1 } else { 1 << 1 };
        let coded = [&[0, 0, 0, 1, nal, 1][..], &generate::slice_bytes(rng, len)].concat();
        let payload = [generate::sender_header(rng, if keyframe { 2 } else { 1 }, coded.len(), number), coded].concat();
        let mut packets: Vec<(u64, Vec<u8>)> =
            self.video.packetize(&payload, 20, 200, true).into_iter().map(|packet| (packet.index, packet.bytes)).collect();
        seal(&self.handoff, &mut packets);
        for (at, (_, packet)) in packets.iter().enumerate() {
            if !lost(at) {
                self.socket.send_to(packet, self.video_peer).unwrap();
            }
        }
    }

    /// Sends frames on a fixed schedule, so that a session lasts as long whatever the client's timers do.
    fn frames(&mut self, rng: &mut Rng, count: usize, lost: impl Fn(usize, usize) -> bool) {
        let start = Instant::now();
        for frame in 0..count {
            self.frame(rng, false, 9_000, |packet| lost(frame, packet));
            self.run_until(start + FRAME_INTERVAL * (frame as u32 + 1));
        }
    }

    fn finish(mut self) {
        self.section("end");
        self.ask("stop");
        self.run(300);
        let Client { mut child, input, .. } = self.client;
        drop(input);
        assert!(child.wait().unwrap().success(), "the client failed");
        eprint!("{}", std::fs::read_to_string(&self.log).unwrap());
        std::fs::remove_file(&self.log).unwrap();
        for line in self.lines {
            println!("{line}");
        }
    }
}

/// An input packet that does not end the session.
fn sound_input(rng: &mut Rng) -> Vec<u8> {
    loop {
        let packet = generate::whole_input_packet(rng);
        if NvstInputCodec::default().encode(&packet, 0).is_ok() {
            return packet;
        }
    }
}

fn everything(server: &mut Server, rng: &mut Rng) {
    if server.layout == "plain" {
        // No word about the cursor until the client stops waiting for it.
        server.section("cursor timeout");
        server.run(3_300);
    } else {
        server.tell("control_channel_reliable", &[0x0f, 0x01, 4, 0, 5, 0, 0, 0]);
        server.run(100);
    }
    server.section("input");
    for _ in 0..200 {
        let event = sound_input(rng);
        server.ask(&format!("{} {}", if rng.chance(4) { "send" } else { "input" }, hex(&event)));
        server.run(3);
    }
    server.run(150);
    server.section("text");
    for text in ["plain", "é世界🦫\r\n", &"long text ".repeat(300)] {
        server.ask(&format!("text {}", hex(text.as_bytes())));
        server.run(60);
    }
    server.section("server messages");
    for step in 0..120 {
        let label = if step % 3 == 0 { "control_channel_partially_reliable" } else { "control_channel_reliable" };
        server.tell(label, &generate::server_packet(rng));
        server.run(4);
    }
    for (code, payload) in [(0x104_u16, &[60, 0, 0, 0][..]), (0x105, &[0; 4]), (0x104, &[1]), (0x112, &[0, 0, 0, 0, 1, 0, 0, 0]), (0x777, &[])] {
        server.tell("control_channel_reliable", &[&code.to_le_bytes()[..], &(payload.len() as u16).to_le_bytes(), payload].concat());
        server.run(20);
    }
    for (label, bytes) in [
        ("cursor_channel", &[1, 2, 0, 0][..]),
        ("cursor_channel", &[0, 9, 1, 0, 2, 0, 3]),
        ("cursor_channel", &[7; 40]),
        ("rtcp_on_sctp_private", &[0x81, 0xc9, 0, 1, 0, 0, 0, 1]),
    ] {
        if server.channels.contains_key(label) {
            server.tell(label, bytes);
            server.run(10);
        }
    }
    server.section("microphone");
    server.ask("opus 010203 0");
    server.ask("microphone on");
    for n in 0..40_u32 {
        server.ask(&format!("opus f8ff{n:02x} {}", n * 960));
        server.run(5);
    }
    server.run(60);
    server.ask("microphone off");
    server.ask("opus f8 1");
    server.run(30);
    server.section("audio");
    let start = Instant::now();
    for n in 0..200_u64 {
        // On a schedule. A sender slower than its own timestamps makes the client drop audio.
        server.run_until(start + Duration::from_millis(5) * n as u32);
        // One lost packet, one pair out of order.
        let sequence = match n {
            60 => continue,
            100 => 101,
            101 => 100,
            n => n,
        } + 1;
        server
            .rtc
            .direct_api()
            .stream_tx(&Ssrc::from(42))
            .unwrap()
            .write_rtp(str0m::rtp::RtpWrite::new(111.into(), sequence.into(), sequence as u32 * 240, Instant::now(), vec![0xf8, n as u8]));
    }
    server.run(150);
    if server.handoff.get("rtcpOnSctp").is_none() {
        server.section("video");
        server.frame(rng, true, 30_000, |_| false);
        server.run(10);
        server.frames(rng, 60, |_, _| false);
        server.section("video with repairable loss");
        server.frames(rng, 60, |frame, packet| frame % 7 == 3 && packet == 2);
        server.section("video with lost packets");
        let from = server.lines.len();
        let end = Instant::now() + FRAME_INTERVAL * 5 + Duration::from_millis(410);
        server.frames(rng, 30, |frame, packet| frame == 5 && packet < 5);
        server.until(from, "data control_channel_reliable 0203");
        server.run_until(end);
        server.section("a new keyframe");
        server.frame(rng, true, 30_000, |_| false);
        server.frames(rng, 30, |_, _| false);
        server.section("pause");
        server.ask("pause");
        server.run(30);
        server.frames(rng, 5, |_, _| false);
        server.ask("resume");
        server.run(30);
        server.frame(rng, true, 30_000, |_| false);
        server.frames(rng, 10, |_, _| false);
        server.section("recover");
        server.ask("recover");
        server.run(30);
        server.frame(rng, true, 30_000, |_| false);
        server.frames(rng, 10, |_, _| false);
    }
    // The client logs its counters every ten seconds.
    server.section("statistics");
    server.run_until(server.origin + Duration::from_millis(10_600));
}

pub fn serve(program: &str, scenario: &str, seed: u64) {
    crate::go_live();
    let mut rng = Rng(seed);
    let layout = match scenario {
        "dedicated" => "dedicated",
        "plain" => "plain",
        _ => "unified",
    };
    let mut server = Server::start(program, layout, if scenario == "silence" { 600 } else { 30_000 });
    if scenario == "refused" {
        server.section("connect");
        server.until(0, "open input_channel_partially_reliable");
        server.run(150);
        server.section("refuse");
        server.ask("refuse");
        server.run(300);
        return server.finish();
    }
    server.connect();
    match scenario {
        "unified" | "dedicated" | "plain" => everything(&mut server, &mut rng),
        "malformed" => {
            server.section("malformed");
            for _ in 0..40 {
                let event = generate::input_packet(&mut rng);
                server.ask(&format!("input {}", hex(&event)));
                server.run(3);
            }
            server.run(300);
        }
        "termination" => {
            let wire: u32 = *rng.pick(&[0x8003_0023, 0x8003_0000, 0x8003_0006, 0x8003_001a, 0x8011_0001, 5]);
            server.section("termination");
            server.tell("control_channel_reliable", &[&[0x09, 0x01, 4, 0][..], &wire.to_be_bytes()].concat());
            server.run(300);
        }
        "silence" => {
            server.section("silence");
            server.frame(&mut rng, true, 9_000, |_| false);
            server.run(200);
            server.deaf = true;
            server.run(2_000);
        }
        label => {
            server.section("input");
            for _ in 0..20 {
                let event = sound_input(&mut rng);
                server.ask(&format!("input {}", hex(&event)));
                server.run(3);
            }
            server.run(100);
            server.section("close");
            let id = *server.channels.get(label).unwrap_or_else(|| panic!("no scenario or channel {label}"));
            server.rtc.direct_api().close_data_channel(id);
            server.run(400);
        }
    }
    server.finish();
}
