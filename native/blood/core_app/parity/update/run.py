#!/usr/bin/env python3
"""Runs the Rust and Blood updater code on the same generated inputs and compares every line."""

import collections
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
WORKSPACE = HERE.parents[2]
OUT = HERE / "out"
RUST = HERE / "rust/target/release/opennow-update-parity"
BLOOD = OUT / "blood-parity"


def build_blood():
    """`blood build` leaves out files named `*_test.blood`, so build a copy in which none are."""
    copy = OUT / "workspace"
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(WORKSPACE, copy, ignore=shutil.ignore_patterns(".blood", "out", "target"))
    for path in copy.rglob("*_test.blood"):
        path.rename(path.with_name(path.stem + "_module.blood"))
    subprocess.run(["blood", "build", "core_app.update_parity.main", "-o", BLOOD], cwd=copy, check=True)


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


def main():
    OUT.mkdir(exist_ok=True)
    subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=HERE / "rust", check=True)
    build_blood()
    subprocess.run([RUST, "generate", OUT], check=True)
    memory = "/dev/shm" if pathlib.Path("/dev/shm").is_dir() else None
    with tempfile.TemporaryDirectory(dir=memory) as work:
        results = [compare("manifest", OUT / "manifests.bin"), compare("case", OUT / "manifests.bin"), compare("archive", OUT / "archives.bin", work)]
    sys.exit(0 if all(results) else 1)


main()
