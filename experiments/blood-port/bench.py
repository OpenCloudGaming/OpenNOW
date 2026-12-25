#!/usr/bin/env python3
"""Builds both sides, proves parity, then times them head to head. See README.md.

    ./bench.py [--rounds N] [--samples N] [--core N]

Every binary runs `samples` passes per round. Rounds interleave the binaries so machine drift hits
all of them. Results go to stdout and out/results.md.
"""

import argparse
import hashlib
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
V3 = {"RUSTFLAGS": "-C target-cpu=x86-64-v3"}
SAME = ["--features", "same-shape"]
# label -> (target directory, extra environment, extra cargo arguments)
RUST = {
    "Rust": ("target", {}, []),
    "Rust, x86-64-v3": ("target-v3", V3, []),
    "Rust, same shape": ("target-same", {}, SAME),
    "Rust, same shape, x86-64-v3": ("target-v3-same", V3, SAME),
}
# label -> (output directory, extra environment). Blood targets x86-64-v3 unless told otherwise.
BLOOD = {
    "Blood": ("generic", {"BLOOD_CPU": "generic"}),
    "Blood, x86-64-v3": ("v3", {}),
}
INPUTS = {
    "nvst": ["h265-clean.trace", "h265-loss2.trace", "av1-clean.trace"],
    "catalog": ["catalog-100.json", "catalog-900.json"],
}


def run(command, cwd=HERE, env=None, **kwargs):
    return subprocess.run([str(part) for part in command], cwd=cwd, env=os.environ | (env or {}), check=True, **kwargs)


def binaries(slice_name):
    """`same-shape` changes only the streamer slice."""
    rust = {label: HERE / "rust" / spec[0] / "release" / slice_name for label, spec in RUST.items()}
    if slice_name == "catalog":
        rust = {label: path for label, path in rust.items() if "same" not in label}
    return rust | {label: HERE / "bin" / directory / slice_name for label, (directory, _) in BLOOD.items()}


def build():
    for target, env, extra in RUST.values():
        run(["cargo", "build", "--release", "--locked", "--quiet", "--target-dir", target, *extra], HERE / "rust", env)
    for directory, env in BLOOD.values():
        (HERE / "bin" / directory).mkdir(parents=True, exist_ok=True)
        for name in INPUTS:
            run(["blood", "build", f"{name}.cli.main", "-o", f"../bin/{directory}/{name}"], HERE / "blood", env, stdout=subprocess.DEVNULL)
    run([HERE / "rust/target/release/generate", HERE / "data"], stdout=subprocess.DEVNULL)


def parity():
    lines = ["| Slice | Input | Output lines | sha256 | Identical |", "|---|---|---|---|---|"]
    same = True
    cases = [("nvst", "fuzz.traces"), ("catalog", "fuzz.catalogs")]
    cases += [("nvst", name) for name in INPUTS["nvst"]]
    for name in INPUTS["catalog"]:
        framed = HERE / "data" / f"{name}.framed"
        document = (HERE / "data" / name).read_bytes()
        framed.write_bytes(len(document).to_bytes(4, "little") + document)
        cases.append(("catalog", framed.name))
    for slice_name, data in cases:
        outputs = [
            run([path, "parity", HERE / "data" / data], stdout=subprocess.PIPE).stdout for path in binaries(slice_name).values()
        ]
        equal = all(output == outputs[0] for output in outputs)
        same &= equal
        digest = hashlib.sha256(outputs[0]).hexdigest()[:16]
        lines.append(f"| {slice_name} | {data} | {outputs[0].count(b'\n'):,} | {digest} | {'yes' if equal else 'NO'} |")
    return same, "\n".join(lines)


def timings(rounds, samples, core):
    out = []
    for slice_name, inputs in INPUTS.items():
        for data in inputs:
            rows = {label: [] for label in binaries(slice_name)}
            for _ in range(rounds):
                for label, path in binaries(slice_name).items():
                    command = ["taskset", "-c", core, path, "bench", HERE / "data" / data, samples]
                    text = run(command, stdout=subprocess.PIPE, text=True).stdout
                    rows[label].append([int(line.split()[0]) / 1e6 for line in text.splitlines()])
            shipped = statistics.median(sum(rows["Rust"], []))
            size = (HERE / "data" / data).stat().st_size / 1e6
            out.append(f"\n**{data}** ({size:.1f} MB)\n")
            out.append("| Build | median ms | min ms | median ms of each round | MB/s | time vs Rust as shipped |")
            out.append("|---|---|---|---|---|---|")
            for label, groups in rows.items():
                every = sum(groups, [])
                median = statistics.median(every)
                spread = ", ".join(f"{statistics.median(group):.2f}" for group in groups)
                out.append(
                    f"| {label} | {median:.2f} | {min(every):.2f} | {spread} | {size / median * 1000:,.0f} | {median / shipped:.2f}x |"
                )
    return "\n".join(out)


def footprint():
    out = ["| Slice | Build | binary KB | peak RSS MB | clean build s |", "|---|---|---|---|---|"]
    for slice_name, inputs in INPUTS.items():
        for label, path in binaries(slice_name).items():
            command = ["/usr/bin/time", "-f", "%M", path, "bench", HERE / "data" / inputs[-1], 1]
            rss = int(run(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True).stderr.split()[-1]) / 1024
            scratch = tempfile.mkdtemp()
            start = time.monotonic()
            if label in BLOOD:
                env = BLOOD[label][1] | {"BLOOD_CACHE_DIR": f"{scratch}/cache"}
                run(["blood", "build", f"{slice_name}.cli.main", "-o", f"{scratch}/out"], HERE / "blood", env, stdout=subprocess.DEVNULL)
            else:
                _, env, extra = RUST[label]
                run(["cargo", "build", "--release", "--locked", "--quiet", "--bin", slice_name, "--target-dir", scratch, *extra], HERE / "rust", env)
            seconds = time.monotonic() - start
            subprocess.run(["chmod", "-R", "u+w", scratch], check=False)
            shutil.rmtree(scratch, ignore_errors=True)
            out.append(f"| {slice_name} | {label} | {path.stat().st_size / 1024:.0f} | {rss:.0f} | {seconds:.1f} |")
    return "\n".join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--rounds", type=int, default=7)
    parser.add_argument("--samples", type=int, default=21)
    parser.add_argument("--core", type=int, default=2)
    options = parser.parse_args()
    build()
    same, table = parity()
    sections = [f"## Parity\n\n{table}"]
    if same:
        sections.append(f"## Time per pass\n{timings(options.rounds, options.samples, options.core)}")
        sections.append(f"## Size, memory, build\n\n{footprint()}")
    text = "\n\n".join(sections) + "\n"
    (HERE / "out").mkdir(exist_ok=True)
    (HERE / "out" / "results.md").write_text(text)
    print(text)
    if not same:
        sys.exit("outputs differ")


if __name__ == "__main__":
    main()
