#!/usr/bin/env python3
"""Drives both builds' settings code with the same files and changes, then has each build load the
files the other wrote.

usage: settings_fuzz.py RUST_PROGRAM BLOOD_PROGRAM WORK_DIR [CASES] [SEED]
"""
import json, os, random, re, shutil, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
RUST_SETTINGS = os.path.join(HERE, "../../../../opennow-core/src/settings.rs")


# "file:///C|/x" is left out: the URL standard reads it as C:/x, as Blood does, and Rust's url crate keeps the
# "|" there, so on Windows Blood accepts it as an image and Rust does not. No file picker writes it.
FILE_URLS = ["file:///a%20b/c.png", "file://localhost/x", "file://host/x", "file:///x?q", "file:///x#f", "FILE:///x", "file:x", "https://e/x", "file:///%zz",
             "file:///C:/a%20b.png", "file:///c%3A/x", "file:///c%3a", "file://C|/x", "file:C|/x", "file://C:/x", "file:///C:", "file:///C:/%FF", "file:///C:/%zz", "file:///Cd/x", "file:C:/x",
             "file:///C:/../x", "file://LOCALHOST/C:/x", "file://host", "file://host/%FF", "file://host/../x", "file://host:80/x", "file://192.168.1.2/s/x.png", "file://[::1]/x",
             "file://xn--a/x", "file:////host/x", "file:////C:/x", "C:\\x.png", "file:\\\\host\\x"]


def run(program, cwd, requests):
    text = "".join(json.dumps(r) + "\n" for r in requests)
    done = subprocess.run([os.path.abspath(program), "settings"], cwd=cwd, input=text.encode(), capture_output=True)
    if done.returncode != 0:
        sys.exit(f"{program} failed ({done.returncode}): {done.stderr.decode()[-2000:]}")
    lines = done.stdout.decode().split("\n")[:-1]
    if len(lines) != len(requests):
        sys.exit(f"{program} answered {len(lines)} of {len(requests)} requests")
    return lines


def tree(root):
    files = {}
    for base, _, names in os.walk(root):
        for name in names:
            path = os.path.join(base, name)
            with open(path, "rb") as f:
                files[os.path.relpath(path, root)] = (oct(os.stat(path).st_mode & 0o777), f.read())
    return files


