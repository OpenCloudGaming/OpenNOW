//! Copies the opennow-core program's modules and adds the hooks in `src/hooks`, which can then reach
//! the private items of the module they are added to.
use std::{env, fs, path::Path};

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap();
        if path.is_dir() {
            copy(&path, &to.join(name));
        } else {
            fs::copy(&path, to.join(name)).unwrap();
        }
    }
}

fn main() {
    let manifest = env::var("CARGO_MANIFEST_DIR").unwrap();
    let sources = Path::new(&manifest).join("../../../../opennow-core/src").canonicalize().unwrap();
    let hooks = Path::new(&manifest).join("src/hooks");
    let output = Path::new(&env::var("OUT_DIR").unwrap()).join("core");
    println!("cargo:rerun-if-changed={}", sources.display());
    println!("cargo:rerun-if-changed={}", hooks.display());
    let _ = fs::remove_dir_all(&output);
    copy(&sources, &output);
    let mut root = "use opennow_core::update_apply;\n".to_owned();
    for line in fs::read_to_string(sources.join("main.rs")).unwrap().lines() {
        let Some(name) = line.strip_prefix("mod ").and_then(|rest| rest.strip_suffix(';')) else { continue };
        if name == "settings_rpc" {
            continue;
        }
        let mut file = output.join(format!("{name}.rs"));
        if output.join(name).is_dir() {
            let nested = output.join(name).join("mod.rs");
            fs::rename(&file, &nested).unwrap();
            file = nested;
        }
        if let Ok(hook) = fs::read_to_string(hooks.join(format!("{name}.rs"))) {
            fs::write(&file, fs::read_to_string(&file).unwrap() + "\n" + &hook).unwrap();
        }
        root.push_str(&format!("#[path = {:?}]\nmod {name};\n", file.to_str().unwrap()));
    }
    fs::write(output.join("root.rs"), root).unwrap();
}
