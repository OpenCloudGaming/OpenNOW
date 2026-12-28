#!/usr/bin/env python3
"""Runs the same frames through the Rust and Blood frame producers and compares every answer, pixels included.

usage: cases.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--random N]
"""
import argparse
import collections
import itertools
import random
import subprocess
import sys

NV12, P010, NV24, P410, I420, BGRA8, RGBA8 = range(7)
SDR, PQ, HLG = range(3)
SAND = 0x0700000000000004
IGNORED = 0xFFFFFFFF
GENERAL, SAMPLED_LAYOUT = 1, 5
SAMPLED, DPB = 0x4, 0x1000
MUTABLE = 0x8
FOURCC = {name: int.from_bytes(name.encode(), "little") for name in ("NV12", "P010", "R8  ", "GR88", "R16 ", "GR32", "P030")}
R8, RG8, R16, RG16 = 9, 16, 70, 77
R10, RG10 = 1000156007, 1000156008
PACKED = {NV12: 1000156003, P010: 1000156013, NV24: 1000330000, P410: 1000330001}
TEN = (P010, P410)
FULL = (NV24, P410)


def fmt(pixel, width=16, height=8, full=0, matrix=1, transfer=SDR, primaries=None, chroma=0):
    if primaries is None:
        primaries = int(transfer != SDR)
    return [pixel, width, height, full, matrix, transfer, primaries, chroma]


def looks():
    """Every range, matrix and chroma location."""
    return ({"full": full, "matrix": matrix, "chroma": chroma} for full, matrix, chroma in itertools.product(range(2), range(3), range(3)))


def planes(*entries):
    words = [len(entries)]
    for stride, rows, count in entries:
        words += [stride, rows, count]
    return words


def dmabuf(objects, layers):
    words = [len(objects)]
    for entry in objects:
        words += entry
    words.append(len(layers))
    for fourcc, entries in layers:
        words += [fourcc, len(entries)]
        for plane in entries:
            words += plane
    return words


