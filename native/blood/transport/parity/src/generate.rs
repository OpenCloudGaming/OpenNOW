//! Writes the traces both programs run. Synthetic and deterministic: no account or capture data.

use super::nvst::harness::{CONTROL, DATAGRAM, LIFECYCLE, PLAY, POLL_RECOVERY, RECEIVER_REPORT, WATCHDOG, seal};
use serde_json::{Value, json};
use std::path::Path;

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
    fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u64) as usize]
    }
}

/// Carry-less multiply mod 0x11d, bit by bit: independent of the table code under test.
fn multiply(mut left: u8, mut right: u8) -> u8 {
    let mut product = 0;
    while right != 0 {
        if right & 1 != 0 {
            product ^= left;
        }
        left = (left << 1) ^ if left & 0x80 != 0 { 0x1d } else { 0 };
        right >>= 1;
    }
    product
}

fn inverse(value: u8) -> u8 {
    (1..=255).find(|&other| multiply(value, other) == 1).unwrap()
}

const SOF: u8 = 4;
const EOF: u8 = 2;
const PIC: u8 = 1;

struct Packet {
    index: u64,
    bytes: Vec<u8>,
    data: bool,
    block: usize,
}

struct Stream {
    index: u64,
    stream_packet_index: u32,
    frame: u32,
    blocks: usize,
    packet_size: usize,
}

impl Stream {
    /// Splits one frame payload into GS packets with FEC parity, as `reference_fec_block` does in
    /// `nvst_recovery_tests.rs`. `percent == 0` sends no FEC.
    fn packetize(&mut self, payload: &[u8], percent: usize, max_block: usize, pad: bool) -> Vec<Packet> {
        let media_len = self.packet_size - 16;
        let chunks: Vec<&[u8]> = payload.chunks(media_len).collect();
        // The wire has two bits for the block index, so a frame has at most four blocks.
        let blocks: Vec<&[&[u8]]> = chunks.chunks(max_block.max(chunks.len().div_ceil(4))).collect();
        let mut packets = Vec::new();
        for (block_index, block) in blocks.iter().enumerate() {
            let count = block.len();
            let parity_count = (count * percent).div_ceil(100);
            let block_byte = ((block_index as u8) << 4) | (((blocks.len() - 1) as u8) << 6);
            let first = packets.len();
            for shard in 0..count + parity_count {
                let mut packet = vec![0x90, 0xe0];
                packet.extend((self.index as u16).to_be_bytes());
                packet.extend((self.frame * 750).to_be_bytes());
                packet.extend(0x1122_3344_u32.to_be_bytes());
                packet.extend([0x47, 0x53, 0, 4]);
                let fec = if percent == 0 {
                    0
                } else {
                    ((percent as u32) << 4) | ((shard as u32) << 12) | ((count as u32) << 22)
                };
                if shard < count {
                    packet.extend((self.stream_packet_index << 8).to_le_bytes());
                    self.stream_packet_index = (self.stream_packet_index + 1) & 0xff_ffff;
                    packet.extend(self.frame.to_le_bytes());
                    let start = if shard == 0 { SOF } else { 0 };
                    let end = if shard == count - 1 { EOF } else { 0 };
                    packet.extend([PIC | start | end, 0, 0, block_byte]);
                    packet.extend(fec.to_le_bytes());
                    packet.extend(block[shard]);
                    if pad {
                        packet.resize(self.packet_size + 16, 0);
                    }
                } else {
                    let mut parity = vec![0; self.packet_size + 16];
                    for data in 0..count {
                        let coefficient = inverse(((parity_count + data) ^ (shard - count)) as u8);
                        let table: Vec<u8> = (0..=255).map(|value| multiply(value, coefficient)).collect();
                        let source: &Packet = &packets[first + data];
                        for (target, value) in parity.iter_mut().zip(&source.bytes) {
                            *target ^= table[usize::from(*value)];
                        }
                    }
                    parity[..16].copy_from_slice(&packet);
                    parity[20..24].copy_from_slice(&self.frame.to_le_bytes());
                    parity[27] = block_byte;
                    parity[28..32].copy_from_slice(&fec.to_le_bytes());
                    packet = parity;
                }
                packets.push(Packet {
                    index: self.index,
                    bytes: packet,
                    data: shard < count,
                    block: self.blocks,
                });
                self.index += 1;
            }
            self.blocks += 1;
        }
        self.frame += 1;
        packets
    }
}

