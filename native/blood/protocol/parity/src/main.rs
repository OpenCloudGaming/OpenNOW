//! Answers the same requests as `../parity.blood`. Each line on stdin is `<operation> <hex input>`;
//! each answer is a line of text.

use opennow_streamer_protocol::{
    AudioOutputDevice, Command, ReplayBufferConfig, SessionContext, log::message_summary,
    text_input::TextInputSlot,
};
use serde_json::{Value, json};
use std::io::{Read, Write};

fn command(bytes: &[u8]) -> Option<Value> {
    let c: Command = serde_json::from_slice(bytes).ok()?;
    let rect = |r: Option<opennow_streamer_protocol::RenderSurfaceRect>| {
        r.map(|r| json!([r.x, r.y, r.width, r.height]))
    };
    let surface = c.surface.map(|s| {
        json!([rect(s.rect), s.visible, s.device_scale_factor.to_bits(), s.window_handle, rect(s.screen_rect)])
    });
    Some(json!([
        c.id, c.kind, c.protocol_version, c.context, c.paused, c.muted, c.enabled,
        c.microphone_enabled, surface, c.max_bitrate_kbps, c.reason, c.recovery, c.shortcuts,
        c.host, c.port, c.payload_base64, c.output_path
    ]))
}

fn answer(operation: &str, bytes: &[u8]) -> Option<String> {
    let value = || serde_json::from_slice::<Value>(bytes).ok();
    match operation {
        "value" => value().map(|v| v.to_string()),
        "command" => command(bytes).map(|v| v.to_string()),
        "context" => value()
            .and_then(|v| serde_json::from_value::<SessionContext>(v).ok())
            .map(|c| serde_json::to_value(c).unwrap().to_string()),
        "summary" => value().map(|v| message_summary(&v)),
        "event" => value().map(|v| opennow_streamer_protocol::event("kind", v).to_string()),
        "settings" => value().map(|v| {
            let r = ReplayBufferConfig::from_settings(&v);
            let device = match AudioOutputDevice::from_settings(&v) {
                Ok(d) => format!("device {}", d.device_name().unwrap_or("-")),
                Err(e) => e,
            };
            format!("{} {} {} {device}", r.enabled, r.duration.as_secs(), r.memory_bytes)
        }),
        "text" => TextInputSlot::default().submit(bytes).ok().map(|t| t.as_str().to_owned()),
        _ => panic!("unknown operation {operation}"),
    }
}

fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    let mut out = String::new();
    for line in input.lines() {
        let (operation, hex) = line.split_once(' ').unwrap();
        let bytes: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        out.push_str(&match answer(operation, &bytes) {
            Some(text) => format!("ok {}\n", text.replace('\n', "\u{2424}").replace('\r', "\u{240d}")),
            None => "refused\n".to_owned(),
        });
    }
    std::io::stdout().write_all(out.as_bytes()).unwrap();
}
