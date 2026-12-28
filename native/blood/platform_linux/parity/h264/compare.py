#!/usr/bin/env python3
"""Runs H.264 streams through the Rust and Blood parity programs and compares every line.

The streams are the cros-codecs test streams, streams encoded here by ffmpeg with libx264, damaged copies
of both, and synthetic slice headers for what those lack: long-term references, reordering, gaps.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--damaged N] [--synthetic N]
"""
import argparse
import collections
import random
import re
import struct
import subprocess
import sys
from pathlib import Path

VENDORED = Path(__file__).resolve().parents[4] / "opennow-streamer/vendor/cros-codecs-extended/src/codec/h264/test_data"
ENCODED = {
    "low delay": ("320x180", "bframes=0:ref=1:sliced-threads=1:slices=4", []),
    "many references": ("192x108", "bframes=3:ref=8:b-pyramid=normal:weightp=2:weightb=1", []),
    "temporal direct": ("176x144", "bframes=2:ref=4:direct=temporal:cabac=0", []),
    "fields": ("176x144", "tff=1:bframes=2:ref=4:weightp=0", []),
    "fields bottom first": ("208x160", "bff=1:bframes=3:ref=5:b-pyramid=strict:weightp=0", []),
    "fake interlaced": ("176x144", "fake-interlaced=1:bframes=1", []),
    "intra refresh": ("160x120", "intra-refresh=1:bframes=0:ref=3:keyint=20", []),
    "short groups": ("160x120", "keyint=5:min-keyint=1:bframes=2:open-gop=1:aud=1", []),
    "hrd": ("160x120", "nal-hrd=cbr:force-cfr=1", ["-b:v", "200k", "-maxrate", "200k", "-bufsize", "200k"]),
    "scaling lists": ("160x120", "cqm=jvt:8x8dct=1:bframes=2", []),
    "four two two": ("160x120", "bframes=2:ref=3", ["-pix_fmt", "yuv422p10le"]),
    "colours": ("146x98", "bframes=0:colorprim=bt709:transfer=bt709:colormatrix=bt709:fullrange=on:sar=4/3:chromaloc=2", []),
}


def encode(size, params, extra):
    command = ["ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"testsrc2=size={size}:rate=25", "-frames:v", "40", "-c:v", "libx264",
               "-threads", "1", "-x264-params", params, *extra, "-f", "h264", "-"]
    return subprocess.run(command, check=True, capture_output=True).stdout


class Bits:
    def __init__(self):
        self.text = ""

    def u(self, width, value):
        self.text += format(value, f"0{width}b") if width else ""
        return value

    def ue(self, value):
        digits = format(value + 1, "b")
        self.text += "0" * (len(digits) - 1) + digits
        return value

    def se(self, value):
        self.ue(2 * value - 1 if value > 0 else -2 * value)
        return value

    def unit(self, header, tail=b""):
        text = self.text + "1"
        text += "0" * (-len(text) % 8)
        body = bytes(int(text[i:i + 8], 2) for i in range(0, len(text), 8)) + tail
        return b"\0\0\0\x01" + bytes([header]) + re.sub(rb"\0\0(?=[\0-\x03])", b"\0\0\x03", body)


