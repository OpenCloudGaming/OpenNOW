#!/usr/bin/env python3
"""Compares the WebRTC compatibility session of the Blood transport with the shipped Rust one.

    ./peer.py RUST_PROGRAM BLOOD_PROGRAM [--seeds 1 2 3] [--scenarios NAME ...]

First both read the same 1,500 offers, most of them damaged, with 4,000 candidates, 500 host names and
500 input packets, and must give the same answers, errors and log lines. Then a Rust server plays whole
sessions with each client over local sockets and compares what it received, what the client reported and
its log lines.

Hidden before comparing: random credentials, fingerprints, stream ids and ports, the numbers in log lines,
and where the SDP parser stopped, which Rust reports as a memory address. Keyframe requests, statistics and
heartbeats follow timers, so their counts may differ by 3 and 15%. Reports of dropped frames follow a timer
too, so what they add up to is compared instead of each report. As in live.py, both clients play a
session up to three times and any equal pair counts.
"""
import argparse
import pathlib
import re
import subprocess
import sys
import tempfile
from collections import Counter, defaultdict

SCENARIOS = ["full", "hevc", "hevc10", "high", "microphone", "lite", "trickle", "legacy", "odd", "late", "loss",
             "overload", "malformed", "candidates", "close", "silence", "mute", "absent"]
PLAYS = 3
DROPS = re.compile(r"WebRTC media dropped video=(\d+) audio=(\d+) awaiting_keyframe=(\w+)")
RANDOM = [(re.compile(pattern, re.M), text) for pattern, text in [
    (r"^(a=ice-ufrag:|a=ice-pwd:|a=fingerprint:sha-256 ).*$", r"\1#"),
    (r"^(o=\S+ )\d+", r"\1#"),
    (r"^a=ssrc:.*$|^a=ssrc-group:.*$|^a=msid:.*$|^a=msid-semantic:.*$", "a=ssrc"),
    (r"(candidate:\S+ 1 udp \d+ \S+ )\d+", r"\1#"),
    (r"( ufrag )\S+", r"\1#"),
]]


def without_random(text):
    for pattern, replacement in RANDOM:
        text = pattern.sub(replacement, text)
    return text


def readable(line):
    """One result with its hexadecimal parts as text."""
    words = line.split(" ")
    if words[0] == "refused":
        text = bytes.fromhex(words[2]).decode()
        return f"refused {words[1]} " + (text.split("SDP parse:")[0] + "SDP parse" if "SDP parse:" in text else text)
    if words[0] == "answer":
        return "\n".join(["answer", without_random(bytes.fromhex(words[1]).decode()), words[2], without_random(bytes.fromhex(words[3]).decode()), *words[4:]])
    return line


def note(line):
    return re.sub(r"\d[\d.:]*", "#", line)


def compare_offers(rust, blood, seed):
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run([rust, "generate", folder, str(seed)], check=True)
        cases = pathlib.Path(folder) / "offers.cases"
        results = []
        for program in (rust, blood):
            run = subprocess.run([program, "offers", cases], capture_output=True, text=True)
            # How far a session gets before it is stopped is a matter of luck.
            logs = [path for path in (pathlib.Path(f"{cases}.log.previous"), pathlib.Path(f"{cases}.log")) if path.exists()]
            notes = [note(line) for path in logs for line in path.read_text().splitlines()
                     if "webrtc-ice" not in line and "webrtc-connection" not in line]
            for path in logs:
                path.unlink()
            results.append(([readable(line) for line in run.stdout.splitlines()], notes, run.returncode, run.stderr[-300:]))
    same = True
    for name, left, right in zip(("results", "log lines"), results[0], results[1]):
        wrong = [at for at in range(max(len(left), len(right))) if left[at:at + 1] != right[at:at + 1]]
        print(f"seed {seed} offers: {len(left)} {name}, {f'{len(wrong)} DIFFERENT' if wrong else 'equal'}", flush=True)
        for at in wrong[:6]:
            for a, b in zip((left[at:at + 1] or [""])[0].split("\n"), (right[at:at + 1] or [""])[0].split("\n")):
                if a != b:
                    print(f"    {at} rust:  {a[:300]}\n    {at} blood: {b[:300]}")
                    break
            else:
                print(f"    {at} one is longer")
        same &= not wrong
    if results[0][2:] != results[1][2:]:
        print("    exit", results[0][2:], results[1][2:])
        same = False
    return same


def play(server, client, scenario, seed):
    run = subprocess.run([server, "serve-peer", client, scenario, str(seed)], capture_output=True, text=True)
    exact, timed = defaultdict(list), defaultdict(int)
    dropped = Counter()
    if run.returncode != 0:
        exact["failed"].append(run.stderr[-600:])
    for line in run.stdout.splitlines():
        _, kind, *rest = line.split(" ")
        if kind == "NEVER":
            exact["failed"].append(line)
        elif kind == "keyframe" or kind == "stats":
            timed[line.split(" ", 1)[1]] += 1
        elif report := DROPS.search(line):
            dropped.update({"video": int(report[1]), "audio": int(report[2]), f"reports awaiting_keyframe={report[3]}": 0})
        elif kind == "data" and rest[2] == "02000000" and rest[0] == "input_channel_v1":
            timed["heartbeat"] += 1
        elif kind == "data" and rest[2].startswith("23"):
            exact[rest[0]].append(rest[1] + " 23" + "T" * 16 + rest[2][18:])
        elif kind != "section":
            name = {"event": "events", "open": "opened"}.get(kind, rest[0] if kind == "data" else kind)
            exact[name].append(line.split(" ", 1)[1])
    if dropped:
        exact["dropped"] = [f"{name} {count}" for name, count in sorted(dropped.items())]
    notes = {re.sub(r"\d+", "#", line) for line in run.stderr.splitlines()}
    return exact, timed, notes


def differences(rust, blood):
    for name in sorted(rust[0].keys() | blood[0].keys()):
        left, right = rust[0][name], blood[0][name]
        if left != right:
            at = next((at for at, pair in enumerate(zip(left, right)) if pair[0] != pair[1]), min(len(left), len(right)))
            yield f"{name}: {len(left)} and {len(right)}, first at {at}\n      rust:  {str(left[at:at + 2])[:300]}\n      blood: {str(right[at:at + 2])[:300]}"
    for name in sorted(rust[1].keys() | blood[1].keys()):
        left, right = rust[1][name], blood[1][name]
        if abs(left - right) > 3 + max(left, right) * 0.15:
            yield f"{name}: {left} and {right} times"
    for name, lines in (("only rust", rust[2] - blood[2]), ("only blood", blood[2] - rust[2])):
        for line in sorted(lines):
            yield f"{name} notes: {line[:400]}"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seeds", type=int, nargs="+", default=[1])
    parser.add_argument("--scenarios", nargs="*", default=SCENARIOS)
    options = parser.parse_args()
    failed = False
    for seed in options.seeds:
        failed |= not compare_offers(options.rust, options.blood, seed)
        for scenario in options.scenarios:
            rust, blood = [], []
            for plays in range(1, PLAYS + 1):
                rust.append(play(options.rust, options.rust, scenario, seed))
                blood.append(play(options.rust, options.blood, scenario, seed))
                found = min((list(differences(left, right)) for left in rust for right in blood), key=len)
                if not found:
                    break
            items = sum(map(len, rust[0][0].values()))
            print(f"seed {seed} {scenario}: {items} items, {'DIFFERENT' if found else 'equal'} after {plays} plays", flush=True)
            for line in found:
                print(f"    {line}")
            failed |= bool(found)
    sys.exit(failed)


if __name__ == "__main__":
    main()
