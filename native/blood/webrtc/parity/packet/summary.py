#!/usr/bin/env python3
"""Prints the median time per frame of both programs: summary.py RUST BLOOD PASSES."""
import statistics
import sys

runs = [[line.split() for line in open(path)] for path in sys.argv[1:3]]
passes = int(sys.argv[3])
for case, name in enumerate(("in order", "1% late", "in order", "1% late")):
    times = []
    for lines in runs:
        mine = [line for i, line in enumerate(lines) if i // passes % 4 == case]
        assert len({tuple(line[:3]) for line in mine}) == 1
        times.append([int(line[3]) / int(line[1]) for line in mine])
        codec, frames, size = mine[0][:3]
    rust, blood = (statistics.median(t) for t in times)
    spread = " ".join(f"{label} {statistics.quantiles(t, n=10)[0]:.0f}..{statistics.quantiles(t, n=10)[-1]:.0f}" for label, t in zip(("rust", "blood"), times))
    print(f"{codec} {name}: rust {rust:.0f} ns, blood {blood:.0f} ns a frame of {int(size) // int(frames)} bytes ({blood / rust - 1:+.0%}); 10..90%: {spread}")
