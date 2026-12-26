//! Archives built field by field, so that any of them can be wrong.
use crate::generate::{Random, put};
use std::io::{Read, Write};

struct Item {
    name: Vec<u8>,
    data: Vec<u8>,
    size: u64,
    crc: u32,
    method: u16,
    flags: u16,
    made_by: u16,
    attributes: u32,
    extra: Vec<u8>,
    comment: Vec<u8>,
    local_name: Vec<u8>,
    zip64: bool,
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(bytes);
    crc.sum()
}

fn deflate(bytes: &[u8], level: u32) -> Vec<u8> {
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(level));
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

const NAMES: [&str; 44] = [
    "a", "b", "bin/app", "bin/App", "Bin/app", "bin/", "bin", "dir/", "dir/x", "dir", "a/b/c/d", "../escaped",
    "a/../b", "./a", "a/./b", "a//b", "/abs", "C:/evil", "a\\b", "a:b", "a\0b", "", "/", "dir//", "CON", "con.txt",
    "dir/NUL.a.b", "com1", "COM0", "lpt9.x", "COM10", "comx", "trail.", "trail ", "x/trail./y", "\u{e9}", "\u{c9}",
    "\u{130}", "\u{3a3}\u{3a3}", "\u{3c3}\u{3c2}", ".hidden", "...", "Contents/Qt/A/Qt", "Contents/Qt/Current",
];

const TARGETS: [&str; 22] = [
    "A", "a", "bin/app", "../a", "../../a", "..", ".", "./a", "/etc/passwd", "missing", "", "a\\b", "C:x", "a\0b",
    "dir/../a", "A/Qt", "Contents", "../Contents/Qt/A", "a/..", "a//b", "link", "\u{e9}",
];

fn field(id: u16, content: &[u8]) -> Vec<u8> {
    let mut out = id.to_le_bytes().to_vec();
    out.extend((content.len() as u16).to_le_bytes());
    out.extend(content);
    out
}

fn extra(random: &mut Random, item: &Item) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..random.below(3) {
        let mut one = match random.below(9) {
            0 => field(0x5455, &[1, 2, 3, 4, 5, 6, 7, 8, 9][..random.below(10)]),
            1 => {
                let mut content = vec![0, 0, 0, 0, 1, 0, 24, 0];
                content.extend([7; 24]);
                if random.below(3) == 0 {
                    let at = random.below(8);
                    content[at] ^= 1;
                }
                field(0x000a, &content)
            }
            2 | 3 => {
                let mut content = vec![1];
                let crc = if random.below(4) == 0 { 7 } else { crc32(&item.name) };
                content.extend(crc.to_le_bytes());
                content.extend(random.pick(&["renamed", "bin/app", "../x", "\u{e9}", ""]).as_bytes());
                if random.below(5) == 0 {
                    content.push(0xff);
                }
                field(if random.below(4) == 0 { 0x6375 } else { 0x7075 }, &content)
            }
            4 => field(0x0001, &vec![1; random.below(4) * 8]),
            5 => field(0x9901, &[1, 0, 65, 69, 3, 0, 0]),
            6 => field(0xa11e, &[4, 0]),
            _ => field(0xcafe, &vec![9; random.below(6)]),
        };
        match random.below(12) {
            0 => one.truncate(random.below(one.len())),
            1 => one[2] = random.below(40) as u8,
            2 => one.push(0),
            _ => {}
        }
        out.extend(one);
    }
    out
}

