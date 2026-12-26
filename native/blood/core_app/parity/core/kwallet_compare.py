#!/usr/bin/env python3
"""Checks that the Rust and Blood builds share KWallet, and that Blood never fails on it.

usage: with_kwallet.sh python3 kwallet_compare.py RUST_PROGRAM BLOOD_PROGRAM [ROUNDS]

KWallet cannot use about one in 100 of the sessions that programs open with it. Blood avoids those, but the Rust build
does not, so Rust gets several tries here. KWallet also ends a secret at its first zero character, so none has one.
keyring_compare.py does more, for stores without these faults.
"""
import json, random, subprocess, sys

RUST, BLOOD = sys.argv[1:3]
ROUNDS = int(sys.argv[3]) if len(sys.argv) > 3 else 300
rng = random.Random(1)
failures = checks = 0


def ask(program, op, account, **more):
    request = json.dumps(dict(op=op, service="app.opennow.auth", account=account, **more)) + "\n"
    return subprocess.run([program, "keyring"], input=request, capture_output=True, text=True, timeout=60, check=True).stdout.rstrip("\n")


def expect(label, got, wanted):
    global failures, checks
    checks += 1
    if got != wanted:
        failures += 1
        print(f"DIFFERENT {label}: {got[:300]!r} instead of {wanted[:300]!r}")


def secret_of(answer):
    return json.loads(answer[3:]) if answer.startswith('ok "') else answer


def text():
    return "".join(rng.choice('aZ9"\\\né漢🎮') for _ in range(rng.choice([0, 1, 15, 16, 17, 33, 200, 2600, 20000])))


def rust(op, account, wanted, **more):
    for _ in range(5):
        got = ask(RUST, op, account, **more)
        if got == wanted:
            break
    return got


def rust_reads(account, wanted):
    for _ in range(5):
        got = secret_of(ask(RUST, "get", account))
        if got == wanted:
            break
    return got


for n in range(ROUNDS):
    account = f"session:{n % 7}-{rng.choice(['plain', 'é漢🎮', 'a b=c;d', 'x' * 300])}"
    first, second = text(), text()
    expect("missing", ask(BLOOD, "get", account), "ok null")
    expect("save", ask(BLOOD, "set", account, secret=first), "ok null")
    expect("read", secret_of(ask(BLOOD, "get", account)), first)
    if n % 5 == 0:
        expect("Rust reads what Blood saved", rust_reads(account, first), first)
        for _ in range(5):
            rust("set", account, "ok null", secret=second)
            if rust_reads(account, second) == second:
                break
        expect("Blood reads what Rust saved", secret_of(ask(BLOOD, "get", account)), second)
    expect("replace", ask(BLOOD, "set", account, secret=first + "x"), "ok null")
    expect("read back", secret_of(ask(BLOOD, "get", account)), first + "x")
    if n % 5 == 0:
        expect("Rust reads what Blood replaced", rust_reads(account, first + "x"), first + "x")
        expect("Rust deletes", rust("delete", account, "ok null"), "ok null")
    else:
        expect("delete", ask(BLOOD, "delete", account), "ok null")
    expect("gone", ask(BLOOD, "get", account), "ok null")
    expect("delete what is missing", ask(BLOOD, "delete", account), "ok null")

print(f"{checks} checks, {failures} different")
sys.exit(failures != 0)
