//! Copies the Rust audio modules and adds a way to reach their private items.
use std::{env, fs, path::Path};

const AUDIO: &str = "
pub(crate) fn parity_lead(lead: usize, queued: usize, channels: usize) -> usize {
    lead_samples_to_prime(lead, queued, channels)
}
";

const DEVICES: &str = "
pub(crate) fn parity_sinks(bytes: &[u8]) -> Result<Vec<(AudioOutputDevice, bool)>> {
    Ok(parse_pipewire_sinks(bytes)?.into_iter().map(|sink| (sink.device, sink.port_available)).collect())
}
pub(crate) fn parity_listed(pipewire: &[u8], alsa: Result<Vec<AudioOutputDevice>>) -> Result<Vec<AudioOutputDevice>> {
    listed_output_devices(parse_pipewire_sinks(pipewire), || alsa)
}
";

fn main() {
    let sources = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../../../opennow-streamer/crates/opennow-streamer-platform-linux/src")
        .canonicalize()
        .unwrap();
    let output = env::var("OUT_DIR").unwrap();
    for (name, extra) in [("audio.rs", AUDIO), ("audio_devices.rs", DEVICES), ("error.rs", "")] {
        let source = sources.join(name);
        println!("cargo:rerun-if-changed={}", source.display());
        let text = fs::read_to_string(source).unwrap();
        fs::write(Path::new(&output).join(name), text + extra).unwrap();
    }
}
