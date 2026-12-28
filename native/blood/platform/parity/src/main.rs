//! Runs a script of media operations against the Rust modules and prints what each one answered.
//! `../parity.blood` runs the same script against the Blood package.
#![allow(dead_code, unused_imports)]

mod audio_playout {
    include!(concat!(env!("OUT_DIR"), "/audio_playout.rs"));
}

mod h264 {
    include!(concat!(env!("OUT_DIR"), "/h264.rs"));
}

mod linux_pixels {
    pub enum PixelFormat {
        Nv12,
        I420,
        Nv24,
        P010,
        P410,
        Bgra8,
        Rgba8,
    }
}

mod media {
    use crate::linux_pixels as opennow_streamer_platform_linux;
    use opennow_streamer_protocol::{RecordingCompletion, RecordingCutReason};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel};
    use std::sync::{Arc, Mutex, Weak};
    include!(concat!(env!("OUT_DIR"), "/media.rs"));

    pub fn tapped(frames: &[EncodedFrame], completion: RecordingCompletion) -> EncodedRecordingReceiver {
        let tap = RecordingTap::default();
        let receiver = tap.subscribe().unwrap();
        frames.iter().for_each(|frame| tap.publish(frame));
        tap.close(completion);
        receiver
    }
}

mod recording {
    include!(concat!(env!("OUT_DIR"), "/recording.rs"));

    pub fn avc(data: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let repacked = annexb_to_avcc(data);
        (repacked.config_record, repacked.packetized)
    }

    pub fn hevc(data: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
        annexb_to_hvcc(data).map(|repacked| (repacked.config_record, repacked.packetized))
    }

    pub fn picture(frame: &EncodedFrame, codec: MediaVideoCodec) -> bool {
        has_video_picture(frame, codec)
    }
}

mod replay {
    include!(concat!(env!("OUT_DIR"), "/replay.rs"));

    /// Feeds each frame at its scripted arrival, also after the buffer took the real time for a new origin.
    pub fn buffered(config: ReplayBufferConfig, reserved: usize, frames: &[(Duration, EncodedFrame)]) -> ReplaySnapshot {
        let started = Instant::now();
        let mut buffer = Buffer {
            config,
            frames: VecDeque::new(),
            bytes: 0,
            origin: started,
            video: None,
            audio: None,
            latest: Duration::ZERO,
            cancelled: Arc::default(),
            reserved: Arc::default(),
        };
        for (arrival, frame) in frames {
            let origin = buffer.origin;
            buffer.push(frame, reserved, started + *arrival);
            if buffer.origin != origin {
                buffer.origin = started + *arrival;
            }
        }
        buffer.reserved.store(buffer.bytes, Ordering::Release);
        ReplaySnapshot { frames: buffer.frames, cancelled: buffer.cancelled, reserved: buffer.reserved }
    }

    pub fn describe(snapshot: &ReplaySnapshot) -> String {
        let mut out = format!("{}", snapshot.reserved.load(Ordering::Acquire));
        for kept in &snapshot.frames {
            out += &format!(" {}:{}", kept.time.as_nanos(), kept.frame.timestamp);
        }
        out
    }
}

mod video_queue {
    include!(concat!(env!("OUT_DIR"), "/video_queue.rs"));

    pub fn waiting(queue: &VideoQueue) -> usize {
        queue.state.lock().unwrap().frames.len()
    }
}

use media::*;
use opennow_streamer_protocol::{RecordingCompletion, RecordingCutReason, ReplayBufferConfig};
use std::io::BufRead;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "-".to_owned();
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

struct Args<'a>(std::str::Split<'a, char>);