/// Entropy-coded-looking bytes with emulation prevention, so no false start codes appear.
fn slice_bytes(rng: &mut Rng, len: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(len + 8);
    while bytes.len() < len {
        for byte in rng.next().to_le_bytes() {
            if byte <= 3 && bytes.ends_with(&[0, 0]) {
                bytes.push(3);
            }
            bytes.push(byte);
        }
    }
    bytes.truncate(len);
    if let Some(last) = bytes.last_mut() {
        *last |= 0x80;
    }
    bytes
}

/// The versioned sender header with capture time, AU length and presentation time.
fn sender_header(rng: &mut Rng, kind: u8, length: usize, frame: u32) -> Vec<u8> {
    let mut header = vec![0x81, 8, 0, kind];
    header.extend((frame * 8_333).to_le_bytes());
    let mut extensions = Vec::new();
    extensions.extend([0x02, 0x02, 4, 0]);
    extensions.extend((length as u32).to_le_bytes());
    extensions.extend([0x01, 0x02, 8, 0]);
    extensions.extend((u64::from(frame) * 8_333).to_le_bytes());
    if rng.chance(2) {
        extensions.extend([0x00, 0x02, 1, 0, 1]);
    }
    header.extend((extensions.len() as u32).to_le_bytes());
    header.extend(extensions);
    header
}

fn fuzz_payload(rng: &mut Rng, codec: u32, frame: u32) -> Vec<u8> {
    let len = 1 + rng.below(160) as usize;
    let mut coded = slice_bytes(rng, len);
    if codec != 2 {
        let kinds: &[u8] = if codec == 0 { &[0x65, 0x61, 0x67, 0x09] } else { &[38, 2, 66, 70, 42] };
        let long = rng.chance(2);
        let mut nal = if long { vec![0, 0, 0, 1] } else { vec![0, 0, 1] };
        nal.push(*rng.pick(kinds));
        coded.splice(..0, nal);
        while rng.chance(3) {
            coded.extend([0, 0, 0, 1, *rng.pick(kinds), 0xf0]);
        }
        if rng.chance(12) {
            coded.extend([0, 0, 1]);
        }
    }
    let kind = rng.below(9) as u8;
    match rng.below(7) {
        0 => coded,
        1 => [vec![0x47, 0x53, 0, kind | 0x10], coded].concat(),
        2 if codec == 2 => {
            let mut header = vec![0; 20];
            header[0] = 0x81;
            header[3] = kind;
            header[16..20].copy_from_slice(&((coded.len() as u32).wrapping_sub(rng.below(3) as u32)).to_le_bytes());
            [header, coded].concat()
        }
        3 | 4 => {
            let slack = rng.below(4) as usize;
            [sender_header(rng, kind, coded.len().saturating_sub(slack), frame), coded].concat()
        }
        5 => [vec![0x01, 8 + rng.below(4) as u8, 0, kind, 1, 2, 3, 4, 0, 0, 0, 0], coded].concat(),
        _ => [vec![0x01, 0, 0, kind, rng.below(60) as u8, 0, 0, 0], coded].concat(),
    }
}

fn mutate_packet(rng: &mut Rng, bytes: &mut Vec<u8>) {
    match rng.below(8) {
        0 | 1 => {
            let at = rng.below(bytes.len().min(48) as u64) as usize;
            bytes[at] = rng.next() as u8;
        }
        2 => {
            let at = rng.below(bytes.len() as u64) as usize;
            bytes[at] ^= 1 << rng.below(8);
        }
        3 => bytes.truncate(rng.below(bytes.len() as u64 + 1) as usize),
        4 => {
            let padding = rng.below(12) as u8;
            bytes[0] |= 0x20;
            bytes.extend(std::iter::repeat_n(padding, usize::from(padding.min(9))));
        }
        5 => {
            bytes[0] |= 2;
            bytes.splice(12..12, [9; 8]);
        }
        6 => {
            bytes[0] &= !0x10;
            bytes.drain(12..32);
        }
        _ => bytes.extend(std::iter::repeat_n(0xee, rng.below(80) as usize)),
    }
}


