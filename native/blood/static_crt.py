#!/usr/bin/env python3
"""Builds a Blood program for Windows with the C runtime inside: static_crt.py ENTRY TRIPLE OUT --libs kernel32 ...

`blood build` always needs VCRUNTIME140.dll, which a clean Windows does not have. That does not matter for programs
that ship beside a Visual C++ runtime, but it does for the update helper, which runs outside the installation, and for
the check that testers download. So Blood writes LLVM code here, and Clang links it."""
import argparse, concurrent.futures, os, pathlib, subprocess, sys, tempfile

# What Blood's own runtime and standard library use.
SYSTEM_LIBRARIES = ("kernel32", "synchronization", "bcrypt", "ws2_32", "legacy_stdio_definitions")


def run(command, **options):
    if subprocess.run([str(part) for part in command], **options).returncode:
        sys.exit(f"static_crt.py: {pathlib.Path(str(command[0])).name} failed")


def flags(manifest, name):
    found = [line for line in manifest if line.startswith(f"{name}: ")]
    if not found:
        sys.exit(f"static_crt.py: Blood's manifest has no {name}")
    if "-fms-runtime-lib=dll" not in found[0]:
        sys.exit(f"static_crt.py: the {name} no longer choose the C runtime as expected")
    return found[0].partition(": ")[2].replace("-fms-runtime-lib=dll", "-fms-runtime-lib=static").split()


def build(entry, triple, out, libraries, *, folders=(), slot=(), cwd=None, env=None):
    with tempfile.TemporaryDirectory() as temporary:
        code = pathlib.Path(temporary) / "code"
        run(["blood", "build", entry, "--emit", "ir", "--target", triple, *slot, "-o", code], cwd=cwd, env=env)
        manifest = (code / "MANIFEST.txt").read_text().splitlines()
        jobs = [(file, "cflags") for file in sorted(code.glob("*.ll"))]
        jobs += [(file, "native-cflags") for file in sorted(code.glob("native/**/*.c"))]
        objects = [pathlib.Path(temporary) / f"{index}.obj" for index in range(len(jobs))]
        settings = {name: flags(manifest, name) for name in {name for _, name in jobs}}
        with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as compilers:
            tasks = [compilers.submit(run, ["clang", *settings[name], "-c", file, "-o", target], cwd=code, env=env)
                     for (file, name), target in zip(jobs, objects)]
            for task in tasks:
                task.result()
        run(["clang", f"--target={triple}", "-fms-runtime-lib=static", "-fuse-ld=lld", "-Wl,/STACK:8388608", "-Wl,/OPT:REF",
             "-Wl,/MANIFEST:NO", "-o", out, *objects, *sorted(code.glob("*.res")), *(f"-L{folder}" for folder in folders),
             *(f"-l{name}" for name in dict.fromkeys((*SYSTEM_LIBRARIES, *libraries)))], env=env)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("entry")
    parser.add_argument("triple")
    parser.add_argument("out", type=pathlib.Path)
    parser.add_argument("--libs", nargs="*", default=[])
    options = parser.parse_args()
    build(options.entry, options.triple, options.out.resolve(), options.libs, cwd=pathlib.Path(__file__).resolve().parent)
