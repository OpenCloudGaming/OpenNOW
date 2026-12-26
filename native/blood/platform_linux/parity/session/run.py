#!/usr/bin/env python3
"""Plays the same streams through whole Rust and Blood sessions and compares every picture, event, answer and
timing count.

usage: run.py [--decoder NAME] [--embedded] [--seed N] [--damaged N]

NAME is a decoder preference, `software` unless given. The others check a machine's own hardware, and
the run fails when they give no pictures. `automatic` may fall back to software: the counts at the end name the
decoders. --embedded asks for pictures the app can show, as the app does; `v4l2` implies it, because its request
API decoder refuses anything else, and `vulkan` cannot have it, because that needs Qt's device. DMA-BUF pictures are compared by
layout, not by pixel.

Needs cargo, blood, and an ffmpeg program with libx264 and libx265. LD_LIBRARY_PATH must hold the FFmpeg
libraries of README.md for the Blood session; the Rust one links its own. Both run on one processor, because
FFmpeg conceals damage differently from run to run on several.
"""
import argparse
import collections
import os
import random
import re
import struct
import subprocess
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
out = here / "out"
target = Path(os.environ.get("CARGO_TARGET_DIR", here / "target"))
programs = {"rust": [target / "release/session-parity"], "blood": [out / "parity", "session"]}
H264, HEVC, AV1 = range(3)
DECODERS = ["software", "automatic", "hardware", "vulkan", "cuda", "vaapi", "v4l2", "mediacodec"]
CODERS = {
    H264: ["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-g", "12", "-threads", "1", "-aud", "1", "-f", "h264"],
    HEVC: ["-c:v", "libx265", "-preset", "veryfast", "-tune", "zerolatency",
           "-x265-params", "log-level=none:keyint=12:pools=none:frame-threads=1:aud=1", "-f", "hevc"],
}
COLOURS = ["-color_range", "pc", "-colorspace", "smpte170m", "-color_trc", "smpte170m", "-color_primaries", "smpte432"]


def encode(codec, size, *extra, frames=30):
    """The access units of a test picture, each starting at its delimiter."""
    command = ["ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"testsrc2=size={size}:rate=60", "-frames:v", str(frames),
               "-pix_fmt", "yuv420p", *extra, *CODERS[codec], "-"]
    stream = subprocess.run(command, check=True, capture_output=True).stdout
    delimiter = rb"\0\0\0\x01\x09" if codec == H264 else rb"\0\0\0\x01\x46\x01"
    starts = [found.start() for found in re.finditer(delimiter, stream)]
    units = [stream[a:b] for a, b in zip(starts, starts[1:] + [len(stream)])]
    assert len(units) == frames, f"{len(units)} access units for {frames} frames"
    return units


def is_key(codec, unit):
    kinds = [unit[found.end()] for found in re.finditer(rb"\0\0\x01", unit) if found.end() < len(unit)]
    return any(kind & 31 == 5 if codec == H264 else 16 <= kind >> 1 & 63 <= 21 for kind in kinds)


def start(codec, width, height):
    return struct.pack("<BxII", codec, width, height)


def frame(codec, number, unit, key=None):
    return struct.pack("<BBQI", 0, is_key(codec, unit) if key is None else key, 1000 + number * 16_667, len(unit)) + unit


def pause(on):
    return struct.pack("<BB", 1, on)


def reconfigure(width, height):
    return struct.pack("<BII", 2, width, height)