impl Args<'_> {
    fn int(&mut self) -> u64 {
        self.0.next().unwrap().parse().unwrap()
    }
    fn flag(&mut self) -> bool {
        self.int() != 0
    }
    fn bytes(&mut self) -> Vec<u8> {
        let text = self.0.next().unwrap().trim_start_matches('-');
        (0..text.len() / 2).map(|at| u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).unwrap()).collect()
    }
    fn text(&mut self) -> String {
        String::from_utf8(self.bytes()).unwrap()
    }
    fn video(&mut self) -> MediaVideoCodec {
        [MediaVideoCodec::H264, MediaVideoCodec::H265, MediaVideoCodec::Av1][self.int() as usize]
    }
    fn stream(&mut self) -> MediaStreamConfig {
        MediaStreamConfig { codec: self.video(), width: self.int() as u32, height: self.int() as u32, ..Default::default() }
    }
    fn frame(&mut self) -> (Duration, EncodedFrame) {
        let arrival = Duration::from_millis(self.int());
        let codec = match self.int() {
            0 => MediaCodec::H264,
            1 => MediaCodec::H265,
            2 => MediaCodec::Av1,
            3 => MediaCodec::Unsupported("vp9".to_owned()),
            channels => MediaCodec::Opus { channels: (channels - 4) as u8 },
        };
        let frame = EncodedFrame {
            mid: if matches!(codec, MediaCodec::Opus { .. }) { "audio" } else { "video" }.to_owned(),
            codec,
            timestamp: self.int(),
            clock_rate_hz: self.int() as u32,
            keyframe: self.flag(),
            contiguous: self.flag(),
            data: self.bytes().into(),
            frame_index: None,
            ssrc: None,
        };
        (arrival, frame)
    }
}

fn repacked((config, packet): (Vec<u8>, Vec<u8>)) -> String {
    format!("{} {}", hex(&config), hex(&packet))
}

fn ending(completion: RecordingCompletion) -> &'static str {
    match completion {
        RecordingCompletion::Complete => "complete",
        RecordingCompletion::Cut { reason: RecordingCutReason::Discontinuity } => "discontinuity",
        RecordingCompletion::Cut { reason: RecordingCutReason::QueueOverflow } => "queue-overflow",
        RecordingCompletion::Cut { reason: RecordingCutReason::Interrupted } => "interrupted",
    }
}