class Values:
    def __init__(self, rng, defaults, words):
        self.rng, self.defaults, self.words = rng, defaults, words
        self.keys = sorted(defaults)

    def text(self):
        r = self.rng
        return r.choice([
            lambda: r.choice(self.words),
            lambda: r.choice(self.words).upper(),
            lambda: " \t" + r.choice(self.words) + "\u00a0\n",
            lambda: "é" * r.choice([1, 80, 128, 512, 513, 600]),
            lambda: "x" * r.choice([0, 80, 81, 128, 129, 256, 257, 1024, 1025, 8193]),
            lambda: "a\0b",
            lambda: f"{r.choice([0, 640, 641, 1920, 7680, 7682, 99999, '+1920', ' 640'])}x{r.choice([480, 1080, 4320, 4322, 1, ''])}",
            lambda: "+".join(r.sample(["Ctrl", "ctrl ", "Shift", "Alt", "Meta", "cmd", "F11", "G", "g", "F3", "Space"], r.randint(1, 4))),
            lambda: r.choice(["user:p%40ss@Proxy.Example:8080", "socks5://h:1", "http://[::1]:80", "https://a.b", "ftp://x:21", "h:0", "h:65536"]),
            lambda: r.choice(FILE_URLS),
        ])()

    def number(self):
        r = self.rng
        return r.choice([
            lambda: r.randint(-5, 400),
            lambda: r.choice([-(2**63), 2**63, 2**64 - 1, 2**64, -1, 0, 1, 9999, 32767, 32768, -32768, -32769]),
            lambda: round(r.uniform(-2, 200), r.randint(0, 4)),
            lambda: r.uniform(0, 4),
            lambda: r.choice([1e300, -1e300, 5e-324, 0.5, 2.0, 100.0, 1e16]),
        ])()

    def any(self, depth=0):
        r = self.rng
        kind = r.randrange(9 if depth < 3 else 6)
        if kind == 0:
            return None
        if kind == 1:
            return r.random() < 0.5
        if kind in (2, 3):
            return self.number()
        if kind in (4, 5):
            return self.text()
        if kind == 6:
            return [self.any(depth + 1) for _ in range(r.randint(0, 5))]
        if kind == 7:
            return {r.choice(self.keys + self.words): self.any(depth + 1) for _ in range(r.randint(0, 5))}
        return json.loads(json.dumps(r.choice(list(self.defaults.values()))))

    def collections(self):
        r = self.rng
        def one(i):
            c = {"id": r.choice([f"c{i}", f" c{i} ", "same", "界" * 128, "界" * 129]) if r.random() < 0.4 else f"c{i}",
                 "name": r.choice(["Name", "  Padded ", "界" * 80, "界" * 81, ""]) if r.random() < 0.4 else "Name",
                 "gameIds": [r.choice([f"g{j}", f" g{j}", "dup"]) if r.random() < 0.2 else f"g{j}" for j in range(r.randint(0, 4))]}
            if r.random() < 0.08:
                c[r.choice(["id", "name", "gameIds", "extra"])] = self.any()
            if r.random() < 0.04:
                c.pop(r.choice(["id", "name", "gameIds"]), None)
            return c
        return [one(i) for i in range(r.choice([0, 1, 2, 3, 3, 100, 101]))]

    def profiles(self):
        r = self.rng
        out = {}
        for i in range(r.choice([0, 1, 3, 40, 70])):
            key = r.choice([f"guid:{i:03}", f"motion|RTX|{i}", "", "k" * 160, "k" * 161, "é" * 96, "é" * 97]) if r.random() < 0.3 else f"p{i:03}"
            fields = {name: r.choice([self.number, self.any, lambda: r.randint(0, 100)])() for name in r.sample([
                "name", "leftStickDeadzone", "rightStickDeadzone", "vibrationIntensity", "lastSeen", "engine", "gpu", "width",
                "height", "fps", "refreshHz", "p50Ms", "p95Ms", "maxMs", "frames", "gpuTimed", "testedAt", "version", "engineMaxFactor"], r.randint(0, 19))}
            if r.random() < 0.6:
                fields.update(width=r.randint(1, 8000), height=r.randint(1, 5000), fps=r.randint(-1, 400))
            if r.random() < 0.6:
                fields["allowed"] = [r.choice([2, 3, 4, 7, 2.0, "x", None]) for _ in range(r.randint(0, 6))]
            out[key] = fields if r.random() < 0.95 else self.any()
        return out

    def value_for(self, key):
        r = self.rng
        if key == "gameCollections" and r.random() < 0.8:
            return self.collections()
        if key in ("controllerProfiles", "frameGenerationProfiles") and r.random() < 0.8:
            return self.profiles()
        if key == "desktopBackgroundImage" and r.random() < 0.8:
            return r.choice(FILE_URLS)
        default = self.defaults.get(key)
        if r.random() < 0.25:
            return self.any()
        if isinstance(default, bool):
            return r.random() < 0.5
        if isinstance(default, (int, float)):
            return self.number()
        if isinstance(default, str):
            return self.text()
        if isinstance(default, dict) and default and r.random() < 0.7:
            changed = json.loads(json.dumps(default))
            for name in r.sample(sorted(changed), min(len(changed), 3)):
                changed[name] = self.any()
            return changed
        if isinstance(default, list) and r.random() < 0.7:
            return [self.text() if r.random() < 0.7 else f"id{r.randint(0, 9)}" for _ in range(r.choice([0, 3, 10, 210]))]
        return self.any()


LEGACY = ["allianceWebrtcCompatibility", "consoleProfilePickerOnLaunch", "sessionTimeRemainingDisplay", "nativeHdrSupported",
          "nativeHdrDisplay", "qtConsoleModePolicyVersion", "steamDeckIdentityDefaultApplied", "errorReportingConsent",
          "automaticBugReports", "telemetryInstallId", "futureSetting"]


def saved_file(rng, values):
    if rng.random() < 0.12:
        return rng.choice([b"{", b"null", b"[]", b"", b"\xff\xfe", b'{"a":1}x', b'{"fps":1e999}', b"[" * 200, b'{"a":"\\ud800"}'])
    keys = rng.sample(values.keys + LEGACY * 3, rng.randint(0, 40))
    saved = {key: values.value_for(key) for key in keys}
    if rng.random() < 0.6:
        saved.pop("gameCollections", None)
    if rng.random() < 0.5:
        saved["onboardingCompleted"] = rng.random() < 0.5
    if rng.random() < 0.5:
        saved["qtConsoleModePolicyVersion"] = rng.choice([1, 1, 1.0, 2, "1"])
    if rng.random() < 0.1:
        saved.update(shortcutToggleFullscreen="F10", shortcutScreenshot="F11")
    if "sessionTimeRemainingDisplay" in saved:
        saved["sessionTimeRemainingDisplay"] = rng.choice(["stats", "both", "off"])
    return json.dumps(saved, ensure_ascii=rng.random() < 0.5, indent=rng.choice([None, 2])).encode("utf-8", "surrogatepass")


