#!/usr/bin/env python3
"""Updates an installed OpenNOW 1.0.8 to a Blood build, that one to a newer one, and goes back, with whole programs.

usage: upgrade.py KIND RELEASED_PACKAGE BLOOD_PACKAGE [--work FOLDER]

KIND is appimage, deb, zip or dmg. RELEASED_PACKAGE is the 1.0.8 package of that kind from the release page (the
ZIP on macOS). BLOOD_PACKAGE is a finished package of that kind, or what blood.yml built: its .deb, whose files then
replace those in the 1.0.8 package, or on macOS its ZIP.

Both applications run as they were built, but their core and update helper are built here with a key of this test and
with GitHub's address replaced by a server of this script: a released core accepts nothing else. The 1.0.8 ones
come from the tag, so the checkout needs it. The test is the shell: it asks the installed core to check, download
and install, as the application's own buttons do. Everything after that is the updater's and helper's work, up to the
new application starting on the person's data and confirming it.

Accounts, tokens and caches are made up, and the network is closed. On Linux run it inside with_keyring.sh, with
squashfs-tools and a display (xvfb-run). For KIND deb the 1.0.8 package replaces an installed one, and pkexec must not ask.
On macOS make a new, unlocked keychain the default one first.
"""

import argparse
import base64
import hashlib
import http.server
import json
import os
import pathlib
import queue
import shutil
import signal
import subprocess
import sys
import threading
import time

from helper import ROOT, sign
from updater import PORT, SEED, SITE, Server, redirect_to_site
from workspace import copy_workspace

LINUX, WINDOWS, MACOS = (sys.platform.startswith(name) for name in ("linux", "win", "darwin"))
SUFFIX = ".exe" if WINDOWS else ""
CORE, HELPER = f"opennow-core{SUFFIX}", f"opennow-update-helper{SUFFIX}"
OLD, NEW, NEWER = "1.0.8", "1.0.9", "1.0.10"
FINAL = ("completed", "rolledBack", "failed", "managedPending", "rebootRequired")
RETIRED = {"errorReportingConsent", "automaticBugReports", "telemetryInstallId"}
ARTWORK = "https://img.example.invalid/made-up/portal.png"
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
PROVIDER = {"idpId": "PDiAhv2kJTFeQ7WOPqiQ2tRZ7lGhR2X11dXvM4TZSxg", "code": "NVIDIA", "displayName": "NVIDIA",
            "streamingServiceUrl": "https://prod.cloudmatchbeta.nvidiagrid.net/", "priority": 0}
CHANGES = {"fps": 120, "codec": "av1", "resolution": "2560x1440", "maxBitrateMbps": 63, "appAccentColor": "blue", "autoCheckForUpdates": False,
           "favoriteGameIds": ["100", "ü-200"], "controllerModePromptDismissed": True, "sessionProxyUrl": "http://user:p%40ss@proxy.invalid:8080/"}
failures = 0


def run(*command, **options):
    print("+", *(str(part) for part in command), flush=True)
    return subprocess.run([str(part) for part in command], check=True, **options)


def expect(label, good, detail=""):
    global failures
    failures += not good
    print(f"{'ok' if good else 'FAILED'}  {label}" + ("" if good else f": {detail}"), flush=True)
    return good


def public_key():
    der = subprocess.run(["openssl", "pkey", "-inform", "DER", "-pubout", "-outform", "DER"],
                         input=bytes.fromhex("302e020100300506032b657004220420") + SEED, capture_output=True, check=True).stdout
    return base64.b64encode(der[12:]).decode()


def programs(work, key):
    """The core and helper of 1.0.8 from its tag, and of two Blood versions from this checkout."""
    built = {version: work / f"programs-{version}" for version in (OLD, NEW, NEWER)}
    if not (built[OLD] / HELPER).exists():
        tag = work / "tag"
        shutil.rmtree(tag, ignore_errors=True)
        tag.mkdir(parents=True)
        run("git", "-C", ROOT, "archive", "-o", work / "tag.tar", f"v{OLD}", "native/opennow-core", "opennow-qt/qml", "locales")
        shutil.unpack_archive(work / "tag.tar", tag, filter="data")
        redirect_to_site(tag / "native/opennow-core/src/updater.rs")
        target = work / "tag-target"
        environment = {**os.environ, "OPENNOW_BUILD_VERSION": OLD, "OPENNOW_UPDATE_ED25519_PUBLIC_KEY": key, "CARGO_TARGET_DIR": str(target)}
        run("cargo", "build", "--quiet", "--release", "--locked", "--bin", "opennow-core", "--bin", "opennow-update-helper",
            "--manifest-path", tag / "native/opennow-core/Cargo.toml", env=environment)
        built[OLD].mkdir(exist_ok=True)
        for name in (CORE, HELPER):
            shutil.copy2(target / "release" / name, built[OLD] / name)
    # build.py takes Opus from beside the workspace on macOS.
    copy = work / "native/blood"
    if MACOS and not (work / "native/opennow-streamer").exists():
        (work / "native").mkdir(exist_ok=True)
        (work / "native/opennow-streamer").symlink_to(ROOT / "native/opennow-streamer")
    if not (built[NEWER] / HELPER).exists():
        copy_workspace(copy)
        redirect_to_site(copy / "core_app/updater.blood", copy / "core_app/updater_releases.blood")
        for version in (NEW, NEWER):
            run(sys.executable, copy / "build.py", "opennow-core", "opennow-update-helper", "--out", built[version], "--work", work / "blood-work",
                "--version", version, f"--public-key={key}")
    return built


