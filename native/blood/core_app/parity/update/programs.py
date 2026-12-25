#!/usr/bin/env python3
"""Runs the three release programs of opennow-core and their Blood ports on the same inputs.

    python3 programs.py [COUNT [SEED]]

COUNT scenarios for each of opennow-update-manifest, opennow-license-report and opennow-acceptance-verify. Both sides
run in the same directory, one after the other. The exit code, both output streams and every file left behind must be
equal. The license report also runs once on the real dependency graphs of the application core and the streamer; on
Windows only that, because the stand-in for cargo is a shell script. Windows words its own errors, and Blood uses the
POSIX words for them, so there the text of a system error is not compared.
"""

import base64
import collections
import copy
import hashlib
import json
import os
import pathlib
import random
import re
import shutil
import subprocess
import sys
import tempfile

from workspace import copy_workspace

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[4]
OUT = pathlib.Path(tempfile.gettempdir()) / "opennow-programs-parity"
SUFFIX = ".exe" if os.name == "nt" else ""
PROGRAMS = ("update-manifest", "license-report", "acceptance-verify")


def build():
    target = OUT / "target"
    environment = {**os.environ, "CARGO_TARGET_DIR": str(target)}
    subprocess.run(["cargo", "build", "--quiet", "--bins", "--manifest-path", ROOT / "native/opennow-core/Cargo.toml"], env=environment, check=True)
    workspace = OUT / "workspace"
    copy_workspace(workspace)
    built = {}
    for name in PROGRAMS:
        blood = OUT / f"blood-{name}{SUFFIX}"
        subprocess.run(["blood", "build", f"core_app.{name.replace('-', '_')}.main", "-o", blood], cwd=workspace, check=True)
        built[name] = (target / f"debug/opennow-{name}{SUFFIX}", blood)
    return built


def tree(directory):
    found = {}
    for path in sorted(directory.rglob("*")):
        name = str(path.relative_to(directory))
        if path.is_symlink():
            found[name] = "link"
        else:
            found[name] = (path.stat().st_mode & 0o777, path.read_bytes() if path.is_file() else None)
    return found


def compare(programs, directory, arguments, environment):
    """What each side did in its own copy of `directory`, which is put back between the two."""
    kept = directory.with_name("kept")
    shutil.rmtree(kept, ignore_errors=True)
    shutil.copytree(directory, kept, symlinks=True)
    answers = []
    for program in programs:
        shutil.rmtree(directory)
        shutil.copytree(kept, directory, symlinks=True)
        run = subprocess.run([program, *arguments], cwd=directory, env={**os.environ, **environment}, capture_output=True, timeout=120)
        errors = re.sub(rb": [^:]*\(os error \d+\)", b": system error", run.stderr) if os.name == "nt" else run.stderr
        if sys.platform == "darwin":
            # core_app.files.remove_file words its refusal of a directory as Linux does.
            errors = errors.replace(b"Operation not permitted (os error 1)", b"Is a directory (os error 21)")
        answers.append((run.returncode, run.stdout, errors, tree(directory)))
    return answers