class Script:
    def __init__(self, rng):
        self.rng, self.lines = rng, []

    def say(self, name, *words):
        self.lines.append(" ".join([name] + [str(word % 2 ** 64) for word in words]))

    def seed(self):
        return self.rng.randrange(1, 2 ** 31)

    def cpu(self, shape, entries, slot=None):
        self.say("cpu", self.rng.randrange(2) if slot is None else slot, *shape, self.seed(), *entries)

    def direct(self, shape, storage=0, slot=None, layout=SAMPLED_LAYOUT, usage=SAMPLED, flags=None, families=(0,), foreign=0, count=None, luma=None, chroma=None):
        pixel, width, height = shape[:3]
        divisor = 1 if pixel in FULL else 2
        if storage == 2:
            images = [dict(source=1, width=width, height=height, format=PACKED.get(pixel, 0))]
        else:
            formats = (R8, RG8) if pixel not in TEN else (R16, RG16) if storage == 0 else (R10, RG10)
            images = [dict(source=1, width=width, height=height, format=formats[0]),
                      dict(source=2, width=width // divisor, height=height // divisor, format=formats[1])]
        for image, change in zip(images, (luma, chroma)):
            image.update(change or {})
        words = []
        for image in images[:count]:
            image = {"layout": layout, "semaphore": 1, "value": 1, "family": IGNORED, **image}
            words += [image[key] for key in ("source", "width", "height", "format", "layout", "semaphore", "value", "family")]
        if flags is None:
            flags = MUTABLE if storage == 2 else 0
        self.say("direct", self.rng.randrange(2) if slot is None else slot, *shape, self.seed(), storage, layout, usage, flags,
                 len(families), *families, foreign, len(words) // 8, *words)

    def sand(self, shape, objects, layers):
        self.say("sand", *shape, self.seed(), *dmabuf(objects, layers))


def sand_parts(width, height, split, column=None, pitch=None):
    columns = (width + 127) // 128
    if split:
        return ([[0, max(columns * 128 * height, 1), SAND], [1, max(columns * 64 * height, 1), SAND]],
                [(FOURCC["NV12"], [[0, 0, height], [1, 0, height // 2]])])
    column = column or height * 3 // 2 + 32
    return ([[0, columns * 128 * column, SAND | column << 8]],
            [(FOURCC["NV12"], [[0, 0, pitch or width], [0, height * 128, pitch or width]])])


def conversions(s):
    for look in looks():
        for width, height in ((2, 2), (16, 8), (38, 22), (130, 66)):
            shape = fmt(NV12, width, height, **look)
            stride = width + s.rng.choice([0, 0, 1, 6, 64])
            s.cpu(shape, planes((stride, height, stride * height), (stride + 2, height // 2 + 1, (stride + 2) * (height // 2 + 1) + 3)))
        for split, (width, height) in itertools.product((False, True), ((2, 2), (128, 64), (130, 66), (258, 34))):
            s.sand(fmt(NV12, width, height, **look), *sand_parts(width, height, split))
        for pixel, storage, transfer in itertools.product((NV12, P010, NV24, P410), range(3), (SDR, PQ, HLG)):
            if transfer != SDR and pixel not in TEN:
                continue
            width, height = s.rng.choice([(16, 8), (38, 22), (4, 4)] + ([(15, 7)] if pixel in FULL else []))
            s.direct(fmt(pixel, width, height, transfer=transfer, **look), storage, layout=s.rng.choice([GENERAL, SAMPLED_LAYOUT]))


def refusals(s):
    good = planes((16, 8, 128), (16, 4, 64))
    for pixel, transfer, primaries in itertools.product(range(7), range(3), range(2)):
        shape = fmt(pixel, transfer=transfer, primaries=primaries)
        for entries in ((), ((16, 8, 128),), ((16, 8, 128), (16, 4, 64)), ((32, 8, 256), (32, 4, 128)), ((64, 8, 512),),
                        ((16, 8, 128), (8, 4, 32), (8, 4, 32))):
            s.cpu(shape, planes(*entries))
        s.direct(shape, 2 if pixel in PACKED and s.rng.random() < 0.5 else 0)
    for width, height in ((0, 8), (16, 0), (15, 8), (16, 7), (16386, 2), (2, 16386)):
        s.cpu(fmt(NV12, width, height), good)
    for entries in (((15, 8, 128), (16, 4, 64)), ((16, 8, 127), (16, 4, 64)), ((16, 7, 128), (16, 4, 64)), ((16, 8, 128), (15, 4, 64)),
                    ((16, 8, 128), (16, 3, 64)), ((16, 8, 128), (16, 4, 63)), ((2 ** 63, 4, 128), (16, 4, 64)), ((16, 0, 0), (16, 0, 0)),
                    ((2 ** 64 - 1, 2 ** 64 - 1, 1), (16, 4, 64))):
        s.cpu(fmt(NV12), planes(*entries))
    for slot in (2, 8, 2 ** 32 - 1):
        s.cpu(fmt(NV12), good, slot=slot)
    for pixel, storage in itertools.product((NV12, P010, NV24, P410), range(3)):
        shape = fmt(pixel)
        for change in (dict(usage=0), dict(usage=SAMPLED | DPB), dict(usage=SAMPLED | 0xFF00), dict(families=()), dict(families=(1,)), dict(families=(1, 0)),
                       dict(foreign=1), dict(count=0), dict(count=1), dict(flags=0), dict(flags=MUTABLE | 1),
                       dict(luma=dict(source=0)), dict(luma=dict(width=14)), dict(luma=dict(height=6)), dict(luma=dict(format=37)),
                       dict(luma=dict(layout=0)), dict(luma=dict(layout=8)), dict(luma=dict(family=0)), dict(luma=dict(family=1)),
                       dict(luma=dict(semaphore=0)), dict(luma=dict(value=0)), dict(luma=dict(value=2)),
                       dict(chroma=dict(source=1)), dict(chroma=dict(source=0)), dict(chroma=dict(width=4)), dict(chroma=dict(height=2)),
                       dict(chroma=dict(format=RG16)), dict(chroma=dict(format=RG8)), dict(chroma=dict(value=0)), dict(chroma=dict(value=9))):
            s.direct(shape, storage, **change)
    for pixel, other in itertools.product((NV12, P010, NV24, P410), repeat=2):
        s.direct(fmt(pixel), 2, luma=dict(format=PACKED[other]))


def random_dmabuf(rng, width, height):
    """A SAND layout with up to three values changed, or a generic one."""
    objects, layers = sand_parts(width, height, rng.random() < 0.5, column=rng.choice([None, height * 3 // 2, height * 3 // 2 + 8]))
    if rng.random() < 0.3:
        fourcc = rng.choice([("NV12",), ("P010",), ("R8  ", "GR88"), ("R16 ", "GR32"), ("NV12", "GR88"), ("P030",)])
        pitch = rng.choice([width, width * 2, 64, 256])
        chroma = [0, pitch * rng.choice([height, height + 8, height - 1]) + rng.choice([0, 0, 1]), pitch]
        layers = [(FOURCC[fourcc[0]], [[0, 0, pitch]] + ([chroma] if len(fourcc) == 1 else []))]
        layers += [(FOURCC[name], [chroma]) for name in fourcc[1:]]
        objects = [[0, 1 << 20, rng.choice([0, 1, 2 ** 56 - 1])] for _ in range(rng.choice([1, 1, 2]))]
    for _ in range(rng.choice([0, 0, 1, 1, 2, 3])):
        choice = rng.randrange(8)
        entry = rng.choice(objects) if objects else None
        layer = rng.randrange(len(layers)) if layers else None
        plane = rng.choice(layers[layer][1]) if layers and layers[layer][1] else None
        if choice == 0 and entry:
            entry[1] = rng.choice([0, 1, entry[1] - 1, entry[1] + 5, entry[1] // 2])
        elif choice == 1 and entry:
            entry[2] = rng.choice([0, SAND, SAND | height << 8, SAND | 2 ** 56 - 256, SAND ^ 1 << 56, SAND | (height * 2) << 8, 2 ** 64 - 1])
        elif choice == 2 and entry:
            entry[0] = rng.choice([2 ** 32 - 1, 5])
        elif choice == 3 and plane:
            plane[0] = rng.choice([0, 1, 2, 7])
        elif choice == 4 and plane:
            plane[1] = rng.choice([0, 64, 128, plane[1] + 128, plane[1] + 1, 2 ** 64 - 128, 2 ** 63, 2 ** 57])
        elif choice == 5 and plane:
            plane[2] = rng.choice([0, 1, height, height * 2, 2 ** 57, 2 ** 64 - 1])
        elif choice == 6 and layers:
            layers[layer] = (rng.choice(list(FOURCC.values()) + [0]), layers[layer][1])
        elif choice == 7:
            rng.choice([lambda: objects.append([3, 1 << 16, SAND]), lambda: layers.append((FOURCC["NV12"], [[0, 0, 128]])),
                        lambda: objects.clear(), lambda: layers.clear(), lambda: layers and layers[0][1].append([0, 0, 128]),
                        lambda: layers and layers[0][1].clear()])()
    return objects, layers


def fuzz(s, count):
    rng = s.rng
    for _ in range(count):
        width, height = rng.choice([(2, 2), (16, 8), (130, 66), (256, 16)])
        pixel = rng.choice([NV12] * 12 + [P010, P010, NV24, P410, I420])
        transfer = rng.choice([SDR] * 9 + [PQ])
        shape = fmt(pixel, width, height, full=rng.randrange(2), matrix=rng.randrange(3), chroma=rng.randrange(3), transfer=transfer,
                    primaries=rng.choice([int(transfer != SDR)] * 9 + [1]))
        objects, layers = random_dmabuf(rng, width, height)
        s.say("route", rng.randrange(2), rng.randrange(2), *shape, *dmabuf(objects, layers))
        if all(entry[1] % 2 ** 64 < 1 << 18 for entry in objects):
            s.sand(shape, objects, layers)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--random", type=int, default=4000)
    options = parser.parse_args()
    script = Script(random.Random(options.seed))
    conversions(script)
    refusals(script)
    fuzz(script, options.random)
    data = "".join(line + "\n" for line in script.lines).encode()
    answers = []
    for program in ([options.rust], [options.blood, "frames"]):
        run = subprocess.run(program, input=data, capture_output=True)
        if run.returncode != 0:
            sys.exit(f"{program[0]} exited {run.returncode}: {run.stderr.decode()[-2000:]}")
        answers.append(run.stdout.decode().split("\n")[:-1])
    rust, blood = answers
    if not len(rust) == len(blood) == len(script.lines):
        sys.exit(f"{len(script.lines)} cases, {len(rust)} Rust answers, {len(blood)} Blood answers")
    counts, errors, pixels = collections.Counter(), collections.Counter(), 0
    for number, (line, expected, actual) in enumerate(zip(script.lines, rust, blood)):
        if expected != actual:
            at = next((i for i, pair in enumerate(zip(expected, actual)) if pair[0] != pair[1]), min(len(expected), len(actual)))
            sys.exit(f"case {number} differs at character {at}\n  {line[:400]}\n  rust  {expected[max(0, at - 80):at + 80]}\n  blood {actual[max(0, at - 80):at + 80]}")
        name, kind = line.split(" ")[0], expected.split(" ")[0]
        counts[name, "layout" if name == "route" else kind] += 1
        if kind == "ok":
            pixels += len(expected.split(" ")[-1]) // 2
        elif name != "route":
            errors[expected] += 1
    for (name, kind), total in sorted(counts.items()):
        print(f"{name} {kind}: {total} equal")
    print(f"{pixels} bytes of converted pixels equal, {len(errors)} distinct refusals")


main()