class Synthetic:
    """A stream of parameter sets and slice headers with every element in play. Slice data is noise: neither
    decoder reads it."""

    def __init__(self, rng):
        self.rng, self.out = rng, []
        self.chance = lambda odds: int(rng.random() < odds)
        # Most guesses at a picture number name none and end the decode, so most streams make few.
        self.guesses = rng.choice([1, 0.1, 0.1, 0.02])
        self.sps()
        self.pps()
        frame_num, order, since_idr = 0, 0, 0
        for picture in range(rng.randint(8, 40)):
            idr = picture == 0 or self.chance(0.04)
            if idr:
                frame_num, order, since_idr = 0, 0, 0
            elif self.chance(0.03):
                frame_num += rng.randint(1, 5)
            is_reference = idr or self.chance(0.8 if self.refs else 0)
            order = since_idr * 2 + rng.choice([0, 0, 0, 4, -2, 6]) if not idr else 0
            fields = self.chance(0.6) if self.interlaced else 0
            bottom = self.chance(0.3)
            for part in range(2 if fields and not self.chance(0.02) else 1):
                kind = 2 if idr and part == 0 else rng.choice([0, 0, 0, 1, 1, 2])
                clear = self.slices(idr and part == 0, is_reference, frame_num, max(order, 0) + part, fields, bottom ^ part, kind)
                if clear:
                    frame_num, since_idr = 0, 0
            since_idr += 1
            if is_reference:
                frame_num += 1
        self.stream = b"".join(self.out)

    def scaling(self, b, count):
        for i in range(count):
            if b.u(1, self.chance(0.4)):
                last, step = 8, 8
                for _ in range(16 if i < 6 else 64):
                    if step:
                        delta = self.rng.choice([0, 1, 2, -1, 5, -last if self.chance(0.1) else 3])
                        b.se(delta)
                        step = (last + delta) % 256
                    last = step or last

    def sps(self):
        rng, b = self.rng, Bits()
        high = self.chance(0.5)
        b.u(8, rng.choice([100, 100, 110, 122, 244]) if high else rng.choice([66, 77, 88]))
        b.u(8, rng.choice([0xC0, 0xC0, 0xC0, 0x40, 0xD0, 0]))
        b.u(8, rng.choice([9, 10, 11, 13, 21, 30, 31, 40, 41, 51, 52]))
        b.ue(0)
        self.chroma, self.planes = 1, 0
        if high:
            self.chroma = b.ue(rng.choice([1, 1, 1, 0, 2, 3]))
            if self.chroma == 3:
                self.planes = b.u(1, self.chance(0.3))
            b.ue(rng.choice([0, 0, 2]))
            b.ue(rng.choice([0, 0, 2]))
            b.u(1, 0)
            if b.u(1, self.chance(0.3)):
                self.scaling(b, 12 if self.chroma == 3 else 8)
        self.frame_bits = 4 + b.ue(rng.choice([0, 0, 1, 4]))
        self.order_type = b.ue(rng.choice([0, 0, 1, 1, 2]))
        if self.order_type == 0:
            self.order_bits = 4 + b.ue(rng.choice([0, 1, 4]))
        elif self.order_type == 1:
            self.no_deltas = b.u(1, self.chance(0.3))
            b.se(rng.randint(-3, 3))
            b.se(rng.randint(-2, 2))
            for _ in range(b.ue(rng.randint(0, 4))):
                b.se(rng.randint(-3, 6))
        self.refs = b.ue(rng.choice([1, 2, 3, 4, 4, 5, 8, 16]))
        b.u(1, self.chance(0.5))
        b.ue(rng.randint(3, 40))
        b.ue(rng.randint(3, 40))
        self.interlaced = 1 - b.u(1, self.chance(0.5))
        if self.interlaced:
            b.u(1, self.chance(0.5))
        b.u(1, 1)
        if b.u(1, self.chance(0.3)):
            for _ in range(4):
                b.ue(rng.randint(0, 6))
        if b.u(1, self.chance(0.5)):
            b.u(8, 0)
            if b.u(1, self.chance(0.7)):
                b.u(1, 1)
                for _ in range(4):
                    b.ue(rng.randint(0, 16))
                b.ue(rng.randint(0, 3))
                b.ue(rng.randint(0, 16))
        self.out.append(b.unit(0x67))

    def pps(self):
        rng, b = self.rng, Bits()
        b.ue(0)
        b.ue(0)
        self.cabac = b.u(1, self.chance(0.5))
        self.order_present = b.u(1, self.chance(0.5))
        b.ue(0)
        self.active = b.ue(rng.choice([0, 1, 2, 5])), b.ue(rng.choice([0, 0, 1, 3]))
        self.weighted = b.u(1, self.chance(0.4)), b.u(2, rng.choice([0, 1, 1, 2]))
        for _ in range(3):
            b.se(rng.randint(-5, 5))
        self.deblocking = b.u(1, self.chance(0.5))
        b.u(1, self.chance(0.5))
        self.redundant = b.u(1, self.chance(0.1))
        if self.chance(0.5):
            wide = b.u(1, self.chance(0.5))
            if b.u(1, self.chance(0.3)):
                self.scaling(b, 6 + wide * (6 if self.chroma == 3 else 2))
            b.se(rng.randint(-5, 5))
        self.out.append(b.unit(0x68))

    def slices(self, idr, is_reference, frame_num, order, field, bottom, kind):
        """One picture. Says whether it cleared every reference."""
        rng, clear = self.rng, 0
        marking = Bits()
        if idr:
            marking.u(1, self.chance(0.1))
            marking.u(1, self.chance(0.3))
        elif is_reference and marking.u(1, self.chance(0.3 * self.guesses ** 0.5)):
            for _ in range(rng.randint(1, 3)):
                op = marking.ue(rng.choice([1, 1, 2, 3, 3, 4, 4, 6, 6, 5 if self.chance(0.3) else 1]))
                clear |= op == 5
                if op in (1, 3):
                    marking.ue(rng.choice([0, 0, 1, 1, 2, 3]))
                if op == 2:
                    marking.ue(rng.randint(0, 2))
                if op in (3, 6):
                    marking.ue(rng.randint(0, 2))
                if op == 4:
                    marking.ue(rng.randint(0, 4))
            marking.ue(0)
        wrapped, order_delta = frame_num % (1 << self.frame_bits), rng.randint(-2, 2)
        for first in [0] + [rng.randint(1, 15) for _ in range(rng.choice([0, 0, 0, 1, 3]))]:
            b = Bits()
            b.ue(first)
            b.ue(kind + rng.choice([0, 5]))
            b.ue(0)
            if self.planes:
                b.u(2, 0)
            b.u(self.frame_bits, wrapped)
            if self.interlaced and b.u(1, field):
                b.u(1, bottom)
            if idr:
                b.ue(0)
            if self.order_type == 0:
                b.u(self.order_bits, order % (1 << self.order_bits))
            if self.order_type == 0 and self.order_present and not field:
                b.se(order_delta)
            if self.order_type == 1 and not self.no_deltas:
                b.se(order_delta)
                if self.order_present and not field:
                    b.se(-order_delta)
            if self.redundant:
                b.ue(0)
            if kind == 1:
                b.u(1, self.chance(0.5))
            active = list(self.active)
            if kind < 2:
                if b.u(1, self.chance(0.4)):
                    for i in range(kind + 1):
                        active[i] = b.ue(rng.choice([0, 1, 2, 4, 15]))
                for _ in range(kind + 1):
                    if b.u(1, self.chance(0.3 * self.guesses)):
                        for _ in range(rng.randint(1, 3)):
                            b.ue(rng.choice([0, 0, 0, 1, 2]))
                            b.ue(rng.choice([0, 0, 1, 2]))
                        b.ue(3)
                if (self.weighted[0] if kind == 0 else self.weighted[1] == 1):
                    b.ue(rng.randint(0, 7))
                    if self.chroma and not self.planes:
                        b.ue(rng.randint(0, 7))
                    for i in range(kind + 1):
                        for _ in range(active[i] + 1):
                            for size in [2] + [4] * (self.chroma and not self.planes):
                                if b.u(1, self.chance(0.3)):
                                    for _ in range(size):
                                        b.se(rng.choice([0, 1, -1, 64, -64, 127, -128]))
            if is_reference or idr:
                b.text += marking.text
            if self.cabac and kind < 2:
                b.ue(rng.randint(0, 2))
            b.se(rng.randint(-10, 10))
            if self.deblocking and b.ue(rng.randint(0, 2)) != 1:
                b.se(rng.randint(-6, 6))
                b.se(rng.randint(-6, 6))
            self.out.append(b.unit((0x65 if idr else 0x41 if is_reference else 0x01), rng.randbytes(rng.randint(8, 40))))
        return clear


