//! Input, cursor, audio order and microphone: the parts of the crate that need no packets.
//! `../input.blood` does the same with the Blood port and prints the same text.

use crate::nvst_audio_jitter::{AudioJitterBuffer, AudioPacket};
use crate::nvst_cursor::{CursorCommand, NvstCursorCapture, valid_cursor_channel_message};
use crate::nvst_input::*;
use crate::nvst_input_delivery::{NvstInputDelivery, NvstInputDeliveryError};
use crate::nvst_microphone::MicrophoneQueue;
use opennow_streamer_hid::generic::{GenericDevice, GenericOutbound};
use opennow_streamer_protocol::text_input::TextInputSlot;
use std::fmt::Write as _;
use std::io::Write as _;

pub const SUBMIT: u8 = 0;
pub const FLUSH: u8 = 1;
pub const PASTE: u8 = 2;
pub const CANCEL: u8 = 3;
pub const NEUTRAL: u8 = 4;
pub const RICH_SLOTS: u8 = 5;
pub const SERVER_BYTES: u8 = 6;
pub const AUDIO_PUSH: u8 = 7;
pub const AUDIO_POP: u8 = 8;
pub const CURSOR: u8 = 9;
pub const HID: u8 = 10;
pub const MICROPHONE: u8 = 11;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn list(messages: &[NvstEncodedInput], out: &mut String) {
    for message in messages {
        write!(out, " {:?}/{}/{}", message.route, u8::from(message.meaningful), hex(&message.bytes)).unwrap();
    }
}

/// How the transport answers the writes of one step.
struct Link<'a> {
    pattern: u8,
    writes: u32,
    out: &'a mut String,
}

impl Link<'_> {
    fn send(&mut self, message: &NvstEncodedInput) -> NvstInputWrite {
        self.writes += 1;
        let outcome = match self.pattern {
            0 => NvstInputWrite::Sent,
            1 => NvstInputWrite::Deferred,
            2 if self.writes % 4 == 0 => NvstInputWrite::Deferred,
            2 => NvstInputWrite::Sent,
            _ => NvstInputWrite::Closed,
        };
        write!(self.out, " {outcome:?}").unwrap();
        list(std::slice::from_ref(message), self.out);
        outcome
    }
}

fn finish(result: Result<(), NvstInputDeliveryError>, delivery: &NvstInputDelivery, out: &mut String) {
    match result {
        Ok(()) => out.push_str(" ok"),
        Err(NvstInputDeliveryError::Encoding(error)) => write!(out, " {error}").unwrap(),
        Err(NvstInputDeliveryError::Exhausted) => out.push_str(" exhausted"),
        Err(NvstInputDeliveryError::Closed) => out.push_str(" closed"),
    }
    let s = delivery.snapshot();
    write!(
        out,
        " [{} {} {} {} {} {}]",
        s.pending_messages, s.pending_bytes, s.pending_text_messages, s.pending_text_bytes, s.deferred_writes, s.dropped_motion
    )
    .unwrap();
}

fn server_bytes(bytes: &[u8], out: &mut String) {
    write!(out, " version={:?} cursor={}", input_protocol_version(bytes), valid_cursor_channel_message(bytes)).unwrap();
    for m in server_cursor_messages(bytes) {
        write!(
            out, " c{}@{}:{} {:?} {:?} {:?} {}", m.command, m.offset, hex(&m.raw), m.cursor_id, m.position, m.visible,
            m.normalized.map_or("-".to_owned(), |update| hex(&update))
        )
        .unwrap();
    }
    for_each_sony_output(bytes, |id, operation| write!(out, " s{id}:{}", hex(operation)).unwrap());
    for_each_generic_hid_message(bytes, |message| match message {
        GenericHidMessage::Response { request_id, control, opaque, device_id } => {
            write!(out, " r{request_id} {control} {opaque} {device_id}").unwrap();
        }
        GenericHidMessage::Output { device_id, interface, operation, bytes } => {
            write!(out, " o{device_id} {interface} {operation}:{}", hex(bytes)).unwrap();
        }
    });
}

fn hid(arg: u8, bytes: &[u8], out: &mut String) {
    let word = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let mut report = [0; 64];
    let taken = bytes.len().min(64);
    report[..taken].copy_from_slice(&bytes[..taken]);
    let outbound = match arg % 4 {
        0 => GenericOutbound::Attach {
            request_id: bytes[0],
            device: GenericDevice { slot: 0, incarnation: 1, vendor: word(1), product: word(3), revision: word(5), interfaces: vec![] },
        },
        1 => GenericOutbound::Detach { device_id: bytes[0] },
        _ => GenericOutbound::Report {
            device_id: bytes[0], interface: bytes[1], operation: bytes[2] % 6, error: bytes[3] % 2 == 1,
            bytes: bytes[7..].to_vec(), slot: 0, incarnation: 1, release: false,
        },
    };
    for command in [
        sony_device_change_command(SonyDeviceControl::Attach, bytes[0]),
        sony_device_change_command(SonyDeviceControl::Removal, bytes[0]),
        sony_report_command(bytes[0], &report),
        generic_hid_command(&outbound),
    ] {
        write!(out, " {}", command.map_or("-".to_owned(), |bytes| hex(&bytes))).unwrap();
    }
}