struct Writer {
    records: Vec<u8>,
    count: u32,
}

impl Writer {
    fn push(&mut self, op: u8, arg: u8, at: u64, bytes: &[u8]) {
        self.records.extend([op, arg]);
        self.records.extend(at.to_le_bytes());
        self.records.extend((bytes.len() as u32).to_le_bytes());
        self.records.extend(bytes);
        self.count += 1;
    }

    fn finish(self, handoff: &Value, out: &mut Vec<u8>) {
        let text = handoff.to_string();
        out.extend((text.len() as u32).to_le_bytes());
        out.extend(text.as_bytes());
        out.extend(self.count.to_le_bytes());
        out.extend(self.records);
    }
}

const KEY: &str = "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F";
const GCM_SALT: &str = "A0B0C0D0E0F010209ECA935E";
const CM_SALT: &str = "0EC675AD498AFEEBB6960B3AABE6";
const CODECS: [&str; 3] = ["H264", "H265", "AV1"];

/// 240 frames at 120 fps, one 300 KB keyframe then 40 to 116 KB P-frames (about 75 Mbit/s),
/// 1264-byte media payloads, 20 percent FEC, sealed with the AES-256-GCM and 8-byte tag GFN video
/// uses. `loss` drops that many packets in a thousand but never more than a block's parity can repair.
fn bench_trace(codec: usize, loss: u64) -> Vec<u8> {
    let mut rng = Rng(7);
    let mut stream = Stream { index: 10, stream_packet_index: 1, frame: 1, blocks: 0, packet_size: 1280 };
    let mut packets = Vec::new();
    for frame in 0..240_u32 {
        let len = if frame == 0 { 300_000 } else { 40_000 + rng.below(76_000) as usize };
        let coded = if codec == 2 {
            [&[0x12, 0x00][..], &slice_bytes(&mut rng, len)].concat()
        } else {
            let nal = if frame == 0 { 19 << 1 } else { 1 << 1 };
            [&[0, 0, 0, 1, nal, 1][..], &slice_bytes(&mut rng, len)].concat()
        };
        let kind = if frame == 0 { 2 } else { 1 };
        let payload = [sender_header(&mut rng, kind, coded.len(), frame), coded].concat();
        packets.extend(stream.packetize(&payload, 20, 200, true).into_iter().map(|packet| (frame, packet)));
    }
    let mut parity = vec![0_usize; stream.blocks];
    for (_, packet) in &packets {
        parity[packet.block] += usize::from(!packet.data);
    }
    packets.retain(|(_, packet)| {
        if rng.below(1000) < loss && parity[packet.block] > 0 {
            parity[packet.block] -= 1;
            return false;
        }
        true
    });
    let handoff = json!({
        "clientUdpPort": 49005, "videoPeerIp": "192.0.2.20", "videoPeerPort": 5004, "srtpAesKeyHex": KEY,
        "srtpSaltHex": GCM_SALT, "codec": CODECS[codec], "packetSize": 1280,
    });
    let mut sealed: Vec<(u64, Vec<u8>)> =
        packets.iter_mut().map(|(_, packet)| (packet.index, std::mem::take(&mut packet.bytes))).collect();
    seal(&handoff, &mut sealed);
    let mut writer = Writer { records: Vec::new(), count: 0 };
    for ((frame, _), (_, bytes)) in packets.iter().zip(&sealed) {
        writer.push(DATAGRAM, 0, u64::from(*frame) * 8_333_333, bytes);
    }
    let mut out = Vec::new();
    writer.finish(&handoff, &mut out);
    out
}

