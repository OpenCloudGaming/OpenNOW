#!/usr/bin/env python3
"""Runs the Rust and Blood transports on the same generated traces and input steps and compares every
line, stderr included.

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
            for command, file in (("parity", "fuzz.traces"), ("input", "input.steps")):
                programs = (options.rust, options.blood)
                runs = [subprocess.run([program, command, str(Path(folder) / file)], capture_output=True, check=True) for program in programs]
                for name in ("stdout", "stderr"):
                    rust, blood = (getattr(run, name).splitlines() for run in runs)
                    if rust == blood and rust:
                        print(f"seed {seed} {command} {name}: {len(rust)} lines equal")
                    else:
                        failed = True
                        print(f"seed {seed} {command} {name}: DIFFERENT, {first_difference(rust, blood)}")
    sys.exit(failed)


if __name__ == "__main__":
    main()
