//! Writes every input the parity and benchmark runs use. Synthetic and deterministic: no account,
//! capture or catalog data is involved.
//!
//!     generate OUT_DIR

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

fn write_header(out: &mut Vec<u8>, codec: u32, max_au: u32, packet_size: usize, window: u32, count: usize) {
    for value in [codec, max_au, packet_size as u32, window, count as u32] {
        out.extend(value.to_le_bytes());
    }
}

fn write_record(out: &mut Vec<u8>, index: u64, at_ns: u64, bytes: Option<&[u8]>) {
    out.extend(index.to_le_bytes());
    out.extend(at_ns.to_le_bytes());
    match bytes {
        Some(bytes) => {
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend(bytes);
        }
        None => out.extend(u32::MAX.to_le_bytes()),
    }
}

/// 240 frames at 120 fps, one 300 KB keyframe then 40 to 116 KB P-frames (about 75 Mbit/s),
/// 1264-byte media payloads, 20 percent FEC. `loss` drops that many packets in a thousand but
/// never more than a block's parity can repair.
fn bench_trace(codec: u32, loss: u64) -> Vec<u8> {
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
    let mut out = Vec::new();
    write_header(&mut out, codec, 2 * 1024 * 1024, 1280, 1024, packets.len());
    for (frame, packet) in &packets {
        write_record(&mut out, packet.index, u64::from(*frame) * 8_333_333, Some(&packet.bytes));
    }
    out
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

fn fuzz_traces(cases: usize) -> Vec<u8> {
    let mut rng = Rng(99);
    let mut out = Vec::new();
    for _ in 0..cases {
        let codec = rng.below(3) as u32;
        let percent = *rng.pick(&[0, 0, 10, 20, 50, 66, 100, 200]);
        let packet_size = 48 + rng.below(64) as usize;
        let max_block = 1 + rng.below(12) as usize;
        let mut stream = Stream {
            index: *rng.pick(&[0, 5, 65_530, 1 << 33]),
            stream_packet_index: *rng.pick(&[1, 0xff_fffc]),
            frame: 1 + rng.below(3) as u32,
            blocks: 0,
            packet_size,
        };
        let mut packets = Vec::new();
        for _ in 0..2 + rng.below(9) {
            let payload = fuzz_payload(&mut rng, codec, stream.frame);
            let pad = rng.chance(2);
            packets.extend(stream.packetize(&payload, percent, max_block, pad));
            if rng.chance(25) {
                stream.index += *rng.pick(&[1, 7, 1_100, 3_000]);
            }
        }
        let loss = *rng.pick(&[1_000_000, 12, 5, 3]);
        packets.retain(|_| !rng.chance(loss));
        if rng.chance(2) {
            for _ in 0..rng.below(6) {
                if packets.len() > 1 {
                    let at = rng.below(packets.len() as u64 - 1) as usize;
                    let to = (at + 1 + rng.below(4) as usize).min(packets.len() - 1);
                    packets.swap(at, to);
                }
            }
        }
        let damage = *rng.pick(&[1_000_000, 30, 8]);
        let mut records = Vec::new();
        let mut count = 0;
        let mut at_ns = 0;
        for packet in &mut packets {
            let original = packet.bytes.clone();
            if rng.chance(damage) {
                mutate_packet(&mut rng, &mut packet.bytes);
            }
            at_ns += *rng.pick(&[0, 0, 0, 100_000, 3_000_000, 20_000_000, 52_000_000]);
            write_record(&mut records, packet.index, at_ns, Some(&packet.bytes));
            count += 1;
            if rng.chance(20) {
                write_record(&mut records, packet.index, at_ns, Some(&original));
                count += 1;
            }
            if rng.chance(8) {
                write_record(&mut records, 0, at_ns + 1_000_000, None);
                count += 1;
            }
        }
        for step in 1..4 {
            write_record(&mut records, 0, at_ns + step * 52_000_000, None);
            count += 1;
        }
        let max_au = *rng.pick(&[40, 150, 4096, 4096]);
        let window = *rng.pick(&[4, 64, 1024]);
        write_header(&mut out, codec, max_au, packet_size, window, count);
        out.extend(records);
    }
    out
}

const WORDS: &[&str] = &[
    "Iron", "Harbor", "Night", "Signal", "Ember", "Quiet", "Atlas", "Rover", "Delta", "Frost", "Orbit", "Lantern",
    "Forge", "Summit", "Drift", "Paper", "Violet", "Marrow", "Kingdom", "Tactics",
];

fn words(rng: &mut Rng, count: u64) -> String {
    (0..count).map(|_| *rng.pick(WORDS)).collect::<Vec<_>>().join(" ")
}

fn artwork(rng: &mut Rng, kind: &str) -> Value {
    json!(format!("https://img.nvidiagrid.net/apps/{:08x}/ZZ/{kind}_{:016x}.jpg", rng.next() as u32, rng.next()))
}

/// One item of the shape `LIBRARY_QUERY` selects.
fn catalog_item(rng: &mut Rng, id: u64) -> Value {
    let stores = ["STEAM", "EPIC", "XBOX", "UPLAY", "GOG", "BATTLENET"];
    let variants: Vec<Value> = (0..1 + rng.below(4))
        .map(|variant| {
            let owned = rng.chance(4);
            json!({
                "id": (100_000 + id * 10 + variant).to_string(),
                "appStore": stores[((id + variant) % 6) as usize],
                "storeUrl": format!("https://store.example/app/{id}/{variant}"),
                "supportedControls": ["GAMEPAD", "KEYBOARD_MOUSE"],
                "paymentModels": [{"__typename":"PurchasePaymentModel"}],
                "subscriptions": if rng.chance(5) { json!(["GAME_PASS"]) } else { json!([]) },
                "gfn": {
                    "status": "AVAILABLE",
                    "features": [
                        {"__typename":"GfnSubscriptionFeatureValue","key":"RTX_ENABLED","value":rng.chance(2).to_string()},
                        {"__typename":"GfnSubscriptionFeatureValue","key":"REFLEX_ENABLED","value":"true"},
                        {"__typename":"GfnSubscriptionFeatureValue","key":"IN_GAME_SETTINGS_PERSISTENCE_ENABLED","value":"true"},
                        {"__typename":"GfnSubscriptionFeatureValueList","key":"SUPPORTED_HDR_VERSION","values":["HDR10"]}
                    ],
                    "library": {
                        "status": if owned { "PLATFORM_SYNC" } else { "NOT_OWNED" },
                        "selected": owned, "lastPlayedDate": if owned { json!("2026-11-02T18:22:41Z") } else { Value::Null },
                        "playStatus": "NOT_PLAYED", "installed": false, "subscription": "NONE"
                    },
                    "stateDetails": if rng.chance(8) {
                        json!({"__typename":"VariantGfnAutoPatchingMetadata","subType":"PATCHING","startTime":"2026-12-01T00:00:00Z","endTime":null,"historicalEtaMins":42.5,"etaPredictionType":"HISTORICAL"})
                    } else { Value::Null }
                }
            })
        })
        .collect();
    let title_words = 2 + rng.below(3);
    let screenshots: Vec<Value> = (0..5).map(|_| artwork(rng, "SCREENSHOT")).collect();
    json!({
        "id": format!("cms-{id:08}"),
        "title": words(rng, title_words),
        "developerName": words(rng, 2), "publisherName": words(rng, 2),
        "genres": ["ACTION", "ROLE_PLAYING", "INDIE"], "supportedControls": ["GAMEPAD", "KEYBOARD_MOUSE"],
        "library": {"favorited": rng.chance(9)},
        "images": {
            "KEY_ART": artwork(rng, "KEY_ART"), "KEY_IMAGE": artwork(rng, "KEY_IMAGE"),
            "GAME_BOX_ART": artwork(rng, "GAME_BOX_ART"), "TV_BANNER": artwork(rng, "TV_BANNER"),
            "HERO_IMAGE": artwork(rng, "HERO_IMAGE"), "MARQUEE_HERO_IMAGE": artwork(rng, "MARQUEE_HERO_IMAGE"),
            "FEATURE_IMAGE": artwork(rng, "FEATURE_IMAGE"), "GAME_LOGO": artwork(rng, "GAME_LOGO"),
            "SCREENSHOTS": screenshots
        },
        "variants": variants,
        "gfn": {
            "playType": "INSTALL_TO_PLAY", "playabilityState": "PLAYABLE",
            "minimumMembershipTierLabel": *rng.pick(&["Free", "Premium", ""]),
            "catalogSkuStrings": {"SKU_BASED_TAG": "Ready", "SKU_BASED_PLAYABILITY_TEXT": null}
        },
        "itemMetadata": {"campaignIds": []}
    })
}

fn catalog(rng: &mut Rng, items: u64) -> Value {
    let items: Vec<Value> = (0..items).map(|id| catalog_item(rng, id)).collect();
    json!({"data":{"apps":{
        "numberReturned": items.len(), "numberSupported": items.len(),
        "pageInfo": {"hasNextPage": false, "endCursor": "", "totalCount": items.len()},
        "items": items
    }}})
}

const URLS: &[&str] = &[
    "https://img.nvidiagrid.net/apps/game%20art/BOX.jpg;w=90;h=120;dpr=1;f=webp?locale=en",
    "HTTPS://IMG.NVIDIAGRID.NET/apps/BOX.jpg#frag",
    "https://img.nvidiagrid.net:443/a/../b/./c.jpg;x=1;w=2",
    "https://img.nvidiagrid.net:8443/a b/c d.jpg;h",
    "https://user:pa%20ss@img.nvidiagrid.net/a.jpg?q=a b#x y",
    "https://img.nvidiagrid.net",
    "https://img.nvidiagrid.net/",
    "https://img.nvidiagrid.net/a/",
    "http:\\\\img.nvidiagrid.net\\a\\b.jpg",
    "https://img%2Envidiagrid.net/a.jpg",
    "https://\u{ff49}mg.nvidiagrid.net/a.jpg",
    "https://img\u{3002}nvidiagrid\u{3002}net/a.jpg",
    "https://img.nvidiagrid.net./a.jpg",
    "https://img.nvidia\tgrid.net/a\n.jpg",
    "https://img.nvidiagrid.net/\u{e9}t\u{e9}/\u{65e5}.jpg;w=1;\u{e9}=2",
    "https://img.nvidiagrid.net/a.jpg;f=;;w=;;",
    "https://img.nvidiagrid.net/%2e%2e/%zz/a|b^c`{}\"<>.jpg",
    "ftp://img.nvidiagrid.net/a.jpg",
    "nvidia://img.nvidiagrid.net/a/../b.jpg;w=1 2",
    "file:///img.nvidiagrid.net/a.jpg",
    "file://img.nvidiagrid.net/C|/a.jpg",
    "//img.nvidiagrid.net/a.jpg",
    "img.nvidiagrid.net/a.jpg",
    "https://example.com/img.nvidiagrid.net/BOX.jpg;w=90",
    "https://img.nvidiagrid.net:99999/a.jpg",
    "https://[::1]/a.jpg",
    "  https://img.nvidiagrid.net/trim.jpg  ",
    "\u{a0}https://img.nvidiagrid.net/nbsp.jpg\u{2003}",
    "",
    "   ",
];

const TEXTS: &[&str] = &[
    "\u{39f}\u{394}\u{3a5}\u{3a3}\u{3a3}\u{395}\u{3a5}\u{3a3}", "\u{130}stanbul", "STRASSE \u{df} \u{1e9e}", "\u{1f3ae} Game",
    "\u{2003}Padded\u{3000}", "A\u{301}\u{3a3}\u{ad}. \u{3a3}", "\u{1d400}\u{3a3}", "\u{aa}\u{3a3}\u{3a3}x", "Tab\tNew\nLine", "quote\"back\\slash/", "\u{0}\u{1f}\u{7f}\u{80}\u{2028}", "\u{c0}\u{c9}\u{10a0}\u{13a0}",
    "123", "\u{661}\u{662}", "0", "Free tier", " premium ", "FREE", "true", "TRUE", "NONE", "MANUAL", "IN_LIBRARY", "\u{85}x\u{85}",
];

fn random_value(rng: &mut Rng, depth: u32) -> Value {
    match rng.below(if depth > 2 { 9 } else { 12 }) {
        0 => Value::Null,
        1 => json!(rng.chance(2)),
        2 => json!(rng.next() as i64 >> rng.below(64)),
        3 => json!(rng.next()),
        4 => json!((rng.next() as i64 as f64) / 10_f64.powi(rng.below(30) as i32)),
        5 | 6 => json!(rng.pick(TEXTS)),
        7 => json!(rng.pick(URLS)),
        8 => json!("x".repeat(*rng.pick(&[23, 24, 255, 256, 257]))),
        9 => Value::Array((0..rng.below(4)).map(|_| random_value(rng, depth + 1)).collect()),
        10 => json!({"key":"RTX_ENABLED","value":true,"name":random_value(rng, depth + 1),"label":"Label"}),
        _ => (0..rng.below(4)).map(|_| (rng.pick(TEXTS).to_string(), random_value(rng, depth + 1))).collect(),
    }
}

/// Replaces, removes or duplicates one node somewhere below `value`.
fn mutate(rng: &mut Rng, value: &mut Value) {
    let descend = !rng.chance(5);
    match value {
        Value::Object(map) if !map.is_empty() && descend => {
            let key = map.keys().nth(rng.below(map.len() as u64) as usize).unwrap().clone();
            if rng.chance(8) {
                map.remove(&key);
            } else {
                mutate(rng, &mut map[&key]);
            }
        }
        Value::Array(items) if !items.is_empty() && descend => {
            let at = rng.below(items.len() as u64) as usize;
            match rng.below(10) {
                0 => {
                    items.remove(at);
                }
                1 => items.push(items[at].clone()),
                _ => mutate(rng, &mut items[at]),
            }
        }
        _ => *value = random_value(rng, 0),
    }
}

/// JSON text with object keys in a fixed scrambled order. `serde_json::Value` sorts keys, but a server
/// answers in query order, and sorted input would flatter both sides' maps.
fn server_text(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by_key(|key| key.bytes().fold(7_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)));
            let members: Vec<String> = keys.iter().map(|key| format!("{}:{}", json!(key), server_text(&map[*key]))).collect();
            format!("{{{}}}", members.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(server_text).collect::<Vec<_>>().join(",")),
        _ => value.to_string(),
    }
}

