//! Copies the shipped transport crate and adds the harness as a child of its `nvst` module, so the
//! harness reaches private items without changing the crate. The copy differs from the shipped source
//! in three ways: the clock is the trace's, one test-only sealing function is compiled, and the
//! harness module is declared.
use std::{env, fs, path::Path};

fn replace(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "nvst.rs no longer has {from:?}");
    text.replace(from, to)
}

fn copy_sources(source: &Path, copy: &Path, here: &str) {
    fs::create_dir_all(copy).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        if path.is_dir() {
            copy_sources(&path, &copy.join(name), here);
            continue;
        }
        let mut text = fs::read_to_string(&path).unwrap();
        if name == "nvst.rs" {
            text = replace(&text, "#[cfg(test)]\nfn protect_aes_gcm(", "fn protect_aes_gcm(");
            text = replace(&text, "Instant::now()", "crate::trace_now()");
            text = replace(&text, "origin.elapsed()", "crate::trace_now().saturating_duration_since(origin)");
            text += &format!("\n#[path = {:?}]\npub mod harness;\n", format!("{here}/src/harness.rs"));
        }
        if path.ends_with("webrtc/mod.rs") {
            text += &format!("\n#[path = {:?}]\npub mod harness;\n", format!("{here}/src/peer.rs"));
        }
        fs::write(copy.join(name), text).unwrap();
    }
}

fn main() {
    let here = env::var("CARGO_MANIFEST_DIR").unwrap();
    let source = Path::new(&here)
        .join("../../../opennow-streamer/crates/opennow-streamer-transport/src")
        .canonicalize()
        .unwrap();
    let copy = Path::new(&env::var("OUT_DIR").unwrap()).join("transport");
    println!("cargo:rerun-if-changed={}", source.display());
    println!("cargo:rerun-if-changed=build.rs");
    copy_sources(&source, &copy, &here);
}
