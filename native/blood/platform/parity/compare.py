#!/usr/bin/env python3
"""Runs random media scripts through the Rust and Blood parity programs and compares every answer.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--rounds N]
"""
import argparse
import json
import random
import struct
import subprocess
import sys
from collections import Counter

H264, H265, AV1, OTHER = 0, 1, 2, 3
# A real x265 keyframe.
X265 = [bytes.fromhex(unit) for unit in (
    "40010c02ffff01600000030090000003000003001e00009598acc048",
    "42010201600000030090000003000003001e80000160000003009000000300000300a0208105965662b349265780b4040000"
    "030004000003007820",
    "4401c172b42240",
    "2801af0860f92a5cfffbcfe562e8",
)]
SHORTCUTS = ("toggleStats", "togglePointerLock", "toggleFullscreen", "stopStream", "toggleAntiAfk", "screenshot", "toggleRecording", "saveClip")


class Bits:
    def __init__(self):
        self.text = ""

    def put(self, value, count):
        self.text += format(value, "b").zfill(count)[-count:] if count else ""

    def golomb(self, value):
        self.put(value + 1, 2 * (value + 1).bit_length() - 1)

    def bytes(self, stop=True):
        text = self.text + ("1" if stop else "")
        text += "0" * (-len(text) % 8)
        return bytes(int(text[at:at + 8], 2) for at in range(0, len(text), 8))


def escaped(payload):
    out, zeroes = bytearray(), 0
    for byte in payload:
        if zeroes == 2 and byte <= 3:
            out.append(3)
            zeroes = 0
        out.append(byte)
        zeroes = zeroes + 1 if byte == 0 else 0
    return bytes(out)


def noise(rng, most=40):
    return bytes(rng.choice([0, 0, 1, 3, 0x80, 0xFF, rng.randrange(256)]) for _ in range(rng.randint(0, most)))


def hevc_sps(rng):
    bits = Bits()
    layers = rng.choice([0, 0, 0, 1, 2, 6, 7])
    for value, count in ((0, 4), (layers, 3), (rng.randrange(2), 1), (rng.randrange(256), 8), (rng.getrandbits(32), 32),
                         (rng.choice([0, rng.getrandbits(48)]), 48), (rng.choice([90, 120, 153, 186]), 8)):
        bits.put(value, count)
    described = [(rng.randrange(2), rng.randrange(2)) for _ in range(layers)]
    for profile, level in described:
        bits.put(profile << 1 | level, 2)
    if layers:
        bits.put(0, (8 - layers) * 2)
    for profile, level in described:
        bits.put(rng.getrandbits(88), 88 * profile)
        bits.put(rng.getrandbits(8), 8 * level)
    chroma = rng.choice([0, 1, 1, 2, 3, rng.randrange(300)])
    bits.golomb(rng.randrange(16))
    bits.golomb(chroma)
    if chroma == 3:
        bits.put(rng.randrange(2), 1)
    bits.golomb(rng.choice([1280, 1920, 3840]))
    bits.golomb(rng.choice([720, 1080, 2160]))
    window = rng.randrange(2)
    bits.put(window, 1)
    for _ in range(4 * window):
        bits.golomb(rng.randrange(9))
    bits.golomb(rng.choice([0, 0, 2, 4, rng.randrange(300)]))
    bits.golomb(rng.choice([0, 0, 2, 4, rng.randrange(300)]))
    return b"\x42\x01" + escaped(bits.bytes())


