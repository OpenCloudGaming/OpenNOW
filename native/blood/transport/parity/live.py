#!/usr/bin/env python3
"""Plays the same sessions with the Rust and the Blood client over local sockets and compares what the
server receives and what each client reports, log templates included.

usage: live.py RUST_PROGRAM BLOOD_PROGRAM [--seeds N ...] [--scenarios NAME ...]

Compared item by item and in order: channels, input, controller output, cursor commands, recovery requests,
frame acknowledgements, microphone packets, events, video and audio frames. The transport's own clock is
masked. Messages sent on a timer are compared by kind, and by count within a margin; a repeated request for
the same lost frame may come once more or once less. Pings may differ by 40%: they are due every 20 ms, but
Rust waits with a socket timeout, which the system rounds up to its own tick, so it sends one about every
31 ms. Acknowledgements travel on an unordered channel, so their order does not count. A session may end with
up to four audio frames or acknowledgements still on their way. On Windows, Rust may miss up to four audio
packets that Blood has, but not the other way round; `lost_by_rust` says why.

Two sessions of the same client can differ: a stop can lose the last key releases, in Rust more often than in
Blood. That Rust lost them is allowed; Blood must send them in one of its plays. On a difference both clients play again, up to three times, and any equal pair counts; the plays it
took are printed.
"""
import argparse
import re
import subprocess
import sys
from collections import defaultdict

SCENARIOS = ["unified", "dedicated", "plain", "refused", "termination", "malformed", "silence",
             "control_channel_reliable", "control_channel_partially_reliable", "input_channel_partially_reliable"]
KEEPALIVE, FRAME_PACING, FRAME_ACK, INPUT, QOS_REPORT, WRAPPED_INPUT, NACK = 0x200, 0x203, 0x204, 0x206, 0x207, 0x20D, 0x317
INVALIDATION, REPEATED = 0x301, "repeated request for a new reference"
CURSOR_CAPTURE, CURSOR_TRACKING = 0x308, 0x30D
IN_FLIGHT = 4
PLAYS = 3


def commands(data):
    at = 0
    while at + 4 <= len(data):
        code, length = int.from_bytes(data[at:at + 2], "little"), int.from_bytes(data[at + 2:at + 4], "little")
        yield code, data[at + 4:at + 4 + length]
        at += 4 + length
    if at != len(data):
        yield "tail", data[at:]


def without_clock(code, payload):
    """Hides timestamps the transport took from its own clock. The ones the input brought are random."""
    payload = bytearray(payload)
    if code == WRAPPED_INPUT:
        for start in (1, len(payload) - 8):
            if 0 < int.from_bytes(payload[start:start + 8], "big") < 1 << 32:
                payload[start:start + 8] = b"T" * 8
    if code == INPUT:
        for start in (len(payload) - 8, len(payload) - 16):
            if start >= 0 and 0 < int.from_bytes(payload[start:start + 8], "little") < 1 << 32:
                payload[start:start + 8] = b"T" * 8
    return bytes(payload)


def play(server, client, scenario, seed):
    run = subprocess.run([server, "serve", client, scenario, str(seed)], capture_output=True, text=True)
    exact, timed = defaultdict(list), defaultdict(int)
    if run.returncode != 0:
        exact["failed"].append(run.stderr[-600:])
    for line in run.stdout.splitlines():
        _, kind, *rest = line.split(" ")
        if kind == "NEVER":
            exact["failed"].append(line)
        elif kind == "ping":
            timed[line.split(" ", 2)[2]] += 1
        elif kind == "data":
            label, data = rest[0], bytes.fromhex(rest[1] if len(rest) > 1 else "")
            for code, payload in commands(data):
                if code in (KEEPALIVE, QOS_REPORT, CURSOR_TRACKING) or (code == CURSOR_CAPTURE and payload[0]):
                    timed[f"{label} {code:#x} of {len(payload)} bytes"] += 1
                elif code == NACK:
                    if payload not in exact[f"{label} nack"]:
                        exact[f"{label} nack"].append(payload)
                elif code == INVALIDATION and (code, payload.hex()) in exact[label]:
                    timed[REPEATED] += 1
                elif code == FRAME_ACK:
                    exact[f"{label} acknowledged"].append((len(payload), payload[:8].hex()))
                elif code == FRAME_PACING:
                    timed[f"{label} pacing of {len(payload)} bytes"] += 1
                else:
                    exact[label].append((code, without_clock(code, payload).hex()))
        elif kind != "section":
            exact["events" if kind == "event" else "opened" if kind == "open" else kind].append(line.split(" ", 1)[1])
    notes = {re.sub(r"0x[0-9a-f]+|kind=(stun|dtls|other)|(raw|nattBytes|elapsed)=\S+|\d[\d.]*", "#", line) for line in run.stderr.splitlines()}
    return exact, timed, notes


def lost_by_rust(rust, blood):
    """A receive that times out on Windows can lose the datagram that arrives at that moment. The Rust client
    waits that way, so it now and then misses an audio packet. The next one is then marked as not contiguous."""
    left, right = ([frame.split(" ")[:7] + frame.split(" ")[8:] for frame in side] for side in (rust, blood))
    rest = iter(right)
    return len(right) - len(left) <= IN_FLIGHT and all(frame in rest for frame in left)


def same_but_for_the_end(name, left, right):
    """What was still on its way when the session ended. A stop also races with the last command sent."""
    if sys.platform == "win32" and name == "audio" and lost_by_rust(left, right):
        return True
    shared = min(len(left), len(right))
    if name == "control_channel_reliable" and len(left) < len(right):  # Rust lost the last releases.
        return left == right[:shared] and all(code in (INPUT, WRAPPED_INPUT) for code, _ in right[shared:])
    if "acknowledged" in name or name == "audio":
        return left[:shared] == right[:shared] and max(len(left), len(right)) - shared <= IN_FLIGHT
    return name == "error" and set(left) == set(right) and max(len(left), len(right)) - shared <= 1


def differences(rust, blood):
    for name in sorted(rust[0].keys() | blood[0].keys()):
        left, right = rust[0][name], blood[0][name]
        if "acknowledged" in name:  # The channel is unordered.
            left, right = (sorted(side, key=lambda sent: int.from_bytes(bytes.fromhex(sent[1])[4:8], "little")) for side in (left, right))
        if left == right or same_but_for_the_end(name, left, right):
            continue
        at = next((at for at, pair in enumerate(zip(left, right)) if pair[0] != pair[1]), min(len(left), len(right)))
        yield f"{name}: {len(left)} and {len(right)}, first at {at}\n      rust:  {str(left[at:at + 2])[:300]}\n      blood: {str(right[at:at + 2])[:300]}"
    for name in sorted(rust[1].keys() | blood[1].keys()):
        left, right = rust[1][name], blood[1][name]
        margin = 1 if name == REPEATED else 3 + max(left, right) * (0.4 if "ping" in name.lower() or ":loc1" in name else 0.15)
        if abs(left - right) > margin:
            yield f"{name}: sent {left} and {right} times"
    for name, lines in (("only rust", rust[2] - blood[2]), ("only blood", blood[2] - rust[2])):
        for line in sorted(lines):
            yield f"{name} notes: {line[:1000]}"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seeds", type=int, nargs="+", default=[1])
    parser.add_argument("--scenarios", nargs="+", default=SCENARIOS)
    options = parser.parse_args()
    failed = False
    for seed in options.seeds:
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