class Site(http.server.BaseHTTPRequestHandler):
    """The release page: one release with one signed package."""

    protocol_version = "HTTP/1.1"
    release, files = None, {}

    def do_GET(self):
        body = None
        if self.path == "/releases?per_page=100":
            body = json.dumps([Site.release]).encode()
        elif self.path == "/releases/latest":
            body = json.dumps(Site.release).encode()
        elif self.path in Site.files:
            body = Site.files[self.path].read_bytes()
        self.send_response(404 if body is None else 200)
        self.send_header("content-length", str(len(body or b"")))
        self.end_headers()
        self.wfile.write(body or b"")

    def log_message(self, *_):
        pass


def publish(package, version):
    sign(package, version, package.parent.parent / "seed")
    manifest = package.with_name(package.name + ".manifest.json")
    place = f"/download/v{version}/"
    Site.files = {place + path.name: path for path in (package, manifest)}
    Site.release = {"tag_name": f"v{version}", "html_url": f"https://github.com/OpenCloudGaming/OpenNOW/releases/tag/v{version}", "body": "Notes", "draft": False,
                    "prerelease": False, "assets": [{"name": path.name, "browser_download_url": SITE + place + path.name, "size": path.stat().st_size}
                                                    for path in (package, manifest)]}


def is_running(pid):
    if WINDOWS:
        return str(pid) in subprocess.run(["tasklist", "/fi", f"PID eq {pid}", "/nh"], capture_output=True, text=True).stdout.split()
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return bool(state) and not state.startswith("Z")


def stop(pid):
    """Ends a program at once. The application asks before it closes, and its SDL takes the gentler signals."""
    try:
        if WINDOWS:
            subprocess.run(["taskkill", "/f", "/pid", str(pid)], capture_output=True)
        else:
            os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        return
    if not wait(lambda: not is_running(pid), 30):
        raise SystemExit(f"process {pid} does not stop")


def processes(name):
    """The running programs of that file name."""
    if WINDOWS:
        rows = subprocess.run(["tasklist", "/fo", "csv", "/nh", "/fi", f"IMAGENAME eq {name}"], capture_output=True, text=True).stdout.splitlines()
        return [int(row.split('","')[1]) for row in rows if row.startswith(f'"{name}"')]
    if LINUX:
        found = []
        for entry in pathlib.Path("/proc").iterdir():
            try:
                if entry.name.isdigit() and os.path.basename(os.readlink(entry / "exe")) == name:
                    found.append(int(entry.name))
            except OSError:
                continue
        return found
    rows = subprocess.run(["ps", "-axo", "pid=,stat=,comm="], capture_output=True, text=True).stdout.splitlines()
    return [int(row.split()[0]) for row in rows if row.endswith(f"/{name}") and not row.split()[1].startswith("Z")]


def quit_applications():
    for name in ("opennow-qt" if LINUX else f"OpenNOW{SUFFIX}", CORE):
        for pid in processes(name) if name != CORE else ():
            stop(pid)
        # A core stops by itself once its application is gone.
        if not wait(lambda: not processes(name), 30):
            raise SystemExit(f"{name} is still running")


def kill_helper():
    found = processes(HELPER)
    if not found:
        raise SystemExit("no helper is running")
    for pid in found:
        stop(pid)


def wait(done, seconds):
    deadline = time.time() + seconds
    while time.time() < deadline:
        found = done()
        if found:
            return found
        time.sleep(0.1)
    return done()


