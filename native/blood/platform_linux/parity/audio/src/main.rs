//! Answers one line for each line of a script, using the Rust audio modules. `run.py` holds the
//! answers against those of `audio.blood`.
#![allow(dead_code)]

mod audio {
    include!(concat!(env!("OUT_DIR"), "/audio.rs"));
}
mod audio_devices {
    include!(concat!(env!("OUT_DIR"), "/audio_devices.rs"));
}
mod error {
    include!(concat!(env!("OUT_DIR"), "/error.rs"));
}

use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use audio::{AudioBackendPreference, AudioConfig, AudioPacket, OpusDecoder};
use audio_devices::AudioOutputDevice;
pub use error::{Error, Result, Subsystem};

struct Args<'a>(std::str::Split<'a, char>);

impl Args<'_> {
    fn int(&mut self) -> u64 {
        self.0.next().unwrap().parse().unwrap()
    }

    fn bytes(&mut self) -> Vec<u8> {
        let text = self.0.next().unwrap();
        (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
    }

    fn text(&mut self) -> String {
        String::from_utf8(self.bytes()).unwrap()
    }

    fn config(&mut self) -> AudioConfig {
        let config = AudioConfig {
            output_device: self.text(),
            alsa_device: self.text(),
            sample_rate: self.int() as u32,
            channels: self.int() as u8,
            queue_depth: self.int() as usize,
            preference: match self.int() {
                0 => AudioBackendPreference::PipeWireThenAlsa,
                1 => AudioBackendPreference::AlsaThenPipeWire,
                2 => AudioBackendPreference::PipeWireOnly,
                _ => AudioBackendPreference::AlsaOnly,
            },
            ..AudioConfig::default()
        };
        config.muted.store(self.int() != 0, Ordering::Release);
        config
    }

    fn packet(&mut self) -> AudioPacket {
        let (rtp_timestamp, clock_rate_hz, ssrc) = (self.int() as u32, self.int() as u32, self.int() as u32);
        AudioPacket { data: self.bytes().into(), rtp_timestamp, clock_rate_hz, ssrc }
    }

    fn devices(&mut self) -> Vec<AudioOutputDevice> {
        (0..self.int()).map(|_| AudioOutputDevice { id: self.text(), name: self.text() }).collect()
    }
}

fn hash(bytes: &[u8]) -> String {
    format!("{:016x}", bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)))
}

fn pcm(samples: &[f32]) -> String {
    let bytes: Vec<u8> = samples.iter().flat_map(|sample| sample.to_bits().to_le_bytes()).collect();
    format!("{} {}", samples.len(), hash(&bytes))
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn devices(found: &[AudioOutputDevice]) -> String {
    found.iter().map(|device| format!("[{} {}]", hex(&device.id), hex(&device.name))).collect()
}

fn answer<T>(result: Result<T>, show: impl FnOnce(T) -> String) -> String {
    match result {
        Ok(value) => show(value),
        Err(error) => format!("error {error}"),
    }
}

fn run(decoder: &mut Option<OpusDecoder>, operation: &str, args: &mut Args) -> String {
    match operation {
        "config" => answer(args.config().validate(), |()| "ok".into()),
        "packet" => answer(args.packet().validate(), |()| "ok".into()),
        "decoder" => answer(OpusDecoder::open(&args.config()), |opened| {
            *decoder = Some(opened);
            "ok".into()
        }),
        "decode" => answer(decoder.as_mut().unwrap().decode(&args.packet()), pcm),
        "conceal" => answer(decoder.as_mut().unwrap().conceal_before(&args.packet()), pcm),
        "dropped" => {
            decoder.as_mut().unwrap().record_dropped_packet(&args.packet());
            "ok".into()
        }
        "lead" => audio::parity_lead(args.int() as usize, args.int() as usize, args.int() as usize).to_string(),
        "sinks" => answer(audio_devices::parity_sinks(&args.bytes()), |sinks| {
            sinks.iter().map(|(device, available)| format!("{available} {}", devices(std::slice::from_ref(device)))).collect()
        }),
        "listed" => {
            let dump = args.bytes();
            let alsa = if args.int() == 0 { Err(Error::unavailable(Subsystem::Alsa, "no library")) } else { Ok(args.devices()) };
            answer(audio_devices::parity_listed(&dump, alsa), |found| devices(&found))
        }
        "require" => {
            let id = args.text();
            answer(audio_devices::require_device(&id, &args.devices()), |()| "ok".into())
        }
        "query" => {
            let timeout = Duration::from_millis(args.int());
            let mut command = Command::new(args.text());
            for _ in 0..args.int() {
                command.arg(args.text());
            }
            answer(audio_devices::bounded_command_output(&mut command, timeout), |bytes| format!("{} {}", bytes.len(), hash(&bytes)))
        }
        "alsa" => answer(audio_devices::alsa_devices(), |found| devices(&found)),
        "all" => answer(audio_devices::audio_output_devices(), |found| devices(&found)),
        "play" => {
            let config = args.config();
            let samples: Vec<f32> = (0..args.int()).map(|at| (at % 251) as f32 / 256.0 - 0.5).collect();
            answer(audio::open_audio_sink(&config), |mut sink| {
                std::thread::sleep(Duration::from_millis(100));
                let mut text = format!("{:?}", sink.backend());
                for chunk in samples.chunks(480) {
                    text += &answer(sink.write(chunk, &|| false), |status| format!(" {status:?}"));
                }
                text
            })
        }
        "fallback" => {
            let backend = if args.int() == 0 { audio::AudioBackend::PipeWire } else { audio::AudioBackend::Alsa };
            answer(audio::open_audio_fallback(&args.config(), backend), |sink| format!("{:?}", sink.backend()))
        }
        "probe" => {
            let backend = if args.int() == 0 { audio::AudioBackend::PipeWire } else { audio::AudioBackend::Alsa };
            audio::probe_audio_backend(backend).unwrap_or_else(|error| format!("error {error}"))
        }
        _ => panic!("unknown operation {operation}"),
    }
}

fn main() {
    let input = std::io::read_to_string(std::io::stdin()).unwrap();
    let mut decoder = None;
    for line in input.lines() {
        let mut args = Args(line.split(' '));
        let operation = args.0.next().unwrap();
        println!("{}", run(&mut decoder, operation, &mut args));
    }
}
