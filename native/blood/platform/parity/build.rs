//! Copies the Rust modules Blood replaces, so the parity program can reach their private items.
use std::{env, fs, path::Path};

fn main() {
    let sources = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../../opennow-streamer/crates/opennow-streamer-platform/src")
        .canonicalize()
        .unwrap();
    println!("cargo:rerun-if-changed={}", sources.display());
    let read = |name: &str| fs::read_to_string(sources.join(name)).unwrap();
    let write = |name: &str, text: String| {
        fs::write(Path::new(&env::var("OUT_DIR").unwrap()).join(name), text).unwrap()
    };
    for name in ["audio_playout.rs", "h264.rs", "recording.rs", "replay.rs", "video_queue.rs"] {
        let text = read(name).replace("//!", "//").replace("#[cfg(any(windows, test))]", "");
        write(name, text.replace("#[cfg(any(windows, test))]\n", ""));
    }
    let media = read("media.rs");
    let slice = |from: &str, to: &str| {
        let start = media.find(from).unwrap();
        &media[start..start + media[start..].find(to).unwrap()]
    };
    let constants = slice("const RECORDING_TAP_QUEUE_CAPACITY", "#[cfg(test)]");
    let types = slice("pub struct EncodedRecordingReceiver", "#[derive(Debug, Clone, PartialEq, Eq)]\npub enum CapturedInput");
    let capacities = slice("const VIDEO_QUEUE_CAPACITY", "// Ten 20 ms");
    write("media.rs", format!("{capacities}{constants}{types}"));
}
