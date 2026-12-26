//! Fixed-seed case files.
use crate::update_apply::verification::{UpdateManifest, signature_payload};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signer, SigningKey};
use std::path::Path;

pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        value ^ (value >> 31)
    }
    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
    pub fn pick<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.below(items.len())]
    }
}

pub fn put(out: &mut Vec<u8>, record: &[u8]) {
    out.extend((record.len() as u32).to_le_bytes());
    out.extend(record);
}

pub fn all(directory: &Path) {
    std::fs::create_dir_all(directory).unwrap();
    std::fs::write(directory.join("manifests.bin"), manifests()).unwrap();
    std::fs::write(directory.join("archives.bin"), crate::archives::archives()).unwrap();
    std::fs::write(directory.join("transactions.bin"), crate::transactions::transactions()).unwrap();
}

fn signed(random: &mut Random, key: &SigningKey) -> UpdateManifest {
    let mut manifest = UpdateManifest {
        schema_version: if random.below(12) == 0 { random.below(4) as u32 } else { 1 },
        version: random
            .pick(&[
                "1.2.3", "v1.2.3", "1.2.4", "1.0.0-nightly.7.1", "1.0.0-supporter.7.1", "vv1.2.3",
                "1.2", "01.2.3", "1.2.3-", "1.2.3+build.01", "1.2.3-01", "", "18446744073709551616.0.0",
                "18446744073709551615.0.0", " 1.2.3", "1.2.3-\u{e9}", "V1.2.3", "1.2.3-a..b",
            ])
            .to_owned(),
        asset: random
            .pick(&[
                "OpenNOW.zip", "OpenNOW.AppImage", "OpenNOW.zip", "a..b", "", "../a", "a/b", "a b",
                "\u{e9}.zip", ".", "-", "a\0b",
            ])
            .to_owned(),
        size: *random.pick(&[&[1u64, 13, 4294967296, 4294967297, 0, u64::MAX, 77][..]])
            .get(random.below(7))
            .unwrap(),
        sha256: random
            .pick(&[
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdeF",
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde",
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeg",
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            ])
            .to_owned(),
        signature: String::new(),
    };
    if random.below(2) == 0 {
        manifest.schema_version = 1;
        manifest.version = "1.2.3".to_owned();
        manifest.asset = "OpenNOW.zip".to_owned();
        manifest.size = 13;
        manifest.sha256 = "0123456789abcdef".repeat(4);
    }
    manifest.signature =
        STANDARD.encode(key.sign(signature_payload(&manifest).as_bytes()).to_bytes());
    manifest
}

const ORDER: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

fn small_points() -> Vec<[u8; 32]> {
    let mut points: Vec<[u8; 32]> = curve25519_dalek::constants::EIGHT_TORSION
        .iter()
        .map(|point| point.compress().to_bytes())
        .collect();
    for low in [0xec, 0xed, 0xee, 0xef, 0xf0, 0xff] {
        let mut point = [0xff; 32];
        point[0] = low;
        points.push(point);
        point[31] = 0x7f;
        points.push(point);
    }
    let mut negative_one = [0u8; 32];
    negative_one[0] = 1;
    negative_one[31] = 0x80;
    points.push(negative_one);
    points
}

fn change_signature(random: &mut Random, manifest: &mut UpdateManifest, points: &[[u8; 32]]) {
    let mut bytes = STANDARD.decode(&manifest.signature).unwrap();
    match random.below(9) {
        0 => {
            let at = random.below(64);
            bytes[at] ^= 1 << random.below(8);
        }
        1 => {
            let mut carry = 0u16;
            for index in 0..32 {
                let sum = bytes[32 + index] as u16 + ORDER[index] as u16 + carry;
                bytes[32 + index] = sum as u8;
                carry = sum >> 8;
            }
        }
        2 => bytes[..32].copy_from_slice(&points[random.below(points.len())]),
        3 => {
            bytes[..32].copy_from_slice(&points[random.below(points.len())]);
            bytes[32..].fill(0);
        }
        4 => bytes.truncate(random.below(64)),
        5 => bytes.push(0),
        6 => {
            let trimmed = manifest.signature.trim_end_matches('=').to_owned();
            manifest.signature = trimmed;
            return;
        }
        7 => {
            let at = random.below(manifest.signature.len() + 1);
            manifest.signature.insert(at, *[' ', '\n', '=', '-', '_', '!'].get(random.below(6)).unwrap());
            return;
        }
        _ => {
            let at = manifest.signature.len() - 3;
            let symbol = *b"ABCDEFGHQRghwxyz".get(random.below(16)).unwrap() as char;
            manifest.signature.replace_range(at..at + 1, &symbol.to_string());
            return;
        }
    }
    manifest.signature = STANDARD.encode(bytes);
}

