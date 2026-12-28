#!/usr/bin/env python3
"""Crashes and hangs decoders on purpose in a session that a C program loaded, as Qt loads it, and checks that the session
goes on.

usage: run.py [--rounds N]

Blood contains a trap only in a library, so `blood test` cannot check this. Needs blood, cc, an ffmpeg program with
libx264, and the FFmpeg libraries of README.md in LD_LIBRARY_PATH. A software decoder plays the part of the decoder
that crashes, so no hardware is needed; hardware that is there may take over from it."""
import argparse
import os
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
root, out = here.parents[2], here / "out"
PACKAGE = """/// The library parity/crash loads.
Package {
    name: "crash_library"
    deps: [Dep { name: "platform_linux", allow_ffi: true }]
    ffi: Ffi { symbols: ["opennow_crash_play"] }
}
"""
LIBRARY = """namespace crash_library

@export("opennow_crash_play")
pub fn play(script: u64, bytes: u64, backend: u64, point: u64, timestamp_us: u64) -> i32 {
    provide { std.Unsafe } { provide { std.sys.Host } { provide { platform_linux.Host } {
        platform_linux.parity.session.crash(platform_linux.sys.load_bytes(script, bytes), platform_linux.sys.c_string(backend), platform_linux.sys.c_string(point), timestamp_us)
        1
    } } }
}
"""


def build():
    work = out / "workspace"
    shutil.rmtree(work, ignore_errors=True)
    shutil.copytree(root, work, ignore=shutil.ignore_patterns(".blood", "out", "target", "__pycache__"))
    (work / "crash_library").mkdir()
    (work / "crash_library/package.blood").write_text(PACKAGE)
    (work / "crash_library/library.blood").write_text(LIBRARY)
    members = work / "workspace.blood"
    members.write_text(members.read_text().replace("members: [", 'members: [\n        "crash_library"', 1))
    subprocess.run(["blood", "pkg", "fetch"], cwd=work, check=True)
    subprocess.run(["blood", "build", "crash_library", "--emit", "cdylib", "-o", str(out / "libcrash.so")], cwd=work, check=True)
    subprocess.run(["cc", str(here / "host.c"), "-o", str(out / "host"), f"-L{out}", "-lcrash", f"-Wl,-rpath,{out}"], check=True)


def encode(frames=30, every=10):
    command = ["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=60", "-frames:v", str(frames), "-pix_fmt", "yuv420p",
               "-c:v", "libx264", "-tune", "zerolatency", "-g", str(every), "-threads", "1", "-aud", "1", "-f", "h264", "-"]
    stream = subprocess.run(command, check=True, capture_output=True).stdout
    starts = [found.start() for found in re.finditer(rb"\0\0\0\x01\x09", stream)]
    return [stream[a:b] for a, b in zip(starts, starts[1:] + [len(stream)])]


def frame(number, unit, every=10):
    return struct.pack("<BBQI", 0, number % every == 0, time_of(number), len(unit)) + unit


def time_of(number):
    return 1000 + number * 16_667


AUTOMATIC, V4L2_ONLY = 1, 6
RECONFIGURE = struct.pack("<BII", 2, 320, 180)
PAUSE = b"\x01\x01\x01\x00"


def start(preference):
    return struct.pack("<BBII", 0, preference, 320, 180)


def play(script, backend, point, timestamp=0, rounds=1):
    (out / "script.bin").write_bytes(script)
    done = subprocess.run([str(out / "host"), str(out / "script.bin"), backend, point, str(timestamp), str(rounds)], capture_output=True, text=True, timeout=600)
    lines = done.stdout.splitlines()
    if done.returncode != 0 or sum(line.startswith("host answer 1") for line in lines) != rounds:
        sys.exit(f"{backend} {point}: the host ended with {done.returncode}\n{done.stdout[-2000:]}\n{done.stderr[-2000:]}")
    return lines, done.stderr