fn handoff(rng: &mut Rng, codec: usize, packet_size: usize) -> Value {
    let (profile, key, salt) = *rng.pick(&[
        ("AEAD_AES_256_GCM_8", KEY, GCM_SALT),
        ("AEAD_AES_256_GCM_8", KEY, GCM_SALT),
        ("AEAD_AES_256_GCM", KEY, GCM_SALT),
        ("AEAD_AES_128_GCM_8", &KEY[..32], GCM_SALT),
        ("AEAD_AES_128_GCM", &KEY[..32], GCM_SALT),
        ("AES_CM_128_HMAC_SHA1_80", &KEY[..32], CM_SALT),
        ("AES_CM_128_HMAC_SHA1_32", &KEY[..32], CM_SALT),
        ("AES_CM_256_HMAC_SHA1_80", KEY, CM_SALT),
        ("AES_CM_256_HMAC_SHA1_32", KEY, CM_SALT),
    ]);
    let timeout = *rng.pick(&[250, 500, 5_000]);
    let mut handoff = json!({
        "clientUdpPort": 49005, "videoPeerIp": *rng.pick(&["192.0.2.20", "2001:db8::20"]), "videoPeerPort": 5004,
        "srtpProfile": profile, "srtpAesKeyHex": key, "srtpSaltHex": salt, "codec": CODECS[codec],
        "packetSize": packet_size, "timeoutMs": timeout,
        "reorderWindowPackets": *rng.pick(&[4, 64, 1024]),
        "maxAccessUnitBytes": *rng.pick(&[150, 4096, 1 << 20, 1 << 20]),
    });
    for (name, value) in [
        ("rtpPayloadType", json!(96)),
        ("rtpSsrc", json!(0x1122_3344)),
        ("videoPeerPortEnd", json!(5005)),
        ("rtcpOnSctp", json!(true)),
        ("framePacingFeedbackMode", json!(rng.below(2))),
        ("startupTimeoutMs", json!(timeout * 2)),
    ] {
        if rng.chance(3) {
            handoff[name] = value;
        }
    }
    handoff
}

fn receive_cases(rng: &mut Rng, cases: usize, out: &mut Vec<u8>) {
    for _ in 0..cases {
        let codec = rng.below(3) as usize;
        let percent = *rng.pick(&[0, 0, 10, 20, 50, 66, 100, 200]);
        let packet_size = 256 + rng.below(64) as usize;
        let max_block = 1 + rng.below(12) as usize;
        let mut stream = Stream {
            index: *rng.pick(&[0, 5, 65_530]),
            stream_packet_index: *rng.pick(&[1, 0xff_fffc]),
            frame: 1 + rng.below(3) as u32,
            blocks: 0,
            packet_size,
        };
        let handoff = handoff(rng, codec, packet_size);
        let mut packets = Vec::new();
        for _ in 0..2 + rng.below(14) {
            let mut payload = fuzz_payload(rng, codec as u32, stream.frame);
            if rng.chance(2) {
                let more = rng.below(1500) as usize;
                payload.extend(slice_bytes(rng, more));
            }
            let pad = rng.chance(2);
            packets.extend(stream.packetize(&payload, percent, max_block, pad));
            if rng.chance(25) {
                stream.index += *rng.pick(&[1, 7, 1_100, 3_000]);
            }
        }
        let loss = *rng.pick(&[1_000_000, 12, 5, 3]);
        let mut lost = Vec::new();
        packets.retain(|packet| {
            let keep = !rng.chance(loss);
            if !keep {
                lost.push((packet.index, packet.bytes.clone()));
            }
            keep
        });
        if rng.chance(2) {
            for _ in 0..rng.below(6) {
                if packets.len() > 1 {
                    let at = rng.below(packets.len() as u64 - 1) as usize;
                    let to = (at + 1 + rng.below(4) as usize).min(packets.len() - 1);
                    packets.swap(at, to);
                }
            }
        }
        let damage = *rng.pick(&[1_000_000, 1_000_000, 30, 8]);
        let mut sealed: Vec<(u64, Vec<u8>)> = Vec::new();
        for packet in packets {
            let original = (packet.index, packet.bytes.clone());
            let mut bytes = packet.bytes;
            if rng.chance(damage) {
                mutate_packet(rng, &mut bytes);
            }
            sealed.push((packet.index, bytes));
            if rng.chance(20) {
                sealed.push(original);
            }
            // A retransmission of an earlier loss.
            if !lost.is_empty() && lost[0].0 < packet.index && rng.chance(4) {
                sealed.push(lost.remove(0));
            }
        }
        seal(&handoff, &mut sealed);
        let mut writer = Writer { records: Vec::new(), count: 0 };
        let mut at = 0;
        if rng.chance(10) {
            writer.push(PLAY, 0, at, &[]);
        }
        for (_, bytes) in &mut sealed {
            at += *rng.pick(&[0, 0, 0, 100_000, 3_000_000, 20_000_000, 52_000_000]);
            if rng.chance(400) {
                at += 600_000_000;
            }
            if rng.chance(40) && !bytes.is_empty() {
                let index = rng.below(bytes.len() as u64) as usize;
                if rng.chance(2) {
                    bytes[index] ^= 1 << rng.below(8);
                } else {
                    bytes.truncate(index);
                }
            }
            let port = if rng.chance(30) { rng.below(3) as u8 } else { 0 };
            writer.push(DATAGRAM, port, at, bytes);
            for (odds, op, args) in [
                (8, POLL_RECOVERY, 1),
                (6, CONTROL, 8),
                (12, WATCHDOG, 1),
                (15, RECEIVER_REPORT, 1),
                (150, LIFECYCLE, 3),
                (60, PLAY, 2),
            ] {
                if rng.chance(odds) {
                    let arg = rng.below(args) as u8;
                    writer.push(op, arg, at + rng.below(2) * 1_000_000, &[]);
                    if op == WATCHDOG && rng.chance(2) {
                        writer.push(LIFECYCLE, 2, at + 1_000_000, &[]);
                    }
                    if op == LIFECYCLE && arg == 0 {
                        writer.push(LIFECYCLE, 1, at + 1_000_000, &[]);
                    }
                }
            }
        }
        for step in 1..5 {
            at += *rng.pick(&[20_000_000, 52_000_000, 300_000_000]);
            for op in [POLL_RECOVERY, WATCHDOG, CONTROL, RECEIVER_REPORT] {
                writer.push(op, 0, at, &[]);
            }
            if step == 3 && rng.chance(4) {
                writer.push(LIFECYCLE, 3, at, &[]);
            }
        }
        writer.finish(&handoff, out);
    }
}

