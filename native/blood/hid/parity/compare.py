#!/usr/bin/env python3
"""Runs random HID scripts through the Rust and Blood parity programs and compares every answer.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--worlds N] [--steps N]
"""
import argparse
import random
import re
import struct
import subprocess
import sys
from pathlib import Path

RUST = Path(__file__).resolve().parents[3] / "opennow-streamer/crates/opennow-streamer-hid/src"
STICK = bytes.fromhex("05010904a1010509190129081500250175019508810205010930150026ff00750895018102"
                      "093915002507750495018142750495018103c0")
ALLOWED = [(0x044F, 0x0402), (0x046D, 0xC24F), (0x0738, 0xA221)]
PADS = [(0x054C, 0x05C4), (0x054C, 0x0CE6), (0x054C, 0x0DF2), (0x045E, 0x02EA)]

QUEUED = ["ok", "generic HID: StaleSource", "generic HID: UnknownInterface", "generic HID: Faulted", "generic HID: Unbound",
          "generic HID: Inactive", "generic HID: Overflow", "generic HID: InvalidPayload", "generic HID: InvalidOperation"]
REACHED = [(name, answer) for name in ("generic-submit", "generic-push") for answer in QUEUED] + [
    ("submit", answer) for answer in ("Admitted", "AdmittedInactive", "Unbound", "Faulted", "StaleSource", "Overflow")] + [
    ("generic-inventory", f"generic HID: {answer}") for answer in (
        "InvalidSlot", "InvalidIncarnation", "DuplicateSlot", "NotAllowlisted", "TooManyInterfaces", "UnknownInterface",
        "DuplicateInterface", "DescriptorTooLarge")]


def descriptors():
    """Every byte table in the Rust descriptor tests."""
    text = (RUST / "descriptor.rs").read_text()
    tables = [bytes(int(byte, 16) for byte in re.findall(r"0x([0-9a-f]{2})\b", body))
              for body in re.findall(r"const \w+: &\[u8\] = &\[(.*?)\];", text, re.S)]
    assert len(tables) == 4
    return tables + [STICK]


def hid_item(rng):
    kind, tag = rng.choice([(0, 8), (0, 8), (0, 9), (0, 10), (0, 11), (0, 12), (1, 0), (1, 1), (1, 2), (1, 7), (1, 8), (1, 9),
                            (1, 10), (1, 11), (2, 0), (2, 1), (2, 2), (rng.randrange(4), rng.randrange(16))])
    size = rng.choice([0, 1, 1, 1, 1, 2, 3])
    value = rng.choice([0, 1, 1, 2, 3, 4, 7, 8, 9, 0x39, 0x30, 0x42, 0x40, 0x0F, 0x7F, 0x80, 0xFF, rng.randrange(256)])
    rest = [rng.choice([0, 0, 0, 1, 0x80, 0xFF]) for _ in range((4 if size == 3 else size) - 1)]
    return bytes([tag << 4 | kind << 2 | size] + ([value] if size else []) + rest)


def descriptor(rng, known):
    data = bytearray(rng.choice(known))
    roll = rng.random()
    if roll < 0.2:
        body = b"".join(hid_item(rng) for _ in range(rng.randint(1, 12)))
        return bytes([5, 1, 9, 4, 0xA1, 1]) + body + b"\xc0"
    if roll < 0.7:
        for _ in range(rng.randint(1, 4)):
            data[rng.randrange(len(data))] = rng.choice([0, 1, 2, 8, 9, 0x39, 0x7F, 0x80, 0xFF, rng.randrange(256)])
    if roll > 0.9:
        at = rng.randrange(len(data))
        data[at:at] = hid_item(rng)
    return bytes(data[:rng.randrange(len(data))] if rng.random() < 0.05 else data)


def report_bytes(rng):
    if rng.random() < 0.7:
        return bytes(rng.randrange(256) for _ in range(3))
    size = rng.choice([0, 1, 2, 3, 4, 8, 12, 64, 255, 256, 257])
    return bytes([rng.choice([0, 1, 2, 7, 255])] + [rng.randrange(256)] * size)[:size]


