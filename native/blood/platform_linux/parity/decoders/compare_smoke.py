#!/usr/bin/env python3
"""Runs the Rust `mediacodec_smoke` example and the Blood port of it against the same scripted bridge and
compares what they print, how they exit and every byte they send. Usage: compare_smoke.py RUST BLOOD"""
import re
import struct
import sys
import tempfile
from pathlib import Path

from compare_mediacodec import BYE, CLOSE, DRAIN, HANG_UP, OK, OPENED, POLL, SUBMIT, error, message, name, result, run

W, H = 1280, 720
TIMES = 987_654_321, 987_687_654


def black(pts, luma=16, chroma=128, spot=None):
    body = bytearray(bytes([luma]) * (W * H) + bytes([chroma]) * (W * H // 2))
    if spot is not None:
        body[spot] = 200
    return struct.pack(">QII", pts, W * H, W * H // 2) + body


def session(pts=TIMES[0], close=BYE, **changes):
    return [OK, {SUBMIT: result(0, black(pts, **changes)), POLL: result(), DRAIN: result(1), CLOSE: close}]


def cases():
    usual = ["SOCKET", "STREAM"]
    yield "passes", usual, [session(), session(TIMES[1])]
    yield "nearly black", usual, [session(luma=18, chroma=126), session(TIMES[1])]
    yield "second session wrong", usual, [session(), session(TIMES[0])]
    yield "wrong timestamp", usual, [session(5)]
    for label, spot in {"first": 0, "middle": W * 360 + 640, "last": W * H - 1, "chroma": W * H + W * 180, "unchecked": 7}.items():
        yield f"{label} pixel wrong", usual, [session(spot=spot), session(TIMES[1])]
    yield "too bright", usual, [session(luma=19)]
    yield "software codec", usual, [[message(OPENED, name(software=1))]]
    yield "refused", usual, [[error(1)]]
    yield "fails on the picture", usual, [[OK, error(1), BYE]]
    yield "hangs up", usual, [[OK, HANG_UP]]
    yield "refuses to close", usual, [session(close=error(1))]
    yield "no arguments", [], []
    yield "no stream", ["SOCKET"], []
    yield "one too many", [*usual, "more"], []
    yield "no such stream", ["SOCKET", "/nonexistent"], []
    yield "no such socket", ["/nonexistent", "STREAM"], []
    yield "empty stream", ["SOCKET", "/dev/null"], [session()]


def outcome(program, arguments, sessions):
    code, printed, errors, sent = run([*program, *arguments], [], sessions, scripted=True)
    # anyhow quotes the system for a file; the port names the file.
    errors = re.sub(r"Error: (cannot read|No such file).*", "Error: no such stream", errors)
    return code, re.sub(r"elapsed_ms=\d+", "elapsed_ms=N", printed), errors, sent


def main():
    failed = 0
    with tempfile.NamedTemporaryFile() as stream:
        Path(stream.name).write_bytes(b"\0\0\0\x01\x67\0\0\0\x01\x65black")
        for label, arguments, sessions in cases():
            arguments = [stream.name if argument == "STREAM" else argument for argument in arguments]
            theirs, ours = outcome([sys.argv[1]], arguments, sessions), outcome([sys.argv[2], "mediacodec-smoke"], arguments, sessions)
            failed += theirs != ours
            print(f"{'ok' if theirs == ours else 'DIFFERENT'}: {label}: {theirs[0]} {(theirs[2] or theirs[1]).splitlines()[-1][:150]}")
            if theirs != ours:
                print(f"  rust:  {theirs[:3]!r} {[len(one) for one in theirs[3]]}\n  blood: {ours[:3]!r} {[len(one) for one in ours[3]]}")
    sys.exit(failed != 0)


if __name__ == "__main__":
    main()
