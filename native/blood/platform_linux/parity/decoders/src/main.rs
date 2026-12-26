//! Runs the V4L2 and MediaCodec decoders of the Rust crate from commands on standard input.
//! `parity.blood` takes the same commands and prints the same lines.
#[path = "../../../../../opennow-streamer/crates/opennow-streamer-platform-linux/src/error.rs"]
mod error;
#[path = "../../../../../opennow-streamer/crates/opennow-streamer-platform-linux/src/format.rs"]
mod format;
mod video;

pub use error::{Error, Result, Subsystem};
pub use format::*;

use std::io::{BufRead, Write};
use video::VideoDecoder;

fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    })
}

fn describe(format: &StreamFormat) -> String {
    format!(
        "{}x{} {:?} {:?} {:?} {:?} {:?} {:?}",
        format.width, format.height, format.pixel_format, format.color_range, format.color_matrix,
        format.color_transfer, format.color_primaries, format.chroma_location
    )
}

fn frames(result: Result<Vec<DecodedVideoFrame>>) -> Vec<String> {
    match result {
        Err(error) => vec![format!("error {error}")],
        Ok(frames) => frames
            .iter()
            .map(|frame| {
                let planes: String = frame
                    .planes
                    .iter()
                    .map(|p| format!(" {}/{}/{}/{}", p.stride, p.rows, p.data.len(), hash(&p.data)))
                    .collect();
                format!("frame {} {}{planes}", frame.timestamp_us, describe(&frame.format))
            })
            .collect(),
    }
}

fn codec(name: &str) -> VideoCodec {
    match name {
        "h264" => VideoCodec::H264,
        "h265" => VideoCodec::H265,
        _ => VideoCodec::Av1,
    }
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap()).collect()
}

fn opened(result: Result<Box<dyn VideoDecoder>>, decoder: &mut Option<Box<dyn VideoDecoder>>) -> Vec<String> {
    match result {
        Ok(new) => {
            *decoder = Some(new);
            vec!["opened".to_owned()]
        }
        Err(error) => vec![format!("error {error}")],
    }
}

fn main() {
    let mut decoder: Option<Box<dyn VideoDecoder>> = None;
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let words: Vec<&str> = line.split(' ').collect();
        let number = |at: usize| words[at].parse::<u64>().unwrap();
        let format = |at: usize| {
            let mut format = StreamFormat::video_default(number(at) as u32, number(at + 1) as u32)?;
            if words[at + 2] == "full" {
                format.color_range = ColorRange::Full;
            }
            Ok(format)
        };
        let lines = match (words[0], decoder.as_mut()) {
            ("mediacodec", _) => {
                let result = format(2).and_then(|format| video::mediacodec(codec(words[1]), format, words[5]));
                opened(result, &mut decoder)
            }
            ("v4l2", _) => {
                let path = (words[4] != "-").then(|| words[4].into());
                opened(format(1).and_then(|format| video::v4l2(format, path)), &mut decoder)
            }
            ("probe", _) => vec![match video::probe_mediacodec() {
                Ok(name) => format!("codec {name}"),
                Err(error) => format!("error {error}"),
            }],
            ("devices", _) => video::devices(),
            ("request", _) => vec![video::request(codec(words[1]), number(2) as u32, number(3) as u32)],
            ("sleep", _) => {
                std::thread::sleep(std::time::Duration::from_millis(number(1)));
                vec![]
            }
            (_, None) => vec!["no decoder".to_owned()],
            ("unit", Some(open)) => frames(
                EncodedVideoFrame::new(hex(words[3]), number(1), words[2] == "key").and_then(|unit| open.decode(&unit)),
            ),
            ("poll", Some(open)) => frames(open.poll()),
            ("flush", Some(open)) => frames(open.flush()),
            ("change", Some(open)) => {
                vec![open.take_format_change().map_or("same".to_owned(), |to| format!("change {}", describe(&to)))]
            }
            ("close", Some(open)) => {
                let result = open.close();
                decoder = None;
                vec![result.map_or_else(|error| format!("error {error}"), |()| "closed".to_owned())]
            }
            (other, _) => panic!("unknown command {other}"),
        };
        let mut out = std::io::stdout().lock();
        writeln!(out, "> {}", words[..words.len().min(3)].join(" ")).unwrap();
        for line in lines {
            writeln!(out, "{line}").unwrap();
        }
        out.flush().unwrap();
    }
}