/// `stateDetails` shapes serde's internally tagged enum accepts or refuses, arrays included.
const STATE_DETAILS: &[&str] = &[
    r#"{"__typename":"VariantGfnAutoPatchingMetadata"}"#,
    r#"{"__typename":"VariantGfnAutoPatchingMetadata","historicalEtaMins":"42"}"#,
    r#"{"__typename":"VariantGfnAutoPatchingMetadata","historicalEtaMins":18446744073709551615,"extra":[1]}"#,
    r#"{"__typename":"VariantGfnManualPatchingMetadata","subType":"A","startTime":null,"endTime":"B","historicalEtaMins":"x"}"#,
    r#"{"__typename":"VariantGfnManualPatchingMetadata","subType":1}"#,
    r#"{"__typename":"VariantGfnMaintenanceMetadata","subType":"M","startTime":1}"#,
    r#"{"__typename":"Unknown","subType":1}"#,
    r#"{"__typename":"SomethingNew"}"#,
    r#"{"__typename":1}"#,
    r#"{"__typename":null}"#,
    r#"{"subType":"M"}"#,
    r#"["VariantGfnMaintenanceMetadata","M"]"#,
    r#"["VariantGfnMaintenanceMetadata",null]"#,
    r#"["VariantGfnMaintenanceMetadata"]"#,
    r#"["VariantGfnMaintenanceMetadata","M","extra"]"#,
    r#"["VariantGfnManualPatchingMetadata","A","B","C"]"#,
    r#"["VariantGfnAutoPatchingMetadata","A","B","C",7,"D"]"#,
    r#"["VariantGfnAutoPatchingMetadata","A","B","C","7","D"]"#,
    r#"["SomethingNew"]"#,
    r#"["SomethingNew",1,2]"#,
    r#"[1]"#,
    "[]",
    "{}",
    "\"VariantGfnMaintenanceMetadata\"",
    "3",
    "false",
];

