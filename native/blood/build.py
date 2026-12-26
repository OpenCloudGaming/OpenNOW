#!/usr/bin/env python3
"""Builds the programs OpenNOW ships from the Blood workspace. CMake calls it for -DOPENNOW_BLOOD_BACKEND=ON.

It works in a copy of the workspace, because the version and the update key are part of the source, and
builds everything for the oldest processors we support. The C libraries and the Blood programs are built side by side."""
import argparse, concurrent.futures, os, pathlib, platform, re, shutil, subprocess, sys

import static_crt

HERE = pathlib.Path(__file__).resolve().parent
PROGRAMS = {
    "opennow-core": "core_app.opennow_core.main",
    "opennow-acceptance-verify": "core_app.acceptance_verify.main",
    "opennow-update-helper": "core_app.update_helper.main",
    "opennow-awdl-helper": "awdl_helper.main",
}
LIBRARY = "opennow_streamer_ffi"
# A small C program that starts the Blood code in LIBRARY. CMake builds it with the C libraries.
LAUNCHER = "opennow-streamer"
# The update helper runs outside the installation, so on Windows it carries the C runtime. These are the `windows`
# libraries of core_app's package.blood and of the packages it uses.
HELPER = "opennow-update-helper"
HELPER_LIBRARIES = ("libssl", "libcrypto", "advapi32", "crypt32", "user32", "msi", "ntdll")
# Blood builds a program on all processors but leaves many idle, and more than two at once gain nothing.
AT_ONCE = 2
OPENSSL = {
    ("Linux", "x86_64"): "linux-x86_64", ("Linux", "arm64"): "linux-aarch64",
    ("Darwin", "x86_64"): "darwin64-x86_64-cc", ("Darwin", "arm64"): "darwin64-arm64-cc",
    ("Windows", "x86_64"): "VC-WIN64A", ("Windows", "arm64"): "VC-WIN64-CLANGASM-ARM",
}
SHARED = {"Darwin": "lib{}.dylib", "Windows": "{}.dll"}.get(platform.system(), "lib{}.so")
KEPT = {".blood", "vendor", "out", "lib"}
SYSTEM = platform.system()
# Linux programs for another processor: Blood's name for it, and what GCC's tools for it start with.
CROSS = {"arm64": ("linux-arm64", "aarch64-linux-gnu-")} if SYSTEM == "Linux" else {}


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


def finish(tasks):
    """Waits for all, or until one fails. Then those that have not started never do."""
    done, others = concurrent.futures.wait(tasks, return_when=concurrent.futures.FIRST_EXCEPTION)
    for task in others:
        task.cancel()
    for task in done:
        task.result()


def build_ffmpeg(out, env):
    run(shutil.which("bash"), HERE / "ffmpeg.sh", HERE.parent / "opennow-streamer/vendor/ffmpeg-sys-next", out, env=env)


def build_libraries(out, libraries, arch, env):
    settings = ["-DCMAKE_BUILD_TYPE=Release", *(f"-D{name}={os.environ.get(name, '')}" for name in ("OPENNOW_SDL2_SOURCE", "OPENNOW_OPENH264_SOURCE"))]
    if SYSTEM == "Darwin":
        settings += [f"-DCMAKE_OSX_ARCHITECTURES={arch}", "-DCMAKE_OSX_DEPLOYMENT_TARGET=13.0"]
    if SYSTEM == "Windows":
        # Visual Studio's own generator mixes up the settings of C++ and NASM files.
        settings += ["-G", "Ninja", "-DCMAKE_C_COMPILER=cl", "-DCMAKE_CXX_COMPILER=cl"]
        if arch != architecture(platform.machine()):
            settings += ["-DCMAKE_SYSTEM_NAME=Windows", f"-DCMAKE_SYSTEM_PROCESSOR={arch.upper()}"]
    run("cmake", "-S", HERE / "platform/libraries", "-B", libraries, *settings, env=env)
    run("cmake", "--build", libraries, "--config", "Release", "--parallel", env=env)
    launcher = LAUNCHER + (".exe" if SYSTEM == "Windows" else "")
    for file in *(SHARED.format(name) for name in ("opennow-sdl2", "opennow-opus", "opennow-openh264")), launcher:
        shutil.copy2(libraries / "lib" / file, out)


def build_windows_helper(file, work, arch, slot=(), env=None):
    triple = f"{'aarch64' if arch == 'arm64' else 'x86_64'}-pc-windows-msvc"
    static_crt.build(PROGRAMS[HELPER], triple, file, HELPER_LIBRARIES, folders=[work / "base/vendor/lib"], slot=slot, cwd=work, env=env)