def scenario_manifest(rng, directory):
    seed = rng.choice([bytes([rng.randrange(256)]) * 32, rng.randbytes(32)])
    public = public_key(seed)
    private_text, public_text = base64.b64encode(seed).decode(), base64.b64encode(public).decode()
    environment = {"OPENNOW_UPDATE_ED25519_PRIVATE_KEY": private_text, "OPENNOW_UPDATE_ED25519_PUBLIC_KEY": public_text}
    if rng.random() < 0.3:
        name = rng.choice(list(environment))
        environment[name] = rng.choice([
            "", "not-base64", base64.b64encode(b"x" * 31).decode(), base64.b64encode(b"\x02" + b"\0" * 31).decode(),
            environment[name].rstrip("="), f"  {environment[name]}\n", f"\u00a0{environment[name]}\u2003", base64.b64encode(rng.randbytes(32)).decode(),
            base64.b64encode(b"\1" + b"\0" * 31).decode(), private_text])
    name = rng.choice(["OpenNOW-Qt-1.2.3.deb"] * 30 + ["a", "x..y", "sp ace.zip", "é.zip", "plus+.zip", ".hidden"] + ([] if os.name == "nt" else ["n" * 240, "n" * 241, "dot."]))
    data = rng.choice([b"package", b"" if rng.random() < 0.1 else b"p", rng.randbytes(rng.choice([1, 65536, 131072, 300001]))])
    kind = rng.random()
    if kind < 0.85:
        (directory / name).write_bytes(data)
    elif kind < 0.9:
        (directory / name).mkdir()
    elif kind < 0.95:
        (directory / "real").write_bytes(data)
        (directory / name).symlink_to("real")
    (directory / "sub").mkdir()
    asset = rng.choice([name] * 30 + [f"./{name}", str(directory / name), f"sub/../{name}", f"sub/{name}", "", ".", "..", f"{name}/"])
    version = rng.choice(["1.2.3", "v1.2.3", "1.0.0-nightly.123456.2", "1.2.3+build.5"] * 8 + ["vv1.2.3", "1.2", "01.2.3", "", "1.2.3-", "99999999999999999999.0.0", "1.2.3 ", "V1.2.3"])
    arguments = [asset, version]
    if rng.random() < 0.5:
        arguments.append(rng.choice(["out.json", "sub/out.json", "out", "sub", "missing/out.json", "a.b.c", ".json", "sub/x.manifest.json", str(directory / "o.json"), ""]))
    if rng.random() < 0.05:
        arguments.append("extra")
    if rng.random() < 0.05:
        arguments = arguments[:rng.randrange(2)]
    return arguments, environment


def public_key(seed):
    """The Ed25519 public key of `seed`."""
    p, d = 2**255 - 19, 37095705934669439343138083508754565189542113879843219016388785533085940283555
    base = (15112221349535400772501151409588531511454012693041857206046113283949847762202, 46316835694926478169428394003475163141307993866256225615783033603165251855960)

    def add(a, b):
        x = (a[0] * b[1] + b[0] * a[1]) * pow(1 + d * a[0] * b[0] * a[1] * b[1], -1, p)
        y = (a[1] * b[1] + a[0] * b[0]) * pow(1 - d * a[0] * b[0] * a[1] * b[1], -1, p)
        return x % p, y % p

    hashed = bytearray(hashlib.sha512(seed).digest()[:32])
    hashed[0] &= 248
    hashed[31] = hashed[31] & 127 | 64
    scalar, point = int.from_bytes(hashed, "little"), (0, 1)
    while scalar:
        if scalar & 1:
            point = add(point, base)
        base, scalar = add(base, base), scalar >> 1
    return (point[1] | (point[0] & 1) << 255).to_bytes(32, "little")


TEXTS = ["MIT License\n", "\n  Apache 2.0  \n\n", "\u00a0ISC\u2003\n", "BSD\r\n", "", "\ufeffZlib", "é漢🎮\n"]