def av1_sequence(rng):
    bits = Bits()
    flag = lambda: rng.randrange(2)
    profile = rng.choice([0, 0, 1, 2])
    reduced = int(rng.random() < 0.15)
    bits.put(profile, 3)
    bits.put(1 if reduced and rng.random() < 0.9 else 0, 1)
    bits.put(reduced, 1)
    if reduced:
        bits.put(rng.randrange(32), 5)
    else:
        delay_bits, timing = 0, flag()
        bits.put(timing, 1)
        if timing:
            bits.put(rng.getrandbits(64), 64)
            equal = flag()
            bits.put(equal, 1)
            if equal:
                bits.golomb(rng.randrange(40))
            model = flag()
            bits.put(model, 1)
            if model:
                delay_bits = rng.randint(1, 32)
                bits.put(delay_bits - 1, 5)
                bits.put(rng.getrandbits(42), 42)
        display = flag()
        bits.put(display, 1)
        points = rng.choice([1, 1, 2, 5])
        bits.put(points - 1, 5)
        for _ in range(points):
            bits.put(rng.getrandbits(12), 12)
            level = rng.randrange(32)
            bits.put(level, 5)
            if level > 7:
                bits.put(flag(), 1)
            if delay_bits:
                present = flag()
                bits.put(present, 1)
                bits.put(rng.getrandbits(2 * delay_bits + 1), (2 * delay_bits + 1) * present)
            if display:
                present = flag()
                bits.put(present, 1)
                bits.put(rng.getrandbits(4), 4 * present)
    width, height = rng.randint(1, 16), rng.randint(1, 16)
    bits.put(width - 1, 4)
    bits.put(height - 1, 4)
    bits.put(rng.getrandbits(width + height), width + height)
    if not reduced:
        ids = flag()
        bits.put(ids, 1)
        bits.put(rng.getrandbits(7), 7 * ids)
    bits.put(rng.getrandbits(3), 3)
    if not reduced:
        bits.put(rng.getrandbits(4), 4)
        order = flag()
        bits.put(order, 1)
        bits.put(rng.getrandbits(2), 2 * order)
        choose = flag()
        bits.put(choose, 1)
        tools = 1
        if not choose:
            tools = flag()
            bits.put(tools, 1)
        if tools:
            choose = flag()
            bits.put(choose, 1)
            if not choose:
                bits.put(flag(), 1)
        bits.put(rng.getrandbits(3), 3 * order)
    bits.put(rng.getrandbits(3), 3)
    high = flag()
    bits.put(high, 1)
    twelve = 0
    if high and profile == 2:
        twelve = flag()
        bits.put(twelve, 1)
    mono = 0
    if profile != 1:
        mono = int(rng.random() < 0.2)
        bits.put(mono, 1)
    described = flag()
    bits.put(described, 1)
    srgb = described and rng.random() < 0.3
    if described:
        bits.put(0x010D00 if srgb else rng.choice([0x010101, 0x091009, rng.getrandbits(24)]), 24)
    if mono:
        bits.put(flag(), 1)
    else:
        both = profile == 0
        if not srgb:
            bits.put(flag(), 1)
            if profile == 2 and twelve:
                across = flag()
                bits.put(across, 1)
                if across:
                    down = flag()
                    bits.put(down, 1)
                    both = down
        if both and not srgb:
            bits.put(rng.randrange(4), 2)
        bits.put(flag(), 1)
    bits.put(flag(), 1)
    return obu(rng, 1, bits.bytes())


def obu(rng, kind, payload):
    extension = rng.random() < 0.2
    size, length = len(payload), bytearray()
    while True:
        length.append(size & 0x7F | (0x80 if size > 0x7F else 0))
        size >>= 7
        if not size:
            break
    return bytes([kind << 3 | extension << 2 | 2]) + (b"\x20" if extension else b"") + bytes(length) + payload


def annex_b(rng, units):
    return b"".join(rng.choice([b"\0\0\0\1", b"\0\0\0\1", b"\0\0\1"]) + unit for unit in units)


def h264_sets(rng):
    sequence = b"\x67" + escaped(bytes([rng.choice([66, 77, 100, 110, 122, 244]), 0, rng.choice([31, 40, 51])]) + golomb(rng.randrange(40)) + noise(rng, 12))
    picture = bytes([rng.choice([0x68, 0x28])]) + escaped(golomb(rng.randrange(300)) + noise(rng, 6))
    return [sequence, picture]


def golomb(value):
    bits = Bits()
    bits.golomb(value)
    return bits.bytes()


def picture_unit(rng, codec, keyframe):
    body = escaped(noise(rng) + b"\x80")
    if codec == H264:
        return bytes([0x65 if keyframe else 0x41]) + body
    return bytes([0x26 if keyframe else 0x02, 1]) + body


def access_unit(rng, codec, keyframe):
    """A frame such as the game server sends: parameter sets come with every keyframe."""
    if codec == AV1:
        body = obu(rng, 6, noise(rng, 200))
        return obu(rng, 2, b"") + (av1_sequence(rng) if keyframe else b"") + body
    if codec == H264:
        units = h264_sets(rng) if keyframe else []
    else:
        units = [X265[0], rng.choice([X265[1], hevc_sps(rng)]), X265[2]] if keyframe else []
    units += [X265[3] if codec == H265 and keyframe and rng.random() < 0.3 else picture_unit(rng, codec, keyframe) for _ in range(rng.choice([1, 1, 1, 3]))]
    return annex_b(rng, units)


def damaged(rng, data):
    data = bytearray(data)
    for _ in range(rng.randint(0, 3)):
        roll = rng.random()
        if not data:
            break
        if roll < 0.5:
            data[rng.randrange(len(data))] = rng.choice([0, 1, 3, 0x80, 0xFF, rng.randrange(256)])
        elif roll < 0.75:
            del data[rng.randrange(len(data)):]
        else:
            at = rng.randrange(len(data))
            data[at:at] = noise(rng, 5)
    return bytes(data)


