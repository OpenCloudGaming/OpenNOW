//! Runs the shipping Rust modules on case files, one result line per case. See ../README.md.
#![allow(dead_code)]

mod archives;
mod generate;
mod transactions;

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

fn tree(root: &std::path::Path, prefix: &str, out: &mut String) {
    use std::os::unix::fs::MetadataExt;
    let mut names: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    for name in names {
        let path = root.join(&name);
        let shown = format!("{prefix}{name}");
        let stat = std::fs::symlink_metadata(&path).unwrap();
        let mode = stat.mode() & 0o7777;
        if stat.is_symlink() {
            out.push_str(&format!(" {shown} -> {}", std::fs::read_link(&path).unwrap().display()));
        } else if stat.is_dir() {
            out.push_str(&format!(" {shown}/ {mode}"));
            tree(&path, &format!("{shown}/"), out);
        } else {
            let sum = archives::crc32(&std::fs::read(&path).unwrap());
            out.push_str(&format!(" {shown} {mode} {} {sum}", stat.len()));
        }
    }
}

fn archive(work: &std::path::Path, links: bool, bytes: &[u8]) -> String {
    let package = work.join("rust.zip");
    let destination = work.join("rust-tree");
    std::fs::write(&package, bytes).unwrap();
    let result = update_apply::extract_zip(&package, &destination, links);
    if let Err(error) = result {
        return format!("refused{}: {error}", if destination.exists() { " with leftovers" } else { "" });
    }
    let mut out = "ok:".to_owned();
    tree(&destination, "", &mut out);
    std::fs::remove_dir_all(&destination).unwrap();
    out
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
        "archive" => {
            let bytes = std::fs::read(&arguments[1]).unwrap();
            for (index, pair) in records(&bytes).chunks(2).enumerate() {
                let line = archive(std::path::Path::new(&arguments[2]), pair[0] == b"1", pair[1]);
                println!("{index} {}", line.replace('\n', "\\n"));
            }
        }
        "transaction" => {
            let bytes = std::fs::read(&arguments[1]).unwrap();
            let path = std::path::Path::new(&arguments[2]).join("rust.json");
            for (index, pair) in records(&bytes).chunks(2).enumerate() {
                std::fs::write(&path, pair[1]).unwrap();
                let line = match update_apply::metadata(std::str::from_utf8(pair[0]).unwrap(), &path) {
                    Ok(text) => format!("ok: {text}"),
                    Err(error) => format!("refused: {error}"),
                };
                println!("{index} {}", line.replace('\n', "\\n"));
            }
        }
        "hold" => update_apply::hold(std::path::Path::new(&arguments[1])),
        "is-held" => println!("{}", update_apply::is_held(std::path::Path::new(&arguments[1])).unwrap()),
        "case" => {
            for block in 0..0x1100u32 {
                let mut out = block.to_string();
                for letter in (block * 256..block * 256 + 256).filter_map(char::from_u32) {
                    let key = letter.to_lowercase().to_string().replace('\u{3c2}', "\u{3c3}");
                    if key != letter.to_string() {
                        out.push_str(&format!(" {letter}{key}"));
                    }
                }
                println!("{out}");
            }
        }
        other => panic!("unknown mode {other}"),
    }
}
