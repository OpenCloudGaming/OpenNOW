#!/usr/bin/env python3
"""Runs streams through the Rust and Blood VA-API decoders on a mock libva and compares every driver call.

Both programs load `mock_va.c`, which writes each call with a hash of its buffers. They print the pictures
they get to the same output, so one trace holds everything in order. Calls and pictures must match line for
line. Lines that free something may come at another time, but both must free the same things, and the mock
says when anything is used after that or left over. The port uses surfaces again and Rust does not, so
making and freeing them is left out, and the mock numbers a surface by the picture on it.

The streams are those of `parity/h264`, cut into access units. Some runs also make one driver call fail, or
change what the driver offers.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--damaged N] [--synthetic N]
"""
import argparse
import collections
import concurrent.futures
import os
import random
import re
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "h264"))
from compare import ENCODED, VENDORED, Synthetic, damage, encode, units  # noqa: E402

CALLS = ["BUFFER", "BEGIN", "RENDER", "END", "SYNC", "EXPORT", "CONFIG", "CONTEXT"]
DRIVERS = [
    {}, {"MOCK_NODES": "129"}, {"MOCK_NODES": ""}, {"MOCK_NO_PROFILE": "128"}, {"MOCK_NO_PROFILE": "128", "MOCK_NODES": "128"},
    {"MOCK_NO_DECODE": "128"}, {"MOCK_NO_DECODE": "128", "MOCK_NODES": "128"}, {"MOCK_NO_CONTEXT": "128"},
    {"MOCK_NO_CONTEXT": "128", "MOCK_NODES": "128"}, {"MOCK_DEAD": "128"}, {"MOCK_DEAD": "128", "MOCK_NODES": "128"},
    {"MOCK_SMALLEST": "16"}, {"MOCK_SMALLEST": "95"}, {"MOCK_SMALLEST": "128"}, {"MOCK_NO_VENDOR": "1"},
    {"MOCK_SHAPE": "1"}, {"MOCK_SHAPE": "2"}, {"MOCK_SHAPE": "3"},
    {"MOCK_FAIL_SURFACES": "1"}, {"MOCK_FAIL_PROFILES": "1"}, {"MOCK_FAIL_ENTRYPOINTS": "1"}, {"MOCK_FAIL_INITIALIZE": "1"},
]


def access_units(stream):
    """Joins NAL units into access units the way a sender would. Damaged streams give odd ones, which is fine."""
    out, has_slice = [], False
    for unit in units(stream):
        body = unit.lstrip(b"\0")[1:]
        is_slice = bool(body) and 1 <= body[0] & 31 <= 5
        first = is_slice and len(body) > 1 and body[1] & 0x80
        if not out or (has_slice and (first or not is_slice)):
            out.append(b"")
            has_slice = False
        out[-1] += unit
        has_slice |= is_slice
    return b"".join(struct.pack("<I", len(unit)) + unit for unit in out)


def trace(program, data, driver, library):
    environment = {key: value for key, value in os.environ.items() if not key.startswith("MOCK_")}
    environment.update({"MOCK_NODES": "128 129", "LD_LIBRARY_PATH": library, "LD_PRELOAD": f"{library}/libva.so.2"}, **driver)
    done = subprocess.run(program, input=data, env=environment, capture_output=True)
    if done.returncode != 0:
        return [f"exit {done.returncode} {done.stderr.decode()[-300:]}"]
    return done.stdout.decode().split("\n")[:-1]


GUARD = re.compile(r"config 6 1 1: 0 1\n(context 1 128x128 flags 1 targets 0\n- context 1\n- config 1\n)(?=config 6)")


