#!/usr/bin/env python3
"""Times the Rust and Blood receivers on the same encrypted traces and writes the raw samples.

usage: bench.py OUT.json LABEL=PROGRAM ... [--rounds N] [--samples N] [--core N]

The first program is the baseline and must be a Rust one, because it writes the traces. Rounds
alternate the programs, in a different order each time, so machine drift hits all of them.
"""
import argparse
import json
import random
import statistics
import subprocess
import tempfile
from pathlib import Path

RUNS = [("bench", "h265-clean"), ("bench", "h265-loss2"), ("bench", "av1-clean"), ("bench", "av1-loss2"), ("decrypt", "av1-clean")]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("out")
    parser.add_argument("programs", nargs="+")
    parser.add_argument("--rounds", type=int, default=9)
    parser.add_argument("--samples", type=int, default=15)
    parser.add_argument("--core", default="2")
    options = parser.parse_args()
    programs = dict(item.split("=", 1) for item in options.programs)
    baseline = next(iter(programs))
    results = {}
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run([programs[baseline], "generate", folder], check=True)
        for mode, trace in RUNS:
            samples = {label: [] for label in programs}
            answers = set()
            for _ in range(options.rounds):
                for label in random.sample(list(programs), len(programs)):
                    command = ["taskset", "-c", options.core, programs[label], mode, str(Path(folder) / f"{trace}.trace"), str(options.samples)]
                    text = subprocess.run(command, check=True, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True).stdout
                    lines = [line.split(" ", 1) for line in text.splitlines()]
                    samples[label].append([int(ns) / 1e6 for ns, _ in lines])
                    answers |= {rest for _, rest in lines}
            assert len(answers) == 1, f"{trace}: the programs disagree: {answers}"
            results[f"{mode} {trace}"] = samples
            base = statistics.median(sum(samples[baseline], []))
            print(f"\n{mode} {trace}")
            for label, rounds in samples.items():
                median = statistics.median(sum(rounds, []))
                medians = [statistics.median(r) for r in rounds]
                print(f"  {label:22} median {median:7.2f} ms  min {min(map(min, rounds)):7.2f}  rounds {min(medians):.2f}-{max(medians):.2f}  {median / base:.2f}x")
    Path(options.out).write_text(json.dumps({"unit": "ms per pass", "samples": results}, indent=1))


if __name__ == "__main__":
    main()
