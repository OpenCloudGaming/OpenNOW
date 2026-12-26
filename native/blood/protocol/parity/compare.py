#!/usr/bin/env python3
"""Compares the Rust and Blood parity programs on generated and malformed inputs.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--cases N]
"""
import argparse
import json
import random
import re
import subprocess
import sys

NUMBERS = ["0", "-0", "1", "-1", "7", "60", "65535", "65536", "4294967295", "4294967296", "-2147483648", "-2147483649",
           "9223372036854775807", "9223372036854775808", "-9223372036854775808", "-9223372036854775809",
           "18446744073709551615", "18446744073709551616", "1.0", "1.50", "0.1", "1e2", "1E+2", "1e-7", "1e16", "1e21",
           "1.5e300", "1e400", "-1e400", "1e-400", "0e999", "123456789.125", "01", "1.", ".5", "+1", "1e", "-", "NaN"]
STRINGS = ["", "a", "start", "stop", "log", "telemetry", "error", "keyframe-request", "tracking", "keyframe-pending",
           "embedded Linux decoder queue overflow", "Linux decoder device was lost", "https://private.example",
           "a b-c_d.e", "x" * 64, "x" * 65, "é", "\U0001f9ab", "a\nb", "a\u0000b", "\u001f", "\"\\/", "é" * 513,
           "USB Speakers — 音声"]
ESCAPED = [r'"\ud800"', r'"\uDFFF"', r'"\ud83e\uDDAB"', r'"a\ud83ex"', r'"\ud83e\n"', r'"\ud83e\u0041"', r'"\ud800\ud83e\uddab"', r'"\\ud800"',
           r'"\ud7ff\ue000"']
COMMAND = ["id", "type", "protocolVersion", "context", "paused", "muted", "enabled", "microphoneEnabled", "surface",
           "maxBitrateKbps", "reason", "recovery", "shortcuts", "host", "port", "payloadBase64", "outputPath", "future",
           "protocol_version"]
SURFACE = ["rect", "visible", "deviceScaleFactor", "windowHandle", "screenRect", "other"]
RECT = ["x", "y", "width", "height", "other"]
SUMMARY = ["id", "type", "event", "status", "code", "backend", "phase", "protocolVersion", "protocol", "paused", "fps",
           "width", "framesReceived", "media", "unit", "count", "sampleRate", "channels", "reason", "message",
           "decodeProgressStage", "transportFrameProgressStalled", "decodeTimings", "frameStageTimings"]
TIMINGS = ["epoch", "submissionsTotal", "outputsTotal", "inFlight", "assembledFramesTotal", "pendingDeliveries", "url"]
CONTEXT = ["session", "settings", "shortcuts", "nvstVideo", "future"]
SESSION = ["sessionId", "subSessionId", "serverIp", "mediaConnectionInfo", "connectionInfo", "iceServers"]
CONNECTION = ["ip", "port", "usage", "protocol", "appLevelProtocol", "resourcePath", "extra"]
SETTINGS = ["replayBufferEnabled", "replayBufferSeconds", "replayBufferMemoryMiB", "audioOutputDevice", "fps"]


class Gen:
    def __init__(self, rng):
        self.rng = rng

    def scalar(self):
        rng = self.rng
        return rng.choice([lambda: rng.choice(NUMBERS[:-8]), lambda: rng.choice(NUMBERS), self.string, self.string,
                           lambda: rng.choice(["true", "false", "null"])])()

    def string(self):
        if self.rng.random() < 0.02:
            return self.rng.choice(ESCAPED)
        return json.dumps(self.rng.choice(STRINGS), ensure_ascii=self.rng.random() < 0.5)

    def any(self, depth=0):
        r = self.rng.random()
        if depth > 3 or r < 0.7:
            return self.scalar()
        if r < 0.85:
            return "[" + ",".join(self.any(depth + 1) for _ in range(self.rng.randint(0, 3))) + "]"
        return self.object({k: self.any for k in ["a", "b", "z", "type", "é"]}, 0.4, depth + 1)

    def object(self, fields, keep, depth=0):
        members = [f"{json.dumps(k)}:{make()}" for k, make in fields.items() if self.rng.random() < keep]
        if self.rng.random() < 0.3:
            self.rng.shuffle(members)
        if members and self.rng.random() < 0.02:
            members.append(self.rng.choice(members))
        return "{" + self.rng.choice([",", ", ", ",\n"]).join(members) + "}"

    def maybe(self, good, odds=0.93):
        return lambda: good() if self.rng.random() < odds else self.any()

    def pick(self, *texts):
        return self.maybe(lambda: self.rng.choice(texts))

    def fields(self, names, **known):
        return {k: known.get(k, self.any) for k in names}

    def rect(self):
        n = self.pick("-1", "0", "1920", "4294967295")
        return self.object(self.fields(RECT, x=n, y=n, width=self.pick("0", "1920"), height=self.pick("0", "1080")), 0.95)

    def surface(self):
        flag = self.pick("true", "false")
        return self.object(self.fields(SURFACE, rect=self.maybe(self.rect), visible=flag, screenRect=self.maybe(self.rect),
                                       deviceScaleFactor=self.pick("1", "1.25", "1.1", "2.0", "1e-50", "3.4e38", "16777217"),
                                       windowHandle=self.maybe(self.string)), 0.7)

    def command(self):
        flag = self.pick("true", "false", "null")
        text = self.maybe(self.string)
        rare = lambda make: lambda: make() if self.rng.random() < 0.5 else "null"
        return self.object(self.fields(
            COMMAND, id=text, type=text, protocolVersion=self.pick("8", "null"), paused=flag, muted=flag, enabled=flag,
            microphoneEnabled=flag, surface=rare(self.surface), maxBitrateKbps=self.pick("50000", "null"), reason=text,
            recovery=self.pick("true", "false"), host=text, port=self.pick("1", "65535", "null"), payloadBase64=text,
            outputPath=text), 0.9)

    def connection(self):
        n = self.pick("0", "443", "4294967295")
        text = self.maybe(self.string)
        return self.object(self.fields(CONNECTION, ip=text, port=n, usage=n, protocol=n, appLevelProtocol=n,
                                       resourcePath=text), 0.95)

    def session(self):
        text = self.maybe(self.string, 0.98)
        many = lambda: "[" + ",".join(self.connection() for _ in range(self.rng.randint(0, 2))) + "]"
        return self.object(self.fields(SESSION, sessionId=text, subSessionId=text, serverIp=text,
                                       mediaConnectionInfo=self.maybe(self.connection), connectionInfo=self.maybe(many)), 0.97)

    def context(self):
        return self.object(self.fields(CONTEXT, session=self.maybe(self.session, 0.99)), 0.97)

    def timings(self):
        return self.object(self.fields(TIMINGS), 0.7)

    def summary(self):
        return self.object(self.fields(
            SUMMARY, type=self.pick('"telemetry"', '"log"'), event=self.pick('"keyframe-request"', '"x"'),
            decodeTimings=self.maybe(self.timings), frameStageTimings=self.maybe(self.timings),
            transportFrameProgressStalled=self.pick("true", "false")), 0.6)

    def settings(self):
        n = self.maybe(lambda: self.rng.choice(NUMBERS[:-8]))
        return self.object(self.fields(SETTINGS, replayBufferEnabled=self.pick("true", "false"), replayBufferSeconds=n,
                                       replayBufferMemoryMiB=n, audioOutputDevice=self.maybe(self.string)), 0.8)

    def damaged(self, text):
        data = bytearray(text.encode())
        if data and self.rng.random() < 0.12:
            for _ in range(self.rng.randint(1, 3)):
                at = self.rng.randrange(len(data))
                self.rng.choice([lambda: data.pop(at), lambda: data.insert(at, self.rng.randrange(256)),
                                 lambda: data.__setitem__(at, self.rng.choice(b'"\\{}[],:0\x00\xff')),
                                 lambda: data.__delitem__(slice(at, None))])()
                if not data:
                    break
        return bytes(data)