def build_program(name, out, work, arch, dev, env):
    if name == LIBRARY:
        file, entry, kind = SHARED.format(name), "streamer_ffi", "cdylib"
    else:
        file, entry, kind = name + (".exe" if SYSTEM == "Windows" else ""), PROGRAMS[name], "exe"
    # In a slot of its own, a program's compiler cache survives the build of the next program.
    slot = ["--slot", name + "-dev", "--dev"] if dev else ["--slot", name]
    if SYSTEM == "Darwin":
        run(shutil.which("bash"), work / "platform_macos/build.sh", entry, kind, arch, out / file, *slot, cwd=work, env=env)
    else:
        target = []
        if SYSTEM == "Windows" and arch == "arm64":
            # Blood itself has no Windows ARM64 release, so the x64 one builds for it, on either processor.
            target = ["--target", "aarch64-pc-windows-msvc"]
        elif arch != architecture(platform.machine()):
            target = ["--target", CROSS[arch][0]]
        if SYSTEM == "Windows" and name == HELPER:
            print("+ static_crt.py", entry, arch, file=sys.stderr, flush=True)
            build_windows_helper(out / file, work, arch, slot[:2], env)
            return
        # By default Blood optimizes a library at link time only where it finds ld.lld, so say what we ship.
        run("blood", "build", entry, "--emit", kind, *target, *slot, *([] if dev else ["--lto", "off"]), "-o", out / file, cwd=work, env=env)
    if name == LIBRARY and SYSTEM == "Windows":
        # Rust's name for the import library, which CMake links.
        shutil.copyfile(out / f"{name}.lib", out / f"{name}.dll.lib")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("names", nargs="+", choices=[*PROGRAMS, LIBRARY, LAUNCHER], help="what to build")
    parser.add_argument("--out", type=pathlib.Path, required=True, help="folder for the finished files")
    parser.add_argument("--work", type=pathlib.Path, required=True, help="folder for the workspace copy")
    parser.add_argument("--version", required=True)
    parser.add_argument("--public-key", default="")
    parser.add_argument("--hardware-only", action="store_true", help="refuse software video decoding on Linux")
    parser.add_argument("--dev", action="store_true", help="build quickly and optimize little, to try a change")
    parser.add_argument("--arch", type=architecture, default=architecture(platform.machine()))
    options = parser.parse_args()
    # Two Blood compilers share their workers by default, and then leave processors idle.
    env = {"BLOOD_JOBSERVER": "off", **os.environ, "BLOOD_CPU": "generic", "ARCH": options.arch}
    if SYSTEM == "Linux" and options.arch != architecture(platform.machine()):
        # Needs that GCC, its pkg-config and ld.lld, which Blood links with. CMake reads the same variable.
        if options.arch not in CROSS or not env.get("CMAKE_TOOLCHAIN_FILE"):
            sys.exit(f"build.py: cannot build for {options.arch} on this machine without a CMAKE_TOOLCHAIN_FILE for it")
        env["CROSS_COMPILE"] = CROSS[options.arch][1]
    if SYSTEM == "Darwin":
        env["MACOSX_DEPLOYMENT_TARGET"] = "13.0"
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

    bash = shutil.which("bash") or sys.exit("build.py: bash is needed")
    with concurrent.futures.ThreadPoolExecutor() as beside, concurrent.futures.ThreadPoolExecutor(AT_ONCE) as compilers:
        tasks = []
        if SYSTEM == "Linux" and LIBRARY in options.names:
            tasks.append(beside.submit(build_ffmpeg, out, env))
        if {LIBRARY, LAUNCHER} & set(options.names):
            tasks.append(beside.submit(build_libraries, out, options.work.resolve() / "libraries", options.arch, env))
        run(bash, (work / "base/openssl/build.sh").as_posix(), OPENSSL[SYSTEM, options.arch], env=env)
        if SYSTEM == "Darwin":
            opus = HERE.parent / "opennow-streamer/vendor/audiopus-sys/opus"
            run(bash, work / "platform_macos/opus/build_opus.sh", env={**env, "OPUS_SOURCE": str(opus)})
        run("blood", "pkg", "fetch", cwd=work, env=env)
        # The library takes longest, so it goes first.
        for name in sorted(set(options.names) - {LAUNCHER}, key=lambda name: (name != LIBRARY, options.names.index(name))):
            tasks.append(compilers.submit(build_program, name, out, work, options.arch, options.dev, env))
        finish(tasks)


if __name__ == "__main__":
    main()