class World:
    """Writes one script, tracking just enough to keep most operations meaningful."""

    def __init__(self, rng):
        self.rng, self.lines = rng, []
        self.next, self.claims, self.devices, self.opened, self.clock, self.request = 1, {}, {}, 0, 0, 10

    def say(self, *words):
        self.lines.append(" ".join(str(int(word)) if isinstance(word, bool) else str(word) for word in words))

    def fresh(self):
        self.next += 1
        return self.rng.choice([self.next] * 30 + [0, 1, 2 ** 53 - 1, 2 ** 53, 2 ** 64 - 1])

    def snapshot(self):
        rng = self.rng
        slot = rng.choice(list(self.claims) or [0]) if rng.random() < 0.95 else rng.choice([0, 1, 2, 3, 4, 255])
        incarnation = self.claims.get(slot, (1,))[0] if rng.random() < 0.95 else rng.choice([0, 1, 5, 2 ** 53])
        self.clock += rng.choice([0, 1, 999, 4000, 1000000, 2 ** 40])
        axis = lambda: rng.choice([0, 0, 1, 0x7FFF, 0x8000, 0xFFFF, rng.randrange(65536)])
        quiet = rng.random() < 0.3
        value = lambda make: 0 if quiet else make()
        words = [slot, incarnation, value(lambda: rng.randrange(65536)), value(lambda: rng.choice([0, 1, 255])),
                 value(lambda: rng.choice([0, 128]))] + [value(axis) for _ in range(4)] + [value(lambda: rng.randrange(2))]
        for _ in range(2):
            words += [value(lambda: rng.randrange(2)), axis(), axis()]
        return words + [self.clock]

    def claim_words(self):
        rng = self.rng
        if rng.random() < 0.2:
            self.claims = {}
        for slot in range(4):
            if rng.random() < 0.3:
                self.claims[slot] = (self.fresh(), *rng.choice(PADS))
        entries = [(slot, *claim) for slot, claim in self.claims.items()]
        if rng.random() < 0.2:
            entries.append((rng.choice([0, 1, 4, 255]), rng.choice([0, 1, self.next]), *PADS[0]))
        rng.shuffle(entries)
        words = [len(entries)]
        for entry in entries:
            words += [1, *entry]
        return words

    def device_words(self):
        rng = self.rng
        for slot in range(8):
            roll = rng.random()
            if roll < 0.15:
                self.devices.pop(slot, None)
            elif roll < 0.4:
                known = [STICK, STICK, STICK, b"", STICK[:6] + b"\x85\x01" + STICK[6:]]
                interfaces = [(number, rng.choice(known)) for number in rng.sample(range(5), rng.choice([1, 1, 2]))]
                self.devices[slot] = (self.fresh(), *rng.choice(ALLOWED), 256, interfaces)
        entries = list(self.devices.items())
        if rng.random() < 0.2:
            entries.append((rng.choice([0, 7, 8, 255]), (rng.choice([0, 9]), *rng.choice(ALLOWED + [(1, 2)]), 1,
                            rng.choice([[], [(255, b"")], [(1, b""), (1, b"")], [(1, b"\0" * 4097)]]))))
        words = [len(entries)]
        for slot, (incarnation, vendor, product, revision, interfaces) in entries:
            words += [slot, incarnation, vendor, product, revision, len(interfaces)]
            for number, data in interfaces:
                words += [number, data.hex()]
        return words

    def traffic(self):
        rng = self.rng
        slot = rng.choice(list(self.devices) or [0])
        known = self.devices.get(slot)
        incarnation = known[0] if known and rng.random() < 0.95 else rng.choice([0, 1, 7])
        interface = rng.choice(known[4])[0] if known and rng.random() < 0.95 else rng.randrange(256)
        operation, error = rng.choice([0] * 8 + [1, 2, 3, 4, 5]), rng.random() < 0.1
        data = b"" if error and rng.random() < 0.7 else report_bytes(rng)
        return [slot, incarnation, interface, operation, error, data.hex()]

    def step(self):
        rng = self.rng
        self.say(*rng.choices([
            lambda: ("inventory", *self.claim_words()), self.open, lambda: ("close", rng.randrange(self.opened + 1)),
            lambda: ("bind", rng.randint(1, 3)), lambda: ("unbind", rng.randint(1, 3)),
            lambda: ("admit", rng.choice([15, 15, rng.randrange(16)]), rng.choice([0] * 9 + [1])),
            lambda: ("active", rng.random() < 0.8), lambda: ("submit", *self.snapshot()), lambda: ("drain", rng.choice([0, 1, 8, 32, 80])),
            lambda: ("state",), lambda: ("session-reconcile",), lambda: ("session-adopt", *self.claim_words()),
            lambda: ("session-retire", rng.randrange(6)), lambda: ("session-build", *self.snapshot()),
            lambda: ("session-release", rng.randrange(6)),
            lambda: ("session-output", rng.randint(4, 11), bytes(rng.choice([5, 5, 5, 1, 4, rng.randrange(256)]) for _ in range(rng.choice([6, 6, 5, 32]))).hex()),
            lambda: ("generic-inventory", *self.device_words()), lambda: ("generic-submit", *self.traffic()),
            lambda: ("generic-push", *self.traffic()), lambda: ("generic-take",), lambda: ("generic-drain", rng.choice([0, 1, 4, 100])),
            lambda: ("generic-reconcile",), lambda: ("generic-capture", rng.random() < 0.7),
            lambda: ("generic-fault", rng.randrange(9), rng.choice([v[0] for v in self.devices.values()] or [1])),
            lambda: ("generic-sent", rng.choice([1, 2, 50])), self.response,
            lambda: ("generic-output", rng.choice([20, 21, 22, 23, 9]), rng.randrange(5), rng.choice([0, 0, 1, 2, 3, 5]), rng.choice(["00", "000001", "000000", "", "00" * 257])),
            lambda: ("generic-state",),
        ], [5, 2, 1, 3, 1, 5, 4, 30, 8, 8, 5, 1, 1, 10, 2, 4, 4, 20, 6, 4, 12, 10, 3, 1, 14, 10, 5, 8])[0]())

    def open(self):
        self.opened += 1
        return ("open",)

    def response(self):
        rng = self.rng
        return ("generic-response", rng.randint(10, 10 + min(self.next, 40)), rng.choice([1] * 9 + [0, 2]), rng.choice([20, 21, 22, 23, 24, 25, 9, 255]))


