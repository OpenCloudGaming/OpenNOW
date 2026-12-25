#!/usr/bin/env python3
"""Writes command scripts for a `vicodec` that calls its FWHT streams H.264, and compares what the Rust
and the Blood program made of them. compare_v4l2.sh runs both programs in between.
Usage: v4l2_cases.py write STREAMS OUT [DAMAGED] | v4l2_cases.py compare SCRIPTS RESULTS"""
import pathlib
import random
import sys

MAGIC = b"\x4f\x4f\x4f\x4f\xff\xff\xff\xff"
HEADER = 44


def units(path):
    return [MAGIC + unit for unit in path.read_bytes().split(MAGIC)[1:]]


def feed(stream, start=0, wait=0):
    """One access unit after the other. With `wait`, output is collected before the next one."""
    lines = []
    for i, unit in enumerate(stream):
        lines.append(f"unit {start + i * 16667} {'key' if i == 0 else 'delta'} {unit.hex()}")
        if wait:
            lines += [f"sleep {wait}", "poll", "change"]
    return lines


def write(streams, out, damaged):
    s = {path.stem: units(path) for path in sorted(streams.glob("*.fwht"))}
    cases = {"devices": ["devices", "request h264 1920 1080", "v4l2 640 360 limited /dev/video0", "v4l2 640 360 limited /dev/video9"]}
    for name, stream in s.items():
        for range_ in ("limited", "full"):
            cases[f"{name}-{range_}"] = [f"v4l2 1280 720 {range_} -", *feed(stream), "flush", "change", "poll", "flush", "close"]
        cases[f"{name}-paced"] = ["v4l2 640 360 limited -", *feed(stream, wait=30), "flush", "close"]
    order = ["a", "b", "c", "e", "d", "a601", "a2020", "a709f", "ajpeg", "a"]
    joined = [(at, unit) for at, name in enumerate(order) for unit in s[name][:5]]
    changes = [unit for _, unit in joined]
    cases["changes"] = ["v4l2 640 360 limited -", *feed(changes), "flush", "change", "close"]
    cases["changes-paced"] = ["v4l2 640 360 limited -", *feed(changes, wait=40), "flush", "close"]
    cases["no-input"] = ["v4l2 640 360 limited -", "poll", "change", "flush", "poll", "close"]
    cases["after-flush"] = ["v4l2 640 360 limited -", *feed(s["a"][:3]), "flush", *feed(s["a"][3:5], 90000), "poll", "flush", "close"]
    cases["dropped"] = ["v4l2 640 360 limited -", *feed(s["a"])]
    cases["reopened"] = [*cases["a-limited"], *cases["b-limited"]]
    cases["too-large"] = ["v4l2 640 360 limited -", f"unit 1 key {'00' * (3 * 1024 * 1024)}", *feed(s["a"][:4]), "flush", "close"]
    random.seed(23)
    for n in range(damaged):
        stream = list(s["abcd"[n % 4]][:6])
        at = random.randrange(len(stream))
        unit = bytearray(stream[at])
        kind = random.randrange(4)
        if kind == 0:
            spot = random.randrange(HEADER)
            unit[spot] ^= 1 << random.randrange(8)
        elif kind == 1:
            for _ in range(20):
                unit[random.randrange(HEADER, len(unit))] = random.randrange(256)
        elif kind == 2:
            del unit[random.randrange(1, len(unit)):]
        else:
            unit = bytearray(random.randbytes(random.randrange(1, 4000)))
        stream[at] = bytes(unit)
        cases[f"damaged-{n:03}-kind{kind}-unit{at}"] = ["v4l2 640 360 limited -", *feed(stream, wait=25), "flush", "change", "close"]
    sizes = [(1920, 1080), (3840, 2160), (8192, 8192)]
    cases["request-api"] = ["devices", *[f"request {codec} {w} {h}" for codec in ("h264", "h265", "av1") for w, h in sizes]]
    out.mkdir(parents=True, exist_ok=True)
    for name, lines in cases.items():
        (out / name).write_text("\n".join(lines) + "\n")


def outcome(text):
    """What came out, in order, without which call it came out of: that depends on the driver's timing."""
    return [line for line in text.splitlines() if not line.startswith("> ") and line != "same"]


def compare(scripts, results):
    runs = failed = exact = frames = 0
    names = sorted(path.name for path in scripts.iterdir())
    errors = {}
    for module in sorted(path for path in results.iterdir() if path.is_dir()):
        for name in names:
            if not (module / f"{name}.rust").exists():
                continue
            runs += 1
            rust, blood = ((module / f"{name}.{side}").read_text() for side in ("rust", "blood"))
            exact += rust == blood
            mine = outcome(rust)
            frames += sum(line.startswith("frame") for line in mine)
            for line in mine:
                if line.startswith("error"):
                    errors[line] = errors.get(line, 0) + 1
            if mine != outcome(blood) or not rust.startswith("> ") or "exit 0" not in rust.splitlines()[-1]:
                failed += 1
                print(f"DIFFERENT {module.name}/{name}")
                for one, other in zip(mine + ["(end)"], outcome(blood) + ["(end)"]):
                    if one != other:
                        print(f"  rust:  {one[:300]}\n  blood: {other[:300]}")
                        break
    for line, count in sorted(errors.items()):
        print(f"{count:5} {line}")
    print(f"{runs} runs, {failed} different, {exact} the same call for call, {frames} frames")
    return failed != 0 or runs == 0


if sys.argv[1] == "write":
    write(pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3]), int(sys.argv[4]) if len(sys.argv) > 4 else 80)
else:
    sys.exit(compare(pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])))
