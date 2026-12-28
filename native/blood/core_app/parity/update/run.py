#!/usr/bin/env python3
"""Runs the Rust and Blood updater code on the same generated inputs and compares every line."""

import collections
import pathlib
import subprocess
import sys
import tempfile

from workspace import copy_workspace

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE / "out"
RUST = HERE / "rust/target/release/opennow-update-parity"
BLOOD = OUT / "blood-parity"


def build_blood():
    copy_workspace(OUT / "workspace")
    subprocess.run(["blood", "build", "core_app.update_parity.main", "-o", BLOOD], cwd=OUT / "workspace", check=True)


DECODER = ("corrupt deflate stream", "incomplete deflate stream", "File is larger than its declared uncompressed size")


def damaged_deflate(rust, blood):
    """Both refuse a damaged stream but at another point, or Rust reads zeros from before its start."""
    late = blood.endswith(DECODER[0])
    return late or (rust.endswith(DECODER) and blood.endswith(DECODER))


def newer_letters(rust, blood):
    """Blood's Unicode tables are newer, so it may pair more letters, never fewer or others."""
    return set(rust.split(" ")) < set(blood.split(" "))


KNOWN = {
    "archive": (damaged_deflate, "damaged deflate data"),
    "case": (newer_letters, "letters newer than Rust's Unicode tables"),
}

def compare(mode, cases, *more):
    lines = []
    for program in (RUST, BLOOD):
        result = subprocess.run([program, mode, cases, *more], capture_output=True)
        if result.returncode:
            sys.exit(f"{program.name} {mode} exited with {result.returncode}: {result.stderr[-2000:].decode(errors='replace')}")
        lines.append(result.stdout.decode(errors="replace").split("\n")[:-1])
    rust, blood = lines
    if len(rust) != len(blood) or not rust:
        sys.exit(f"{mode}: Rust gave {len(rust)} results, Blood {len(blood)}")
    different = [(a, b) for a, b in zip(rust, blood) if a != b]
    rule, reason = KNOWN.get(mode, (lambda *_: False, ""))
    known = [pair for pair in different if rule(*pair)]
    rust_only = sum(" ok" in a[:10] for a, _ in known)
    different = [pair for pair in different if pair not in known]
    verdicts = [(a, b) for a, b in different if (" ok" in a[:10]) != (" ok" in b[:10])]
    accepted = sum(" ok" in line[:10] for line in rust)
    kinds = collections.Counter(line.partition(" ")[2].split(" at line")[0][:44] for line in rust)
    print(f"{mode}: {len(rust)} cases, {accepted} accepted by Rust, {len(verdicts)} accepted by only one side, "
          f"{len(different)} different lines, {len(kinds)} kinds of result")
    if known:
        print(f"  {len(known)} more differ on {reason} only, {rust_only} of them accepted by Rust alone")
    for a, b in (verdicts + different)[:12]:
        print(f"  rust:  {a}\n  blood: {b}")
    if "-v" in sys.argv:
        for kind, count in kinds.most_common(40):
            print(f"  {count:7} {kind}")
    return not different


def locks_agree():
    """Each program holds `apply.lock` in turn while both are asked whether a helper runs."""
    agree = True
    for holder in (RUST, BLOOD):
        with tempfile.TemporaryDirectory() as directory:
            def answers():
                return [subprocess.run([asker, "is-held", directory], capture_output=True, text=True, check=True).stdout.strip()
                        for asker in (RUST, BLOOD)]
            process = subprocess.Popen([holder, "hold", directory], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            process.stdout.readline()
            held = answers()
            process.communicate()
            freed = answers()
        print(f"lock held by {holder.name}: Rust says {held[0]}, Blood says {held[1]}; released: {freed[0]}, {freed[1]}")
        agree = agree and held == ["true"] * 2 and freed == ["false"] * 2
    return agree


def main():
    OUT.mkdir(exist_ok=True)
    subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=HERE / "rust", check=True)
    build_blood()
    subprocess.run([RUST, "generate", OUT], check=True)
    memory = "/dev/shm" if pathlib.Path("/dev/shm").is_dir() else None
    if not locks_agree():
        sys.exit("lock: a helper and a core of different languages do not see each other")
    with tempfile.TemporaryDirectory(dir=memory) as work:
        results = [compare("manifest", OUT / "manifests.bin"), compare("case", OUT / "manifests.bin"), compare("archive", OUT / "archives.bin", work),
                   compare("transaction", OUT / "transactions.bin", work)]
    sys.exit(0 if all(results) else 1)


if __name__ == "__main__":
    main()