const FIELDS: &[&str] = &[
    "clientUdpPort", "videoPeerIp", "videoPeerPort", "videoPeerPortEnd", "bundlePeerIp", "bundlePeerPort", "srtpAesKeyHex",
    "srtpProfile", "srtpSaltHex", "codec", "audioTrack", "pingPayload", "pingVersion", "bundleNattRemoteUsername",
    "remoteDtlsFingerprint", "rtcpOnSctp", "qosFeedbackVersion", "qosTimingsVersion", "qosBlobStatsVersion",
    "framePacingFeedbackMode", "maxQosMessagesSize", "mjolnirUdpPort", "unifiedSocket", "hidDeviceMask",
    "localIceUsernameFragment", "localIcePassword", "remoteIceUsernameFragment", "remoteIcePassword", "rtpPayloadType",
    "rtpSsrc", "reorderWindowPackets", "maxAccessUnitBytes", "timeoutMs", "startupTimeoutMs", "packetSize",
    "microphoneOnBundle", "recoveryPolicy", "presentationEstimator",
];
const NUMBERS: &[f64] = &[
    0.0, 1.0, 2.0, 5.0, 6.0, 7.0, 9.0, 56.0, 105.0, 106.0, 212.0, 249.0, 250.0, 256.0, 1_071.0, 1_280.0, 4_000.0, 5_003.0,
    5_004.0, 5_019.0, 5_020.0, 65_535.0, 65_536.0, 90_000.0, 90_001.0, 16_777_216.0, 16_777_217.0, 4_294_967_295.0,
    4_294_967_296.0,
];
const TEXTS: &[&str] = &[
    "", " ", "PING", "h264", " HEVC ", "avc", "AV1", "VP9", "opus", "192.0.2.21", "192.0.2.021", "0.0.0.0", "10.0.0.1",
    "127.0.0.1", "224.0.0.1", "255.255.255.255", "::1", "::", "ff02::1", "2001:DB8::1", "::ffff:10.0.0.1", "fe80::1%1",
    "example.com", "1.2.3", "SRTP_AEAD_AES_256_GCM_8", "aead_aes_128_gcm", " AES_CM_256_HMAC_SHA1_80 ", "NULL", "server47999",
    "a:b", "caf\u{e9}", "AA:BB", "0x10", "\u{39f}\u{394}", KEY, GCM_SALT, CM_SALT, "0011", "00000000000000009eca935e",
    "zz000000000000009eca935e",
];