def scenario_licenses(rng, directory):
    packages = []
    for index in range(rng.randrange(8)):
        folder = directory / rng.choice(["a", "b", "c d", f"p{index}"])
        folder.mkdir(exist_ok=True)
        for _ in range(rng.randrange(4)):
            path = folder / rng.choice(["LICENSE", "license-mit", "LICENSE-APACHE", "COPYING", "NOTICE.txt", "Copyright", "README", "UNLICENSE", "licenses"])
            if path.exists() or path.is_symlink():
                continue
            kind = rng.random()
            if kind < 0.9:
                path.write_text(rng.choice(TEXTS), encoding="utf-8", newline="")
            elif kind < 0.93:
                path.mkdir()
            elif kind < 0.95:
                path.symlink_to(rng.choice(["LICENSE", "nowhere"]))
            elif kind < 0.97:
                path.write_bytes(b"\xff\xfe")
            else:
                path.write_bytes(b"x" * rng.choice([2097152, 2097153]))
        package = {
            "name": rng.choice(["serde", "alpha", "beta", "opennow-core", "opennow-streamer-ffi", "é"]),
            "version": rng.choice(["1.0.0", "1.10.0", "1.9.0"]), "license": rng.choice(["MIT", "MIT OR Apache-2.0", None]),
            "repository": rng.choice(["https://a.invalid", None]), "homepage": rng.choice(["https://b.invalid", None]),
            "source": rng.choice(["registry+https://c.invalid", None]), "manifest_path": str(folder / "Cargo.toml"),
            "license_file": rng.choice([None] * 6 + ["LICENSE", "../a/LICENSE", str(folder / "COPYING"), "missing"])}
        for name in list(package):
            if rng.random() < 0.02:
                del package[name]
            elif rng.random() < 0.02:
                package[name] = rng.choice([1, [], "", "/", "bare", {}])
        packages.append(package)
    metadata = json.dumps(rng.choice([{"packages": packages}] * 20 + [{}, [], {"packages": 1}, {"packages": [1, None]}]), ensure_ascii=False)
    if rng.random() < 0.04:
        metadata = metadata[:-1]
    (directory / "metadata").write_text(metadata, encoding="utf-8")
    code = 101 if rng.random() < 0.03 else 0
    cargo = directory / "cargo"
    cargo.write_text(f"#!/bin/sh\n[ \"$*\" = \"metadata --format-version 1 --manifest-path $5\" ] || exit 9\necho \"  error: $5 \" >&2\ncat {directory}/metadata\nexit {code}\n")
    cargo.chmod(0o755)
    (directory / "NOTICE").write_text(rng.choice(TEXTS), encoding="utf-8", newline="")
    if rng.random() < 0.3:
        (directory / "out.txt").write_text("old")
    (directory / "folder").mkdir()
    base = rng.choice(["NOTICE"] * 9 + ["missing", "folder"])
    output = rng.choice(["out.txt"] * 6 + ["deep/er/out.txt", "folder", "NOTICE/out.txt", "out", "", "/", str(directory / "abs.txt")])
    arguments = [base, output, "Cargo.toml"] + ["other/Cargo.toml"] * (rng.random() < 0.2)
    if rng.random() < 0.05:
        arguments = arguments[:rng.randrange(3)]
    return arguments, {"CARGO": str(directory / rng.choice(["cargo"] * 30 + ["none"]))}


ATTESTATIONS = """deviceLogin accountSwitching subscriptionRefresh regionRefresh guideVideoOrdering keyboardInput relativeMouseInput
controllerInput controllerNeutralState windowResize fullscreen displayMigration highestRefreshRate screenshotVisible recordingPlayback
thumbnailGenerated mediaReveal networkRecovery streamerRecovery terminalErrorUsable installUpgradeUninstall
desktopAndProtocolAssociations""".split()
LIVE_CHECKS = """streamingTenMinutes firstFramePresented nvstTransportActive nativeInputReady inputOwnershipExercised allGuidePagesVisited
surfaceReconfigured fullscreenControlExercised statsControlExercised recordingRoundTrip mediaArtifactsComplete networkRecoveryExercised
streamerRecoveryExercised noTerminalMediaError deviceRecoveryBalanced""".split()
ROWS = {
    "windows-x64": ("windows", "AMD64", "windows", ["OpenNOW-Setup.exe", "OpenNOW.zip"]),
    "windows-arm64": ("Windows 11", "arm64", "windows", ["x-setup.exe", "x.ZIP"]),
    "macos-apple-silicon": ("macOS", "aarch64", "cocoa", ["x.dmg", "x.zip"]),
    "macos-intel": ("Darwin", "x86_64", "cocoa", ["x.dmg", "x.zip"]),
    "linux-x64-x11": ("linux", "x64", "xcb", ["x.AppImage", "x.deb"]),
    "linux-x64-wayland": ("Linux", "x86_64", "wayland-egl", ["x.AppImage", "x+1.deb"]),
    "linux-arm64-native": ("linux", "aarch64", "xcb", ["x.AppImage", "x.deb"]),
}
VALUES = [None, True, False, 0, 1, 2, 1.0, -1, 0.5, 600000, 599999, 2**64, -2**63, 1e300, "", "x", "1", "a@b", "HTTP://x", "wss://x", "/Home/me",
          "C:\\Users\\me", "bad label", "n" * 128, "n" * 129, "é", "offscreen", "Software", "unknown", "0" * 64, "A" * 64, [], [1], {}, {"Token": 1}, {"x": {"sessionId": 2}}]


