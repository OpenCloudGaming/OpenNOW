"""Builds the Rust side twice: from a copy of sctp-proto with fixed secrets, and from the published crate."""
import pathlib
import shutil
import subprocess

HERE = pathlib.Path(__file__).resolve().parent
BLOOD = HERE.parents[2]
NATIVE = BLOOD.parent
TARGET = HERE / "target"
PROGRAMS = [[str(TARGET / n / "target/release" / n)] for n in ("fixed", "published")]
BLOOD_PROGRAM = [str(TARGET / "webrtc-parity"), "sctp"]

MANIFEST = """[package]
name = "sctp-parity"
version = "0.0.0"
edition = "2024"
[workspace]
[[bin]]
name = "{name}"
path = "../../rust/main.rs"
[features]
fixed = []
default = [{features}]
[dependencies]
str0m = {{ path = "../str0m", default-features = false }}
sctp-proto = "=0.10.3"
[profile.release]
debug-assertions = false
overflow-checks = false
{patch}"""


def replace(path, old, new):
    text = path.read_text()
    assert text.count(old) == 1, (path, old, text.count(old))
    path.write_text(text.replace(old, new))


def copy(source, target, module, name):
    if target.exists():
        shutil.rmtree(target)
    shutil.copytree(source, target)
    shutil.copy(HERE / "rust" / module, target / "src" / "parity.rs")
    with open(target / "src" / "lib.rs", "a") as f:
        f.write(f"\n#[allow(missing_docs)]\npub mod {name};\n")


def rust():
    streamer = NATIVE / "opennow-streamer"
    crates = list(pathlib.Path.home().glob(".cargo/registry/src/*/sctp-proto-0.10.3"))
    if not crates:
        subprocess.run(["cargo", "fetch", "--manifest-path", streamer / "Cargo.toml"], check=True)
        crates = list(pathlib.Path.home().glob(".cargo/registry/src/*/sctp-proto-0.10.3"))
    copy(streamer / "vendor/str0m", TARGET / "str0m", "endpoint.rs", "parity")
    proto = TARGET / "sctp-proto"
    copy(crates[0], proto, "packets.rs", "parity")
    replace(proto / "src/util.rs", "rand::random::<u32>()", "crate::parity::tag()")
    replace(proto / "src/association/mod.rs", "let tsn = random::<NonZeroU32>().get();", "let tsn = crate::parity::tsn();")
    replace(proto / "src/endpoint/mod.rs", "self.local_cid_generator.generate_aid()", "crate::parity::next_tag()")
    replace(proto / "src/endpoint/mod.rs", "Instant::now()", "crate::parity::now()")
    # Rust's order here is a hash map's, so it differs from run to run. Blood goes by stream id.
    ordered = "alloc::collections::BTreeMap"
    replace(proto / "src/association/mod.rs", "Result<(HashMap<u16, i64>, u32)>", f"Result<({ordered}<u16, i64>, u32)>")
    replace(proto / "src/association/mod.rs", "bytes_acked_per_stream = HashMap::new()", f"bytes_acked_per_stream = {ordered}::new()")
    replace(proto / "src/association/mod.rs", "stream_map: HashMap<u16, u16> = HashMap::new()", f"stream_map: {ordered}<u16, u16> = {ordered}::new()")
    replace(proto / "src/param/param_state_cookie.rs", "rand::rng().fill(cookie.as_mut());", "crate::parity::cookie(cookie.as_mut());")
    for name, features, patch in [("fixed", '"fixed"', '[patch.crates-io]\nsctp-proto = { path = "../sctp-proto" }\n'), ("published", "", "")]:
        crate = TARGET / name
        crate.mkdir(parents=True, exist_ok=True)
        (crate / "Cargo.toml").write_text(MANIFEST.format(name=name, features=features, patch=patch))
        subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=crate, check=True)
    return PROGRAMS


def blood():
    TARGET.mkdir(exist_ok=True)
    subprocess.run(["blood", "build", "webrtc.parity.main", "-o", BLOOD_PROGRAM[0]], cwd=BLOOD, check=True)
    return BLOOD_PROGRAM