class Core:
    """The installed core, driven as the shell drives it."""

    def __init__(self, program, environment, log):
        self.log = open(log, "ab")
        self.process = subprocess.Popen([program], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log, env=environment)
        self.lines, self.number = queue.Queue(), 0
        threading.Thread(target=self.pump, daemon=True).start()
        self.ask("core.hello", {"protocolVersion": 6, "shell": "qt", "shellVersion": OLD})

    def pump(self):
        for line in self.process.stdout:
            self.lines.put(json.loads(line))
        self.lines.put(None)

    def try_ask(self, method, params=None):
        self.number += 1
        request = {"type": "request", "id": str(self.number), "method": method, "params": params or {}}
        self.process.stdin.write(json.dumps(request).encode() + b"\n")
        self.process.stdin.flush()
        while True:
            message = self.lines.get(timeout=300)
            if message is None:
                raise SystemExit(f"the core stopped during {method}")
            if message.get("type") == "response" and message["id"] == str(self.number):
                return message

    def ask(self, method, params=None):
        answer = self.try_ask(method, params)
        if not answer["ok"]:
            raise SystemExit(f"{method} failed: {answer['error']}")
        return answer["result"]

    def close(self):
        self.process.stdin.close()
        self.process.wait(30)
        self.log.close()


class Installation:
    """An installed application. Subclasses know its package and where its programs are."""

    package_name = None

    def __init__(self, root, environment):
        self.root, self.environment = root, environment
        self.started = []

    def start(self, data, *arguments):
        """Runs the application on a data folder and returns its process id."""
        log = open(self.root / "application.log", "ab")
        process = subprocess.Popen([self.launcher(), "--desktop", *arguments], env={**self.environment, "OPENNOW_DATA_DIR": str(data)},
                                   stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        self.started.append(process)
        found = wait(lambda: (data / "diagnostics/current.log").exists() and self.application(process), 60)
        if not found:
            raise SystemExit("the application did not start: " + (self.root / "application.log").read_text(errors="replace")[-3000:])
        return found

    def launcher(self):
        return self.executable()

    def application(self, process):
        return process.pid if process.poll() is None else None

    def core_environment(self, pid):
        return {**self.environment, "OPENNOW_APP_EXECUTABLE": str(self.executable(pid)), "OPENNOW_APP_PID": str(pid)}

    def core(self, pid=None):
        return self.executable(pid).with_name(CORE)

    def transactions(self, data):
        """Where the helper keeps its work: beside the installation, or in the data folder for a system package."""
        return sorted(self.place().glob(".opennow-update-*"), key=lambda path: path.stat().st_mtime)

    def reap(self):
        for process in self.started:
            process.poll()


class AppImage(Installation):
    package_name = "OpenNOW-Qt-{}-Linux-x64.AppImage"

    def launcher(self):
        return self.root / "Apps/OpenNOW.AppImage"

    def place(self):
        return self.root / "Apps"

    def executable(self, pid=None):
        return pathlib.Path(os.readlink(f"/proc/{pid}/exe"))

    def application(self, process):
        for entry in pathlib.Path("/proc").iterdir():
            try:
                if entry.name.isdigit() and os.readlink(entry / "exe").endswith("/usr/bin/opennow-qt"):
                    environment = (entry / "environ").read_bytes().split(b"\0")
                    if f"APPIMAGE={self.launcher()}".encode() in environment:
                        return int(entry.name)
            except OSError:
                continue
        return None

    def core_environment(self, pid):
        return {**super().core_environment(pid), "APPIMAGE": str(self.launcher())}

    def install(self, package):
        self.place().mkdir(exist_ok=True)
        shutil.copy2(package, self.launcher())
        self.launcher().chmod(0o755)

    def installed(self):
        return self.launcher().read_bytes()

    @staticmethod
    def unpack(released, blood, folder):
        """The files of both AppImages, or for a Blood build that is not one the released ones with its programs in their place."""
        for version, image in ((OLD, released), (NEW, blood)):
            if image.suffix == ".deb":
                replace_programs(folder / OLD, image, folder)
                shutil.copyfile(folder / f"runtime-{OLD}", folder / f"runtime-{NEW}")
                continue
            image.chmod(0o755)
            offset = subprocess.run([image, "--appimage-offset"], capture_output=True, text=True, check=True).stdout.strip()
            run("unsquashfs", "-quiet", "-no-progress", "-offset", offset, "-dest", folder / version, image, stdout=subprocess.DEVNULL)
            with open(image, "rb") as whole:
                (folder / f"runtime-{version}").write_bytes(whole.read(int(offset)))

    @staticmethod
    def pack(files, package, version):
        squashed = package.with_suffix(".squashfs")
        squashed.unlink(missing_ok=True)
        run("mksquashfs", files, squashed, "-quiet", "-no-progress", "-root-owned", "-noappend", "-comp", "zstd", "-Xcompression-level", "3", stdout=subprocess.DEVNULL)
        with open(package, "wb") as image:
            image.write((files.parent / f"runtime-{files.name}").read_bytes())
            image.write(squashed.read_bytes())
        squashed.unlink()
        package.chmod(0o755)

    @staticmethod
    def programs(files):
        return files / "usr/bin"

    @staticmethod
    def break_application(files):
        script = files / "AppRun"
        script.unlink()
        script.write_text("#!/bin/sh\nexit 3\n")
        script.chmod(0o755)


def replace_programs(old, blood, folder):
    """Puts what a Blood build installs into the folder layout that both Linux packages of a release have."""
    new, build = folder / NEW, folder / "build"
    shutil.copytree(old, new, symlinks=True)
    run("dpkg-deb", "-x", blood, build)
    (new / "usr/lib/libopennow_streamer_ffi.so").unlink()
    for part in ("bin", "lib"):
        for path in (build / "usr" / part).iterdir():
            target = new / "usr" / part / path.name
            if path.is_dir():
                continue
            target.unlink(missing_ok=True)
            shutil.copy2(path, target, follow_symlinks=False)


class Deb(Installation):
    package_name = "OpenNOW-Qt-{}-Linux-x64.deb"

    def launcher(self):
        return pathlib.Path("/usr/bin/opennow-qt")

    def executable(self, pid=None):
        return pathlib.Path("/opt/opennow/usr/bin/opennow-qt")

    def application(self, process):
        return process.pid if process.poll() is None and os.readlink(f"/proc/{process.pid}/exe") == str(self.executable()) else None

    def transactions(self, data):
        return sorted((data / "updates").glob(".opennow-update-*"), key=lambda path: path.stat().st_mtime)

    def install(self, package):
        run("sudo", "dpkg", "--install", package, stdout=subprocess.DEVNULL)

    def installed(self):
        return subprocess.run(["dpkg-query", "--show", "--showformat=${Version}", "opennow"], capture_output=True, check=True).stdout + self.core().read_bytes()

    @staticmethod
    def unpack(released, blood, folder):
        run("dpkg-deb", "-R", released, folder / OLD)
        run("dpkg-deb", "-R", blood, folder / NEW)
        if (folder / NEW / "opt/opennow").exists():
            return
        shutil.rmtree(folder / NEW)
        shutil.copytree(folder / OLD, folder / NEW, symlinks=True)
        replaced = folder / "appdir"
        replaced.mkdir()
        replace_programs(folder / OLD / "opt/opennow", blood, replaced)
        shutil.rmtree(folder / NEW / "opt/opennow")
        (replaced / NEW).rename(folder / NEW / "opt/opennow")

    @staticmethod
    def pack(files, package, version):
        control = files / "DEBIAN/control"
        lines = control.read_text().splitlines()
        control.write_text("\n".join(f"Version: {version}" if line.startswith("Version:") else line for line in lines) + "\n")
        (files / "DEBIAN/md5sums").unlink(missing_ok=True)
        run("dpkg-deb", "--root-owner-group", "-Zzstd", "-z1", "-b", files, package, stdout=subprocess.DEVNULL)

    @staticmethod
    def programs(files):
        return files / "opt/opennow/usr/bin"

    @staticmethod
    def break_application(files):
        # The helper starts this program itself, past the AppRun that the menu entry starts.
        shutil.copy2(files / "opt/opennow/usr/bin/opennow-acceptance-verify", files / "opt/opennow/usr/bin/opennow-qt")


class Portable(Installation):
    package_name = "OpenNOW-Qt-{}-Windows-x64.zip"

    def executable(self, pid=None):
        return self.root / "OpenNOW portable/bin/OpenNOW.exe"

    def place(self):
        return self.root

    def install(self, package):
        folder = self.executable().parent.parent
        kept = [path for path in folder.iterdir() if path.name == "my notes.txt"] if folder.exists() else []
        kept = {path.name: path.read_bytes() for path in kept}
        shutil.rmtree(folder, ignore_errors=True)
        shutil.unpack_archive(package, self.root / "unpacked")
        next((self.root / "unpacked").iterdir()).rename(folder)
        shutil.rmtree(self.root / "unpacked")
        (folder / "my notes.txt").write_bytes(kept.get("my notes.txt", b"kept beside the program"))

    def installed(self):
        folder = self.executable().parent.parent
        if (folder / "my notes.txt").read_bytes() != b"kept beside the program":
            return b"the person's own file is gone"
        return b"".join((folder / "bin" / name).read_bytes() for name in ("OpenNOW.exe", CORE, HELPER))

    @staticmethod
    def unpack(released, blood, folder):
        for version, package in ((OLD, released), (NEW, blood)):
            shutil.unpack_archive(package, folder / "unpacked")
            (folder / version).mkdir()
            next((folder / "unpacked").iterdir()).rename(folder / version / "OpenNOW")

    @staticmethod
    def pack(files, package, version):
        shutil.make_archive(str(package.with_suffix("")), "zip", files)

    @staticmethod
    def programs(files):
        return files / "OpenNOW/bin"

    @staticmethod
    def break_application(files):
        shutil.copy2(files / "OpenNOW/bin/opennow-acceptance-verify.exe", files / "OpenNOW/bin/OpenNOW.exe")


class Bundle(Installation):
    package_name = "OpenNOW-Qt-{}-Darwin-arm64.dmg"

    def executable(self, pid=None):
        return self.place() / "OpenNOW.app/Contents/MacOS/OpenNOW"

    def place(self):
        return self.root / "Applications"

    def install(self, package):
        self.place().mkdir(exist_ok=True)
        shutil.rmtree(self.place() / "OpenNOW.app", ignore_errors=True)
        self.copy_out(package, self.place())

    def installed(self):
        return b"".join(self.executable().with_name(name).read_bytes() for name in ("OpenNOW", CORE, HELPER))

    @staticmethod
    def unpack(released, blood, folder):
        for version, package in ((OLD, released), (NEW, blood)):
            (folder / version).mkdir()
            if package.suffix == ".dmg":
                Bundle.copy_out(package, folder / version)
            else:
                run("ditto", "-x", "-k", package, folder / "unpacked")
                # CPack puts the application into a folder with the package's name, which a release does not.
                next((folder / "unpacked").glob("**/OpenNOW.app")).rename(folder / version / "OpenNOW.app")
                shutil.rmtree(folder / "unpacked")

    @staticmethod
    def copy_out(package, folder):
        mount = folder / "mount"
        run("hdiutil", "attach", "-quiet", "-readonly", "-nobrowse", "-mountpoint", mount, package)
        try:
            run("ditto", mount / "OpenNOW.app", folder / "OpenNOW.app")
        finally:
            run("hdiutil", "detach", "-quiet", "-force", mount)
        shutil.rmtree(mount, ignore_errors=True)

    @staticmethod
    def pack(files, package, version):
        """Signs without an identity, but so that both versions count as the same program, as Developer ID does."""
        bundle = files / "OpenNOW.app"
        for program in sorted((bundle / "Contents/MacOS").iterdir()):
            if program.name != "OpenNOW":
                Bundle.sign(program, program.stem)
        Bundle.sign(bundle, "io.github.opencloudgaming.OpenNOW")
        package.unlink(missing_ok=True)
        run("hdiutil", "create", "-quiet", "-volname", "OpenNOW", "-srcfolder", files, "-format", "UDZO", package)

    @staticmethod
    def sign(path, identifier):
        run("codesign", "--force", "--sign", "-", "--identifier", identifier, f'-r=designated => identifier "{identifier}"', path)

    @staticmethod
    def programs(files):
        return files / "OpenNOW.app/Contents/MacOS"

    @staticmethod
    def break_application(files):
        shutil.copy2(files / "OpenNOW.app/Contents/MacOS/opennow-acceptance-verify", files / "OpenNOW.app/Contents/MacOS/OpenNOW")


KINDS = {"appimage": AppImage, "deb": Deb, "zip": Portable, "dmg": Bundle}


def packages(kind, released, blood, built, work):
    """The four packages of the test: 1.0.8, two Blood versions, and one whose application stops at once."""
    out = work / "packages"
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir()
    files = work / "files"
    shutil.rmtree(files, ignore_errors=True)
    files.mkdir()
    kind.unpack(released, blood, files)
    made = {}
    for name, source, version, broken in ((OLD, OLD, OLD, False), (NEW, NEW, NEW, False), (NEWER, NEW, NEWER, False), ("broken", NEW, NEWER, True)):
        (out / name).mkdir()
        for program in (CORE, HELPER):
            target = kind.programs(files / source) / program
            target.unlink()
            shutil.copy2(built[version] / program, target)
        if broken:
            kind.break_application(files / source)
        made[name] = out / name / kind.package_name.format(version)
        kind.pack(files / source, made[name], version)
    shutil.copyfile(work / "seed", out / "seed")
    return made


def account(number):
    expiry = int(time.time() * 1000) + 30 * 86_400_000
    user = {"userId": f"made-up-{number}", "displayName": f"Player {number} é", "email": f"player{number}@example.invalid", "membershipTier": "Ultimate"}
    tokens = {"accessToken": f"made-up-access-{number}-" + "x" * 900, "refreshToken": f"made-up-refresh-{number}", "expiresAt": expiry, "authClientId": "made-up"}
    return {"provider": PROVIDER, "tokens": tokens, "user": user}


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()).hexdigest()


