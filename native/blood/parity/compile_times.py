#!/usr/bin/env python3
"""Times how long the whole backend takes to compile in Rust and in Blood, on this machine.

usage: compile_times.py WORK OUTPUT.json [--rounds N] [--edits N]

WORK gets a separate checkout of this commit, so nothing here changes your own. Both languages build the
programs the application ships with the settings CMake uses: opennow-core, opennow-acceptance-verify,
opennow-update-helper, opennow-streamer and the streamer library. Everything is downloaded first. The edit is
the same in both languages: a few characters of an error message that both have. Run it on an idle Linux
machine."""
import argparse, json, os, pathlib, platform, resource, shutil, statistics, subprocess, sys, time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import build

FEATURES = ["--features", "linux-ffmpeg-bundled,linux-vaapi"]
PROGRAMS = [name for name in build.PROGRAMS if name != "opennow-awdl-helper"] + [build.LAUNCHER, build.LIBRARY]
# The same message in both languages: one in the core, one low in the streamer.
EDITS = {
    "core": ("Invalid CloudMatch session URL", "opennow-core/src/cloudmatch.rs", "core_gfn/cloudmatch/create.blood"),
    "streamer": ("NVST pending input queue exhausted", "opennow-streamer/crates/opennow-streamer-transport/src/nvst.rs", "transport/bundle_input.blood"),
}


def output(*command, **options):
    return subprocess.run([str(part) for part in command], check=True, stdout=subprocess.PIPE, text=True, **options).stdout.strip()