NEGATIVE_ZERO = re.compile(r'"(?:x|y|width|height|protocolVersion|maxBitrateKbps|port)":-0(?![.\deE])')


def lone_surrogate(text):
    """Whether half a surrogate pair is written as an escape."""
    paired = re.sub(r"\\\\", "", text)
    paired = re.sub(r"\\u[dD][89abAB][0-9a-fA-F]{2}\\u[dD][c-fC-F][0-9a-fA-F]{2}", "", paired)
    return re.search(r"\\u[dD][89a-fA-F]", paired) is not None


def differs_by_design(operation, body):
    """The README's list: what Rust skips in a command's unknown members, `-0` in its integer ones, and
    20-digit rounding."""
    try:
        text = body.decode()
    except UnicodeDecodeError:
        return True
    if operation == "command" and (lone_surrogate(text) or NEGATIVE_ZERO.search(text)):
        return True
    return re.search(r"\d{20}", text) is not None


def cases(rng, count):
    gen = Gen(rng)
    makers = {"value": gen.any, "command": gen.command, "context": gen.context, "summary": gen.summary,
              "event": gen.any, "settings": gen.settings}
    for _ in range(count):
        for operation, make in makers.items():
            body = gen.damaged(make())
            if not differs_by_design(operation, body):
                yield operation, body
        yield "text", bytes(rng.choice((rng.randrange(128), rng.randrange(256))) for _ in range(rng.randint(0, 6)))
        yield "text", "".join(rng.choice(STRINGS) for _ in range(2)).encode()
    for depth in (126, 127, 128, 129):
        yield "value", b"[" * depth + b"]" * depth
    for size in (65535, 65536, 65537):
        yield "text", b"a" * size


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--cases", type=int, default=20000)
    options = parser.parse_args()
    requests = list(cases(random.Random(options.seed), options.cases))
    data = "".join(f"{operation} {body.hex()}\n" for operation, body in requests).encode()
    answers = []
    for program in (options.rust, options.blood):
        run = subprocess.run([program], input=data, capture_output=True)
        if run.returncode != 0:
            sys.exit(f"{program} exited {run.returncode}: {run.stderr.decode()[:2000]}")
        answers.append(run.stdout.decode().split("\n")[:-1])
    rust, blood = answers
    if not len(rust) == len(blood) == len(requests):
        sys.exit(f"{len(requests)} requests, {len(rust)} Rust answers, {len(blood)} Blood answers")
    totals, accepted, failures = {}, {}, {}
    for (operation, body), expected, actual in zip(requests, rust, blood):
        totals[operation] = totals.get(operation, 0) + 1
        accepted[operation] = accepted.get(operation, 0) + (expected != "refused")
        if expected != actual:
            failures.setdefault(operation, []).append((body, expected, actual))
    for operation, total in totals.items():
        equal = total - len(failures.get(operation, []))
        print(f"{operation}: {equal}/{total} equal, {accepted[operation]} accepted by Rust")
    for operation, found in failures.items():
        for body, expected, actual in sorted(found, key=lambda item: len(item[0]))[:6]:
            print(f"{operation} {body[:400]!r}\n  rust  {expected[:300]!r}\n  blood {actual[:300]!r}")
    sys.exit(1 if failures else 0)


main()