def units(stream):
    """The stream cut in front of every start code."""
    starts = [match.start() for match in re.finditer(rb"\0?\0\0\x01", stream)]
    return [stream[a:b] for a, b in zip(starts, starts[1:] + [len(stream)])]


def damage(rng, stream):
    cut = units(stream)
    at = rng.randrange(max(1, len(cut) - 40)) if rng.random() < 0.3 else 0
    heads = [unit for unit in cut if unit.lstrip(b"\0")[1] & 31 in (7, 8)][:2]
    cut = (heads if at else []) + cut[at:at + rng.randint(4, 60)]
    for _ in range(rng.choice([1, 1, 1, 2, 3, 6])):
        i = rng.randrange(len(cut))
        unit = bytearray(cut[i])
        roll = rng.random()
        if roll < 0.55:
            low = min(3, len(unit) - 1)
            at = rng.randrange(low, min(len(unit), low + rng.choice([4, 10, 40])))
            unit[at] = unit[at] ^ 1 << rng.randrange(8) if rng.random() < 0.7 else rng.choice([0, 1, 0xFF, rng.randrange(256)])
            cut[i] = bytes(unit)
        elif roll < 0.75:
            if len(cut) > 1:
                del cut[i]
        elif roll < 0.83:
            cut[i] = bytes(unit[:rng.randint(5, max(5, len(unit)))])
        elif roll < 0.9:
            cut.insert(rng.randrange(len(cut) + 1), cut[i])
        else:
            j = rng.randrange(len(cut))
            cut[i], cut[j] = cut[j], cut[i]
    return b"".join(cut)


