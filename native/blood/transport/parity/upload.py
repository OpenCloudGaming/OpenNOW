#!/usr/bin/env python3
"""Plays five minutes of mouse and keys on a link that loses uploads, in simulated time, and prints what the
server got. The delivery of input, the data channels, DTLS and SCTP are the real ones, with the same kind of
end on both sides. Next to the input go the acknowledgements and quality reports of a 120 fps
stream. An outage takes every datagram to the server; nothing is lost on the way back.

usage: upload.py NAME=PROGRAM [NAME=PROGRAM ...] [--seeds N ...] [--seconds N] [--json FILE]

Every row is the worst of its seeds, except for the counts, which are their sum:
  dropped     movements the client threw away, because too much was waiting
  not sent    movements that never arrived for any reason, an outage included
  late        movements that arrived more than 300 ms after they were made, their lifetime
  gap         the longest time without any input at the server
  release     how long the release of a key took, at the 99th percentile and at worst
"""
import argparse
import json
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

# Mouse rate, lost datagrams per 100,000, length of the outage every 20 seconds in ms, round trip in ms.
LINKS = [(hertz, loss, outage, 20) for hertz in (125, 1000) for outage in (0, 1200) for loss in (0, 500, 700, 1000)]
LINKS += [(1000, 700, outage, round_trip) for round_trip in (60, 100, 400) for outage in (0, 1200)]


def play(program, link, seconds, seed):
    run = subprocess.run([program, "upload", *map(str, (*link, seconds, seed))], capture_output=True, text=True)
    if run.returncode:
        sys.exit(f"{program} {link} seed {seed}: exit {run.returncode}\n{run.stderr}")
    result = dict(item.split("=") for item in run.stdout.split())
    return {name: value if name == "ended" else int(value) for name, value in result.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("programs", nargs="+", metavar="NAME=PROGRAM")
    parser.add_argument("--seeds", type=int, nargs="+", default=[1, 2, 3, 4, 5])
    parser.add_argument("--seconds", type=int, default=300)
    parser.add_argument("--json")
    options = parser.parse_args()
    programs = [argument.split("=", 1) for argument in options.programs]
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        jobs = {
            (link, name): [pool.submit(play, program, link, options.seconds, seed) for seed in options.seeds]
            for link in LINKS
            for name, program in programs
        }
        results = {key: [job.result() for job in runs] for key, runs in jobs.items()}
    print("| Mouse | Loss | Outage | Round trip | Program | Dropped | Not sent | Late | Gap ms | Release p99 / max ms | Ended early |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for ((hertz, loss, outage, round_trip), name), runs in results.items():
        total = lambda key: sum(run[key] for run in runs)
        worst = lambda key: max(run[key] for run in runs)
        ended = [run["ended"] for run in runs if run["ended"] != "-"]
        print(
            f"| {hertz} Hz | {loss / 1000:g}% | {outage} ms | {round_trip} ms | {name} | {total('dropped')} of {total('moves')} | {total('moves') - total('arrived')} | {total('late')}"
            f" | {worst('longest_gap_ms')} | {worst('release_p99_ms')} / {worst('release_max_ms')} | {', '.join(ended) or 'no'} |"
        )
    if options.json:
        with open(options.json, "w") as file:
            json.dump([{"hertz": k[0][0], "loss": k[0][1], "outage_ms": k[0][2], "round_trip_ms": k[0][3], "program": k[1], "runs": runs} for k, runs in results.items()], file)


if __name__ == "__main__":
    main()
