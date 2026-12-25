//! Decodes the access units on standard input with the Rust `vaapi.rs` and prints the pictures.
//! `../vaapi.blood` does the same with the port, and `compare.py` compares the two.
#![allow(dead_code, unused_imports)]

use std::io::{Read, Write};

#[path = "../../../../../opennow-streamer/crates/opennow-streamer-platform-linux/src/error.rs"]
mod error;
#[path = "../../../../../opennow-streamer/crates/opennow-streamer-platform-linux/src/format.rs"]
mod format;
use error::*;
use format::*;

mod video;
use video::VideoDecoder;
use video::vaapi::VaApiDecoder;

fn say(line: String) {
    std::io::stdout().write_all(format!("{line}\n").as_bytes()).unwrap();
}

fn describe(frame: &DecodedVideoFrame) -> String {
    let dmabuf = frame.dmabuf.as_ref().unwrap();
    let objects: Vec<String> = dmabuf.objects.iter().map(|o| format!("{}:{}", o.size, o.format_modifier)).collect();
    let layers: Vec<String> = dmabuf
        .layers
        .iter()
        .map(|layer| {
            let planes: Vec<String> =
                layer.planes.iter().map(|p| format!("{}:{}:{}", p.object_index, p.offset, p.pitch)).collect();
            format!("{}/{}", layer.format, planes.join("/"))
        })
        .collect();
    let f = frame.format;
    format!(
        "frame {} {}x{} PixelFormat.{:?} ColorRange.{:?} ColorMatrix.{:?} ColorTransfer.{:?} ColorPrimaries.{:?} ChromaLocation.{:?} objects {} layers {}",
        frame.timestamp_us, f.width, f.height, f.pixel_format,
        f.color_range, f.color_matrix, f.color_transfer, f.color_primaries, f.chroma_location,
        objects.join(","), layers.join(",")
    )
}

/// Keeps the last `HOLD` pictures, as a presenter does.
const HOLD: usize = 3;

fn step(
    decoder: &mut VaApiDecoder,
    held: &mut Vec<DecodedVideoFrame>,
    call: impl FnOnce(&mut VaApiDecoder) -> Result<Vec<DecodedVideoFrame>>,
) -> bool {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| call(decoder)));
    let ok = match result {
        Ok(Ok(frames)) => {
            for frame in frames {
                say(describe(&frame));
                held.push(frame);
            }
            while held.len() > HOLD {
                held.remove(0);
            }
            true
        }
        Ok(Err(error)) => {
            say(format!("failed {error}"));
            false
        }
        Err(panic) => {
            let text = panic.downcast_ref::<String>().cloned().unwrap_or_default();
            say(format!("panicked {text}"));
            false
        }
    };
    if let Some(format) = decoder.take_format_change() {
        say(format!("format {}x{}", format.width, format.height));
    }
    ok
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut input = vec![];
    std::io::stdin().read_to_end(&mut input).unwrap();
    match VaApiDecoder::probe() {
        Ok(vendor) => say(format!("probe {vendor}")),
        Err(error) => say(format!("probe failed {error}")),
    }
    let mut decoder = match VaApiDecoder::open(StreamFormat::video_default(1280, 722).unwrap()) {
        Ok(decoder) => decoder,
        Err(error) => return say(format!("open failed {error}")),
    };
    let mut held = vec![];
    let mut rest = &input[..];
    let mut time = 0;
    let mut ok = true;
    while ok && let [a, b, c, d, tail @ ..] = rest {
        let (unit, after) = tail.split_at(u32::from_le_bytes([*a, *b, *c, *d]) as usize);
        rest = after;
        time += 1000;
        let frame = EncodedVideoFrame::new(unit.to_vec(), time, false).unwrap();
        ok = step(&mut decoder, &mut held, |d| d.decode(&frame));
    }
    if ok {
        step(&mut decoder, &mut held, |d| d.flush());
    }
    say("close".into());
    drop(decoder);
    say("release".into());
    drop(held);
}
