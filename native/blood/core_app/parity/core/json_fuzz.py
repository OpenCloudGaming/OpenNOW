#!/usr/bin/env python3
"""Parses the same generated documents with both builds and compares values, both text forms and errors.

usage: json_fuzz.py RUST_PROGRAM BLOOD_PROGRAM [CASES] [SEED]
"""
import json, random, struct, subprocess, sys

RUST, BLOOD = sys.argv[1:3]
CASES = int(sys.argv[3]) if len(sys.argv) > 3 else 200000
rng = random.Random(int(sys.argv[4]) if len(sys.argv) > 4 else 1)
WORDS = ["a", "", "id", "é", "漢", "😀", "\\u00e9", "\\ud83d\\ude00", "\\ud800", "\\udc00x", "\\n\\t\\b\\f\\r\\/\\\\\\\"", "\\u0000", "\\u001f", "\x7f", "\u2028", "\\x", "\\u12", "\t"]
NUMBERS = ["0", "-0", "0.0", "-0.0", "1e5", "1E-7", "1e400", "1e-400", "01", "1.", ".5", "+1", "-", "5e-324", "2.2250738585072011e-308", "1.7976931348623157e308", "1.7976931348623159e308", "9007199254740993", "123456789012345680.0", "0.1e1", "1e", "NaN", "Infinity"]


def number():
    kind = rng.randrange(6)
    if kind == 0:
        return rng.choice(NUMBERS)
    if kind == 1:
        return str(rng.choice([2**31, 2**53, 2**63, 2**64]) * rng.choice([1, -1]) + rng.randint(-2, 2))
    if kind == 2:
        value = struct.unpack("<d", struct.pack("<Q", rng.getrandbits(64)))[0]
        return repr(value) if value == value and abs(value) != float("inf") else "1.5"
    if kind == 3:
        return str(round(rng.uniform(-1e6, 1e6), rng.randint(0, 8)))
    if kind == 4:
        return "".join(rng.choice("0123456789") for _ in range(rng.randint(1, 40))) + rng.choice(["", ".25", "e10", "E+3", "e-30"])
    return str(rng.randint(-1000, 1000))


def text():
    return '"' + "".join(rng.choice(WORDS) for _ in range(rng.randint(0, 4))) + '"'


def space():
    return rng.choice(["", "", "", " ", "\n", "\t", "\r\n"])


def value(depth):
    kind = rng.randrange(8 if depth < 5 else 5)
    if kind < 2:
        return number()
    if kind < 4:
        return text()
    if kind == 4:
        return rng.choice(["true", "false", "null", "True", "nul"] if rng.random() < 0.1 else ["true", "false", "null"])
    items = [value(depth + 1) for _ in range(rng.randint(0, 4))]
    if kind == 5:
        return "[" + ",".join(space() + item + space() for item in items) + "]"
    return "{" + ",".join(space() + text() + space() + ":" + space() + item + space() for item in items) + "}"


def document():
    if rng.random() < 0.002:
        depth = rng.randint(120, 135)
        return b"[" * depth + b"]" * depth
    data = bytearray((space() + value(0) + space()).encode())
    for _ in range(rng.choice([0, 0, 0, 1, 2])):
        at = rng.randrange(len(data) + 1)
        change = rng.randrange(3)
        if change == 0:
            del data[at:]
        elif change == 1:
            data[at:at] = rng.choice([b",", b"}", b"]", b":", b'"', b"\\", b"\xff", b"\xc3", b"\x00", b"\xed\xa0\x80", b" ", b"x", b"\xef\xbb\xbf"])
        else:
            del data[at : at + 1]
    return bytes(data)


def answers(program, lines):
    return subprocess.run([program, "json"], input=lines, capture_output=True, check=True).stdout.split(b"\n")[:-1]


documents = [document() for _ in range(CASES)]
lines = b"".join(d.hex().encode() + b"\n" for d in documents)
rust, blood = answers(RUST, lines), answers(BLOOD, lines)
if len(rust) != CASES or len(blood) != CASES:
    sys.exit(f"{len(rust)} and {len(blood)} answers to {CASES} documents")
wrong = [i for i in range(CASES) if rust[i] != blood[i]]
for i in wrong[:10]:
    print(documents[i][:300], "\n  rust ", rust[i][:300], "\n  blood", blood[i][:300])
print(f"{CASES} documents, {sum(a.startswith(b'ok') for a in rust)} valid, {len(wrong)} different")
sys.exit(bool(wrong))
