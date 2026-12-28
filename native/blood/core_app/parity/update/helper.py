#!/usr/bin/env python3
"""Runs the signed-package tests of the Rust update helper with the Rust and Blood helpers and applications mixed.

The tests are the four of native/opennow-core/src/update_apply/integration_tests.rs, driven by
opennow-qt/tests/run_update_helper_integration.py. They are built from a copy of the crate in which the two that call
`run_helper` start the helper program instead, so every test goes through the helper under test.

On Linux and Windows the cores that prepare an update are mixed as well. On Linux both must refuse the same spoiled
updates.
"""

import base64
import hashlib
import importlib.util
import json
import os
import pathlib
import platform
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile

from workspace import copy_workspace

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[4]
sys.path.insert(0, str(ROOT / "native/blood"))
from build import architecture, build_windows_helper
OUT = pathlib.Path(tempfile.gettempdir()) / "opennow-update-helper-parity"
SUFFIX = ".exe" if os.name == "nt" else ""
DRIVER = ROOT / "opennow-qt/tests/run_update_helper_integration.py"
RUN_HELPER = '''
fn run_helper(plan: &Path) -> Result<(), String> {
    let output = Command::new(fixture_path("OPENNOW_TEST_UPDATE_HELPER")).arg("--apply").arg(plan).output().unwrap();
    if output.status.success() { Ok(()) } else { Err(String::from_utf8(output.stderr).unwrap()) }
}
'''


def copy_core(out):
    copy = out / "root/native/opennow-core"
    shutil.rmtree(out / "root", ignore_errors=True)
    shutil.copytree(ROOT / "native/opennow-core", copy, ignore=shutil.ignore_patterns("target"))
    shutil.copytree(ROOT / "opennow-qt", out / "root/opennow-qt")
    with open(copy / "src/update_apply/integration_tests.rs", "a") as tests:
        tests.write(RUN_HELPER)
    return copy / "Cargo.toml"


def build_blood(key):
    copy = OUT / "helper-workspace"
    copy_workspace(copy)
    stamp = [sys.executable, ROOT / "native/blood/core_app/tools/stamp.py", copy, "--version", "1.0.0", "--public-key", key]
    subprocess.run(stamp, check=True)
    built = []
    for program in ("update_helper", "update_candidate", "update_core"):
        built.append(str(OUT / f"{program}{SUFFIX}"))
        if os.name == "nt" and program == "update_helper":
            # As we ship it, with the C runtime inside.
            build_windows_helper(built[-1], copy, architecture(platform.machine()))
            continue
        subprocess.run(["blood", "build", f"core_app.{program}.main", "-o", built[-1]], cwd=copy, check=True)
    return built


def build_rust_core(manifest, environment):
    crate = OUT / "rust-core"
    (crate / "src").mkdir(parents=True, exist_ok=True)
    shutil.copyfile(HERE / "core.rs", crate / "src/main.rs")
    (crate / "Cargo.toml").write_text(
        '[package]\nname = "update-core"\nversion = "0.0.0"\nedition = "2024"\n[workspace]\n[dependencies]\n'
        f'opennow-core = {{ path = {json.dumps(str(manifest.parent))} }}\n')
    shutil.copyfile(manifest.with_name("Cargo.lock"), crate / "Cargo.lock")
    subprocess.run(["cargo", "build", "--quiet", "--offline", "--manifest-path", crate / "Cargo.toml"], env=environment, check=True)
    return str(pathlib.Path(environment["CARGO_TARGET_DIR"]) / f"debug/update-core{SUFFIX}")


def sign(package, version, seed_file):
    """Writes the manifest of a package the way the release tool does."""
    data = package.read_bytes()
    fields = {"schemaVersion": 1, "version": version, "asset": package.name, "size": len(data),
              "sha256": hashlib.sha256(data).hexdigest()}
    payload = ("OpenNOW update manifest v1\nversion={version}\nasset={asset}\nsize={size}\nsha256={sha256}\n").format(**fields)
    with tempfile.TemporaryDirectory() as work:
        key, text = pathlib.Path(work, "key.der"), pathlib.Path(work, "text")
        key.write_bytes(bytes.fromhex("302e020100300506032b657004220420") + pathlib.Path(seed_file).read_bytes())
        text.write_bytes(payload.encode())
        signature = subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-keyform", "DER", "-inkey", key, "-in", text],
                                   capture_output=True, check=True).stdout
    fields["signature"] = base64.b64encode(signature).decode()
    package.with_name(package.name + ".manifest.json").write_text(json.dumps(fields))


