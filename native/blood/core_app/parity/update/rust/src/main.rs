//! Runs the shipping Rust modules on case files, one result line per case. See ../README.md.
#![allow(dead_code)]

mod generate;

mod update_apply;

use update_apply::verification;

pub fn records(bytes: &[u8]) -> Vec<&[u8]> {
    let mut rest = bytes;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (length, tail) = rest.split_at(4);
        let length = u32::from_le_bytes(length.try_into().unwrap()) as usize;
        let (record, tail) = tail.split_at(length);
        out.push(record);
        rest = tail;
    }
    out
}

fn manifest(key: &str, bytes: &[u8]) -> String {
    let key = match verification::decode_verifying_key(key) {
        Ok(key) => key,
        Err(error) => return format!("key: {error}"),
    };
    let manifest: verification::UpdateManifest = match serde_json::from_slice(bytes) {
        Ok(manifest) => manifest,
        Err(error) => return format!("parse: {error}"),
    };
    if let Err(error) = verification::verify_manifest(&manifest, &key) {
        return format!("verify: {error}");
    }
    format!("ok: {}", verification::signature_payload(&manifest))
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments[0].as_str() {
        "generate" => generate::all(std::path::Path::new(&arguments[1])),
        "manifest" => {
            let bytes = std::fs::read(&arguments[1]).unwrap();
            for (index, pair) in records(&bytes).chunks(2).enumerate() {
                let key = std::str::from_utf8(pair[0]).unwrap();
                println!("{index} {}", manifest(key, pair[1]).replace('\n', "\\n"));
            }
        }
        other => panic!("unknown mode {other}"),
    }
}
