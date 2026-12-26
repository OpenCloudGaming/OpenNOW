//! Runs the commands on standard input through a `LinuxSession` and prints what came back.
//! `session.blood` does the same with the Blood session, and `run.py` holds the two together.

use opennow_streamer_platform_linux::{
    BackendEvent, DecodedVideoFrame, DecoderPreference, EncodedVideoFrame, FramePlane, LinuxSession, SessionConfig, StreamFormat, VideoCodec,
};
use std::io::Read;
use std::time::{Duration, Instant};

/// In the order of `--decoder` in `run.py`.
const PREFERENCES: [DecoderPreference; 8] = [
    DecoderPreference::SoftwareOnly,
    DecoderPreference::Automatic,
    DecoderPreference::HardwareOnly,
    DecoderPreference::VulkanOnly,
    DecoderPreference::CudaOnly,
    DecoderPreference::VaApiOnly,
    DecoderPreference::V4l2Only,
    DecoderPreference::MediaCodecOnly,
];

struct Input {
    bytes: Vec<u8>,
    at: usize,
}

impl Input {
    fn number(&mut self, size: usize) -> u64 {
        self.take(size).iter().rev().fold(0, |sum, byte| sum << 8 | u64::from(*byte))
    }

    fn take(&mut self, size: usize) -> Vec<u8> {
        self.at += size;
        self.bytes[self.at - size..self.at].to_vec()
    }
}

fn describe(f: StreamFormat) -> String {
    format!(
        "{}x{} {:?} {:?} {:?} {:?} {:?} {:?}",
        f.width, f.height, f.pixel_format, f.color_range, f.color_matrix, f.color_transfer, f.color_primaries, f.chroma_location
    )
}

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |sum, byte| (sum ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3))
}

fn picture(frame: DecodedVideoFrame) {
    let planes: Vec<String> = frame.planes.iter().map(plane).collect();
    println!("picture {} {} {}", frame.timestamp_us, describe(frame.format), planes.join(" "));
    if let Some(shared) = &frame.dmabuf {
        let layers: Vec<String> = shared
            .layers
            .iter()
            .map(|l| {
                let planes: Vec<String> =
                    l.planes.iter().map(|p| format!("{}+{}/{}", p.object_index, p.offset, p.pitch)).collect();
                format!("{:x}:{}", l.format, planes.join(","))
            })
            .collect();
        let modifiers: Vec<String> = shared.objects.iter().map(|o| format!("{:x}", o.format_modifier)).collect();
        println!("dmabuf {} {}", modifiers.join(","), layers.join(" "));
    }
    if let Some(image) = &frame.vulkan {
        match image.download_nv12() {
            Ok(planes) => println!("vulkan {}", planes.iter().map(plane).collect::<Vec<_>>().join(" ")),
            Err(error) => println!("vulkan {error}"),
        }
    }
}

fn plane(p: &FramePlane) -> String {
    format!("{}x{}:{:016x}", p.stride, p.rows, hash(&p.data))
}

fn event(event: BackendEvent) {
    match event {
        BackendEvent::StateChanged(state) => println!("event state {state:?}"),
        BackendEvent::DecoderSelected(backend) => println!("event selected {backend:?}"),
        BackendEvent::DecoderChanged { from, to, reason } => println!("event changed {from:?} {to:?} {reason}"),
        BackendEvent::FormatChanged(format) => println!("event format {}", describe(format)),
        BackendEvent::NeedKeyframe => println!("event keyframe"),
        BackendEvent::QueueOverflow { media, count } => println!("event overflow {media} {count}"),
        BackendEvent::DeviceLost { subsystem, reason } => println!("event lost {subsystem:?} {reason}"),
        BackendEvent::Error(message) => println!("event error {message}"),
        _ => println!("event other"),
    }
}

/// Waits until the worker has been quiet for long enough to have finished the last command.
fn settle(session: &LinuxSession, pictures: &mut Vec<DecodedVideoFrame>) {
    let mut seen = session.decode_timings().submissions_total;
    let mut quiet = Instant::now();
    let enough = std::env::var("SETTLE_MS").map_or(12, |text| text.parse().unwrap());
    while quiet.elapsed() < Duration::from_millis(enough) {
        if let Some(frame) = session.recv_frame_timeout(Duration::from_millis(2)) {
            pictures.push(frame);
            quiet = Instant::now();
        }
        let now = session.decode_timings().submissions_total;
        if now != seen {
            seen = now;
            quiet = Instant::now();
        }
    }
}

fn main() {
    let mut input = Input { bytes: Vec::new(), at: 0 };
    std::io::stdin().read_to_end(&mut input.bytes).unwrap();
    let codec = [VideoCodec::H264, VideoCodec::H265, VideoCodec::Av1][input.number(1) as usize];
    let choice = input.number(1) as usize;
    let preference = PREFERENCES[choice & 127];
    let format = StreamFormat::video_default(input.number(4) as u32, input.number(4) as u32);
    let mut config = match format {
        Ok(format) => SessionConfig::new(format),
        Err(error) => return println!("format {error}"),
    };
    config.codec = codec;
    config.decoder_preference = preference;
    config.embedded_presentation = choice & 128 != 0;
    config.decoded_queue_depth = 16;
    config.audio = None;
    let mut session = match LinuxSession::start(config) {
        Ok(session) => session,
        Err(error) => return println!("start {error}"),
    };
    let mut pictures = Vec::new();
    while input.at < input.bytes.len() {
        let answer = match input.number(1) {
            0 => {
                let keyframe = input.number(1) != 0;
                let timestamp = input.number(8);
                let size = input.number(4) as usize;
                let data = input.take(size);
                EncodedVideoFrame::new(data, timestamp, keyframe)
                    .and_then(|frame| session.submit_video(frame))
                    .map(|outcome| format!("{outcome:?}"))
            }
            1 => {
                let paused = input.number(1) != 0;
                session.set_paused(paused).map(|()| "done".to_owned())
            }
            _ => StreamFormat::video_default(input.number(4) as u32, input.number(4) as u32)
                .and_then(|format| session.reconfigure(format))
                .map(|()| "done".to_owned()),
        };
        println!("command {}", answer.unwrap_or_else(|error| error.to_string()));
        settle(&session, &mut pictures);
        pictures.drain(..).for_each(picture);
        while let Some(next) = session.try_recv_event() {
            event(next);
        }
    }
    let state = session.state();
    let t = session.decode_timings();
    println!(
        "timings {} {} {} {} {} {} {} {}",
        t.submissions_total, t.outputs_total, t.output_calls_total, t.in_flight, t.epoch,
        t.unmatched_outputs, t.unmatched_submissions, t.duplicate_timestamps
    );
    let result = session.stop();
    println!("stop {state:?} {}", result.map_or_else(|error| error.to_string(), |()| "done".to_owned()));
}