class Installation:
    """An installed AppImage that is running, a signed update for it, and the core that will prepare the update."""

    def __init__(self, root, core, helper, environment):
        self.root, self.environment = root, dict(environment)
        self.application, self.data = root / "OpenNOW.AppImage", root / "settings"
        self.package = root / "downloads/OpenNOW-1.2.3.AppImage"
        for path in (self.data, self.package.parent, root / "bin"):
            path.mkdir()
        self.core, self.helper = root / "bin/opennow-core", root / "bin/opennow-update-helper"
        for source, target in ((core, self.core), (helper, self.helper), (environment["OPENNOW_TEST_UPDATE_PREVIOUS"], self.application)):
            shutil.copy(source, target)
        candidate = bytearray(pathlib.Path(environment["OPENNOW_TEST_UPDATE_CANDIDATE"]).read_bytes())
        candidate[8:11] = b"AI\x02"
        self.package.write_bytes(candidate)
        self.sign()
        self.environment["APPIMAGE"] = str(self.application)
        self.version, self.data_dir = "1.2.3", self.data
        self.running = subprocess.Popen([self.application, "--hold"])
        self.pid = self.running.pid

    def sign(self):
        sign(self.package, "1.2.3", self.environment["OPENNOW_TEST_UPDATE_SEED_FILE"])

    def change(self, at, value):
        data = bytearray(self.package.read_bytes())
        data[at] = value
        self.package.write_bytes(data)

    def prepare(self):
        arguments = [self.core, self.package, self.version, self.application, str(self.pid), self.data_dir]
        # A file, because on Windows the helper inherits a pipe and would keep it open until the update is over.
        with open(self.root / "answer", "w+", encoding="utf-8") as answer:
            subprocess.run(arguments, env=self.environment, stdout=answer, timeout=60, check=True)
            answer.seek(0)
            output = answer.read()
        return output.strip().replace(str(self.root), "ROOT").replace(f"Process {self.pid} ", "Process PID ")

    def transactions(self):
        return list(self.root.glob(".opennow-update-*"))

    def close(self):
        self.running.kill()
        self.running.wait()


class PortableInstallation(Installation):
    """The same for the Windows ZIP, which holds the application, its core and its helper."""

    def __init__(self, root, core, helper, environment):
        self.root, self.environment = root, dict(environment)
        programs = root / "installed/bin"
        self.application, self.data = programs / "OpenNOW.exe", root / "settings"
        self.package = root / "downloads/OpenNOW-1.2.3.zip"
        for path in (self.data, self.package.parent, programs):
            path.mkdir(parents=True)
        self.core, self.helper = programs / "opennow-core.exe", programs / "opennow-update-helper.exe"
        for source, target in ((core, self.core), (helper, self.helper), (environment["OPENNOW_TEST_UPDATE_PREVIOUS"], self.application)):
            shutil.copy(source, target)
        with zipfile.ZipFile(self.package, "w", zipfile.ZIP_DEFLATED) as package:
            for source, target in ((core, self.core), (helper, self.helper), (environment["OPENNOW_TEST_UPDATE_CANDIDATE"], self.application)):
                package.write(source, f"bin/{target.name}")
        self.sign()
        self.version, self.data_dir = "1.2.3", self.data
        self.running = subprocess.Popen([self.application, "--hold"])
        self.pid = self.running.pid


def dead_process(installation):
    process = subprocess.Popen(["true"])
    process.wait()
    installation.pid = process.pid


def link_package(installation):
    real = installation.package.with_name("real")
    installation.package.rename(real)
    installation.package.symlink_to(real)


def rename_to_deb(installation):
    installation.package = installation.package.rename(installation.package.with_suffix(".deb"))
    installation.sign()


REFUSALS = {
    "another version selected": lambda i: setattr(i, "version", "1.2.4"),
    "package changed": lambda i: i.change(-1, i.package.read_bytes()[-1] ^ 1),
    "package cut short": lambda i: i.package.write_bytes(i.package.read_bytes()[:-1]),
    "no manifest": lambda i: i.package.with_name(i.package.name + ".manifest.json").unlink(),
    "package is a link": link_package,
    "package of another format": rename_to_deb,
    "not running as an AppImage": lambda i: i.environment.pop("APPIMAGE"),
    "signed file is no AppImage": lambda i: (i.change(8, 0), i.sign()),
    "another architecture": lambda i: (i.change(18, 40), i.sign()),
    "another program's process": lambda i: setattr(i, "pid", os.getpid()),
    "no such process": dead_process,
    "installation inside the settings": lambda i: setattr(i, "data_dir", i.root),
    "no settings directory": lambda i: i.data.rmdir(),
    "helper missing": lambda i: i.helper.unlink(),
    "helper is a link": lambda i: (i.helper.rename(i.root / "real"), i.helper.symlink_to(i.root / "real")),
    "helper stops at once": lambda i: shutil.copy("/bin/false", i.helper),
    "helper cannot start": lambda i: i.helper.write_text("#!/no/such/interpreter\n"),
}