def word(data):
    return data.hex() or "-"


def media(rng, lines, codec, count):
    """A stream's frames, with the timestamp steps, late frames, wraps and gaps a real one can have."""
    keep = rng.random()
    video = rng.choice([0, 90_000, 2**32 - 200_000, 2**32 + 5, rng.getrandbits(32)])
    sound = rng.choice([0, 48_000, 2**32 - 100_000, rng.getrandbits(32)])
    wide = rng.random() < 0.15
    channels = rng.choice([2, 2, 2, 1, 6])
    step = rng.choice([375, 750, 1500, 3000, 1501, 90_000, 400_000, 6 * 90_000])
    arrival = rng.randrange(3000)
    for index in range(count):
        arrival += rng.choice([0, 4, 8, 16, 17, 33])
        odd = rng.random() if keep < 0.5 else 1
        if rng.random() < 0.45:
            sound += rng.choice([960, 960, 960, 480, 240, 0])
            stamp = max(sound - 5000, 0) if odd < 0.02 else sound
            stamp = stamp if wide else stamp % 2**32
            codec_word = 4 + (channels if odd > 0.03 else rng.randrange(8))
            lines.append(f"frame {arrival} {codec_word} {stamp} {rng.choice([48_000] * 60 + [0, 44_100])} {rng.randrange(2)} "
                         f"{int(odd > 0.01)} {word(noise(rng, 90) if odd > 0.05 else b'')}")
            continue
        keyframe = index == 0 or rng.random() < 0.12
        video += step if rng.random() < 0.95 else rng.choice([0, 1, step * 20])
        stamp = rng.choice([max(video - 9000, 0), video + 2**31, 0]) if odd < 0.02 else video
        data = access_unit(rng, codec, keyframe)
        if odd < 0.04:
            data = damaged(rng, data)
        codec_word = codec if odd > 0.01 else rng.randrange(4)
        lines.append(f"frame {arrival} {codec_word} {stamp if wide else stamp % 2**32} {rng.choice([90_000] * 60 + [0, 60_000])} "
                     f"{int(keyframe)} {int(odd > 0.03 or index == 0)} {word(data)}")


def size(rng):
    return rng.choice(["1920 1080", "3840 2160", "1280 720", "1 1", "0 0", "70000 40000"])


def chord(rng):
    parts = [rng.choice(["Ctrl", "Control", "Shift", "Alt", "Meta", "Cmd", "ctrl", " Shift ", "Option", "Super", "Win"])
             for _ in range(rng.randrange(4))]
    parts.append(rng.choice(["F1", "F3", "f11", "F12", "F13", "F24", "F25", "G", "g", "0", "9", "Escape", "Esc", "Space", "Enter", "Tab",
                             "ArrowUp", "Up", "Left", "PageDown", "Home", "Insert", "Delete", "Backspace", "`", "-", "=", "[", "\\", ";",
                             ",", ".", "/", "", "é", "ß", "Ctrl", "Plus", "+", "Numpad1", "PrintScreen", "Pause", "CapsLock"]))
    return "+".join(parts)


