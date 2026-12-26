"""Builds the Rust side twice: from a copy of sctp-proto with fixed secrets, and from the published crate.
Builds Blood twice as well: as it is, and from a copy that waits for message numbers that never come."""
import pathlib
import re
import shutil
import subprocess

HERE = pathlib.Path(__file__).resolve().parent
BLOOD = HERE.parents[2]
NATIVE = BLOOD.parent
TARGET = HERE / "target"
PROGRAMS = [[str(TARGET / n / "target/release" / n)] for n in ("fixed", "published")]
BLOOD_PROGRAM = [str(TARGET / "webrtc-parity"), "sctp"]
WAITING_PROGRAM = [str(TARGET / "webrtc-parity-waiting"), "sctp"]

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
    waiting = TARGET / "blood"
    shutil.rmtree(waiting, ignore_errors=True)
    for package in ("base", "webrtc"):
        shutil.copytree(BLOOD / package, waiting / package, ignore=shutil.ignore_patterns("target"))
    shutil.copy(BLOOD / "package.lock", waiting)
    workspace = (BLOOD / "workspace.blood").read_text()
    (waiting / "workspace.blood").write_text(re.sub(r"members: \[.*?\]", 'members: ["base", "webrtc"]', workspace, flags=re.S))
    replace(waiting / "webrtc/sctp/proto/reassembly.blood", "    q.next_ssn = q.ordered[0].ssn\n    true\n", "    false\n")
    for program, cwd in ((BLOOD_PROGRAM, BLOOD), (WAITING_PROGRAM, waiting)):
        subprocess.run(["blood", "build", "webrtc.parity.main", "-o", program[0]], cwd=cwd, check=True)
    return BLOOD_PROGRAM
