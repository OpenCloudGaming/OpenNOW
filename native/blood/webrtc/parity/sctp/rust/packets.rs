//! Copied into `sctp-proto` by `check.py`: fixed secrets, and packets as text.
use crate::chunk::Chunk;
use crate::chunk::chunk_payload_data::ChunkPayloadData;
use crate::packet::{Packet, PartialDecode};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use bytes::Bytes;
use core::cell::RefCell;
use std::time::Instant;

std::thread_local! {
    static SECRETS: RefCell<(u32, u32, Vec<u8>)> = const { RefCell::new((0, 0, Vec::new())) };
    static NOW: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

pub fn set_secrets(tag: u32, tsn: u32, cookie: &[u8], now: Instant) {
    NOW.with(|n| *n.borrow_mut() = Some(now));
    SECRETS.with(|s| *s.borrow_mut() = (tag, tsn, cookie.to_vec()));
}

/// `Endpoint::connect` reads the clock where the caller already said what time it is.
pub(crate) fn now() -> Instant {
    NOW.with(|n| n.borrow().unwrap())
}

pub(crate) fn tag() -> u32 {
    SECRETS.with(|s| s.borrow().0)
}

/// The endpoint draws until it finds a tag that is free, for associations that str0m drops too.
pub(crate) fn next_tag() -> u32 {
    SECRETS.with(|s| {
        let mut s = s.borrow_mut();
        s.0 = s.0.wrapping_add(1);
        s.0.wrapping_sub(1)
    })
}

pub(crate) fn tsn() -> u32 {
    SECRETS.with(|s| s.borrow().1)
}

pub(crate) fn cookie(out: &mut [u8]) {
    SECRETS.with(|s| out.copy_from_slice(&s.borrow().2));
}

fn hex(raw: &[u8]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

fn describe(c: &(dyn Chunk + Send + Sync)) -> String {
    let check = match c.check() {
        Ok(()) => "ok".to_string(),
        Err(e) => e.to_string(),
    };
    let mut text = format!("{}:{}:{check}", c.header().typ.0, c.value_length());
    if let Some(d) = c.as_any().downcast_ref::<ChunkPayloadData>() {
        let flags = [d.unordered, d.beginning_fragment, d.ending_fragment, d.immediate_sack].map(|b| if b { '1' } else { '0' });
        text += &format!(
            ":{}:{}:{}:{}:{}:{}",
            flags.iter().collect::<String>(),
            d.tsn,
            d.stream_identifier,
            d.stream_sequence_number,
            d.payload_type as u32,
            d.user_data.len()
        );
    }
    text
}

pub fn packet(raw: &[u8]) -> String {
    let raw = Bytes::copy_from_slice(raw);
    let partial = match PartialDecode::unmarshal(&raw) {
        Ok(p) => format!(
            "{} {} {} {} {}",
            p.common_header.source_port,
            p.common_header.destination_port,
            p.common_header.verification_tag,
            p.first_chunk_type.0,
            p.initiate_tag.map_or("-".to_string(), |t| t.to_string())
        ),
        Err(e) => format!("err {e}"),
    };
    let full = match Packet::unmarshal(&raw) {
        Ok(p) => {
            let chunks: Vec<String> = p.chunks.iter().map(|c| describe(c.as_ref())).collect();
            let check = match p.check_packet() {
                Ok(()) => "ok".to_string(),
                Err(e) => e.to_string(),
            };
            let written = match p.marshal() {
                Ok(b) => hex(&b),
                Err(e) => format!("err {e}"),
            };
            format!("[{}] {check} {written}", chunks.join(";"))
        }
        Err(e) => format!("err {e}"),
    };
    format!("{partial} | {full}")
}