fn main() {
    let directory = std::env::temp_dir().join(format!("opennow-platform-parity-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let output = directory.join("parity.mkv");
    let saved = || {
        let bytes = std::fs::read(&output).unwrap();
        std::fs::remove_file(&output).unwrap();
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0);
        hex(&bytes)
    };
    let mut frames: Vec<(Duration, EncodedFrame)> = Vec::new();
    let mut sets = h264::H264ParameterSets::default();
    let mut playout = audio_playout::AudioPlayoutBuffer::new(2);
    let mut queue = video_queue::VideoQueue::new(1);
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut args = Args(line.split(' '));
        let answer = match args.0.next().unwrap() {
            "frame" => {
                frames.push(args.frame());
                "ok".to_owned()
            }
            "record" => {
                let stream = args.stream();
                let completion = [
                    RecordingCompletion::Complete,
                    RecordingCompletion::Cut { reason: RecordingCutReason::Discontinuity },
                    RecordingCompletion::Cut { reason: RecordingCutReason::Interrupted },
                ][args.int() as usize];
                let sent: Vec<_> = frames.drain(..).map(|(_, frame)| frame).collect();
                match recording::record_matroska(&output, stream, tapped(&sent, completion)) {
                    Ok(done) => {
                        format!("ok {} {} {} {}", done.media.video_packets, done.media.audio_packets, ending(done.completion), saved())
                    }
                    Err(error) => format!("error {} {}", error.completion.map_or("none", ending), error.message),
                }
            }
            "clip" => {
                let stream = args.stream();
                let config = ReplayBufferConfig {
                    enabled: true,
                    duration: Duration::from_secs(args.int()),
                    memory_bytes: args.int() as usize,
                };
                let reserved = args.int() as usize;
                let snapshot = replay::buffered(config, reserved, &std::mem::take(&mut frames));
                let kept = replay::describe(&snapshot);
                if kept.split(' ').count() == 1 {
                    println!("not-ready {kept}");
                    continue;
                }
                match recording::record_replay_matroska(&output, stream, snapshot, &AtomicBool::new(false)) {
                    Ok(done) => format!("ok {} {} {} {kept}", done.video_packets, done.audio_packets, saved()),
                    Err(error) => format!("error {error} {kept}"),
                }
            }
            "avc" => repacked(recording::avc(&args.bytes())),
            "hevc" => recording::hevc(&args.bytes()).map_or_else(|error| format!("error {error}"), repacked),
            "av1" => recording::av1_codec_private(&args.bytes()).map_or_else(|error| format!("error {error}"), |config| hex(&config)),
            "picture" => {
                let codec = args.video();
                let frame = EncodedFrame { data: args.bytes().into(), ..blank() };
                recording::picture(&frame, codec).to_string()
            }
            "sets-new" => {
                sets = Default::default();
                "ok".to_owned()
            }
            "sets-retain" => {
                let kept = sets.retain(&args.bytes());
                format!("{} {}", kept.err().unwrap_or_else(|| "ok".to_owned()), hex(&sets.replay()))
            }
            "playout-new" => {
                playout = audio_playout::AudioPlayoutBuffer::new(args.int() as usize);
                "ok".to_owned()
            }
            "playout-push" => {
                let samples: Vec<f32> = args.bytes().chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
                playout.push(&samples).to_string()
            }
            "playout-fill" => {
                let mut samples = vec![9.0_f32; args.int() as usize];
                playout.fill(&mut samples);
                hex(&samples.iter().flat_map(|sample| sample.to_le_bytes()).collect::<Vec<_>>())
            }
            "playout-clear" => {
                playout.clear();
                "ok".to_owned()
            }
            "queue-new" => {
                queue = video_queue::VideoQueue::new(args.int() as usize);
                "ok".to_owned()
            }
            "queue-push" => {
                let frame = EncodedFrame { timestamp: args.int(), keyframe: args.flag(), contiguous: args.flag(), ..blank() };
                match queue.push(frame) {
                    Ok(pushed) => format!("{} {}", pushed.dropped, pushed.request_keyframe),
                    Err(()) => "closed".to_owned(),
                }
            }
            "queue-pop" if video_queue::waiting(&queue) == 0 => "empty".to_owned(),
            "queue-pop" => {
                let packet = queue.pop_packet().unwrap();
                format!("{} {} {}", packet.frame.timestamp, packet.generation, packet.reset_decoder)
            }
            "queue-submit" => queue.submit_if_current(args.int(), || ()).is_some().to_string(),
            "queue-clear" => {
                queue.clear();
                "ok".to_owned()
            }
            "queue-hold" => {
                queue.hold_keyframe_request();
                "ok".to_owned()
            }
            "queue-close" => {
                queue.close();
                "ok".to_owned()
            }
            "chord" => ShortcutChord::parse(&args.text()).map_or("none".to_owned(), |c| format!("{} {}", c.virtual_key, c.modifiers)),
            "bindings" => {
                let bindings = StreamShortcutBindings::from_json(&serde_json::from_str(&args.text()).unwrap());
                let mut out = String::new();
                for virtual_key in 0..256 {
                    for modifiers in 0..16 {
                        if let Some(action) = bindings.action(virtual_key, modifiers) {
                            out += &format!("{virtual_key}:{modifiers}:{} ", action.protocol_name());
                        }
                    }
                }
                out
            }
            other => panic!("unknown operation {other}"),
        };
        println!("{answer}");
    }
    std::fs::remove_dir_all(directory).unwrap();
}

fn blank() -> EncodedFrame {
    EncodedFrame {
        mid: "video".to_owned(),
        codec: MediaCodec::H264,
        data: Vec::new().into(),
        frame_index: None,
        timestamp: 0,
        clock_rate_hz: 90_000,
        keyframe: true,
        contiguous: true,
        ssrc: None,
    }
}