const VALUES: [&str; 26] = [
    "null", "true", "false", "1", "0", "-0", "-1", "1.0", "1.5", "1e2", "4294967295", "4294967296",
    "18446744073709551615", "18446744073709551616", "-9223372036854775809", "\"x\"", "\"\"",
    "\"\\u0041\"", "\"\\ud800\"", "[]", "{}", "[1]", "{\"a\":1}", "01", "nul", "\"a\\nb\"",
];

fn text_of(random: &mut Random, manifest: &UpdateManifest) -> Vec<u8> {
    let string = |text: &str| serde_json::to_string(text).unwrap();
    let fields = vec![
        ("schemaVersion".to_owned(), manifest.schema_version.to_string()),
        ("version".to_owned(), string(&manifest.version)),
        ("asset".to_owned(), string(&manifest.asset)),
        ("size".to_owned(), manifest.size.to_string()),
        ("sha256".to_owned(), string(&manifest.sha256)),
        ("signature".to_owned(), string(&manifest.signature)),
    ];
    let text = scramble(random, fields);
    damage(random, text)
}

/// Writes a struct as an object or an array, often with one field wrong.
pub fn scramble(random: &mut Random, mut fields: Vec<(String, String)>) -> String {
    let count = fields.len();
    let array = random.below(12) == 0;
    match random.below(14) {
        0 => {
            fields.remove(random.below(count));
        }
        1 => {
            let copy = fields[random.below(count)].clone();
            fields.insert(random.below(count + 1), copy);
        }
        2 => {
            let at = random.below(count);
            let value = random.pick(&VALUES).to_owned();
            fields.insert(random.below(count + 1), (fields[at].0.clone(), value));
        }
        3 | 4 => fields[random.below(count)].1 = random.pick(&VALUES).to_owned(),
        5 => {
            let name = random.pick(&["extra", "schema_version", "Version", "", "a\nb", "\u{e9}"]);
            fields.insert(random.below(count + 1), (name.to_owned(), random.pick(&VALUES).to_owned()));
        }
        6 => fields.swap(random.below(count), random.below(count)),
        _ => {}
    }
    fields.sort_by_key(|_| 0);
    let space = random.pick(&["", "", " ", "\n  ", "\r\n\t"]);
    let mut out = String::from(if array { "[" } else { "{" });
    for (index, (name, value)) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(space);
        if !array {
            out.push_str(&serde_json::to_string(name).unwrap());
            out.push_str(if space.is_empty() { ":" } else { " : " });
        }
        out.push_str(value);
    }
    out.push_str(space);
    out.push(if array { ']' } else { '}' });
    out
}

pub fn damage(random: &mut Random, mut out: String) -> Vec<u8> {
    out.push_str(random.pick(&["", "", "", "", "\n", " ", "x", "{}", ","]));
    let mut bytes = out.into_bytes();
    if random.below(6) == 0 {
        for _ in 0..1 + random.below(2) {
            let at = random.below(bytes.len());
            match random.below(4) {
                0 => bytes[at] = random.next() as u8,
                1 => {
                    bytes.remove(at);
                }
                2 => bytes.insert(at, *b"{}[],:\"\\0- \n\xff\x00".get(random.below(14)).unwrap()),
                _ => bytes.truncate(at),
            }
            if bytes.is_empty() {
                break;
            }
        }
    }
    bytes
}

fn manifests() -> Vec<u8> {
    let mut random = Random::new(20261225);
    let key = SigningKey::from_bytes(&[91; 32]);
    let other = SigningKey::from_bytes(&[90; 32]);
    let public = STANDARD.encode(key.verifying_key().to_bytes());
    let points = small_points();
    let mut out = Vec::new();
    for index in 0..60_000 {
        let signer = if random.below(16) == 0 { &other } else { &key };
        let mut manifest = signed(&mut random, signer);
        match random.below(8) {
            0 => manifest.version = "1.2.4".to_owned(),
            1 | 2 => change_signature(&mut random, &mut manifest, &points),
            3 if random.below(2) == 0 => manifest.size ^= 1,
            _ => {}
        }
        let pinned = match index % 20 {
            0 => {
                let bytes: Vec<u8> = (0..32).map(|_| random.next() as u8).collect();
                STANDARD.encode(bytes)
            }
            1 => STANDARD.encode(points[random.below(points.len())]),
            2 => {
                let mut text = public.clone();
                text.insert(random.below(text.len() + 1), ' ');
                text
            }
            3 => STANDARD.encode(vec![7u8; random.below(40)]),
            _ => public.clone(),
        };
        if index % 20 == 1 {
            let mut forged = [0u8; 64];
            forged[..32].copy_from_slice(&points[random.below(points.len())]);
            manifest.signature = STANDARD.encode(forged);
        }
        put(&mut out, pinned.as_bytes());
        let text = text_of(&mut random, &manifest);
        put(&mut out, &text);
    }
    out
}
