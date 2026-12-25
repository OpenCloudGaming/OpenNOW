#!/usr/bin/env python3
"""Compares the Rust and Blood parity programs on generated and malformed inputs.

usage: compare.py RUST_PROGRAM BLOOD_PROGRAM [--seed N] [--cases N]
"""
import argparse
import random
import subprocess
import sys

WORDS = ["token", "Token", "TOKEN", "to\u212aen", "pa\u017f\u017fword", "password", "secret", "Authorization",
         "authorization", "Bearer", "bearer", "GFNJWT", "gfnjwt", "basic", "http://", "https://", "HTTPS://x.y/z",
         "wss://", "/home/", "/HOME/alice/x", "/users/", "/Users/Bob", "C:\\Users\\Alice", "c:\\\\users\\\\bob\\\\v",
         "d:\\users\\", "user@example.com", "@", "access_token", "my_secret_key", "x_token_y", "stats", "HEVC",
         "caf\u00e9", "\U0001f3ae", "\u00e9token", "1token", "a", "abc.def", "outcome=ok", "\u2026"]
GLUE = [" ", "  ", "\t", "\n", "\r", "\u00a0", "\u2003", "\u3000", "\u0085", "\x00", "\x1b", "\u200b", "=", ":", " = ",
        ": ", "\"", "'", "\\", "\\\"", "\\'", ",", ";", "{", "}", "[", "(", ")", ".", "_", "-", "", "", ""]


def line(rng):
    return "".join(rng.choice(rng.choice((WORDS, GLUE))) for _ in range(rng.randint(0, 24)))


def timestamp(rng):
    year = rng.choice(["2026", "0000", "9999", "1969", "2024", "+2026", "-1", "+262142", "+262143", "-262143", "-262144",
                       "20260", "26", "", "+99999999999999999999", " 2026", "1900", "2000"])
    pair = lambda: rng.choice(["01", "1", "02", "12", "28", "29", "30", "31", "00", "13", "23", "24", "59", "60", "61",
                               " 5", "", "003", "\u00a02"])
    fraction = rng.choice(["", ".", ".1", ".123", ".000", ".999999999", ".1234567891234", ".x"])
    tail = rng.choice(["Z", "Z", "", "ZZ", "z", " ", "+00:00", "."])
    text = f"{year}-{pair()}-{pair()}{rng.choice('TTTTt ')}{pair()}:{pair()}:{pair()}{fraction}{tail}"
    if rng.random() < 0.3:
        text = rng.choice(["0", "-0", "+5", "-5", "+-5", "-+5", "--5", "+", "-", "", "00012", "1.5", "0x10", "\u0661",
                           "9223372036854775807", "9223372036854775808", "-9223372036854775808",
                           "-9223372036854775809", "1766683660000", "12Z", "1_000"])
    return text


def arbitrary(rng):
    points = [rng.choice((rng.randrange(0x80), rng.randrange(0x800), rng.randrange(0x3100), rng.randrange(0x110000)))
              for _ in range(rng.randint(0, 80))]
    return "".join(chr(point) for point in points if not 0xD800 <= point <= 0xDFFF)


def cases(rng, count):
    for _ in range(count):
        text = rng.choice((line, line, line, arbitrary))(rng)
        for operation in ("redact-trace", "redact-480", "redact-20", "clean-48"):
            yield operation, text
        yield "timestamp", timestamp(rng)
    for size in (479, 480, 481, 4095, 4096, 4097, 20000):
        for unit in ("x", "\u00e9", "\U0001f3ae", "a ", "token=1 ", "\"token\": \"\\\""):
            yield "failure-reason", (unit * size)[:size]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("rust")
    parser.add_argument("blood")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--cases", type=int, default=50000)
    options = parser.parse_args()
    requests = list(cases(random.Random(options.seed), options.cases))
    data = "".join(f"{operation} {text.encode().hex()}\n" for operation, text in requests).encode()
    answers = []
    for program in (options.rust, options.blood):
        run = subprocess.run([program], input=data, capture_output=True)
        if run.returncode != 0:
            sys.exit(f"{program} exited {run.returncode}: {run.stderr.decode()[:2000]}")
        answers.append(run.stdout.decode().split("\n")[:-1])
    rust, blood = answers
    if not len(rust) == len(blood) == len(requests):
        sys.exit(f"{len(requests)} requests, {len(rust)} Rust answers, {len(blood)} Blood answers")
    totals, failures = {}, {}
    for (operation, text), expected, actual in zip(requests, rust, blood):
        totals[operation] = totals.get(operation, 0) + 1
        if expected != actual:
            failures.setdefault(operation, []).append((text, expected, actual))
    for operation, total in totals.items():
        print(f"{operation}: {total - len(failures.get(operation, []))}/{total} equal")
    for operation, found in failures.items():
        for text, expected, actual in sorted(found, key=lambda item: len(item[0]))[:4]:
            print(f"{operation} {text!r}\n  rust  {bytes.fromhex(expected).decode()!r}"
                  f"\n  blood {bytes.fromhex(actual).decode()!r}")
    sys.exit(1 if failures else 0)


main()