const RAW: &[&str] = &[
    "", " ", "null", "[]", "{}", "{\"data\":{}}", "{\"data\":{\"apps\":{\"items\":[]}}}", "{\"errors\":[]}",
    "{\"errors\":[{\"message\":\"x\"}]}", "{\"errors\":{\"message\":\"x\"}}", "{\"data\":1} x", "{\"data\":1,}", "[1,]", "nul",
    "\"\\ud800\"", "\"\\udc00\\ud800\"", "\"\\ud83c\\udfae\"", "{\"\\udfff\":1}", "\"\\\\ud800\"", "\"\\ud800\\u0041\"", "\"\\uD83C\\uDFAE\\uD83C\"", "\"\\x\"", "\"a\nb\"", "01", "1.", "-", "1e999", "-1e999", "1e-999",
    "\u{feff}{}", "{\"a\":1}", "{'a':1}", "[1 2]", "[NaN]", "+1", ".5", "tru", "truex", "\"unterminated",
];

/// Raw JSON number spellings, spliced in as text so the parser sees them verbatim.
const NUMBERS: &[&str] = &[
    "0", "-0", "-0.0", "1.0", "1.10", "1e2", "1E+2", "1e-7", "123456789012345678901234567890", "18446744073709551615",
    "18446744073709551616", "-9223372036854775808", "-9223372036854775809", "0.1", "2.2250738585072014e-308", "5e-324",
    "1.7976931348623157e308", "9007199254740993", "0.30000000000000004", "1e16", "1e15", "123456789.123456789123456789", "1e-5",
    "3.141592653589793238462643383279", "100000000000000000000", "1e21", "1.5e300", "42.5",
    "18446744073709551616.3", "-184467440737095516150.27e-3", "0e999999999999", "1e-2147483648", "-0e5",
];