def fill(data):
    """The files of a person who has used OpenNOW. 1.0.8 itself moves the accounts into the credential store."""
    data.mkdir(parents=True)
    accounts = [account(1), account(2)]
    (data / "auth-state.json").write_text(json.dumps({"sessions": accounts, "activeUserId": "made-up-1"}))
    now = int(time.time() * 1000)
    languages = {"metadataKind": "languages", "languages": ["en_US", "tr_TR"], "source": "overallGfnSupportedLanguages", "cacheHit": False, "error": None,
                 "fetchedAt": now, "expiresAt": now + 14 * 86_400_000, "freshness": "fresh", "status": "success"}
    page = {"games": [{"id": "100", "title": "Portal ü"}], "hasNextPage": False, "nextCursor": "", "fetchedAt": now, "expiresAt": now + 900_000}
    store = data / "store-cache-v2"
    store.mkdir()
    scope = ["languages-v1", "https://public.games.geforce.com/graphql", PROVIDER, None]
    (store / f"{digest(scope)}-{digest(['languages'])}.json").write_text(json.dumps(languages))
    (store / f"{digest(['made up'])}-{digest(['page', 100, '', ''])}.json").write_text(json.dumps(page))
    objects = data / "artwork-cache/v1/objects"
    objects.mkdir(parents=True)
    (objects / f"{hashlib.sha256(ARTWORK.encode()).hexdigest()}.png").write_bytes(PNG)


