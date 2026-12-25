#!/usr/bin/env python3
"""Runs the Rust and Blood receivers on the same generated traces and compares every line, stderr
included.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seeds N ...]
"""
import argparse
import subprocess
import sys
import tempfile
from pathlib import Path


def first_difference(rust, blood):
    for number, (left, right) in enumerate(zip(rust, blood), 1):
        if left != right:
            return f"line {number}\n  rust:  {left[:400]!r}\n  blood: {right[:400]!r}"
    return f"lengths {len(rust)} and {len(blood)}"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seeds", type=int, nargs="+", default=[1, 2, 3])
    options = parser.parse_args()
    failed = False
    for seed in options.seeds:
        with tempfile.TemporaryDirectory() as folder:
            subprocess.run([options.rust, "generate", folder, str(seed)], check=True)
            command = ["parity", str(Path(folder) / "fuzz.traces")]
            runs = [subprocess.run([program, *command], capture_output=True, check=True) for program in (options.rust, options.blood)]
        for name in ("stdout", "stderr"):
            rust, blood = (getattr(run, name).splitlines() for run in runs)
            if rust == blood and rust:
                print(f"seed {seed} {name}: {len(rust)} lines equal")
            else:
                failed = True
                print(f"seed {seed} {name}: DIFFERENT, {first_difference(rust, blood)}")
    sys.exit(failed)


if __name__ == "__main__":
    main()
