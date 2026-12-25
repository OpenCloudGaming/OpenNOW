#!/usr/bin/env python3
"""Runs the Rust and Blood updater code on the same generated inputs and compares every line."""

import collections
import pathlib
import shutil
import subprocess
import sys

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


def same_but_column(a, b):
    """serde_json points at the bad byte of a string, `core_app.json` at the closing quote."""
    text = "invalid unicode code point at line "
    return text in a and a.rsplit(" column ", 1)[0] == b.rsplit(" column ", 1)[0]


def compare(mode, cases):
    lines = []
    for program in (RUST, BLOOD):
        result = subprocess.run([program, mode, cases], capture_output=True)
        if result.returncode:
            sys.exit(f"{program.name} {mode} exited with {result.returncode}: {result.stderr[-2000:].decode(errors='replace')}")
        lines.append(result.stdout.decode(errors="replace").split("\n")[:-1])
    rust, blood = lines
    if len(rust) != len(blood) or not rust:
        sys.exit(f"{mode}: Rust gave {len(rust)} results, Blood {len(blood)}")
    different = [(a, b) for a, b in zip(rust, blood) if a != b]
    columns = sum(same_but_column(a, b) for a, b in different)
    different = [(a, b) for a, b in different if not same_but_column(a, b)]
    verdicts = [(a, b) for a, b in different if (" ok" in a[:10]) != (" ok" in b[:10])]
    accepted = sum(" ok" in line[:10] for line in rust)
    kinds = collections.Counter(line.split(" ", 1)[1].split(" at line")[0][:44] for line in rust)
    print(f"{mode}: {len(rust)} cases, {accepted} accepted by Rust, {len(verdicts)} accepted by only one side, "
          f"{len(different)} different lines, {columns} with only the UTF-8 error column different, {len(kinds)} kinds of result")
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
    results = [compare("manifest", OUT / "manifests.bin")]
    sys.exit(0 if all(results) else 1)


main()