def script(rng, rounds):
    lines = []
    for index in range(rounds):
        for _ in range(3):
            codec = rng.choice([H264, H265, AV1])
            media(rng, lines, codec, rng.choice([1, 5, 30, 120, 256, 257] if rng.random() < 0.9 else [0]))
            asked = codec if rng.random() < 0.95 else rng.randrange(3)
            lines.append(f"record {asked} {size(rng)} {rng.choice([0] * 12 + [1, 2])}")
        for _ in range(3):
            codec = rng.choice([H264, H265, AV1])
            media(rng, lines, codec, rng.choice([1, 20, 150, 400]))
            lines.append(f"clip {codec} {size(rng)} {rng.choice([1, 5, 15, 60])} {rng.choice([2_000, 20_000, 1 << 24, 1 << 24, 1 << 24, 1 << 24])} "
                         f"{rng.choice([0, 0, 0, 0, 0, 0, 1_000, 1 << 25])}")
        lines.append("sets-new")
        for _ in range(12):
            unit = access_unit(rng, H264, True)
            lines.append(f"sets-retain {word(unit if rng.random() < 0.6 else damaged(rng, unit))}")
        if index % 20 == 0:
            lines.append(f"sets-retain {word(bytes([0, 0, 1, 0x67, 100, 0, 40]) + b'x' * (65_524 + index // 20 * 6 + rng.randrange(6)))}")
        for _ in range(25):
            for name, codec in (("avc", H264), ("hevc", H265), ("av1", AV1)):
                unit = access_unit(rng, codec, rng.random() < 0.9)
                unit = unit if rng.random() < 0.6 else damaged(rng, unit)
                lines.append(f"{name} {word(unit)}")
                lines.append(f"picture {codec} {word(unit)}")
        lines.append(f"playout-new {2 * rng.randint(1, 6)}")
        for _ in range(30):
            roll = rng.random()
            if roll < 0.5:
                lines.append(f"playout-push {word(b''.join(struct.pack('<f', rng.uniform(-1, 1)) for _ in range(rng.randrange(16))))}")
            elif roll < 0.95:
                lines.append(f"playout-fill {rng.randrange(10)}")
            else:
                lines.append("playout-clear")
        lines.append(f"queue-new {rng.choice([1, 2, 2, 5, 60])}")
        for step in range(150):
            roll = rng.random()
            if roll < 0.55:
                lines.append(f"queue-push {step} {int(rng.random() < 0.15)} {int(rng.random() < 0.95)}")
            elif roll < 0.85:
                lines.append("queue-pop")
            elif roll < 0.95:
                lines.append(f"queue-submit {rng.randint(1, 12)}")
            else:
                lines.append(rng.choice(["queue-clear", "queue-hold"]))
        lines += ["queue-close", "queue-push 1 1 1", "queue-pop", "queue-submit 1"]
        for _ in range(20):
            lines.append(f"chord {word(chord(rng).encode())}")
        settings = {name: rng.choice([chord(rng), "", 5, None]) for name in SHORTCUTS if rng.random() < 0.6}
        lines.append(f"bindings {word(json.dumps(settings).encode())}")
    return lines


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--rounds", type=int, default=60)
    options = parser.parse_args()
    lines = script(random.Random(options.seed), options.rounds)
    data = "".join(line + "\n" for line in lines).encode()
    answers = []
    for program in (options.rust, options.blood):
        run = subprocess.run([program], input=data, capture_output=True)
        if run.returncode != 0:
            sys.exit(f"{program} exited {run.returncode}: {run.stderr.decode()[-2000:]}")
        answers.append(run.stdout.decode().split("\n")[:-1])
    rust, blood = answers
    if not len(rust) == len(blood) == len(lines):
        sys.exit(f"{len(lines)} operations, {len(rust)} Rust answers, {len(blood)} Blood answers")
    kinds = {}
    for number, (line, expected, actual) in enumerate(zip(lines, rust, blood)):
        if expected != actual:
            at = next((i for i, pair in enumerate(zip(expected, actual)) if pair[0] != pair[1]), min(len(expected), len(actual)))
            sys.exit(f"operation {number} differs at character {at}\n  {line[:300]}\n  rust  {expected[:60]} .. {expected[max(at - 40, 0):at + 200]}"
                     f"\n  blood {actual[:60]} .. {actual[max(at - 40, 0):at + 200]}")
        kinds.setdefault(line.split(" ")[0], Counter())[kind(line, expected)] += 1
    unseen = [f"{name}: {answer}" for name, answer in REACHED if not kinds[name][answer]]
    for name, seen in kinds.items():
        print(f"{name}: {sum(seen.values())} equal; " + ", ".join(f"{answer} {count}" for answer, count in seen.most_common(14)))
    if unseen:
        sys.exit("the script never reached " + "; ".join(unseen))


def kind(line, answer):
    """The part of an answer that says which path it took."""
    name, words = line.split(" ")[0], answer.split(" ")
    if name == "record":
        return f"ok {words[3]}" if words[0] == "ok" else answer
    if name == "clip":
        return words[0] if words[0] != "error" else "error " + " ".join(word for word in words[1:] if not word[0].isdigit())
    if name in ("avc", "hevc", "av1"):
        return answer if words[0] == "error" else "record" if words[0] != "-" else "no record"
    if name == "sets-retain":
        return " ".join(words[:-1])
    if name in ("queue-push", "queue-submit", "picture"):
        return answer
    return "none" if answer in ("none", "empty") else "answered"


REACHED = [
    ("record", "ok complete"), ("record", "ok discontinuity"), ("record", "error queue-overflow recording ended before a decodable video keyframe arrived"),
    ("clip", "ok"), ("clip", "not-ready"), ("sets-retain", "ok"),
    ("sets-retain", "H.264 parameter set exceeds 64 KiB"), ("sets-retain", "invalid H.264 parameter-set identifier"),
    ("avc", "record"), ("avc", "no record"), ("hevc", "record"), ("hevc", "no record"), ("av1", "record"),
    ("picture", "true"), ("picture", "false"), ("queue-push", "0 false"), ("queue-push", "1 true"), ("queue-push", "1 false"),
    ("queue-push", "closed"), ("queue-submit", "true"), ("queue-submit", "false"),
    ("chord", "none"), ("chord", "answered"),
]

main()