def whole(streams):
    for codec, name in ((H264, "h264"), (HEVC, "hevc")):
        units = streams[codec]
        play = [frame(codec, i, unit) for i, unit in enumerate(units)]
        first = start(codec, 320, 180)
        yield f"{name} whole", first + b"".join(play)
        yield f"{name} without its first key frame", first + b"".join(play[1:])
        yield f"{name} paused", first + b"".join(play[:5]) + pause(1) + b"".join(play[5:9]) + pause(1) + pause(0) + b"".join(play[9:])
        yield f"{name} reconfigured", first + b"".join(play[:15]) + reconfigure(320, 180) + b"".join(play[15:])
        yield f"{name} refused reconfiguration", first + b"".join(play[:3]) + reconfigure(0, 180) + reconfigure(321, 180) + b"".join(play[3:])
        yield f"{name} empty and junk packets", first + b"".join(play[:3]) + frame(codec, 3, b"", 0) + frame(codec, 4, b"\0", 1) + frame(codec, 5, bytes(range(256)), 0) + b"".join(play[6:])
        yield f"{name} repeated timestamps", first + b"".join(frame(codec, i // 2, unit) for i, unit in enumerate(units))
        larger, colours, deep = (encode(codec, "640x360", frames=8), encode(codec, "176x144", *COLOURS, frames=8),
                                 encode(codec, "160x120", "-pix_fmt", "yuv420p10le", frames=8))
        yield f"{name} changing size", first + b"".join(frame(codec, i, unit) for i, unit in enumerate(units[:12] + larger + units[:8]))
        yield f"{name} reconfigured to another size", first + b"".join(play[:12]) + reconfigure(640, 360) + b"".join(frame(codec, 12 + i, unit) for i, unit in enumerate(larger))
        yield f"{name} colours", start(codec, 176, 144) + b"".join(frame(codec, i, unit) for i, unit in enumerate(colours))
        yield f"{name} ten bits", start(codec, 160, 120) + b"".join(frame(codec, i, unit) for i, unit in enumerate(deep))
        for size in "176x144", "322x182":
            # swscale converts these, with other code on each processor.
            wide = encode(codec, size, "-pix_fmt", "yuv422p", frames=8)
            yield f"{name} 4:2:2 {size}", start(codec, *map(int, size.split("x"))) + b"".join(frame(codec, i, unit) for i, unit in enumerate(wide))
        yield f"{name} as the other codec", start(HEVC - codec, 320, 180) + b"".join(play[:10])
    slices = encode(H264, "320x180", "-x264-params", "sliced-threads=0:slices=3")
    yield "h264 three slices", start(H264, 320, 180) + b"".join(frame(H264, i, unit) for i, unit in enumerate(slices))
    yield "no size", start(H264, 0, 180)
    yield "odd size", start(H264, 321, 181) + frame(H264, 0, streams[H264][0])
    yield "av1 junk", start(AV1, 320, 180) + frame(AV1, 0, b"\x12\0\x0a\x01\0", 1)


def damage(rng, streams):
    codec = rng.choice([H264, HEVC])
    units, script = list(streams[codec]), start(codec, 320, 180)
    for i, unit in enumerate(units):
        roll, unit = rng.random(), bytearray(unit)
        if roll < 0.06:
            continue
        if roll < 0.2:
            for _ in range(rng.randint(1, 8)):
                unit[rng.randrange(len(unit))] ^= 1 << rng.randrange(8)
        elif roll < 0.25:
            unit = unit[:rng.randrange(1, len(unit))]
        elif roll < 0.28:
            unit = rng.randbytes(rng.randint(1, 400))
        elif roll < 0.3:
            script += pause(1) + pause(0)
        elif roll < 0.32:
            script += reconfigure(320, 180)
        script += frame(codec, i, bytes(unit), rng.random() < 0.5 if rng.random() < 0.05 else is_key(codec, units[i]))
    return script


def play(name, script):
    done = subprocess.run(["taskset", "-c", "0", *programs[name]], input=script, capture_output=True, timeout=120)
    if done.returncode != 0:
        return [f"exited {done.returncode}: {done.stderr.decode()[-500:]}"]
    return re.sub(r" @ 0x[0-9a-f]+\]", "]", done.stdout.decode()).splitlines()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--decoder", choices=DECODERS, default="software")
    parser.add_argument("--embedded", action="store_true")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--damaged", type=int, default=100)
    options = parser.parse_args()
    # The first picture of a hardware decoder can take 50 ms.
    os.environ.setdefault("SETTLE_MS", "12" if options.decoder == "software" else "120")
    out.mkdir(exist_ok=True)
    subprocess.run(["cargo", "build", "--release", "-q"], cwd=here, check=True)
    subprocess.run(["blood", "build", "platform_linux.parity.main", "-o", str(out / "parity")], cwd=here.parents[2], check=True)
    rng = random.Random(options.seed)
    streams = {codec: encode(codec, "320x180") for codec in CODERS}
    scripts = [*whole(streams), *((f"damaged {i}", damage(rng, streams)) for i in range(options.damaged))]
    decoder = bytes([DECODERS.index(options.decoder) | (options.embedded or options.decoder == "v4l2") << 7])
    scripts = [(title, script[:1] + decoder + script[2:]) for title, script in scripts]
    kinds, different, retried = collections.Counter(), 0, 0
    for title, script in scripts:
        want, got = play("rust", script), play("blood", script)
        kinds.update(" ".join(line.split()[:3 if line.startswith("event selected") else 2 if line.startswith(("event", "command")) else 1]) for line in want)
        if want != got:
            # A step that takes longer than usual answers late, and FFmpeg's concealment varies by itself.
            retried += 1
            wants, gots = ([play(name, script) for _ in range(4)] + [first] for name, first in (("rust", want), ("blood", got)))
            if any(answer in wants for answer in gots):
                continue
            different += 1
            at = next((i for i, pair in enumerate(zip(want, got)) if pair[0] != pair[1]), min(len(want), len(got)))
            print(f"{title}: line {at} differs\n  rust  {want[at:at + 3]}\n  blood {got[at:at + 3]}")
            (out / "different.bin").write_bytes(script)
    print(", ".join(f"{kind} {count}" for kind, count in sorted(kinds.items())))
    print(f"{len(scripts)} sessions, {different} different, {retried - different} equal only when repeated")
    if not kinds["picture"]:
        sys.exit(f"The {options.decoder} decoder gave no pictures, so this compared nothing but refusals.")
    sys.exit(different != 0)


main()