def run(program, data):
    done = subprocess.run(program, input=data, capture_output=True)
    if done.returncode != 0:
        sys.exit(f"{program[0]} exited {done.returncode}: {done.stderr.decode()[-2000:]}")
    return [[part.split("\n")[:-1] for part in re.split(r"^(?:parse|decode)\n", stream, flags=re.M)[1:]]
            for stream in re.split(r"^stream \d+\n", done.stdout.decode(), flags=re.M)[1:]]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--damaged", type=int, default=4000)
    parser.add_argument("--synthetic", type=int, default=4000)
    parser.add_argument("--keep", help="write the first stream that differs here")
    options = parser.parse_args()
    streams = [(path.name, path.read_bytes()) for path in sorted(VENDORED.glob("*.h264"))]
    streams += [(name, encode(*how)) for name, how in ENCODED.items()]
    rng = random.Random(options.seed)
    whole = len(streams)
    for number in range(options.damaged):
        name, stream = rng.choice(streams[:whole])
        streams.append((f"damaged {number} of {name}", damage(rng, stream)))
    streams += [(f"synthetic {number}", Synthetic(rng).stream) for number in range(options.synthetic)]
    lines, kinds, errors, panics, different = collections.Counter(), collections.Counter(), collections.Counter(), collections.Counter(), []
    for first in range(0, len(streams), 200):
        batch = streams[first:first + 200]
        data = b"".join(struct.pack("<I", len(stream)) + stream for _, stream in batch)
        rust, blood = run([options.rust], data), run([options.blood, "h264"], data)
        if not len(rust) == len(blood) == len(batch):
            sys.exit(f"{len(batch)} streams, {len(rust)} Rust answers, {len(blood)} Blood answers")
        for (name, stream), expected, actual in zip(batch, rust, blood):
            for step, want, got in zip(("parse", "decode"), expected, actual):
                if want[-1:] == ["panic"]:
                    # The session turns a Rust panic into a decode error; the port has to report one there.
                    panics[step] += 1
                    want.pop()
                    if not (len(got) > len(want) and got[len(want)].startswith(("refused ", "failed "))):
                        different.append((name, stream, step, len(want), "panic", got[len(want):len(want) + 1]))
                    got = got[:len(want)]
                at = next((i for i, pair in enumerate(zip(want, got)) if pair[0] != pair[1]), min(len(want), len(got)))
                if at < max(len(want), len(got)):
                    different.append((name, stream, step, at, want[at:at + 1], got[at:at + 1]))
                for line in want:
                    word, _, rest = line.partition(" ")
                    if word == "slice":
                        kinds["long-term reference"] += ":2:" in re.sub(r"\d+:-?\d+:(\d):", r":\1:", rest)
                        kinds["both lists"] += "l0  " not in line and not line.endswith("l1 ")
                    lines[f"{step} {word}"] += 1
                    if word in ("refused", "failed", "lost", "end"):
                        errors[f"{word} {re.sub(r'[0-9]+', 'N', rest)[:110]}"] += 1
    for name, total in sorted(lines.items()):
        print(f"{name}: {total} lines")
    print(f"slices with: {dict(kinds)}")
    for name, total in errors.most_common():
        print(f"  {total:6} {name}")
    print(f"{whole} whole and {options.damaged} damaged streams, {options.synthetic} synthetic, Rust panics: {dict(panics)}")
    if different:
        name, stream, *_ = different[0]
        if options.keep:
            Path(options.keep).write_bytes(stream)
        for name, _, step, at, want, got in different[:12]:
            print(f"{name}: {step} line {at} differs\n  rust  {str(want)[:700]}\n  blood {str(got)[:700]}")
        sys.exit(f"{len(different)} differences")
    print("no difference")


if __name__ == "__main__":
    main()