def snapshot(core, data):
    """What the person has, as this core sees it. Asking changes nothing that lasts. The application saves its window's place itself."""
    shown = {"settings": {key: value for key, value in core.ask("settings.get")["settings"].items()
                          if key not in RETIRED and not key.startswith("window")}}
    session = core.ask("auth.session.get")
    shown["signed in"] = session["session"]
    shown["sign-in is kept"] = session["persistence"], session["warnings"], session["deviceIdentity"]
    shown["accounts"] = core.ask("auth.accounts.list")
    switched = core.ask("auth.accounts.switch", {"userId": "made-up-2", "pin": "4711"})
    shown["other account"] = switched.get("session")
    shown["back"] = core.ask("auth.accounts.switch", {"userId": "made-up-1"}).get("session")
    shown["pin"] = core.ask("auth.pin.status", {"userId": "made-up-2"}), core.ask("auth.pin.verify", {"userId": "made-up-2", "pin": "4711"})["ok"]
    languages = core.ask("catalog.languages.get")
    shown["cached catalog"] = languages["languages"], languages["cacheHit"]
    artwork = core.ask("artwork.resolve", {"sourceUrl": ARTWORK})
    shown["cached artwork"] = {key: artwork.get(key) for key in ("status", "cached", "filePath", "revision")}
    core.close()
    shown["device identity"] = (data / "device-identity.json").read_text()
    shown["cache files"] = {path.name: hashlib.sha256(path.read_bytes()).hexdigest() for folder in ("store-cache-v2", "artwork-cache/v1/objects")
                            for path in sorted((data / folder).iterdir())}
    return json.loads(json.dumps(shown))