fn frame_case(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_le_bytes());
    out.extend(bytes);
}

fn fuzz_catalogs(cases: usize) -> Vec<u8> {
    let mut rng = Rng(1234);
    let mut out = Vec::new();
    for raw in RAW {
        frame_case(&mut out, raw.as_bytes());
    }
    for depth in [126, 127, 128, 129, 300] {
        frame_case(&mut out, ("[".repeat(depth) + &"]".repeat(depth)).as_bytes());
        frame_case(&mut out, ("{\"a\":".repeat(depth) + "1" + &"}".repeat(depth)).as_bytes());
    }
    for number in NUMBERS {
        let mut document = catalog(&mut rng, 1);
        document["data"]["apps"]["items"][0]["library"]["favorited"] = json!("NUMBER");
        document["data"]["apps"]["items"][0]["variants"][0]["gfn"]["stateDetails"] =
            json!({"__typename":"VariantGfnAutoPatchingMetadata","historicalEtaMins":"NUMBER"});
        frame_case(&mut out, document.to_string().replace("\"NUMBER\"", number).as_bytes());
    }
    for details in STATE_DETAILS {
        let mut document = catalog(&mut rng, 1);
        document["data"]["apps"]["items"][0]["variants"][0]["gfn"]["stateDetails"] = json!("DETAILS");
        frame_case(&mut out, document.to_string().replace("\"DETAILS\"", details).as_bytes());
    }
    for url in URLS {
        let mut document = catalog(&mut rng, 1);
        document["data"]["apps"]["items"][0]["images"] = json!({"GAME_BOX_ART": url, "KEY_ART": [url, url], "SCREENSHOTS": [url]});
        frame_case(&mut out, document.to_string().as_bytes());
    }
    for text in TEXTS {
        let mut document = catalog(&mut rng, 1);
        document["data"]["apps"]["items"][0]["title"] = json!(text);
        document["data"]["apps"]["items"][0]["gfn"]["minimumMembershipTierLabel"] = json!(text);
        frame_case(&mut out, document.to_string().as_bytes());
    }
    for _ in 0..cases {
        let items = 1 + rng.below(3);
        let mut document = catalog(&mut rng, items);
        if rng.chance(3) {
            let items = document["data"]["apps"]["items"].as_array_mut().unwrap();
            let mut twin = catalog_item(&mut rng, 0);
            twin["title"] = json!(rng.pick(TEXTS));
            items.push(twin);
        }
        for _ in 0..rng.below(7) {
            let whole = rng.chance(12) || document.pointer("/data/apps/items").is_none();
            let target = if whole { &mut document } else { document.pointer_mut("/data/apps/items").unwrap() };
            mutate(&mut rng, target);
        }
        let mut bytes = if rng.chance(4) {
            serde_json::to_vec_pretty(&document).unwrap()
        } else if rng.chance(2) {
            server_text(&document).into_bytes()
        } else {
            document.to_string().into_bytes()
        };
        if rng.chance(6) {
            // Duplicate keys: the last one wins.
            let text = String::from_utf8(bytes).unwrap();
            let key = *rng.pick(&["\"id\":", "\"status\":", "\"KEY_ART\":", "\"gfn\":", "\"__typename\":", "\"SKU_BASED_TAG\":"]);
            let extra = format!("{key}{},{key}", random_value(&mut rng, 1));
            bytes = text.replacen(key, &extra, 1 + rng.below(4) as usize).into_bytes();
        }
        if rng.chance(5) {
            for _ in 0..1 + rng.below(3) {
                let at = rng.below(bytes.len() as u64) as usize;
                match rng.below(4) {
                    0 => bytes[at] = rng.next() as u8,
                    1 => bytes.truncate(at.max(1)),
                    2 => {
                        bytes.remove(at);
                    }
                    _ => bytes.insert(at, *rng.pick(b"{}[],:\"\\0 \n\xff")),
                }
                if bytes.is_empty() {
                    break;
                }
            }
        }
        frame_case(&mut out, &bytes);
    }
    out
}

