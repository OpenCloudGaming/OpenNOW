#!/usr/bin/env python3
"""Compares two builds of the application: startup, memory and size.

usage: benchmark.py RUST_FOLDER BLOOD_FOLDER OUTPUT.json [--rounds N]

Each folder holds what CMake installs: bin/ and lib/. Both must be release builds of the same version. The two
builds take turns, every run gets a new home folder, and nothing here uses the network. Linux only."""
import argparse, json, os, pathlib, platform, statistics, subprocess, sys, tempfile, time

PROGRAMS = ["opennow-core", "opennow-update-helper", "opennow-acceptance-verify", "opennow-streamer"]
LIBRARY = "libopennow_streamer_ffi.so"
HELLO = b'{"type":"request","id":"1","method":"core.hello","params":{"protocolVersion":6,"shell":"qt","shellVersion":"0.5.4"}}\n'
SETTINGS = b'{"type":"request","id":"2","method":"settings.get","params":{}}\n'
# Loads the library as Qt does and prints how long that took and what it added to the process.
LOADER = """
import ctypes, sys, time
def kb(name):
    return next(int(l.split()[1]) for l in open('/proc/self/smaps_rollup') if l.startswith(name + ':'))
rss, pss, start = kb('Rss'), kb('Pss'), time.perf_counter()
ctypes.CDLL(sys.argv[1])
took = time.perf_counter() - start
print(took * 1000, kb('Rss') - rss, kb('Pss') - pss)
"""


def memory(pid):
    rollup = {line.split(":")[0]: int(line.split()[1]) for line in open(f"/proc/{pid}/smaps_rollup").readlines()[1:]}
    threads = next(int(line.split()[1]) for line in open(f"/proc/{pid}/status") if line.startswith("Threads:"))
    return {"rss_kb": rollup["Rss"], "private_kb": rollup["Private_Clean"] + rollup["Private_Dirty"], "threads": threads}


def core(folder, settle):
    """The core from launch to its first answer, then at rest."""
    with tempfile.TemporaryDirectory() as home:
        env = {"HOME": home, "PATH": os.environ["PATH"], "LANG": "C.UTF-8"}
        start = time.perf_counter()
        process = subprocess.Popen(["unshare", "-rn", folder / "bin/opennow-core"], cwd=home, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        process.stdin.write(HELLO)
        process.stdin.flush()
        until(process, "1")
        hello = time.perf_counter() - start
        process.stdin.write(SETTINGS)
        process.stdin.flush()
        until(process, "2")
        settings = time.perf_counter() - start
        result = {"first_answer_ms": hello * 1000, "settings_ms": settings * 1000}
        if settle:
            time.sleep(settle)
            result.update(memory(process.pid))
        process.stdin.close()
        process.wait(30)
        return result


def until(process, request):
    for line in process.stdout:
        message = json.loads(line)
        if message.get("id") == request:
            return
    sys.exit("opennow-core ended without an answer")


def library(folder):
    taken, rss, pss = subprocess.run([sys.executable, "-c", LOADER, folder / "lib" / LIBRARY], check=True, capture_output=True, text=True).stdout.split()
    return {"load_ms": float(taken), "added_rss_kb": int(rss), "added_pss_kb": int(pss)}


def sizes(folder):
    files = {str(path.relative_to(folder)): path.stat().st_size for path in sorted(folder.rglob("*")) if path.is_file() and not path.is_symlink()}
    backend = {name: size for name, size in files.items() if pathlib.PurePath(name).parts[0] in ("bin", "lib") and not name.endswith("opennow-qt")}
    return {"files": backend, "backend_bytes": sum(backend.values()), "installed_bytes": sum(files.values())}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("rust", type=pathlib.Path)
    parser.add_argument("blood", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path)
    parser.add_argument("--rounds", type=int, default=50)
    options = parser.parse_args()
    folders = {"Rust": options.rust.resolve(), "Blood": options.blood.resolve()}
    results = {"system": platform.platform(), "threads": os.cpu_count(), "sizes": {name: sizes(folder) for name, folder in folders.items()}, "core": {}, "library": {}}
    for folder in folders.values():
        core(folder, 0), library(folder)
    for number in range(options.rounds):
        for name in (list(folders) if number % 2 == 0 else reversed(list(folders))):
            results["core"].setdefault(name, []).append(core(folders[name], 1 if number < 10 else 0))
            results["library"].setdefault(name, []).append(library(folders[name]))
    options.output.write_text(json.dumps(results, indent=1) + "\n")

    for part in ("core", "library"):
        for measure in dict.fromkeys(key for run in results[part]["Rust"] for key in run):
            values = [statistics.median(run[measure] for run in results[part][name] if measure in run) for name in folders]
            print(f"{part:8} {measure:18} Rust {values[0]:11.2f}   Blood {values[1]:11.2f}")
    for measure in ("backend_bytes", "installed_bytes"):
        print(f"{'size':8} {measure:18} Rust {results['sizes']['Rust'][measure]:11,}   Blood {results['sizes']['Blood'][measure]:11,}")
    for name in sorted({file for name in folders for file in results["sizes"][name]["files"]}):
        print(f"  {name:36}" + "".join(f"{results['sizes'][language]['files'].get(name, 0):13,}" for language in folders))


main()