fn item(random: &mut Random) -> Item {
    let plain = match random.below(5) {
        0 => Vec::new(),
        1 => vec![b'x'; random.below(70_000)],
        2 => (0..random.below(3000)).map(|_| random.next() as u8).collect(),
        _ => b"candidate executable ".repeat(1 + random.below(40)),
    };
    let link = random.below(6) == 0;
    let mut data = if link { random.pick(&TARGETS).as_bytes().to_vec() } else { plain };
    if link && random.below(12) == 0 {
        data = vec![b'l'; 4090 + random.below(12)];
    }
    if link && random.below(12) == 0 {
        data.push(0xff);
    }
    let mode = if link {
        0o120777
    } else {
        [0o100644, 0o100755, 0o100600, 0o104755, 0o040755, 0, 0o644, 0o020644, 0o010644, 0o140644, 0o100001]
            [if random.below(3) == 0 { random.below(11) } else { 0 }]
    };
    let size = data.len() as u64;
    let crc = crc32(&data);
    let method = if random.below(2) == 0 { 0 } else { 8 };
    if method == 8 {
        data = deflate(&data, random.below(10) as u32);
    }
    let name = if random.below(4) == 0 {
        random.pick(&NAMES).as_bytes().to_vec()
    } else {
        format!("{}{}", random.pick(&["f", "dir/f", "Contents/Qt/f", "x/y/z/f"]), random.below(9)).into_bytes()
    };
    let mut item = Item {
        local_name: name.clone(),
        name,
        data,
        size,
        crc,
        method,
        flags: 0,
        made_by: (*[3u16, 3, 3, 0, 10, 19].get(random.below(6)).unwrap()) << 8,
        attributes: mode << 16 | if random.below(4) == 0 { random.below(64) as u32 } else { 0 },
        extra: Vec::new(),
        comment: Vec::new(),
        zip64: random.below(8) == 0,
    };
    if random.below(4) == 0 {
        item.extra = extra(random, &item);
    }
    match random.below(26) {
        0 => item.name = vec![b'c', 0x87, 0xe1, 0xff, random.next() as u8],
        1 => item.crc ^= 1,
        2 => item.size += 1 + random.below(3) as u64,
        3 => item.size = item.size.saturating_sub(1 + random.below(3) as u64),
        4 => item.method = random.below(100) as u16,
        5 => item.flags = *[1u16, 8, 0x800, 0x809, 0x40, 0x2000].get(random.below(6)).unwrap(),
        6 => item.local_name = b"other".to_vec(),
        7 => item.data.extend(b"trailing"),
        8 => item.data.truncate(random.below(item.data.len() + 1)),
        9 => item.comment = vec![0xe9; random.below(40)],
        10 => {
            item.size = [4294967296u64, 4294967297, 12884901888, u64::MAX, u64::MAX - 1][random.below(5)];
            item.zip64 = true;
        }
        11 | 12 | 13 if item.method == 8 && !item.data.is_empty() => damage(random, &mut item),
        _ => {}
    }
    item
}

/// Changes a deflate stream and then declares what flate2 makes of it, so only the decoder can object.
fn damage(random: &mut Random, item: &mut Item) {
    for _ in 0..1 + random.below(3) {
        let at = random.below(item.data.len());
        item.data[at] ^= 1 << random.below(8);
    }
    let mut out = Vec::new();
    let _ = flate2::read::DeflateDecoder::new(&item.data[..]).take(1 << 20).read_to_end(&mut out);
    item.size = out.len() as u64;
    item.crc = crc32(&out);
}

