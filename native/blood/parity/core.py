#!/usr/bin/env python3
"""Compares two opennow-core programs through the JSON protocol (docs/core-protocol.md).

usage: core.py RUST_PROGRAM BLOOD_PROGRAM [-v]

Each scenario runs twice against Rust and once against Blood, every time in a new home folder and with no
network. What the two Rust runs disagree on, such as times and random ids, may differ in Blood as well,
but must have the same type. Replies, events, the exit code and the files left behind are compared.
Needs Linux, for `unshare`."""
import argparse, json, os, pathlib, queue, re, stat, subprocess, sys, tempfile, threading

REPOSITORY = pathlib.Path(__file__).resolve().parents[3]
HELLO = ("core.hello", {"protocolVersion": 6, "shell": "qt", "shellVersion": "0.5.4"})
# Seconds to listen for events when no reply is due, and to wait for one that is.
QUIET = 0.3
LIMIT = 60


def methods():
    """Every request the Rust core answers."""
    source = (REPOSITORY / "native/opennow-core/src/main.rs").read_text()
    return sorted(set(re.findall(r'^\s*(?:\| )?"([a-z]+(?:\.[a-zA-Z]+)+)"\s*(?:=>|\||$)', source, re.M)) - {"core.hello"})


def scenarios():
    names = methods()
    yield "handshake refused", [("core.hello", {"protocolVersion": 5, "shell": "qt", "shellVersion": "0.5.4"})]
    yield "request before the handshake", [("settings.get", {})]
    for text in ("not json", "[]", "{}", '{"type":"request"}', '{"type":"request","id":1,"method":"x"}', '{"type":"other","id":"9"}', "", "\ufeff{}",
                 '{"type":"cancel","id":"77"}', '{"type":"ack","id":"77"}', "x" * (1 << 20), '{"a":' * 200):
        yield f"line {text[:24]!r}", [HELLO, text, ("settings.get", {})]
    yield "unknown method", [HELLO, ("no.such.method", {}), ("", {}), ("core.hello", HELLO[1])]
    for name in names:
        yield name, [HELLO, (name, {}), (name, None), (name, []), (name, {"provider": 1, "id": "", "url": "file:///etc/passwd", "appId": "x" * 5000, "key": "fps"})]
    settings = [("fps", 120), ("fps", "120"), ("fps", -1), ("resolution", "1920x1080"), ("resolution", "axb"), ("nope", 1), ("codec", "AV1"),
                ("maxBitrateMbps", 1e9), ("sessionProxyEnabled", True), ("sessionProxyUrl", "http://user:pass@h:8080"), ("favoriteGameIds", ["1", "1", 2])]
    yield "settings", [HELLO, ("settings.get", {})] + [("settings.set", {"key": k, "value": v}) for k, v in settings] + [("settings.get", {}), ("settings.reset", {}), ("settings.get", {})]


