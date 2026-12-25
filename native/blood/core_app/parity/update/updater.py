#!/usr/bin/env python3
"""Drives the Rust and Blood update services through the same releases, downloads and faults and compares every answer.

Both are built from copies in which GitHub is a server of this script, with one version and one update key. Each
scenario runs on both: what they answer, which requests they send and which files they leave must be the same.
"""

import argparse
import base64
import collections
import hashlib
import http.server
import json
import os
import pathlib
import platform
import random
import shutil
import subprocess
import sys
import tempfile
import threading

from helper import ROOT, copy_core, sign
from workspace import copy_workspace

HERE = pathlib.Path(__file__).resolve().parent
OUT = pathlib.Path(tempfile.gettempdir()) / "opennow-updater-parity"
PORT = 47831
SITE = f"http://127.0.0.1:{PORT}"
VERSION = "1.2.0-nightly.5.1"
SEED = bytes([7]) * 32
API = '"https://api.github.com/repos/OpenCloudGaming/OpenNOW/releases"'
DOWNLOADS = '"https://github.com/OpenCloudGaming/OpenNOW/releases/download/"'
SUFFIX = ".exe" if os.name == "nt" else ""
SYSTEM, PACKAGE = {"win32": ("Windows", "zip"), "darwin": ("macOS", "dmg")}.get(sys.platform, ("Linux", "deb"))
PROCESSOR = "arm64" if platform.machine().lower() in ("arm64", "aarch64") else "x64"
OTHER_PROCESSOR = {"arm64": "x64", "x64": "arm64"}[PROCESSOR]


def redirect_to_site(*paths):
    text = "".join(path.read_text(encoding="utf-8") for path in paths)
    assert text.count(API) == 1 and text.count(DOWNLOADS) == 1
    for path in paths:
        changed = path.read_text(encoding="utf-8").replace(API, f'"{SITE}/releases"').replace(DOWNLOADS, f'"{SITE}/download/"')
        path.write_text(changed, encoding="utf-8")


def build_rust(key):
    core = copy_core(OUT).parent
    redirect_to_site(core / "src/updater.rs")
    with open(core / "src/lib.rs", "a", encoding="utf-8") as library:
        library.write("pub mod updater;\npub mod version;\n")
    crate = OUT / "driver"
    (crate / "src").mkdir(parents=True, exist_ok=True)
    shutil.copyfile(HERE / "updater.rs", crate / "src/main.rs")
    (crate / "Cargo.toml").write_text(
        '[package]\nname = "updater-driver"\nversion = "0.0.0"\nedition = "2024"\n[workspace]\n[dependencies]\nserde_json = "1"\n'
        f"opennow-core = {{ path = {json.dumps(str(core))} }}\n")
    shutil.copyfile(core / "Cargo.lock", crate / "Cargo.lock")
    environment = {**os.environ, "OPENNOW_BUILD_VERSION": VERSION, "OPENNOW_UPDATE_ED25519_PUBLIC_KEY": key, "CARGO_TARGET_DIR": str(OUT / "target")}
    subprocess.run(["cargo", "build", "--quiet", "--manifest-path", crate / "Cargo.toml"], env=environment, check=True)
    return OUT / f"target/debug/updater-driver{SUFFIX}"


def build_blood(key):
    copy = OUT / "workspace"
    copy_workspace(copy)
    redirect_to_site(copy / "core_app/updater.blood", copy / "core_app/updater_releases.blood")
    subprocess.run([sys.executable, copy / "core_app/tools/stamp.py", copy, "--version", VERSION, "--public-key", key], check=True)
    program = OUT / f"blood-updater{SUFFIX}"
    subprocess.run(["blood", "build", "core_app.updater_parity.main", "-o", program], cwd=copy, check=True)
    return program


