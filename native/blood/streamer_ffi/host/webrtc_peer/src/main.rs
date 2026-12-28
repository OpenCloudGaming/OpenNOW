//! The media half of a stand-in WebRTC seat: it offers a session and plays pictures to whoever answers.
//!
//! usage: webrtc-peer HOST h264|h265. It prints `OFFER port sdp-as-json`, then what happens. It reads commands,
//! one per line: `ANSWER sdp-as-json`, `PLAY file` with each picture after its length in four bytes, `CLOSE` for the
//! input channel, and `QUIET` to send nothing more.
use std::io::{BufRead, Read, Write};
use std::net::UdpSocket;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use str0m::change::SdpAnswer;
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, RtcConfig};

const FPS: u32 = 60;

fn say(line: String) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn pictures(path: &str) -> Vec<Vec<u8>> {
    let mut file = std::fs::File::open(path).expect("pictures");
    let mut out = Vec::new();
    let mut length = [0; 4];
    while file.read_exact(&mut length).is_ok() {
        let mut picture = vec![0; u32::from_be_bytes(length) as usize];
        file.read_exact(&mut picture).expect("a whole picture");
        out.push(picture);
    }
    out
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let (host, hevc) = (&arguments[1], arguments[2] == "h265");
    let mut config = RtcConfig::new().clear_codecs().enable_opus(true);
    let codec = if hevc {
        config.codec_config().add_h265(96.into(), Some(97.into()), 1, 0, 153);
        Codec::H265
    } else {
        config = config.enable_h264(true);
        Codec::H264
    };
    let mut rtc = config.build(Instant::now());
    let socket = UdpSocket::bind((host.as_str(), 0)).expect("socket");
    socket.set_read_timeout(Some(Duration::from_millis(1))).expect("timeout");
    let address = socket.local_addr().expect("address");
    rtc.add_local_candidate(Candidate::host(address, "udp").expect("candidate"));
    let mut changes = rtc.sdp_api();
    changes.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
    let video = changes.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
    let audio = changes.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    changes.add_channel("server-bootstrap".to_owned());
    let (offer, pending) = changes.apply().expect("offer");
    let mut pending = Some(pending);
    say(format!("OFFER {} {}", address.port(), serde_json::to_string(&offer.to_sdp_string()).expect("JSON")));

    let (sender, commands) = mpsc::channel();
    std::thread::spawn(move || std::io::stdin().lock().lines().map_while(Result::ok).try_for_each(|line| sender.send(line)));
    let mut input = None;
    let mut playing = Vec::new().into_iter();
    let mut next = Instant::now();
    let (mut shown, mut sent, mut quiet, mut connected) = (0_u32, 0_u64, false, false);
    let mut buffer = vec![0; 65_536];
    loop {
        match commands.try_recv() {
            Ok(line) => match line.split_once(' ').unwrap_or((&line, "")) {
                ("ANSWER", sdp) => {
                    let sdp: String = serde_json::from_str(sdp).expect("JSON");
                    let answer = SdpAnswer::from_sdp_string(&sdp).expect("an answer");
                    rtc.sdp_api().accept_answer(pending.take().expect("one answer"), answer).expect("a matching answer");
                }
                ("PLAY", path) => {
                    playing = pictures(path).into_iter();
                    next = Instant::now();
                }
                ("CLOSE", _) => input.take().into_iter().for_each(|id| rtc.direct_api().close_data_channel(id)),
                ("QUIET", _) => quiet = true,
                (other, _) => panic!("unknown command {other}"),
            },
            Err(mpsc::TryRecvError::Disconnected) => return,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if rtc.handle_input(Input::Timeout(Instant::now())).is_err() {
            return;
        }
        loop {
            match rtc.poll_output().expect("output") {
                Output::Timeout(_) => break,
                Output::Transmit(packet) => {
                    let media = packet.contents.len() > 200 && packet.contents[0] & 0xc0 == 0x80;
                    sent += u64::from(media);
                    if !quiet {
                        let _ = socket.send_to(&packet.contents, packet.destination);
                    }
                    if media && sent % 8 == 0 {
                        // A keyframe sent at once does not fit in the client's receive buffer.
                        std::thread::sleep(Duration::from_micros(200));
                    }
                }
                Output::Event(Event::Connected) => {
                    connected = true;
                    say("CONNECTED".to_owned());
                }
                Output::Event(Event::ChannelOpen(id, label)) => {
                    say(format!("OPEN {label}"));
                    if label == "input_channel_v1" {
                        input = Some(id);
                        rtc.channel(id).expect("channel").write(true, &[0x0e, 0x02, 3, 0]).expect("version");
                    }
                }
                Output::Event(Event::ChannelData(data)) => {
                    say(format!("DATA {}", data.data.iter().map(|byte| format!("{byte:02x}")).collect::<String>()));
                }
                _ => {}
            }
        }
        if let Ok((length, source)) = socket.recv_from(&mut buffer)
            && let Ok(contents) = (&buffer[..length]).try_into()
        {
            let _ = rtc.handle_input(Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: address, contents }));
        }
        if connected && Instant::now() >= next && let Some(picture) = playing.next() {
            let at = Instant::now();
            for (mid, wanted, time, data) in [
                (video, codec, MediaTime::from_90khz(900_123 + u64::from(shown) * 90_000 / u64::from(FPS)), picture),
                (audio, Codec::Opus, MediaTime::new(48_321 + u64::from(shown) * 960, Frequency::FORTY_EIGHT_KHZ), vec![0xf8, 0xff, 0xfe]),
            ] {
                let writer = rtc.writer(mid).expect("writer");
                let pt = writer.payload_params().find(|params| params.spec().codec == wanted).expect("codec").pt();
                writer.write(pt, at, time, data).expect("write");
            }
            shown += 1;
            next += Duration::from_secs(1) / FPS;
            if playing.len() == 0 {
                say("PLAYED".to_owned());
            }
        }
    }
}