def main():
    rust, blood, work = sys.argv[1:4]
    cases = int(sys.argv[4]) if len(sys.argv) > 4 else 2000
    seed = int(sys.argv[5]) if len(sys.argv) > 5 else 1
    rng = random.Random(seed)
    shutil.rmtree(work, ignore_errors=True)
    start = os.path.join(work, "start")
    os.makedirs(start)
    defaults = json.loads(run(rust, start, [{"op": "load", "dir": "none"}])[0][3:])
    source = open(RUST_SETTINGS).read().split("#[cfg(test)]\nmod tests")[0]
    words = sorted(set(re.findall(r'"([A-Za-z0-9_:+.\-]{1,24})"', source)))
    values = Values(rng, defaults, words)
    shortcuts = [k for k in defaults if k.startswith("shortcut")]

    requests = []
    for i in range(cases):
        name = f"c{i}"
        os.makedirs(os.path.join(start, name))
        for file, chance in [("settings.json", 0.75), ("settings.json.bak", 0.25), ("settings.json.tmp", 0.05)]:
            if rng.random() < chance:
                path = os.path.join(start, name, file)
                with open(path, "wb") as f:
                    f.write(saved_file(rng, values))
                os.chmod(path, rng.choice([0o600, 0o644, 0o666]))
        if rng.random() < 0.03:
            os.makedirs(os.path.join(start, name, "settings.json.tmp"), exist_ok=True) if not os.path.exists(os.path.join(start, name, "settings.json.tmp")) else None
        if rng.random() < 0.3:
            requests.append({"op": "gpu", "dir": name})
        requests.append({"op": "load", "dir": name})
        for _ in range(rng.randint(0, 12)):
            roll = rng.random()
            if roll < 0.8:
                key = rng.choice(values.keys) if rng.random() < 0.97 else rng.choice(["unknown", "nativeHdrSupported"])
                requests.append({"op": "set", "key": key, "value": values.value_for(key)})
            elif roll < 0.9:
                bindings = {rng.choice(shortcuts) if rng.random() < 0.95 else "fps": values.text() if rng.random() < 0.95 else 7
                            for _ in range(rng.randint(0, 3))}
                requests.append({"op": "shortcuts", "bindings": bindings if rng.random() < 0.95 else values.any()})
            elif roll < 0.97:
                requests.append({"op": "region", "provider": rng.choice(["nvidia", "alliance", "", "p" * 257, f"p{rng.randint(0, 40)}"]),
                                 "value": values.any() if rng.random() < 0.3 else values.text()})
            else:
                requests.append({"op": "reset"})
        requests.append({"op": "all"})
    requests += [{"op": "set", "key": "desktopBackgroundImage", "value": url} for url in FILE_URLS]

    differences = 0
    def compare(label, left, right, describe):
        nonlocal differences
        for index, (a, b) in enumerate(zip(left, right)):
            if a != b:
                differences += 1
                if differences <= 12:
                    at = next((k for k, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
                    print(f"{label} {describe(index)}\n  rust  ..{a[max(0, at - 80):at + 120]!r}\n  blood ..{b[max(0, at - 80):at + 120]!r}")

    for name in ("rust", "blood"):
        shutil.copytree(start, os.path.join(work, name))
    answers = {name: run(program, os.path.join(work, name), requests) for name, program in (("rust", rust), ("blood", blood))}
    compare("answer", answers["rust"], answers["blood"], lambda i: json.dumps(requests[i])[:300])
    left, right = tree(os.path.join(work, "rust")), tree(os.path.join(work, "blood"))
    for path in sorted(set(left) | set(right)):
        if left.get(path) != right.get(path):
            differences += 1
            if differences <= 12:
                print(f"file {path}: rust {str(left.get(path))[:160]} blood {str(right.get(path))[:160]}")
    reload = [{"op": "load", "dir": f"c{i}"} for i in range(cases)]
    for name in ("rust", "blood"):
        shutil.copytree(os.path.join(work, name), os.path.join(work, name + "-files"))
    crossed = run(rust, os.path.join(work, "blood-files"), reload), run(blood, os.path.join(work, "rust-files"), reload)
    compare("crossed load", *crossed, lambda i: reload[i]["dir"])
    accepted = sum(a.startswith("ok") for a in answers["rust"])
    print(f"{cases} profiles, {len(requests)} requests ({accepted} accepted by Rust), {len(left)} files, {differences} differences")
    sys.exit(differences != 0)


main()