def shown(lines):
    return [(int(line.split()[1]) - 1000) // 16_667 for line in lines if line.startswith("picture")]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rounds", type=int, default=50)
    options = parser.parse_args()
    out.mkdir(exist_ok=True)
    build()
    units = encode()
    frames = [frame(i, unit) for i, unit in enumerate(units)]
    script = start(AUTOMATIC) + b"".join(frames)
    failures = 0

    def check(title, lines, **expected):
        nonlocal failures
        events = [line for line in lines if line.startswith("event")]
        found = {
            "pictures": shown(lines),
            "changed": [line.split()[2] for line in events if line.startswith("event changed")],
            "reasons": [re.sub(r" at \S+| index.*", "", line.split(" ", 4)[4]) for line in events if line.startswith("event changed")],
            "keyframes": events.count("event keyframe"),
            "errors": [line for line in events if line.startswith("event error")],
            "stop": [line for line in lines if line.startswith("stop")],
        }
        wrong = {key: found[key] for key, value in expected.items() if (not value(found[key]) if callable(value) else found[key] != value)}
        failures += bool(wrong)
        print(f"{'FAILED' if wrong else 'ok'}: {title}" + "".join(f"\n  {key}: {value}" for key, value in wrong.items()))
        if wrong:
            print("  " + "\n  ".join(line[:300] for line in lines))

    everything, done = list(range(30)), ["stop Running done"]
    panicked = lambda doing: lambda reasons: len(reasons) == 1 and reasons[0].startswith(f"Session operation failed: decoder panicked{doing}: ") and "bounds_check" in reasons[0]

    lines, _ = play(script, "none", "none")
    check("nothing crashes", lines, pictures=everything, changed=[], keyframes=1, errors=[], stop=done)
    lines, _ = play(script, "V4l2", "Decode", 1)
    check("the backend that will crash works until then", lines, pictures=everything, errors=[], stop=done)
    lines, _ = play(script, "V4l2", "Decode", time_of(14))
    check("a crash between key frames waits for the next one", lines, pictures=everything[:14] + everything[20:], changed=["V4l2"], reasons=panicked(""), keyframes=2, errors=[], stop=done)
    lines, _ = play(script, "V4l2", "Decode", time_of(10))
    check("a crash on a key frame loses no picture", lines, pictures=everything, changed=["V4l2"], reasons=panicked(""), keyframes=1, errors=[], stop=done)
    lines, _ = play(start(AUTOMATIC) + b"".join(frames[:15]) + PAUSE + b"".join(frames[20:]), "V4l2", "Decode", time_of(3))
    check("a crashed session still pauses and resumes", lines, pictures=everything[:3] + everything[10:15] + everything[20:], errors=[], stop=done)
    lines, _ = play(start(AUTOMATIC) + b"".join(frames[:15]) + RECONFIGURE + b"".join(frames[20:]), "V4l2", "Decode", time_of(3))
    check("a crashed session still changes format", lines, pictures=everything[:3] + everything[10:15] + everything[20:], errors=[], stop=done)
    lines, _ = play(script, "V4l2", "Open")
    check("a crash while opening moves on", lines, pictures=everything, changed=[], keyframes=1, errors=[], stop=done)
    lines, _ = play(script, "V4l2", "Poll")
    check("a crash while polling moves on", lines, pictures=lambda all: all[-10:] == everything[20:], changed=["V4l2"], reasons=panicked(" while polling"), errors=[], stop=done)
    lines, log = play(start(AUTOMATIC) + b"".join(frames[:15]) + RECONFIGURE + b"".join(frames[20:]), "V4l2", "Flush")
    check("a crash while flushing only costs what was left", lines, pictures=everything[:15] + everything[20:], changed=[], errors=[], stop=done)
    if "reconfigure drain incomplete: Session operation failed: decoder panicked while flushing" not in log:
        failures += 1
        print(f"FAILED: the flush was not logged\n{log[-1000:]}")
    burst = b"".join(frame[1:] for frame in frames[1:21])
    lines, log = play(start(AUTOMATIC) + frames[0] + b"\x03\x14" + burst + b"".join(frames[20:]), "V4l2", "Reset")
    check("a crash while resetting reopens the decoder", lines, pictures=lambda all: all[-10:] == everything[20:], changed=[], errors=[], stop=done)
    if "decoder panicked while resetting" not in log:
        failures += 1
        print(f"FAILED: the reset was not logged\n{log[-1000:]}")
    lines, log = play(script, "V4l2", "Close")
    check("a crash while closing disturbs nothing", lines, pictures=everything, errors=[], stop=done)
    if "decoder panicked while closing" not in log:
        failures += 1
        print(f"FAILED: the close was not logged\n{log[-1000:]}")
    lines, _ = play(start(V4L2_ONLY) + b"".join(frames), "V4l2", "Decode", time_of(14))
    check("without another decoder the session fails and says why", lines, pictures=everything[:14], errors=lambda errors: len(errors) == 1 and "decoder panicked: " in errors[0], stop=["stop Failed done"])
    lines, _ = play(start(V4L2_ONLY) + b"".join(frames), "V4l2", "Open")
    check("without another decoder a crash while opening fails the start", lines, pictures=[], stop=[])

    lines, _ = play(script, "V4l2", "Hang", time_of(14))
    check("a decoder that never returns does not hold up the end", lines, pictures=everything[:14], stop=["stop Running Session operation failed: the video decoder did not stop in time"])

    lines, _ = play(start(AUTOMATIC) + b"".join(frames[:12]), "V4l2", "Decode", time_of(5), options.rounds)
    hosts = [[int(word) for word in line.split() if word.isdigit()] for line in lines if line.startswith("host")]
    grown = hosts[-1][2] - hosts[len(hosts) // 5][2]
    leaked = hosts[-1][1] - hosts[0][1]
    failures += leaked != 0
    print(f"{'FAILED' if leaked else 'ok'}: {options.rounds} crashed sessions in one process, {leaked} files left open, {grown} KiB more memory over the last four fifths")
    sys.exit(failures != 0)


main()