class Site(http.server.BaseHTTPRequestHandler):
    """Serves what the scenario's `pages` say: path to status, headers, body and whether to announce or cut its length."""

    protocol_version = "HTTP/1.1"
    pages, seen = {}, []

    def do_GET(self):
        request = (self.path, self.headers.get("user-agent"), self.headers.get("accept"))
        page = Site.pages.get(self.path, {"status": 404})
        # Blood asks once more when a kept connection closes without an answer. Rust gives up.
        if not (page.get("drop") and Site.seen and Site.seen[-1] == request):
            Site.seen.append(request)
        if page.get("drop"):
            self.close_connection = True
            return
        body = page.get("body", b"")
        self.send_response(page.get("status", 200))
        for name, value in page.get("headers", {}).items():
            self.send_header(name, value)
        if page.get("chunked"):
            self.send_header("transfer-encoding", "chunked")
            self.end_headers()
            for at in range(0, len(body), 70_000):
                part = body[at:at + 70_000]
                self.wfile.write(b"%x\r\n%s\r\n" % (len(part), part))
            self.wfile.write(b"0\r\n\r\n")
            return
        self.send_header("content-length", str(len(body) + page.get("cut", 0)))
        self.end_headers()
        self.wfile.write(body)
        self.close_connection = self.close_connection or "cut" in page

    def log_message(self, *_):
        pass


class Server(http.server.ThreadingHTTPServer):
    def handle_error(self, *_):
        """A client may close its connection whenever it has read enough."""


def signed(directory, name, version, data):
    package = directory / name
    package.write_bytes(data)
    sign(package, version, OUT / "seed")
    return json.loads(package.with_name(name + ".manifest.json").read_text())


TAGS = ["v1.1.0", "v1.2.0-nightly.5.1", "v1.2.0-nightly.5.1+other", "v1.2.0-nightly.4.9", "v1.2.0-nightly.5.2", "v1.2.0-nightly.10.1", "v1.2.0",
        "v1.2.1", "v1.3.0-beta", "v1.3.0-supporter.1.1", "v1.10.0", "1.4.0", "vv1.5.0", "v1.6", "v01.6.0", "nightly", "v2.0.0-nightly.1.1"]
FAULTS = ["none"] * 6 + ["bad signature", "wrong key", "version", "name", "size", "hash", "malformed", "extra field", "missing manifest", "huge manifest",
                         "manifest error", "package changed", "package short", "package long", "package cut", "package missing", "package dropped",
                         "chunked", "chunked long", "redirect", "not base64", "old schema"]