def script(rng, worlds, steps):
    known = descriptors()
    lines = []
    for _ in range(worlds * 20):
        lines.append(f"descriptor {descriptor(rng, known).hex()} {report_bytes(rng).hex()}")
        value = rng.choice([struct.unpack("<f", struct.pack("<f", rng.random()))[0], rng.uniform(-0.1, 1.1)])
        bits = struct.unpack("<I", struct.pack("<f", value))[0] if rng.random() < 0.95 else rng.randrange(2 ** 32)
        lines.append(f"touch {bits}")
    for _ in range(worlds):
        world = World(rng)
        world.say("new", rng.choice([5, 5, 5, 7, 4, 1]))
        world.say("inventory", *world.claim_words())
        world.say("generic-inventory", *world.device_words())
        for words in (("open",), ("bind", 1), ("active", 1), ("admit", 15, 0), ("session-reconcile",), ("generic-reconcile",), ("generic-sent", 50)):
            world.say(*words)
        for request in range(10, 18):
            world.say("generic-response", request, 1, request + 10)
        for _ in range(steps):
            if rng.random() < 0.01:
                words = rng.choice([("submit", *world.snapshot()), ("generic-submit", *world.traffic()), ("generic-push", *world.traffic())])
                world.say("active", 1)
                for _ in range(70):
                    world.say(*words)
            world.step()
        world.say("state")
        world.say("generic-state")
        lines += world.lines
    return lines


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--worlds", type=int, default=400)
    parser.add_argument("--steps", type=int, default=300)
    options = parser.parse_args()
    lines = script(random.Random(options.seed), options.worlds, options.steps)
    data = "".join(line + "\n" for line in lines).encode()
    answers = []
    for program in (options.rust, options.blood):
        run = subprocess.run([program], input=data, capture_output=True)
        if run.returncode != 0:
            sys.exit(f"{program} exited {run.returncode}: {run.stderr.decode()[-2000:]}")
        answers.append((run.stdout.decode().split("\n")[:-1], run.stderr.decode().split("\n")[:-1]))
    (rust, rust_log), (blood, blood_log) = answers
    if not len(rust) == len(blood) == len(lines):
        sys.exit(f"{len(lines)} operations, {len(rust)} Rust answers, {len(blood)} Blood answers")
    totals, distinct = {}, {}
    for number, (line, expected, actual) in enumerate(zip(lines, rust, blood)):
        name = line.split(" ")[0]
        totals[name] = totals.get(name, 0) + 1
        distinct.setdefault(name, set()).add(expected)
        if expected != actual:
            sys.exit(f"operation {number} differs\n  {line[:600]}\n  rust  {expected[:600]}\n  blood {actual[:600]}")
    unseen = [f"{name} {answer}" for name, answer in REACHED if answer not in distinct[name]]
    if unseen:
        sys.exit(f"the scripts never reached: {', '.join(unseen)}")
    for name, total in totals.items():
        print(f"{name}: {total} equal, {len(distinct[name])} distinct answers")
    if rust_log != blood_log:
        at = next((i for i, pair in enumerate(zip(rust_log, blood_log)) if pair[0] != pair[1]), min(len(rust_log), len(blood_log)))
        sys.exit(f"stderr differs at line {at}\n  rust  {rust_log[at:at + 1]}\n  blood {blood_log[at:at + 1]}")
    print(f"stderr: {len(rust_log)} equal lines")


main()
