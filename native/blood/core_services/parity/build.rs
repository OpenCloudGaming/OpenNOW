//! Copies the Rust modules Blood replaces, so the parity program can reach their private items.
use std::{env, fs, path::Path};

fn main() {
    let sources = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../../opennow-core/src")
        .canonicalize()
        .unwrap();
    let output = env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed={}", sources.display());
    let diagnostics = fs::read_to_string(sources.join("diagnostics.rs")).unwrap();
    let master = sources.join("diagnostics/master.rs");
    let patched = diagnostics.replacen(
        "mod master;",
        &format!("#[path = {:?}]\nmod master;", master.to_str().unwrap()),
        1,
    );
    assert_ne!(diagnostics, patched);
    fs::write(Path::new(&output).join("diagnostics.rs"), patched).unwrap();
}