def scenario(rng, work):
    """The pages GitHub would serve and the requests the shell would make."""
    pages, releases, packages = {}, [], {}
    for tag in rng.sample(TAGS, rng.randrange(0, 6)):
        release = {"id": rng.randrange(9), "tag_name": tag, "draft": rng.random() < 0.1, "prerelease": "-" in tag if rng.random() < 0.9 else rng.random() < 0.5,
                   "html_url": rng.choice([f"https://github.com/OpenCloudGaming/OpenNOW/releases/tag/{tag}"] * 4 + ["https://example.com/", "https://github.com/OpenCloudGaming/OpenNOW/releases/"]),
                   "assets": [], "author": {"login": "someone"}}
        body = rng.choice([None, "absent", "", " \n\t", "# Notes\n\n- **one**", "\u2003 spaced \u00a0", "ü🎮" * 10_050])
        if body != "absent":
            release["body"] = body
        if rng.random() < 0.85:
            name = f"OpenNOW-Qt-{tag.lstrip('v').replace('+', '_')}-{SYSTEM}-{rng.choice([PROCESSOR] * 8 + [OTHER_PROCESSOR, 'amd64'])}.{rng.choice([PACKAGE] * 8 + [PACKAGE.upper(), 'AppImage'])}"
            data = rng.randbytes(rng.choice([1, 1000, 131_072, 300_000]))
            manifest = signed(work, name, tag.lstrip("v") if rng.random() < 0.5 else tag, data)
            url = f"{SITE}/download/{tag}/{name}"
            size = len(data)
            fault = rng.choice(FAULTS)
            package, metadata = {"body": data}, {}
            if fault == "bad signature":
                manifest["signature"] = "A" * 86 + "=="
            elif fault == "not base64":
                manifest["signature"] = manifest["signature"].rstrip("=")
            elif fault == "wrong key":
                manifest = {**manifest, "signature": base64.b64encode(rng.randbytes(64)).decode()}
            elif fault == "version":
                manifest = signed(work, name, rng.choice(["1.1.0", "9.9.9"]), data)
            elif fault == "name":
                manifest = signed(work, f"OpenNOW-Qt-other-{SYSTEM}-{PROCESSOR}.{PACKAGE}", tag, data)
            elif fault == "size":
                size += 1
            elif fault == "hash":
                manifest["sha256"] = "0" * 64
            elif fault == "old schema":
                manifest["schemaVersion"] = 2
            elif fault == "extra field":
                manifest["extra"] = 1
            elif fault == "package changed":
                package["body"] = data[:-1] + bytes([data[-1] ^ 1])
            elif fault == "package short":
                package["body"] = data[:-1]
            elif fault == "package long":
                package["body"] = data + b"!"
            elif fault == "package cut":
                package["body"] = data[:len(data) // 2]
                package["cut"] = len(data) - len(package["body"])
            elif fault == "package missing":
                package = {"status": rng.choice([404, 500, 403])}
            elif fault == "package dropped":
                package = {"drop": True}
            elif fault == "chunked":
                package["chunked"] = True
            elif fault == "chunked long":
                package = {"body": data + b"more", "chunked": True}
            elif fault == "redirect":
                pages[f"/moved/{tag}"] = package
                package = {"status": 302, "headers": {"location": f"/moved/{tag}"}}
            metadata["body"] = json.dumps(manifest).encode()
            if fault == "malformed":
                metadata["body"] = metadata["body"][:-rng.randrange(1, 20)]
            elif fault == "huge manifest":
                metadata = {"body": metadata["body"] + b" " * 65_536, "chunked": rng.random() < 0.5}
            elif fault == "manifest error":
                metadata = rng.choice([{"status": 500}, {"drop": True}, {**metadata, "cut": 5}])
            manifest_size = rng.choice([len(metadata.get("body", b"x"))] * 9 + [0, 65_537])
            assets = [{"name": name, "browser_download_url": url, "size": size, "state": "uploaded"},
                      {"name": name + ".manifest.json", "browser_download_url": url + ".manifest.json", "size": manifest_size}]
            if fault == "missing manifest":
                assets.pop()
            if rng.random() < 0.05:
                assets[0]["browser_download_url"] = "https://example.com/" + name
            rng.shuffle(assets)
            release["assets"] = assets
            path = f"/download/{tag}/{name}"
            packages[path], packages[path + ".manifest.json"] = package, metadata
        releases.append(release)
    pages.update(packages)
    listed = json.dumps(releases).encode()
    latest = {"status": 404}
    if releases and rng.random() < 0.6:
        latest = {"body": json.dumps(rng.choice(releases)).encode()}
    spoil = rng.random()
    if spoil < 0.12 and releases:
        victim = rng.choice(releases)
        change = rng.randrange(6)
        if change == 0:
            victim.pop(rng.choice(["tag_name", "html_url", "draft", "prerelease", "assets"]))
        elif change == 1:
            victim[rng.choice(["tag_name", "html_url", "draft", "prerelease", "assets", "body"])] = rng.choice([1, "x", [1], {"a": 1}, True])
        elif change == 2 and victim["assets"]:
            victim["assets"][0]["size"] = rng.choice([-1, 1.0, "1", None, 2**64])
        elif change == 3 and victim["assets"]:
            victim["assets"][0].pop(rng.choice(["name", "browser_download_url", "size"]))
        listed = json.dumps(releases).encode()
        if change == 4:
            listed = listed.replace(b'"draft"', b'"draft": false, "draft"', 1)
        elif change == 5:
            listed = listed[:rng.randrange(len(listed))]
    page = {"body": listed}
    if spoil > 0.95:
        page = rng.choice([{"status": 403}, {"status": 404}, {"status": 500}, {"drop": True}, {**page, "cut": 3}, {"body": b"{}"}, {**page, "chunked": True}])
    elif spoil > 0.93:
        latest = rng.choice([{"status": 500}, {"drop": True}, {"body": b"[]"}, {"body": b"null"}])
    elif spoil > 0.925:
        page = {"body": listed + b" " * (8 * 1024 * 1024), "chunked": rng.random() < 0.5}
    pages["/releases?per_page=100"], pages["/releases/latest"] = page, latest
    return pages


def requests(rng):
    channel = lambda: {"op": "check", "params": rng.choice([{}, {"channel": "stable"}, {"channel": "nightly"}, {"channel": "nightly"}, {"channel": "beta"}, {"channel": 1}, None])}
    plan = [{"op": "state"}, channel(), {"op": "highlights"}, {"op": "download"}, {"op": "state"}]
    plan += rng.sample([channel(), {"op": "download"}, {"op": "pending"}, {"op": "failed", "message": "Could not start"}, {"op": "state"},
                        {"op": "install", "params": {}}, {"op": "install", "params": {"confirmed": True}}, {"op": "highlights"}], 5)
    return plan + [{"op": "state"}, channel(), {"op": "download"}, {"op": "state"}]


class Program:
    def __init__(self, path):
        environment = {name: value for name, value in os.environ.items() if name not in ("APPIMAGE", "FLATPAK_ID", "OPENNOW_APP_EXECUTABLE", "OPENNOW_APP_PID")}
        if os.name == "nt":
            application = OUT / "installed/bin/OpenNOW.exe"
            application.parent.mkdir(parents=True, exist_ok=True)
            application.write_bytes(b"MZ")
            environment["OPENNOW_APP_EXECUTABLE"] = str(application)
        self.process = subprocess.Popen([path], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=environment)

    def ask(self, request):
        self.process.stdin.write(json.dumps(request) + "\n")
        self.process.stdin.flush()
        answer = json.loads(self.process.stdout.readline())
        events = answer.pop("events")
        amounts = [event["downloadProgress"]["receivedBytes"] for event in events]
        percents = [event["downloadProgress"]["receivedBytes"] * 100 // event["downloadProgress"]["totalBytes"] for event in events]
        assert percents == sorted(set(percents)) and (not amounts or amounts[0] == 0), amounts
        for state in (*events, answer.get("ok")):
            if isinstance(state, dict) and state.get("lastCheckedAt"):
                assert state["lastCheckedAt"].isdigit()
                state["lastCheckedAt"] = "now"
        for event in events:
            event["downloadProgress"].pop("receivedBytes")
        answer["events"] = [event for i, event in enumerate(events) if i == 0 or event != events[i - 1]]
        answer["complete"] = bool(percents) and percents[-1] == 100
        return answer

    def run(self, pages, plan, directory):
        Site.pages, Site.seen = pages, []
        self.ask({"op": "new", "directory": str(directory)})
        answers = [self.ask(request) for request in plan]
        files = {path.name: hashlib.sha256(path.read_bytes()).hexdigest() for path in sorted((directory / "updates").iterdir())}
        return {"answers": answers, "requests": Site.seen, "files": files}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("count", type=int, nargs="?", default=2000)
    parser.add_argument("--seed", type=int, default=1)
    arguments = parser.parse_args()
    OUT.mkdir(exist_ok=True)
    (OUT / "seed").write_bytes(SEED)
    der = subprocess.run(["openssl", "pkey", "-inform", "DER", "-pubout", "-outform", "DER"],
                         input=bytes.fromhex("302e020100300506032b657004220420") + SEED, capture_output=True, check=True).stdout
    key = base64.b64encode(der[12:]).decode()
    programs = Program(build_rust(key)), Program(build_blood(key))
    server = Server(("127.0.0.1", PORT), Site)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    different, kinds = 0, collections.Counter()
    for number in range(arguments.count):
        rng = random.Random(f"{arguments.seed}/{number}")
        with tempfile.TemporaryDirectory(dir=OUT) as directory:
            directory = pathlib.Path(directory)
            for name in ("work", "rust", "blood"):
                (directory / name).mkdir()
            pages, plan = scenario(rng, directory / "work"), requests(rng)
            rust, blood = (program.run(pages, plan, directory / name) for program, name in zip(programs, ("rust", "blood")))
        for request, answer in zip(plan, rust["answers"]):
            if request["op"] in ("check", "download", "install"):
                kinds[request["op"], answer.get("error") or answer["ok"]["message"]] += 1
        if rust != blood:
            different += 1
            if different <= 5:
                print(f"DIFFERENT: --seed {arguments.seed}, scenario {number}")
                for part in ("requests", "files"):
                    if rust[part] != blood[part]:
                        print(f"  {part}:\n    Rust:  {rust[part]}\n    Blood: {blood[part]}")
                for request, a, b in zip(plan, rust["answers"], blood["answers"]):
                    if a != b:
                        print(f"  {request}:\n    Rust:  {json.dumps(a)[:900]}\n    Blood: {json.dumps(b)[:900]}")
    downloaded = sum(count for (_, text), count in kinds.items() if "downloaded and verified. Ready" in text)
    print(f"updater: {arguments.count} scenarios, {downloaded} verified downloads, {different} different, {len(kinds)} kinds of result")
    for (operation, text), count in sorted(kinds.items(), key=lambda item: -item[1]):
        if "OpenNOW " not in text:
            print(f"  {count:6} {operation}: {text}")
    sys.exit(1 if different or not downloaded else 0)


if __name__ == "__main__":
    main()