pub fn run(bytes: &[u8]) {
    let mut at = 0;
    let u32_at = |at: &mut usize| {
        *at += 4;
        u32::from_le_bytes(bytes[*at - 4..*at].try_into().unwrap()) as usize
    };
    let mut out = String::new();
    while at < bytes.len() {
        let mut codec = NvstInputCodec::default();
        let mut delivery = NvstInputDelivery::default();
        let slot = TextInputSlot::default();
        let mut jitter = AudioJitterBuffer::new(48_000);
        let mut cursor = NvstCursorCapture::default();
        let mut microphone = MicrophoneQueue::new(true);
        for step in 0..u32_at(&mut at) {
            let (op, arg) = (bytes[at], bytes[at + 1]);
            let time = u64::from_le_bytes(bytes[at + 2..at + 10].try_into().unwrap());
            at += 10;
            let len = u32_at(&mut at);
            let data = &bytes[at..at + len];
            at += len;
            let now = crate::trace_at(time);
            write!(out, "{step} {op}").unwrap();
            match op {
                SUBMIT => {
                    match native_input_types(data) {
                        Ok(types) => {
                            for kind in types {
                                write!(out, " {}", native_input_type_name(kind)).unwrap();
                            }
                        }
                        Err(error) => write!(out, " {error}").unwrap(),
                    }
                    let mut link = Link { pattern: arg, writes: 0, out: &mut out };
                    let result = delivery.submit(&mut codec, data, time, |message| link.send(message));
                    finish(result, &delivery, &mut out);
                }
                FLUSH => {
                    let mut link = Link { pattern: arg, writes: 0, out: &mut out };
                    let result = delivery.flush(|message| link.send(message));
                    finish(result, &delivery, &mut out);
                }
                PASTE => match slot.submit(data) {
                    Ok(text) => {
                        let mut link = Link { pattern: arg, writes: 0, out: &mut out };
                        let result = delivery.submit_text(text, time, |message| link.send(message));
                        finish(result, &delivery, &mut out);
                    }
                    Err(error) => write!(out, " {error:?}").unwrap(),
                },
                CANCEL => slot.cancel(),
                NEUTRAL => {
                    list(&delivery.take_neutral_input(time), &mut out);
                    codec = NvstInputCodec::default();
                }
                RICH_SLOTS => list(&codec.set_rich_slot_mask(u16::from(arg), time), &mut out),
                SERVER_BYTES => server_bytes(data, &mut out),
                AUDIO_PUSH => {
                    let header = str0m::rtp::RtpHeader {
                        ssrc: u32::from(arg).into(),
                        sequence_number: u16::from_le_bytes([data[0], data[1]]),
                        timestamp: u32::from_le_bytes(data[2..6].try_into().unwrap()),
                        ..Default::default()
                    };
                    jitter.push(AudioPacket { header, payload: data[6..].into(), received_at_us: time / 1000 }, now);
                    write!(out, " {} {} {:?}", jitter.target_ms(), jitter.len(), jitter.stats).unwrap();
                }
                AUDIO_POP => {
                    while let Some(packet) = jitter.pop(now) {
                        let header = &packet.header;
                        write!(out, " {}/{}/{}/{}/{}", *header.ssrc, header.sequence_number, header.timestamp, packet.payload.len(), packet.received_at_us).unwrap();
                    }
                    write!(out, " {}", jitter.len()).unwrap();
                }
                CURSOR => match arg {
                    0 => cursor.activate(now),
                    1 => cursor.notify(now),
                    2 => cursor.reset(),
                    _ => {
                        let handed_off = cursor.update(now, |command| {
                            out.push_str(match command {
                                CursorCommand::Capture(true) => " capture",
                                CursorCommand::Capture(false) => " release",
                                CursorCommand::Tracking => " track",
                            });
                            arg == 3
                        });
                        write!(out, " {handed_off}").unwrap();
                    }
                },
                HID => hid(arg, data, &mut out),
                MICROPHONE => {
                    let result = match arg {
                        0 => microphone.set_enabled(false),
                        1 => microphone.set_enabled(true),
                        2 => {
                            microphone.close();
                            Ok(())
                        }
                        3 => {
                            while let Some(frame) = microphone.pop(now) {
                                write!(out, " {}/{}", frame.timestamp, frame.payload.len()).unwrap();
                            }
                            Ok(())
                        }
                        _ => microphone.push(data.to_vec(), step as u32, now),
                    };
                    match result {
                        Ok(()) => out.push_str(" ok"),
                        Err(error) => write!(out, " {error}").unwrap(),
                    }
                    write!(out, " {} {}", microphone.dropped(), microphone.generation).unwrap();
                }
                other => panic!("unknown step {other}"),
            }
            out.push('\n');
        }
    }
    std::io::stdout().write_all(out.as_bytes()).unwrap();
}