def timed(commands, env):
    before, start = resource.getrusage(resource.RUSAGE_CHILDREN), time.monotonic()
    for command, folder in commands:
        done = subprocess.run([str(part) for part in command], cwd=folder, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        if done.returncode:
            sys.exit(f"{command} failed:\n{done.stdout[-6000:]}")
    wall, after = time.monotonic() - start, resource.getrusage(resource.RUSAGE_CHILDREN)
    return {"seconds": round(wall, 3), "cpu_seconds": round(after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime, 3)}


class Rust:
    def __init__(self, tree, work, env):
        self.native, self.env = tree / "native", env
        self.targets = {crate: work / f"rust-{crate}" for crate in ("core", "streamer")}

    def cargo(self, verb, crate, *arguments):
        manifest = self.native / f"opennow-{crate}/Cargo.toml"
        return ["cargo", verb, "--offline", "--manifest-path", manifest, "--target-dir", self.targets[crate], *arguments], self.native

    def build(self, *profile):
        return [
            self.cargo("build", "core", "--bin", "opennow-core", "--bin", "opennow-acceptance-verify", *profile),
            self.cargo("build", "core", "--bin", "opennow-update-helper", *profile),
            self.cargo("build", "streamer", "--package", "opennow-streamer-ffi", "--lib", *FEATURES, *profile),
            self.cargo("build", "streamer", "--package", "opennow-streamer", "--bin", "opennow-streamer", *FEATURES, *profile),
        ]

    def shipped(self):
        return self.build("--release")

    everything = shipped

    def development(self):
        return self.build()

    def check(self):
        return [self.cargo("check", "core"), self.cargo("check", "streamer", "--workspace", *FEATURES)]

    def check_with_tests(self):
        return [self.cargo("check", "core", "--all-targets"), self.cargo("check", "streamer", "--workspace", "--all-targets", *FEATURES)]

    def forget_everything(self):
        for target in self.targets.values():
            shutil.rmtree(target, ignore_errors=True)

    def forget_own_code(self):
        for crate in self.targets:
            manifest = self.native / f"opennow-{crate}/Cargo.toml"
            described = json.loads(output("cargo", "metadata", "--offline", "--no-deps", "--format-version", "1", "--manifest-path", manifest))
            command, folder = self.cargo("clean", crate, "--release", *(part for package in described["packages"] for part in ("-p", package["name"])))
            output(*command, cwd=folder, stderr=subprocess.DEVNULL)

    def sources(self, edit):
        return [self.native / EDITS[edit][1]]


class Blood:
    def __init__(self, tree, work, env):
        self.native, self.work, self.out, self.cache = tree / "native", work / "blood", work / "blood-out", work / "blood-cache"
        self.workspace = self.work / "workspace"
        packages = pathlib.Path(env.get("BLOOD_PKG_CACHE", pathlib.Path.home() / ".cache/blood/v1/pkgs"))
        self.env = {**env, "BLOOD_CACHE_DIR": str(self.cache), "BLOOD_PKG_CACHE": str(packages), "BLOOD_CPU": "generic"}

    def everything(self):
        return [([sys.executable, self.native / "blood/build.py", *PROGRAMS, "--out", self.out, "--work", self.work, "--version", "1.0.0"], self.native)]

    # build.py is what CMake runs. After the first time it finds the C libraries built.
    shipped = everything

    def development(self):
        command, folder = self.everything()[0]
        return [(command + ["--dev"], folder)]

    # One command checks programs and tests alike, and the packages of every operating system.
    def check(self):
        return [(["blood", "check"], self.workspace)]

    check_with_tests = check

    def forget_everything(self):
        self.forget_own_code()
        shutil.rmtree(self.work, ignore_errors=True)
        shutil.rmtree(self.out, ignore_errors=True)

    def forget_own_code(self):
        shutil.rmtree(self.cache, ignore_errors=True)
        self.cache.mkdir(parents=True)

    # build.py updates its copy of the workspace, but the checks run there without it.
    def sources(self, edit):
        return [folder / EDITS[edit][2] for folder in (self.native / "blood", self.workspace)]


def machine():
    cpu = next((line.split(":")[1].strip() for line in open("/proc/cpuinfo") if line.startswith("model name")), platform.processor())
    memory = next(int(line.split()[1]) for line in open("/proc/meminfo") if line.startswith("MemTotal"))
    return {"cpu": cpu, "threads": os.cpu_count(), "memory_gb": round(memory / 1048576, 1), "system": platform.platform()}


def lines(folder, suffix, skip=()):
    listed = output("git", "ls-files", folder, cwd=HERE.parent.parent).splitlines()
    return sum(sum(1 for _ in open(HERE.parent.parent / name, encoding="utf-8")) for name in listed if name.endswith(suffix) and not any(part in name for part in skip))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("work", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path)
    parser.add_argument("--rounds", type=int, default=3, help="clean builds of each kind")
    parser.add_argument("--edits", type=int, default=7, help="rebuilds and checks after each kind of edit")
    options = parser.parse_args()
    work, tree = options.work.resolve(), options.work.resolve() / "tree"
    work.mkdir(parents=True, exist_ok=True)
    commit = output("git", "rev-parse", "HEAD", cwd=HERE)
    if not tree.exists():
        output("git", "worktree", "add", "--detach", tree, commit, cwd=HERE)
    output("git", "checkout", "-q", "--force", "--detach", commit, cwd=tree)

    env = {key: value for key, value in os.environ.items() if not key.startswith(("CARGO_", "RUSTC", "RUSTFLAGS")) or key == "CARGO_HOME"}
    for crate in ("core", "streamer"):
        output("cargo", "fetch", "--locked", "--manifest-path", tree / f"native/opennow-{crate}/Cargo.toml")
    output("blood", "pkg", "fetch", cwd=tree / "native/blood")
    missing = [name for name in ("OPENNOW_FFMPEG_ARCHIVE", "OPENNOW_OPENSSL_ARCHIVE", "OPENNOW_SDL2_SOURCE", "OPENNOW_OPENH264_SOURCE") if not os.path.exists(env.get(name, ""))]
    if missing:
        sys.exit(f"set {', '.join(missing)} to local copies, so that no download is timed")

    languages = {"Rust": Rust(tree, work, env), "Blood": Blood(tree, work, env)}
    results = {
        "commit": commit, "machine": machine(),
        "rust": output("rustc", "--version"), "blood": output("blood", "--version"), "clang": output("clang", "--version").splitlines()[0],
        "lines_with_tests": {"Rust": lines("opennow-core/src", ".rs") + lines("opennow-streamer/crates", ".rs"), "Blood": lines("blood", ".blood")},
        "timings": {},
    }

    def record(kind, language, commands):
        taken = timed(commands, languages[language].env)
        results["timings"].setdefault(kind, {}).setdefault(language, []).append(taken)
        options.output.write_text(json.dumps(results, indent=1) + "\n")
        print(f"{kind:32} {language:6} {taken['seconds']:9.2f} s {taken['cpu_seconds']:9.2f} s cpu", flush=True)

    def in_turn(rounds):
        for number in range(rounds):
            for name in (list(languages) if number % 2 == 0 else reversed(list(languages))):
                yield number, name, languages[name]

    for _, name, language in in_turn(options.rounds):
        language.forget_everything()
        record("clean, with dependencies", name, language.everything())
    for _, name, language in in_turn(options.rounds):
        language.forget_own_code()
        record("clean, own code only", name, language.shipped())
    for language in languages.values():
        for commands in (language.development(), language.check(), language.check_with_tests()):
            timed(commands, language.env)
    for edit, (message, *_) in EDITS.items():
        originals = {name: language.sources(edit)[0].read_text() for name, language in languages.items()}
        for name, original in originals.items():
            if original.count(message) != 1:
                sys.exit(f"{languages[name].sources(edit)[0]} should hold {message!r} once")
        counter = 0
        for kind, commands in (("build", "shipped"), ("development build", "development"), ("check", "check"), ("check with tests", "check_with_tests")):
            for number, name, language in in_turn(options.edits):
                counter += 1
                for source in language.sources(edit):
                    source.write_text(originals[name].replace(message, f"{message} {counter}"))
                record(f"{kind} after {edit} edit", name, getattr(language, commands)())
        for name, original in originals.items():
            for source in languages[name].sources(edit):
                source.write_text(original)

    print()
    for kind, taken in results["timings"].items():
        rust, blood = (statistics.median(run["seconds"] for run in taken[name]) for name in ("Rust", "Blood"))
        print(f"{kind:34} Rust {rust:8.2f} s   Blood {blood:8.2f} s   {rust / blood:5.1f}x")


main()