/// Final-sigma context, read back from Rust's own `str::to_lowercase`: a `Σ` becomes `ς` after a
/// cased letter, looking past case-ignorable characters. Blood's `std` has neither property.
fn casing_tables() -> String {
    let after = |prefix: &str, c: char| format!("{prefix}{c}\u{3a3}").to_lowercase().ends_with('\u{3c2}');
    let ranges = |keep: &dyn Fn(char) -> bool| {
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for c in ('\0'..=char::MAX).filter(|&c| keep(c)) {
            match ranges.last_mut() {
                Some(last) if last.1 + 1 == c as u32 => last.1 = c as u32,
                _ => ranges.push((c as u32, c as u32)),
            }
        }
        ranges
    };
    let table = |name: &str, doc: &str, ranges: Vec<(u32, u32)>| {
        let rows: Vec<String> = ranges
            .chunks(8)
            .map(|row| "    ".to_owned() + &row.iter().map(|(a, b)| format!("{a:#x}, {b:#x}")).collect::<Vec<_>>().join(", "))
            .collect();
        format!("\n/// {doc} Inclusive first, last pairs.\npub const {name}: [u32; {}] = [\n{},\n]\n", ranges.len() * 2, rows.join(",\n"))
    };
    "/// Written by `generate casing FILE`; do not edit by hand.\nnamespace catalog\n".to_owned()
        + &table("CASED", "Cased characters that are not case-ignorable.", ranges(&|c| after("", c)))
        + &table("CASE_IGNORABLE", "Case-ignorable characters.", ranges(&|c| after("a", c) && !after("", c)))
}

fn main() {
    let dir = std::env::args().nth(1).expect("output directory");
    if dir == "casing" {
        std::fs::write(std::env::args().nth(2).expect("output file"), casing_tables()).unwrap();
        return;
    }
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, bytes: Vec<u8>| {
        println!("{name}: {} bytes", bytes.len());
        std::fs::write(Path::new(&dir).join(name), bytes).unwrap();
    };
    write("h265-clean.trace", bench_trace(1, 0));
    write("h265-loss2.trace", bench_trace(1, 20));
    write("av1-clean.trace", bench_trace(2, 0));
    write("fuzz.traces", fuzz_traces(20_000));
    write("catalog-100.json", server_text(&catalog(&mut Rng(5), 100)).into_bytes());
    write("catalog-900.json", server_text(&catalog(&mut Rng(6), 900)).into_bytes());
    write("fuzz.catalogs", fuzz_catalogs(20_000));
}