def documents(rng, row, packages):
    system, architecture, window, _ = ROWS[row]
    media = {"fileName": "shot.png", "sizeBytes": 1, "sha256": "0" * 64}
    live = {
        "schemaVersion": 1, "kind": "opennow.live-acceptance", "observedPass": True, "scope": "machine-observed-live-runtime", "applicationVersion": "1.0.0",
        "platform": {"os": system, "cpuArchitecture": architecture, "windowSystem": window}, "checks": dict.fromkeys(LIVE_CHECKS, True),
        "stream": {"status": "streaming", "transport": "nvst", "sessionUptimeMs": 600000}, "media": {"screenshot": media, "recording": {**media, "thumbnail": media}}}

    def performance(width, height):
        return {
            "schemaVersion": 1, "kind": "opennow.qt.performance", "pass": True, "failures": [],
            "environment": {
                "applicationVersion": "1.0.0", "machineLabel": "machine-a", "cpuArchitecture": architecture, "qtPlatform": window, "graphicsApi": "vulkan",
                "screen": "Display-1", "refreshRateOverrideHz": None, "requestedPhysicalWidth": width, "actualPhysicalWidth": width,
                "requestedPhysicalHeight": height, "actualPhysicalHeight": height},
            "workload": {"cycles": 3},
            "steps": [{"name": f"step-{index}", "accepted": True, "focusValid": True, "firstFrameMs": 1.5} for index in range(27)]}

    attestations = {
        "schemaVersion": 1, "kind": "opennow.acceptance-attestations", "releaseCandidate": "v1.0.0-rc1", "applicationVersion": "1.0.0", "matrixRow": row,
        "machineLabel": "machine-a", "checks": dict.fromkeys(ATTESTATIONS, True),
        "displayCapabilities": {"hdr": {"status": "not-supported", "evidence": "probe"}, "vrr": {"status": "passed", "evidence": "capture"}},
        "packages": [{"fileName": name, "sizeBytes": len(data), "sha256": hashlib.sha256(data).hexdigest(), "signingVerified": True, "updateManifestVerified": True}
                     for name, data in packages.items()]}
    return copy.deepcopy({"live": live, "performance-1080p": performance(1920, 1080), "performance-4k": performance(3840, 2160), "attestations": attestations})


def mutate(rng, value):
    """Changes, removes or adds one member somewhere inside `value`."""
    while True:
        keys = list(value) if isinstance(value, dict) else list(range(len(value)))
        if not keys:
            return
        key = rng.choice(keys)
        if isinstance(value[key], (dict, list)) and value[key] and rng.random() < 0.8:
            value = value[key]
            continue
        action = rng.random()
        if action < 0.2:
            del value[key]
        elif action < 0.35 and isinstance(value, dict):
            value[rng.choice(["extra", "Url", "passwordHint", "accessToken"])] = rng.choice(VALUES)
        elif action < 0.4 and isinstance(value, list):
            value.append(copy.deepcopy(value[key]))
        else:
            value[key] = copy.deepcopy(rng.choice(VALUES))
        return