def split(lines):
    """Calls and pictures in order, and what was freed. Rust makes the first context twice; the port once."""
    text = "\n".join(lines) + "\n"
    text = GUARD.sub("", text)
    # The port reports a refused surface as an error where Rust panics.
    text = re.sub(r'^panicked (Failed to export .*?): "(.*)"$', r"failed VaApi operation failed: \1: \2", text, flags=re.M)
    lines = [line for line in text.split("\n")[:-1] if not line.startswith(("surfaces ", "- surface "))]
    return [line for line in lines if not line.startswith("- ")], collections.Counter(line for line in lines if line.startswith("- "))


def rust_driver(driver):
    """The same failure in Rust, whose first config and context are one call later from the second on."""
    return {key: str(int(value) + 1) if key in ("MOCK_FAIL_CONFIG", "MOCK_FAIL_CONTEXT") and int(value) > 1 else value
            for key, value in driver.items()}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--damaged", type=int, default=1000)
    parser.add_argument("--synthetic", type=int, default=2000)
    options = parser.parse_args()
    rng = random.Random(options.seed)
    streams = [(path.name, path.read_bytes()) for path in sorted(VENDORED.glob("*.h264"))]
    streams += [(name, encode(*how)) for name, how in ENCODED.items()]
    whole = len(streams)
    jobs = [(name, stream, {}) for name, stream in streams]
    jobs += [(f"64x64 on {driver}", streams[0][1], driver) for driver in DRIVERS]
    for number in range(options.damaged):
        name, stream = rng.choice(streams[:whole])
        jobs.append((f"damaged {number} of {name}", damage(rng, stream), {}))
    for number in range(options.synthetic):
        jobs.append((f"synthetic {number}", Synthetic(rng).stream, {}))
    for index in range(whole + len(DRIVERS), len(jobs)):
        if rng.random() < 0.3:
            name, stream, _ = jobs[index]
            driver = {f"MOCK_FAIL_{rng.choice(CALLS)}": str(rng.choice([1, 2, 3, rng.randint(1, 40)]))}
            jobs[index] = (f"{name} with {driver}", stream, driver)
    seen, freed, results, different = collections.Counter(), collections.Counter(), collections.Counter(), []
    with tempfile.TemporaryDirectory() as library:
        subprocess.run(["cc", "-shared", "-fPIC", "-O1", "-Wl,-soname,libva.so.2", "-o", f"{library}/libva.so.2",
                        str(HERE / "mock_va.c"), "-ldl"], check=True)
        os.symlink("libva.so.2", f"{library}/libva-drm.so.2")

        def run(job):
            name, stream, driver = job
            data = access_units(stream)
            return trace([options.rust], data, rust_driver(driver), library), trace([options.blood, "vaapi"], data, driver, library)

        with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
            for (name, _, _), (rust, blood) in zip(jobs, pool.map(run, jobs)):
                (want, want_freed), (got, got_freed) = split(rust), split(blood)
                at = next((i for i, pair in enumerate(zip(want, got)) if pair[0] != pair[1]), min(len(want), len(got)))
                if at < max(len(want), len(got)):
                    different.append(f"{name}: line {at}\n  rust  {want[at:at + 1]}\n  blood {got[at:at + 1]}")
                elif want_freed != got_freed:
                    different.append(f"{name}: freed\n  rust  only {want_freed - got_freed}\n  blood only {got_freed - want_freed}")
                bad = [line for line in got if line.startswith(("BAD", "exit"))]
                if bad:
                    different.append(f"{name}: {bad[:3]}")
                for line in want:
                    word = line.split(" ")[0]
                    seen[word] += 1
                    if line.startswith(("failed", "open failed", "probe failed")):
                        results[re.sub(r"[0-9]+", "N", line)[:120]] += 1
                for key, count in want_freed.items():
                    freed[key.split(" ")[1]] += count
    print(f"{len(jobs)} runs")
    print("calls and pictures:", dict(seen))
    print("freed:", dict(freed))
    for line, total in results.most_common(40):
        print(f"  {total:6} {line}")
    if different:
        print("\n".join(different[:10])[:6000])
        sys.exit(f"{len(different)} differences")
    print("no difference")


main()