class Run:
    def __init__(self, program, requests):
        self.program = program
        with tempfile.TemporaryDirectory() as home:
            env = {"HOME": home, "PATH": os.environ["PATH"], "LANG": "C.UTF-8", "HTTP_PROXY": "http://127.0.0.1:9", "HTTPS_PROXY": "http://127.0.0.1:9"}
            process = subprocess.Popen(["unshare", "-rn", program], cwd=home, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
            lines = queue.Queue()
            threading.Thread(target=self.pump, args=(process, lines), daemon=True).start()
            self.replies, self.events = {}, []
            for number, request in enumerate(requests, 1):
                text = request if isinstance(request, str) else json.dumps({"type": "request", "id": str(number), "method": request[0], "params": request[1]})
                try:
                    process.stdin.write(text.encode() + b"\n")
                    process.stdin.flush()
                except BrokenPipeError:
                    break
                if not self.wait(lines, None if isinstance(request, str) else str(number)):
                    break
            try:
                process.stdin.close()
            except BrokenPipeError:
                pass
            try:
                self.exit = process.wait(LIMIT)
            except subprocess.TimeoutExpired:
                process.kill()
                self.exit = "did not stop"
            while self.wait(lines, None):
                pass
            self.events.sort(key=lambda e: json.dumps(e, sort_keys=True))
            self.files = dict(self.read(pathlib.Path(home)))
            self.home = home

    @staticmethod
    def pump(process, lines):
        for line in process.stdout:
            lines.put(line)
        lines.put(None)

    def wait(self, lines, wanted):
        """Reads until the reply `wanted`, or until it is quiet. False once the program has closed its output."""
        while True:
            try:
                line = lines.get(timeout=LIMIT if wanted else QUIET)
            except queue.Empty:
                if wanted:
                    self.replies[wanted] = "no reply"
                return True
            if line is None:
                lines.put(None)
                return False
            message = json.loads(line)
            if message.get("type") != "response":
                self.events.append(message)
                continue
            self.replies[message.get("id")] = message
            if message.get("id") == wanted:
                return True

    @staticmethod
    def read(home):
        for path in sorted(home.rglob("*")):
            if path.is_file() and path.suffix != ".log":
                body = path.read_text(errors="replace")
                try:
                    body = json.loads(body)
                except ValueError:
                    pass
                yield str(path.relative_to(home)), [stat.filemode(path.stat().st_mode), body]

    def outcome(self):
        text = json.dumps({"replies": self.replies, "events": self.events, "files": self.files, "exit": self.exit})
        return json.loads(re.sub(r"\b1[789]\d{11}\b", "1700000000000", text.replace(self.home, "HOME").replace(os.path.dirname(self.program), "PROGRAMS")))


def differences(rust, again, blood, path=""):
    if type(rust) is not type(blood) and not (rust != again and isinstance(rust, (int, float)) and isinstance(blood, (int, float))):
        yield path, rust, blood
    elif isinstance(rust, dict):
        for key in sorted(set(rust) | set(blood)):
            where = f"{path}.{key}" if path else key
            if key not in rust or key not in blood:
                yield where, rust.get(key, "absent"), blood.get(key, "absent")
            else:
                other = again.get(key) if isinstance(again, dict) else None
                yield from differences(rust[key], rust[key] if other is None else other, blood[key], where)
    elif isinstance(rust, list):
        if len(rust) != len(blood):
            if not isinstance(again, list) or len(again) == len(rust):
                yield path, rust, blood
            return
        for i, (a, b) in enumerate(zip(rust, blood)):
            yield from differences(a, again[i] if isinstance(again, list) and i < len(again) else a, b, f"{path}[{i}]")
    elif path.endswith("Ms") and isinstance(rust, (int, float)) and abs(rust - blood) < 500:
        return
    elif rust == again and rust != blood:
        yield path, rust, blood


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust", type=os.path.abspath)
    parser.add_argument("blood", type=os.path.abspath)
    parser.add_argument("-v", action="store_true", help="name every scenario")
    parser.add_argument("--only", default="", help="run scenarios whose name contains this")
    options = parser.parse_args()
    failed = total = 0
    missing = []
    for name, requests in scenarios():
        if options.only not in name:
            continue
        rust, again, blood = (Run(p, requests).outcome() for p in (options.rust, options.rust, options.blood))
        found = list(differences(rust, again, blood))
        total += 1
        if any("Unknown core method" in str(b) and "Unknown core method" not in str(a) for _, a, b in found):
            missing.append(name)
            failed += 1
            continue
        failed += bool(found)
        if options.v or found:
            print(f"{'differs' if found else 'same'}: {name}", flush=True)
        for path, a, b in found[:10]:
            print(f"  {path}\n    rust  {json.dumps(a)[:300]}\n    blood {json.dumps(b)[:300]}")
    if missing:
        print(f"{len(missing)} methods Blood does not know yet: {', '.join(missing)}")
    print(f"{total} scenarios, {failed} differ")
    sys.exit(failed > 0)


main()
