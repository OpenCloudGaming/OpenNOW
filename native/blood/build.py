#!/usr/bin/env python3
"""Builds the programs OpenNOW ships from the Blood workspace. CMake calls it for -DOPENNOW_BLOOD_BACKEND=ON.

It works in a copy of the workspace, because the version and the update key are part of the source, and
builds everything for the oldest processors we support."""
import argparse, os, pathlib, platform, re, shutil, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
PROGRAMS = {
    "opennow-core": "core_app.opennow_core.main",
    "opennow-acceptance-verify": "core_app.acceptance_verify.main",
    "opennow-update-helper": "core_app.update_helper.main",
    "opennow-streamer": "streamer.main",
    "opennow-awdl-helper": "awdl_helper.main",
}
LIBRARY = "opennow_streamer_ffi"
OPENSSL = {
    ("Linux", "x86_64"): "linux-x86_64", ("Linux", "arm64"): "linux-aarch64",
    ("Darwin", "x86_64"): "darwin64-x86_64-cc", ("Darwin", "arm64"): "darwin64-arm64-cc",
    ("Windows", "x86_64"): "VC-WIN64A", ("Windows", "arm64"): "VC-WIN64-CLANGASM-ARM",
}
SHARED = {"Darwin": "lib{}.dylib", "Windows": "{}.dll"}.get(platform.system(), "lib{}.so")
KEPT = {".blood", "vendor", "out", "lib"}
SYSTEM = platform.system()


def architecture(name):
    return {"amd64": "x86_64", "x64": "x86_64", "x86_64": "x86_64", "aarch64": "arm64", "arm64": "arm64"}[name.lower()]


def mirror(source, target):
    """Makes `target` equal to `source` without touching files that already are, so that builds stay incremental."""
    target.mkdir(parents=True, exist_ok=True)
    wanted = {entry.name: entry for entry in os.scandir(source) if entry.name not in KEPT and entry.name != "__pycache__"}
    for entry in list(os.scandir(target)):
        if entry.name in KEPT or entry.name in wanted and entry.is_dir() == wanted[entry.name].is_dir():
            continue
        shutil.rmtree(entry.path) if entry.is_dir() else os.unlink(entry.path)
    for name, entry in wanted.items():
        copy = target / name
        if entry.is_dir():
            mirror(pathlib.Path(entry.path), copy)
        elif not copy.exists() or copy.read_bytes() != pathlib.Path(entry.path).read_bytes():
            shutil.copy2(entry.path, copy)


def run(*command, **options):
    print("+", *command, file=sys.stderr, flush=True)
    if subprocess.run([str(part) for part in command], **options).returncode:
        sys.exit(f"build.py: {pathlib.Path(str(command[0])).name} failed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="+", choices=[*PROGRAMS, LIBRARY], help="what to build")
    parser.add_argument("--out", type=pathlib.Path, required=True, help="folder for the finished files")
    parser.add_argument("--work", type=pathlib.Path, required=True, help="folder for the workspace copy")
    parser.add_argument("--version", required=True)
    parser.add_argument("--public-key", default="")
    parser.add_argument("--hardware-only", action="store_true", help="refuse software video decoding on Linux")
    parser.add_argument("--arch", type=architecture, default=architecture(platform.machine()))
    options = parser.parse_args()
    out, work = options.out.resolve(), options.work.resolve() / "workspace"
    out.mkdir(parents=True, exist_ok=True)

    mirror(HERE, work)
    # An OpenSSL built in the checkout saves building it again. build.sh checks that it is the right one.
    if (HERE / "base/vendor/openssl.stamp").exists() and not (work / "base/vendor").exists():
        shutil.copytree(HERE / "base/vendor", work / "base/vendor")
    run(sys.executable, work / "core_app/tools/stamp.py", work, "--version", options.version, "--public-key", options.public_key)
    if options.hardware_only:
        switch = work / "platform_linux/build_options.blood"
        source, count = re.subn(r"(HARDWARE_ONLY: bool = )false", r"\1true", switch.read_text())
        if count != 1:
            sys.exit(f"build.py: no HARDWARE_ONLY switch in {switch}")
        switch.write_text(source)

    env = {**os.environ, "BLOOD_CPU": "generic", "ARCH": options.arch}
    if SYSTEM == "Darwin":
        env["MACOSX_DEPLOYMENT_TARGET"] = "13.0"
    bash = shutil.which("bash") or sys.exit("build.py: bash is needed")
    run(bash, (work / "base/openssl/build.sh").as_posix(), OPENSSL[SYSTEM, options.arch], env=env)
    if SYSTEM == "Darwin":
        opus = HERE.parent / "opennow-streamer/vendor/audiopus-sys/opus"
        run(bash, work / "platform_macos/opus/build_opus.sh", env={**env, "OPUS_SOURCE": str(opus)})
    run("blood", "pkg", "fetch", cwd=work, env=env)
    if SYSTEM == "Linux" and LIBRARY in options.names:
        run(bash, HERE / "ffmpeg.sh", HERE.parent / "opennow-streamer/vendor/ffmpeg-sys-next", out, env=env)
    if LIBRARY in options.names:
        libraries = options.work.resolve() / "libraries"
        settings = ["-DCMAKE_BUILD_TYPE=Release", *(f"-D{name}={os.environ.get(name, '')}" for name in ("OPENNOW_SDL2_SOURCE", "OPENNOW_OPENH264_SOURCE"))]
        if SYSTEM == "Darwin":
            settings += [f"-DCMAKE_OSX_ARCHITECTURES={options.arch}", "-DCMAKE_OSX_DEPLOYMENT_TARGET=13.0"]
        if SYSTEM == "Windows":
            # Visual Studio's own generator mixes up the settings of C++ and NASM files.
            settings += ["-G", "Ninja", "-DCMAKE_C_COMPILER=cl", "-DCMAKE_CXX_COMPILER=cl"]
            if options.arch != architecture(platform.machine()):
                settings += ["-DCMAKE_SYSTEM_NAME=Windows", f"-DCMAKE_SYSTEM_PROCESSOR={options.arch.upper()}"]
        run("cmake", "-S", HERE / "platform/libraries", "-B", libraries, *settings, env=env)
        run("cmake", "--build", libraries, "--config", "Release", "--parallel", env=env)
        for name in "opennow-sdl2", "opennow-opus", "opennow-openh264":
            shutil.copy2(libraries / "lib" / SHARED.format(name), out)
    for name in options.names:
        if name == LIBRARY:
            file, entry, kind = SHARED.format(name), "streamer_ffi", "cdylib"
        else:
            file, entry, kind = name + (".exe" if SYSTEM == "Windows" else ""), PROGRAMS[name], "exe"
        if SYSTEM == "Darwin":
            run(bash, work / "platform_macos/build.sh", entry, kind, options.arch, out / file, cwd=work, env=env)
        else:
            target = []
            if SYSTEM == "Windows" and options.arch == "arm64":
                # Blood itself has no Windows ARM64 release, so the x64 one builds for it, on either processor.
                target = ["--target", "aarch64-pc-windows-msvc"]
            elif options.arch != architecture(platform.machine()):
                sys.exit(f"build.py: cannot build for {options.arch} on this machine")
            run("blood", "build", entry, "--emit", kind, *target, "-o", out / file, cwd=work, env=env)
        if name == LIBRARY and SYSTEM == "Windows":
            # Rust's name for the import library, which CMake links.
            shutil.copyfile(out / f"{name}.lib", out / f"{name}.dll.lib")


if __name__ == "__main__":
    main()