def check_refusals(cores, helper, environment):
    """Both cores must refuse with the same words, leave the same behind, and not touch the application."""
    agree = True
    for name, spoil in REFUSALS.items():
        results = []
        for core in cores:
            with tempfile.TemporaryDirectory() as directory:
                installation = Installation(pathlib.Path(directory).resolve(), core, helper, environment)
                try:
                    before = installation.application.read_bytes()
                    spoil(installation)
                    answer = installation.prepare()
                    left = sorted(p.name for t in installation.transactions() for p in t.iterdir())
                    statuses = [json.loads((t / "outcome.json").read_text())["status"] for t in installation.transactions()]
                    untouched = installation.application.read_bytes() == before and installation.running.poll() is None
                    results.append((answer, left, statuses, untouched))
                finally:
                    installation.close()
        good = results[0] == results[1] and results[0][0].startswith("refused") and results[0][3]
        agree = agree and good
        print(f"{'same' if good else 'DIFFERENT'}  {name}: {results[0][0]}" + ("" if good else f"\n  Rust:  {results[0]}\n  Blood: {results[1]}"))
    return agree


def check_updates(cores, helpers, environment):
    """Every core with every helper must carry an update through. The core ends as soon as it started the helper."""
    agree = True
    installed = PortableInstallation if os.name == "nt" else Installation
    candidate = pathlib.Path(environment["OPENNOW_TEST_UPDATE_CANDIDATE"]).read_bytes()
    for core_name, core in zip(("Rust", "Blood"), cores):
        for helper_name, helper in zip(("Rust", "Blood"), helpers):
            with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as directory:
                installation = installed(pathlib.Path(directory).resolve(), core, helper, environment)
                answer = installation.prepare()
                status = message = None
                installation.close()
                deadline = time.time() + 60
                transaction = installation.transactions()[0] if installation.transactions() else None
                while transaction and time.time() < deadline and status not in ("completed", "rolledBack", "failed"):
                    time.sleep(0.1)
                    try:
                        outcome = json.loads((transaction / "outcome.json").read_text())
                    except PermissionError:
                        continue
                    status, message = outcome["status"], outcome["message"]
                done = answer.startswith("started") and status == "completed"
                now = installation.application.read_bytes()
                done = done and now[11:] == candidate[11:]
                if transaction:
                    (transaction / "exit-fixture").touch()
                    time.sleep(2 if os.name == "nt" else 0.5)
                agree = agree and done
                print(f"{'done' if done else 'FAILED'}  {core_name} core, {helper_name} helper: {answer.split(':')[0] if done else answer}, {status}: {message}")
    return agree


def main():
    spec = importlib.util.spec_from_file_location("driver", DRIVER)
    driver = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(driver)
    OUT.mkdir(exist_ok=True)
    driver.MANIFEST = copy_core(OUT)
    os.environ["OPENNOW_UPDATE_TEST_TARGET_DIR"] = str(OUT / "helper-target")
    run = driver.run

    def run_mixed(command, environment):
        if "--nocapture" not in command:
            return run(command, environment)
        helper, candidate, core = build_blood(environment["OPENNOW_UPDATE_ED25519_PUBLIC_KEY"])
        rust = (environment["OPENNOW_TEST_UPDATE_HELPER"], environment["OPENNOW_TEST_UPDATE_CANDIDATE"])
        for name, used_helper, application in (
            ("Rust helper, Rust application", *rust),
            ("Blood helper, Rust application", helper, rust[1]),
            ("Rust helper, Blood application", rust[0], candidate),
            ("Blood helper, Blood application", helper, candidate),
        ):
            print(f"== {name}", flush=True)
            run(command, {**environment, "OPENNOW_TEST_UPDATE_HELPER": used_helper, "OPENNOW_TEST_UPDATE_CANDIDATE": application})

        if sys.platform == "darwin":
            return
        cores = (build_rust_core(driver.MANIFEST, environment), core)
        updated = check_updates(cores, (rust[0], helper), environment)
        refused = os.name == "nt" or check_refusals(cores, helper, environment)
        if not (updated and refused):
            sys.exit(1)

    driver.run = run_mixed
    driver.main()


if __name__ == "__main__":
    main()