def scenario_acceptance(rng, directory):
    row = rng.choice(list(ROWS))
    packages = {name: rng.randbytes(rng.choice([1, 5, 200000])) for name in ROWS[row][3]}
    parts = documents(rng, row, packages)
    for _ in range(rng.choice([0, 1, 1, 2, 5])):
        mutate(rng, parts[rng.choice(list(parts))])
    arguments = []
    for name, value in parts.items():
        path = directory / f"{name}.json"
        text = json.dumps(value, ensure_ascii=rng.random() < 0.5).encode()
        damage = rng.random()
        if damage < 0.01:
            text = text[:rng.randrange(len(text))]
        elif damage < 0.015:
            text += b" " * (4 * 1024 * 1024 + 1 - len(text))
        elif damage < 0.02:
            text = text.replace(b"1.0.0", b"\xff", 1)
        path.write_bytes(text)
        if damage > 0.99:
            path.rename(directory / "real.json")
            path.symlink_to("real.json")
        arguments += [f"--{name}", str(path)]
    for name, data in packages.items():
        if rng.random() < 0.05:
            data = data + b"tampered"
        (directory / name).write_bytes(data)
        if rng.random() < 0.97:
            arguments += ["--package", rng.choice([name, f"./{name}", str(directory / name)])]
    if rng.random() < 0.05:
        extra = rng.choice([ROWS[row][3][0], "missing.zip", ".", "bad name.zip", "other.zip"])
        if extra in ("bad name.zip", "other.zip"):
            (directory / extra).write_bytes(b"x")
        arguments += ["--package", extra]
    output = rng.choice(["result.json"] * 12 + ["deep/er/result.json", "live.json", "live.json/x"])
    arguments += ["--output", "result.json" if rng.random() < 0.02 else str(directory / output)]
    damage = rng.random()
    if damage < 0.03:
        del arguments[rng.randrange(len(arguments))]
    elif damage < 0.05:
        at = rng.randrange(0, len(arguments), 2)
        arguments += arguments[at:at + 2]
    elif damage < 0.06:
        arguments.insert(rng.randrange(len(arguments)), rng.choice(["--help", "-h", "--bogus"]))
    elif damage < 0.07:
        at = rng.randrange(0, len(arguments), 2)
        del arguments[at:at + 2]
    return arguments, {}


SCENARIOS = {"update-manifest": scenario_manifest, "license-report": scenario_licenses, "acceptance-verify": scenario_acceptance}


def real_licenses(programs):
    directory = OUT / "real"
    shutil.rmtree(directory, ignore_errors=True)
    directory.mkdir()
    base = ROOT / "opennow-qt/packaging/THIRD-PARTY-NOTICES.txt"
    base = base if base.exists() else ROOT / "LICENSE"
    manifests = [ROOT / "native/opennow-core/Cargo.toml", ROOT / "native/opennow-streamer/Cargo.toml"]
    rust, blood = compare(programs, directory, [base, "report.txt", *manifests], {})
    size = len(rust[3]["report.txt"][1]) if "report.txt" in rust[3] else 0
    print(f"license-report: real dependency graphs, {size} bytes, {'same' if rust == blood else 'DIFFERENT'}, exit code {rust[0]} {rust[2][:300]!r}")
    if rust != blood:
        print(f"  blood: exit code {blood[0]} {blood[2][:300]!r}")
    return rust != blood or not size


def main():
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 500
    first = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    OUT.mkdir(exist_ok=True)
    built = build()
    failed = real_licenses(built["license-report"])
    for name in PROGRAMS:
        if os.name == "nt" and name == "license-report":
            continue
        different, kinds = 0, collections.Counter()
        for seed in range(first, first + count):
            directory = OUT / "run"
            shutil.rmtree(directory, ignore_errors=True)
            directory.mkdir()
            arguments, environment = SCENARIOS[name](random.Random(f"{name} {seed}"), directory)
            rust, blood = compare(built[name], directory, arguments, environment)
            kinds[rust[0]] += 1
            if rust != blood:
                different += 1
                if different <= 8:
                    print(f"DIFFERENT {name} seed {seed}: {arguments}")
                    for side, answer in (("rust", rust), ("blood", blood)):
                        print(f"  {side:5} {answer[0]} {answer[1][:300]!r} {answer[2][:500]!r}")
                    names = [key for key in {**rust[3], **blood[3]} if rust[3].get(key) != blood[3].get(key)]
                    print(f"  files {names}")
        print(f"{name}: {count} scenarios, {different} different, exit codes {dict(sorted(kinds.items()))}")
        failed = failed or different
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