fn build(random: &mut Random, items: &[Item]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    if random.below(8) == 0 {
        out.extend(random.pick(&["#!/bin/sh\n", "PK\x05\x06junk", "PK\x01\x02", "PK\x06\x06", "x"]).as_bytes());
    }
    let shift = if random.below(3) == 0 { 0 } else { out.len() as u64 };
    let mut central = Vec::new();
    for item in items {
        let start = out.len() as u64 - shift;
        out.extend(b"PK\x03\x04\x14\0");
        out.extend(item.flags.to_le_bytes());
        out.extend(item.method.to_le_bytes());
        out.extend([0; 4]);
        out.extend(item.crc.to_le_bytes());
        out.extend((item.data.len() as u32).to_le_bytes());
        out.extend((item.size as u32).to_le_bytes());
        out.extend((item.local_name.len() as u16).to_le_bytes());
        let padding = if random.below(6) == 0 { 4 } else { 0 };
        out.extend((padding as u16).to_le_bytes());
        out.extend(&item.local_name);
        out.extend(vec![0; padding]);
        out.extend(&item.data);
        let mut extra = Vec::new();
        let which = if item.zip64 { 1 + random.below(7) } else { 0 };
        let large = |bit: usize, value: u64, content: &mut Vec<u8>| {
            if which & bit == 0 {
                return value as u32;
            }
            content.extend(value.to_le_bytes());
            u32::MAX
        };
        let size = large(1, item.size, &mut extra);
        let compressed = large(2, item.data.len() as u64, &mut extra);
        let offset = large(4, start, &mut extra);
        if which != 0 {
            extra = field(1, &extra);
        }
        extra.extend(&item.extra);
        central.extend(b"PK\x01\x02\x14");
        central.push((item.made_by >> 8) as u8);
        central.extend([20, 0]);
        central.extend(item.flags.to_le_bytes());
        central.extend(item.method.to_le_bytes());
        central.extend([0; 4]);
        central.extend(item.crc.to_le_bytes());
        central.extend(compressed.to_le_bytes());
        central.extend(size.to_le_bytes());
        central.extend((item.name.len() as u16).to_le_bytes());
        central.extend((extra.len() as u16).to_le_bytes());
        central.extend((item.comment.len() as u16).to_le_bytes());
        central.extend([0; 4]);
        central.extend(item.attributes.to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(&item.name);
        central.extend(extra);
        central.extend(&item.comment);
    }
    let directory = out.len() as u64 - shift;
    out.extend(&central);
    let mut count = items.len() as u64;
    if random.below(24) == 0 {
        count = (count + random.below(3) as u64).saturating_sub(1);
    }
    let zip64 = random.below(6) == 0;
    if zip64 {
        let record = out.len() as u64 - shift;
        let tail = random.below(3) * 7;
        out.extend(b"PK\x06\x06");
        out.extend((44 + tail as u64).to_le_bytes());
        out.extend([20, 3, 45, 0]);
        out.extend([0; 4]);
        out.extend((if random.below(20) == 0 { 1u32 } else { 0 }).to_le_bytes());
        out.extend((if random.below(20) == 0 { count + 1 } else { count }).to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend((central.len() as u64).to_le_bytes());
        out.extend(directory.to_le_bytes());
        out.extend(vec![5; tail]);
        out.extend(b"PK\x06\x07");
        out.extend([0; 4]);
        out.extend(record.to_le_bytes());
        out.extend((random.below(12) as u32 / 10 + 1).to_le_bytes());
    }
    let end = |random: &mut Random, comment: &[u8]| {
        let mut out = b"PK\x05\x06".to_vec();
        let disk = if random.below(40) == 0 { 1u16 } else { 0 };
        out.extend(disk.to_le_bytes());
        out.extend([0; 2]);
        let short = if zip64 && random.below(3) != 0 { u16::MAX } else { count as u16 };
        out.extend(short.to_le_bytes());
        out.extend((if random.below(40) == 0 { short.wrapping_add(1) } else { short }).to_le_bytes());
        out.extend((central.len() as u32).to_le_bytes());
        out.extend((if zip64 { u32::MAX } else { directory as u32 }).to_le_bytes());
        out.extend((comment.len() as u16).to_le_bytes());
        out.extend(comment);
        out
    };
    let comment = match random.below(12) {
        0 => vec![b'c'; random.below(3000)],
        1 => b"PK\x05\x06".repeat(1 + random.below(8)),
        2 => {
            let mut inner = end(random, b"");
            if random.below(2) == 0 {
                let at = 4 + random.below(18);
                inner[at] ^= 1 << random.below(8);
            }
            inner
        }
        _ => Vec::new(),
    };
    let last = end(random, &comment);
    out.extend(last);
    if random.below(16) == 0 {
        out.extend(vec![b't'; random.below(2000)]);
    }
    if random.below(5) == 0 {
        for _ in 0..1 + random.below(3) {
            if out.is_empty() {
                break;
            }
            let near_end = random.below(2) == 0 && out.len() > 300;
            let at = if near_end { out.len() - 1 - random.below(300) } else { random.below(out.len()) };
            match random.below(5) {
                0 | 1 => out[at] ^= 1 << random.below(8),
                2 => out[at] = *[0u8, 1, 0xff, 0x7f, b'P'].get(random.below(5)).unwrap(),
                3 => {
                    out.remove(at);
                }
                _ => out.truncate(at),
            }
        }
    }
    out
}

pub fn archives() -> Vec<u8> {
    let mut random = Random::new(905);
    let mut out = Vec::new();
    for _ in 0..40_000 {
        let mut items: Vec<Item> = (0..random.below(5)).map(|_| item(&mut random)).collect();
        if items.len() > 1 && random.below(12) == 0 {
            items[0].name = items[1].name.clone();
        }
        put(&mut out, if random.below(3) == 0 { b"0" } else { b"1" });
        let bytes = build(&mut random, &items);
        put(&mut out, &bytes);
    }
    out
}