def compare(label, now, before):
    """Every part of the profile must be as it was."""
    same = True
    for part in before:
        if now[part] != before[part]:
            same = False
            if isinstance(before[part], dict) and isinstance(now[part], dict):
                keys = [key for key in sorted({*before[part], *now[part]}) if before[part].get(key) != now[part].get(key)]
                detail = {key: (before[part].get(key), now[part].get(key)) for key in keys}
            else:
                detail = before[part], now[part]
            print(f"    {part}: {json.dumps(detail)[:1500]}")
    expect(f"{label}: settings, sign-ins, PIN, device identity and caches", same, "see above")


class Test:
    def __init__(self, kind, made, built, work):
        self.kind, self.made, self.built, self.work, self.known = kind, made, built, work, {}
        # Nothing may leave this machine, and nothing of this machine's own setup may reach the programs.
        dropped = ("APPIMAGE", "APPDIR", "FLATPAK_ID", "OPENNOW_APP_EXECUTABLE", "OPENNOW_APP_PID", "QT_PLUGIN_PATH", "QML2_IMPORT_PATH", "LD_LIBRARY_PATH")
        closed = {name: "http://127.0.0.1:9" for name in ("HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy")}
        self.environment = {**{name: value for name, value in os.environ.items() if name not in dropped}, **closed, "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}
        self.root, self.other = work / "installed here", work / "other data"
        self.data = self.root / "Player's data é"
        self.installation = kind(self.root, self.environment)

    def core(self, version):
        """The installed core on the person's data. An AppImage holds its core, so there the same file runs from outside."""
        program = self.built[version] / CORE if self.kind is AppImage else self.installation.core()
        return Core(program, {**self.environment, "OPENNOW_DATA_DIR": str(self.data)}, self.work / "core.log")

    def look(self, version):
        return snapshot(self.core(version), self.data)

    def update(self, version, package, interrupt=None):
        """Updates through the installed core and helper, and returns the outcome the helper leaves.

        `interrupt` kills the helper, either "waiting" for the application to close or once it "started" the new one."""
        publish(package, version)
        application = self.installation.start(self.other, "--allow-multiple-instances")
        core = Core(self.installation.core(application), {**self.installation.core_environment(application), "OPENNOW_DATA_DIR": str(self.data)}, self.work / "core.log")
        state = core.ask("updater.check", {"channel": "stable"})
        if not expect(f"{version} is offered", state["status"] == "available" and state["availableVersion"] == version, state):
            raise SystemExit(1)
        state = core.ask("updater.download")
        expect(f"{version} is downloaded and verified", state["status"] == "downloaded", state)
        before = self.installation.transactions(self.data)
        answer = core.try_ask("updater.install", {"confirmed": True})
        if not expect("the helper waits for the application to close", answer["ok"] and answer["result"]["status"] == "awaiting-exit", answer):
            raise SystemExit(1)
        transaction = next(path for path in self.installation.transactions(self.data) if path not in before)
        if interrupt == "waiting":
            kill_helper()
            state = core.ask("updater.state.get")
            expect("the application says that the update stopped and stays open", state["status"] == "failed" and not state["exitRequired"], state)
        core.close()
        stop(application)
        self.installation.reap()

        def outcome():
            try:
                found = json.loads((transaction / "outcome.json").read_text(encoding="utf-8"))
            except (OSError, ValueError):
                return None
            if interrupt == "started" and found["status"] == "awaitingStartup" and found["restartedProcess"]:
                kill_helper()
                return found
            return found if found["status"] in FINAL or interrupt == "waiting" else None

        found = wait(outcome, 240) or {"status": "nothing", "message": "the helper did not finish"}
        print(f"    outcome: {found['status']}: {found['message']}", flush=True)
        return found

    def starts(self):
        """How often each version of the core has started on the person's data, from its own log."""
        logs = [self.data / "diagnostics" / name for name in ("previous.log", "current.log")]
        text = "".join(path.read_text(encoding="utf-8", errors="replace") for path in logs if path.exists())
        return {version: text.count(f"version={version} ") for version in (OLD, NEW, NEWER)}

    def expect_installed(self, version):
        if version not in self.known:
            if self.kind is Deb:
                self.known[version] = version.encode() + (self.built[version] / CORE).read_bytes()
            else:
                other = self.kind(self.work / f"reference {version}", self.environment)
                other.root.mkdir(exist_ok=True)
                other.install(self.made[version])
                self.known[version] = other.installed()
        expect(f"{version} is what is installed", self.installation.installed() == self.known[version], "the files differ")

    def expect_starts(self, version):
        """The installed application starts on the person's data and stays open."""
        before = self.starts()[version]
        application = self.installation.start(self.data)
        started = wait(lambda: self.starts()[version] > before, 60)
        time.sleep(4)
        expect(f"{version} starts and stays open", started and is_running(application), self.starts())
        quit_applications()

    def run(self):
        for folder in (self.root, self.other):
            shutil.rmtree(folder, ignore_errors=True)
            folder.mkdir()
        print(f"== {OLD} with a filled profile")
        self.installation.install(self.made[OLD])
        fill(self.data)
        core = self.core(OLD)
        for key, value in {**CHANGES, "automaticBugReports": "disabled"}.items():
            core.ask("settings.set", {"key": key, "value": value})
        expect("a PIN is set", core.ask("auth.pin.set", {"userId": "made-up-2", "pin": "4711"})["ok"])
        core.close()
        expect(f"{OLD} moved the accounts into the credential store", not (self.data / "auth-state.json").exists())
        first = self.look(OLD)
        expect("both sign-ins, the catalog and the artwork are there",
               first["signed in"]["user"]["userId"] == "made-up-1" and first["other account"]["user"]["userId"] == "made-up-2" and first["sign-in is kept"][0] == "secure-store"
               and first["cached catalog"] == [["en_US", "tr_TR"], True] and first["cached artwork"]["status"] == "ready", first)
        expect("the settings are the changed ones", all(first["settings"][key] == value for key, value in CHANGES.items()), first["settings"])

        print(f"== {OLD} updates itself to Blood {NEW}")
        self.expect_completed(NEW)
        compare(f"after {OLD} to {NEW}", self.look(NEW), first)

        print(f"== Back to {OLD} after changes in Blood")
        core = self.core(NEW)
        for key, value in {"fps": 90, "favoriteGameIds": ["300"]}.items():
            core.ask("settings.set", {"key": key, "value": value})
        core.close()
        changed = self.look(NEW)
        expect("Blood keeps the changes", changed["settings"]["fps"] == 90 and changed["settings"]["favoriteGameIds"] == ["300"], changed["settings"])
        self.installation.install(self.made[OLD])
        self.expect_starts(OLD)
        compare(f"{OLD} after Blood", self.look(OLD), changed)
        saved = json.loads((self.data / "settings.json").read_text(encoding="utf-8"))
        expect(f"{OLD} still knows that bug reports are off", saved.get("automaticBugReports") == "disabled", saved.get("automaticBugReports"))

        print(f"== Blood {NEW} updates itself to {NEWER}")
        self.installation.install(self.made[NEW])
        self.expect_completed(NEWER)
        compare(f"after {NEW} to {NEWER}", self.look(NEWER), changed)

        for version in (OLD, NEW):
            print(f"== {version} updates to an application that does not start")
            self.installation.install(self.made[version])
            # The update itself is driven through a core of this version, which counts as one start.
            before = self.starts()[version] + 1
            outcome = self.update(NEWER, self.made["broken"])
            # Files of a system package are the package manager's, so the helper does not put the old ones back.
            wanted = "failed" if self.kind is Deb else "rolledBack"
            expect(f"the outcome is {wanted}", outcome["status"] == wanted, outcome)
            if self.kind is Deb:
                self.installation.install(self.made[version])
            else:
                expect(f"{version} is started again", wait(lambda: self.starts()[version] > before, 60), self.starts())
            quit_applications()
            self.expect_installed(version)
            compare(f"{version} after the failed update", self.look(version), changed)

            print(f"== The helper of {version} stops while it waits for the application to close")
            self.update(NEWER, self.made[NEWER], interrupt="waiting")
            self.expect_installed(version)
            self.expect_starts(version)
            compare(f"{version} after its helper stopped", self.look(version), changed)

            print(f"== The helper of {version} stops after it started the new application")
            before = self.starts()[NEWER]
            self.update(NEWER, self.made[NEWER], interrupt="started")
            expect(f"{NEWER} starts without its helper", wait(lambda: self.starts()[NEWER] > before, 60), self.starts())
            time.sleep(4)
            quit_applications()
            self.expect_installed(NEWER)
            self.expect_starts(NEWER)
            compare(f"{NEWER} without its helper", self.look(NEWER), changed)

    def expect_completed(self, version):
        before = self.starts()[version]
        outcome = self.update(version, self.made[version])
        expect("the update completed, and the new application confirmed its start", outcome["status"] == "completed", outcome)
        expect(f"{version} runs on the person's data", self.starts()[version] > before, self.starts())
        quit_applications()
        self.expect_installed(version)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("kind", choices=KINDS)
    parser.add_argument("released", type=pathlib.Path)
    parser.add_argument("blood", type=pathlib.Path)
    parser.add_argument("--work", type=pathlib.Path, default=pathlib.Path("upgrade-work"))
    options = parser.parse_args()
    work = options.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    (work / "seed").write_bytes(SEED)
    built = programs(work, public_key())
    kind = KINDS[options.kind]
    made = packages(kind, options.released.resolve(), options.blood.resolve(), built, work)
    threading.Thread(target=Server(("127.0.0.1", PORT), Site).serve_forever, daemon=True).start()
    try:
        Test(kind, made, built, work).run()
    finally:
        for name in ("opennow-qt" if LINUX else f"OpenNOW{SUFFIX}", HELPER, CORE):
            for pid in processes(name):
                stop(pid)
    print(f"{options.kind}: {failures} failures")
    sys.exit(failures != 0)


if __name__ == "__main__":
    main()