fn field_value(rng: &mut Rng, name: &str) -> Value {
    match rng.below(12) {
        0 => Value::Null,
        1 => json!(rng.chance(2)),
        2 => json!(-1),
        3 => json!(rng.pick(NUMBERS) + 0.5),
        4 => json!(*rng.pick(NUMBERS)),
        5 => json!([]),
        6 => json!("a".repeat(*rng.pick(&[256, 257, 512, 513]))),
        7 if name != "audioTrack" => json!({}),
        _ => match name {
            "audioTrack" => {
                let mut track = json!({"payloadType": 97, "codec": "opus", "clockRateHz": 48000, "channels": 2});
                for field in ["payloadType", "codec", "clockRateHz", "channels", "mid", "ssrc", "other"] {
                    if rng.chance(6) {
                        track[field] = field_value(rng, field);
                    }
                }
                track
            }
            "recoveryPolicy" => {
                let mut policy = json!({});
                for (field, flag) in [
                    ("refPicInvalidation", true), ("streamRecoveryType", false), ("framesWithInvalidRefThreshold", false),
                    ("enableRecoveryMode", true), ("recoveryModeTriggerThresholdMs", false),
                    ("enableIntraRefreshInRecoveryMode", true), ("encoderLtrFeatureSetting", false),
                ] {
                    if rng.chance(3) {
                        policy[field] = if flag { json!(rng.chance(2)) } else { json!(rng.below(9)) };
                    }
                    if rng.chance(40) {
                        policy[field] = field_value(rng, field);
                    }
                }
                policy
            }
            "presentationEstimator" => {
                let mut estimator = json!({});
                for field in [
                    "jitterMode", "jitterN", "jitterStddevsX1000", "jitterOutlierUs", "jitterMinAdvanceUs",
                    "jitterMaxAdvanceUs", "renderMode", "renderN", "renderStddevsX1000", "renderMinTimeUs", "renderMaxTimeUs",
                ] {
                    if !rng.chance(60) {
                        estimator[field] = json!(rng.below(5_000));
                    }
                    if rng.chance(60) {
                        estimator[field] = field_value(rng, field);
                    }
                }
                estimator
            }
            _ if rng.chance(2) => json!(*rng.pick(NUMBERS) as u64),
            _ => json!(rng.pick(TEXTS)),
        },
    }
}

/// Handoffs with wrong, missing and borderline fields. They carry no packets.
fn handoff_cases(rng: &mut Rng, cases: usize, out: &mut Vec<u8>) {
    for _ in 0..cases {
        let codec = rng.below(3) as usize;
        let mut value = handoff(rng, codec, 1280);
        let ice = json!({
            "pingVersion": 6, "localIceUsernameFragment": "loc1", "localIcePassword": "local-password-value-01",
            "remoteIceUsernameFragment": "remote01", "remoteIcePassword": "remote-password-with-36-byte-value-001",
            "remoteDtlsFingerprint": "AA:BB", "microphoneOnBundle": true, "bundlePeerIp": "198.51.100.20",
            "bundlePeerPort": 5006,
        });
        let full = rng.chance(2);
        for (name, member) in ice.as_object().unwrap() {
            if full && !rng.chance(12) {
                value[name] = member.clone();
            }
        }
        for _ in 0..rng.below(4) {
            let name = *rng.pick(FIELDS);
            if rng.chance(8) {
                value.as_object_mut().unwrap().remove(name);
            } else {
                value[name] = field_value(rng, name);
            }
        }
        if rng.chance(200) {
            value = json!([value]);
        }
        Writer { records: Vec::new(), count: 0 }.finish(&value, out);
    }
}

pub fn write(directory: &str, seed: u64) {
    let directory = Path::new(directory);
    std::fs::create_dir_all(directory).unwrap();
    let mut fuzz = Vec::new();
    receive_cases(&mut Rng(seed), 6_000, &mut fuzz);
    handoff_cases(&mut Rng(seed ^ 0x5eed), 20_000, &mut fuzz);
    for (name, bytes) in [
        ("fuzz.traces", fuzz),
        ("h265-clean.trace", bench_trace(1, 0)),
        ("h265-loss2.trace", bench_trace(1, 20)),
        ("av1-clean.trace", bench_trace(2, 0)),
        ("av1-loss2.trace", bench_trace(2, 20)),
    ] {
        std::fs::write(directory.join(name), bytes).unwrap();
    }
}
