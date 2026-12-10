import argparse
import hashlib
import os
from pathlib import Path
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tarfile
import zipfile

import stage_source


REPO = Path(__file__).resolve().parents[3]
VERSION = "6.11.3"
MODULES = "qtbase,qtshadertools,qtsvg,qtimageformats,qtdeclarative,qtmultimedia"
QT_URL = "https://download.qt.io/official_releases/qt/6.11"
FFMPEG = "ffmpeg-7.1.6"
FFMPEG_DLLS = {
    "avcodec": "avcodec-61.dll", "avformat": "avformat-61.dll", "avutil": "avutil-59.dll",
    "swresample": "swresample-5.dll", "swscale": "swscale-8.dll",
}
SDL = "SDL3-3.2.30"
NASM = "nasm-2.16.03"
MAKE = "make-4.4.1-3-x86_64.pkg.tar.zst"
PINNED = {
    f"{FFMPEG}.tar.xz": (
        f"https://ffmpeg.org/releases/{FFMPEG}.tar.xz",
        "d1406dea139dba8b99409d78222272fe25fe30cc5dad7e11c70874f45e4ed17f",
    ),
    f"{SDL}.tar.gz": (
        f"https://github.com/libsdl-org/SDL/releases/download/release-3.2.30/{SDL}.tar.gz",
        "4c3b09330d866dc52eb65b66259a6684ad387252ca8c57901b3a2b534eb42e3d",
    ),
    f"{NASM}-win64.zip": (
        f"https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/win64/{NASM}-win64.zip",
        "3ee4782247bcb874378d02f7eab4e294a84d3d15f3f6ee2de2f47a46aa7226e6",
    ),
    MAKE: (
        f"https://repo.msys2.org/msys/x86_64/{MAKE}",
        "af0bdba17f06fe037f0194069adaa31a8fe45f1a11381501896aea1fae37bd5d",
    ),
}
MACHINES = {"x64": 0x8664, "arm64": 0xAA64}
TOOLS = ("moc", "rcc", "qmlcachegen", "qmlimportscanner", "qsb", "windeployqt")
HOST_PACKAGES = {"Qt6CoreTools", "Qt6DBusTools", "Qt6GuiTools", "Qt6HostInfo",
                 "Qt6QmlCompilerPlusPrivateTools", "Qt6QmlTools", "Qt6QuickTools",
                 "Qt6ShaderToolsTools", "Qt6WidgetsTools"}
JOBS = "4"


def run(*args, capture=False, **kwargs):
    args = [os.fspath(arg) for arg in args]
    print(subprocess.list2cmdline(args), flush=True)
    return subprocess.run(args, check=True, text=True, capture_output=capture, **kwargs).stdout


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def fetch(cache, name, url):
    path = cache / name
    run("curl.exe", "--fail", "--location", "--retry", "3", "--output", path, url)
    return path


def unpack_dependencies(work, cache):
    for name, (url, expected) in PINNED.items():
        path = fetch(cache, name, url)
        if digest(path) != expected:
            raise ValueError(f"SHA-256 mismatch: {path.name}")
        if name.endswith(".zip"):
            with zipfile.ZipFile(path) as archive:
                archive.extractall(work)
        elif name == MAKE:
            run("tar.exe", "-xf", path, "-C", work, "usr/bin/make.exe")
        else:
            with tarfile.open(path) as archive:
                archive.extractall(work, filter="data")


def stage(work):
    work.mkdir()
    cache = work / "downloads"
    cache.mkdir()
    source = f"{stage_source.SOURCE_DIR}.tar.xz"
    fetch(cache, source, f"{QT_URL}/{VERSION}/single/{source}")
    for name in (*(name for name, _ in stage_source.BASE_PATCHES),
                 stage_source.BASE_BUNDLE, stage_source.DECLARATIVE_PATCH):
        fetch(cache, name, f"{QT_URL}/{name}")
    stage_source.stage(cache, work / "src")
    unpack_dependencies(work, cache)
    shutil.rmtree(cache)


def pe_machine(path):
    with path.open("rb") as stream:
        if stream.read(2) == b"MZ":
            stream.seek(0x3C)
            offset = stream.read(4)
            if len(offset) == 4:
                stream.seek(struct.unpack("<I", offset)[0])
                header = stream.read(6)
                if len(header) == 6 and header[:4] == b"PE\0\0":
                    return struct.unpack("<H", header[4:])[0]
    raise ValueError(f"Not a PE executable: {path}")


def require_machine(path, arch):
    machine = pe_machine(path)
    if machine != MACHINES[arch]:
        raise ValueError(f"{path}: PE machine 0x{machine:04x}, expected {arch}")


def prefix_path(path, prefix):
    if not path.is_absolute() or not path.resolve(strict=True).is_relative_to(prefix.resolve(strict=True)):
        raise ValueError(f"{path} is outside the selected prefix {prefix}")


def require_path(actual, expected):
    if actual.resolve(strict=True) != expected.resolve(strict=True):
        raise ValueError(f"Expected {expected}, got {actual}")


def sdk_prefix(work, arch):
    return work / f"qt-{arch}"


def sdk_qtpaths(prefix, arch):
    suffix = ".exe" if arch == "x64" else ".bat"
    for base in ("qtpaths6", "qtpaths"):
        candidate = prefix / "bin" / f"{base}{suffix}"
        if candidate.is_file():
            return candidate
    raise ValueError(f"No qtpaths{suffix} in the selected SDK: {prefix}")


def require_msvc(arch):
    if (os.environ.get("VisualStudioVersion") != "17.0"
            or not os.environ.get("VCToolsVersion", "").startswith("14.44.")
            or os.environ.get("WindowsSDKVersion", "").rstrip("\\/") != "10.0.26100.0"
            or os.environ.get("VSCMD_ARG_HOST_ARCH") not in ("x64", "amd64")
            or os.environ.get("VSCMD_ARG_TGT_ARCH") not in
            (("x64", "amd64") if arch == "x64" else ("arm64",))):
        raise ValueError(f"Expected VS 2022 (14.44, SDK 10.0.26100.0), x64 host / {arch} target")
    tool_dir = Path(os.environ["VCToolsInstallDir"]) / "bin/Hostx64" / arch
    for exe in ("cl.exe", "link.exe"):
        require_path(Path(shutil.which(exe) or exe), tool_dir / exe)
    print(f"MSVC {os.environ['VCToolsVersion']}, Windows SDK {os.environ['WindowsSDKVersion']}", flush=True)
    run("cmake", "--version")
    return tool_dir


def msvc_cmake_options(tool_dir, languages):
    compiler = (tool_dir / "cl.exe").as_posix()
    return [f"-DCMAKE_{language}_COMPILER={compiler}" for language in languages]


def require_msvc_cmake(build, tool_dir, languages):
    for language in languages:
        paths = list((build / "CMakeFiles").glob(f"*/CMake{language}Compiler.cmake"))
        if len(paths) != 1:
            raise ValueError(f"Expected one CMake {language} compiler record in {build}: {paths}")
        path = paths[0]
        settings = path.read_text(encoding="utf-8")
        compiler = re.search(rf'^set\(CMAKE_{language}_COMPILER "([^"]+)"\)$', settings, re.MULTILINE)
        if not compiler or f'set(CMAKE_{language}_COMPILER_ID "MSVC")' not in settings:
            raise ValueError(f"Expected MSVC for {language}: {path}")
        require_path(Path(compiler[1]), tool_dir / "cl.exe")


def msys_path(path):
    return f"/{path.drive[0].lower()}{path.as_posix()[2:]}"


def ffmpeg_build_command(build, args):
    return f"cd -- {shlex.quote(msys_path(build))} && {shlex.join(args)} && ../usr/bin/make.exe -j{JOBS} install"


def build_ffmpeg(work, arch, tool_dir):
    prefix = work / f"ff-{arch}"
    build = work / "ff-build"
    build.mkdir()
    msys = Path(os.environ["SystemDrive"] + "/msys64/usr/bin/bash.exe")
    env = os.environ.copy()
    env.update(MSYSTEM="MSYS", MSYS2_PATH_TYPE="inherit")
    env["PATH"] = str(work / NASM) + os.pathsep + env["PATH"]
    args = [
        "sh", f"../{FFMPEG}/configure", f"--prefix={msys_path(prefix)}", "--toolchain=msvc",
        "--enable-shared", "--disable-static", "--disable-programs", "--disable-doc",
        "--disable-debug", "--disable-autodetect", "--enable-d3d11va", "--disable-vulkan",
        "--disable-avdevice", "--disable-avfilter", "--enable-pic",
    ]
    if arch == "arm64":
        host_cl = tool_dir.parent / "x64/cl.exe"
        require_machine(host_cl, "x64")
        (build / "host-cl").write_text(
            f'exec {shlex.quote(host_cl.as_posix())} "$@"\n', encoding="utf-8", newline="\n",
        )
        args += ["--arch=arm64", "--enable-cross-compile", "--disable-asm", "--host-cc=sh host-cl"]
    else:
        args += ["--arch=x86_64"]
    run(msys, "-lc", ffmpeg_build_command(build, args), env=env)
    for component, dll in FFMPEG_DLLS.items():
        if not (prefix / "bin" / f"{component}.lib").is_file():
            raise ValueError(f"Missing MSVC FFmpeg import library: {component}.lib")
        require_machine(prefix / "bin" / dll, arch)
    shutil.rmtree(build)
    return prefix


def validate_qtpaths(tool, target):
    output = run(tool, "-query", capture=True)
    query = dict(line.split(":", 1) for line in output.splitlines() if ":" in line)
    if query.get("QT_VERSION") != VERSION:
        raise ValueError(f"{tool} queried unexpected Qt version: {query.get('QT_VERSION')}")
    for key, relative in (("PREFIX", "."), ("BINS", "bin"), ("PLUGINS", "plugins"), ("QML", "qml")):
        require_path(Path(query[f"QT_INSTALL_{key}"]), target / relative)


def build_sdk(work, arch):
    tool_dir = require_msvc(arch)
    if arch == "arm64":
        host = sdk_prefix(work, "x64")
        validate_qtpaths(sdk_qtpaths(host, "x64"), host)
    ffmpeg = build_ffmpeg(work, arch, tool_dir)
    prefix = sdk_prefix(work, arch)
    build = work / "qb"
    build.mkdir()
    source = work / "src" / stage_source.SOURCE_DIR
    options = [
        "-prefix", prefix.as_posix(), "-opensource", "-confirm-license",
        "-release", "-shared", "-nomake", "examples", "-nomake", "tests", "-cmake-generator", "Ninja",
        "-submodules", MODULES, "-skip", "qtlanguageserver", "-skip", "qtquick3d",
        "-skip", "qtquicktimeline", "-feature-ffmpeg", "-ffmpeg-dir", ffmpeg.as_posix(),
        "-ffmpeg-deploy", "-no-openssl", "-no-feature-vulkan",
    ]
    cmake_options = [*msvc_cmake_options(tool_dir, ("C", "CXX")), "-DCMAKE_FIND_USE_PACKAGE_REGISTRY=OFF",
                     "-DCMAKE_FIND_USE_SYSTEM_PACKAGE_REGISTRY=OFF"]
    for component in FFMPEG_DLLS:
        cmake_options += [
            f"-D{component.upper()}_INCLUDE_DIR={ffmpeg.as_posix()}/include",
            f"-D{component.upper()}_LIBRARY={ffmpeg.as_posix()}/bin/{component}.lib",
        ]
    if arch == "arm64":
        host = sdk_prefix(work, "x64")
        options += ["-qt-host-path", host.as_posix()]
        cmake_options += ["-DCMAKE_SYSTEM_NAME=Windows", "-DCMAKE_SYSTEM_PROCESSOR=ARM64",
                          "-DQT_FORCE_BUILD_TOOLS=OFF",
                          f"-DQT_HOST_PATH_CMAKE_DIR={host.as_posix()}/lib/cmake"]
    run(source / "configure.bat", *options, "--", *cmake_options, cwd=build)
    require_msvc_cmake(build, tool_dir, ("C", "CXX"))
    run("cmake", "--build", build, "--parallel", JOBS)
    run("cmake", "--install", build)
    qtpaths = sdk_qtpaths(prefix, arch)
    if arch == "x64":
        require_machine(qtpaths, "x64")
    validate_qtpaths(qtpaths, prefix)
    require_machine(prefix / "bin/Qt6Core.dll", arch)
    require_machine(prefix / "plugins/multimedia/ffmpegmediaplugin.dll", arch)
    for dll in FFMPEG_DLLS.values():
        target = prefix / "bin" / dll
        if digest(target) != digest(ffmpeg / "bin" / dll):
            raise ValueError(f"Qt SDK did not deploy pinned FFmpeg: {target}")
    shutil.rmtree(build)
    shutil.rmtree(ffmpeg)


def check_cache(cache, host, target, sdl, qtpaths):
    values = {}
    for line in cache.read_text(encoding="utf-8").splitlines():
        match = re.fullmatch(r"([^:#/][^:]*):[^=]+=(.*)", line)
        if match:
            values[match[1]] = match[2]
    require_path(Path(values["Qt6_DIR"]), target / "lib/cmake/Qt6")
    require_path(Path(values["SDL3_DIR"]), sdl / "lib/cmake/SDL3")
    require_path(Path(values["WINDEPLOYQT_EXECUTABLE"]), host / "bin/windeployqt.exe")
    if host != target:
        require_path(Path(values["OPENNOW_TARGET_QTPATHS_EXECUTABLE"]), qtpaths)
    for name, value in values.items():
        if re.fullmatch(r"Qt6\w+_DIR", name) and not value.endswith("-NOTFOUND"):
            package = name.removesuffix("_DIR")
            root = host if package in HOST_PACKAGES else target
            require_path(Path(value), root / "lib/cmake" / package)


def check_sdk_paths(manifest, host, target):
    private = set()
    for line in manifest.read_text(encoding="utf-8").splitlines():
        kind, value = line.split("=", 1)
        if kind in ("host", "target"):
            path = Path(value)
            prefix_path(path, host if kind == "host" else target)
            if kind == "host":
                require_machine(path, "x64")
        elif kind in ("include:GuiPrivate", "include:QuickPrivate"):
            for include in filter(None, value.split(";")):
                prefix_path(Path(include), target)
                private.add(kind)
        else:
            raise ValueError(f"Unexpected SDK path kind: {kind}")
    if private != {"include:GuiPrivate", "include:QuickPrivate"}:
        raise ValueError(f"Missing concrete private header paths: {private}")


def inspect_payload(payload, arch, target, sdl, vc_install):
    binaries = (REPO / "opennow-qt/packaging/windows-release-binaries.txt").read_text().splitlines()
    for name in (*binaries, "Qt6Core.dll", "Qt6Quick.dll", "Qt6Multimedia.dll", "SDL3.dll"):
        require_machine(payload / "bin" / name, arch)
    runtime = {
        "plugins/platforms/qwindows.dll": "qwindows.dll",
        "plugins/tls/qschannelbackend.dll": "qschannelbackend.dll",
        "plugins/multimedia/ffmpegmediaplugin.dll": "ffmpegmediaplugin.dll",
        **{f"bin/{dll}": dll for dll in FFMPEG_DLLS.values()},
    }
    for relative, name in runtime.items():
        matches = list(payload.rglob(name))
        if len(matches) != 1:
            raise ValueError(f"Expected exactly one deployed {name}; got {matches}")
        if digest(matches[0]) != digest(target / relative):
            raise ValueError(f"Deployed {name} is not from the target SDK")
    if digest(payload / "bin/SDL3.dll") != digest(sdl / "bin/SDL3.dll"):
        raise ValueError("Deployed SDL3.dll is not from the pinned SDL3 build")
    if not any(payload.rglob("QtQuick/qmldir")):
        raise ValueError("QtQuick QML import is missing from the deployment")
    redists = {f"vc_redist.{arch}.exe", f"vcredist_{arch}.exe"}
    installers = sorted({path for name in redists for path in payload.rglob(name) if path.is_file()})
    app_local_crt = payload / "bin/vcruntime140.dll"
    if not app_local_crt.is_file() and not installers:
        raise ValueError(f"Missing {arch} Visual C++ runtime DLL or redistributable installer")
    for installer in installers:
        sources = (vc_install / "Redist/MSVC").rglob(installer.name)
        if not any(source.is_file() and digest(source) == digest(installer) for source in sources):
            raise ValueError(f"{installer} does not match a Visual Studio {arch} redistributable")
    for file in sorted(payload.rglob("*")):
        if file.is_file() and file.suffix.lower() in (".dll", ".exe") and file.name not in redists:
            require_machine(file, arch)


def build_app(work, arch):
    tool_dir = require_msvc(arch)
    target = sdk_prefix(work, arch)
    host = sdk_prefix(work, "x64")
    qtpaths = sdk_qtpaths(target, arch)
    validate_qtpaths(qtpaths, target)
    sdl = work / "sdl"
    build = work / "app"
    payload = work / "payload"
    base = ["-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
            "-DCMAKE_FIND_USE_PACKAGE_REGISTRY=OFF", "-DCMAKE_FIND_USE_SYSTEM_PACKAGE_REGISTRY=OFF"]
    cross = [] if arch == "x64" else ["-DCMAKE_SYSTEM_NAME=Windows", "-DCMAKE_SYSTEM_PROCESSOR=ARM64"]
    run("cmake", "-S", work / SDL, "-B", work / "sb", *base, *cross, *msvc_cmake_options(tool_dir, ("C",)),
        "-DSDL_SHARED=ON", "-DSDL_STATIC=OFF", "-DSDL_TEST_LIBRARY=OFF",
        "-DSDL_INSTALL_CMAKEDIR_ROOT=lib/cmake/SDL3",
        f"-DCMAKE_INSTALL_PREFIX={sdl.as_posix()}")
    require_msvc_cmake(work / "sb", tool_dir, ("C",))
    run("cmake", "--build", work / "sb", "--parallel", JOBS)
    run("cmake", "--install", work / "sb")
    require_machine(sdl / "bin/SDL3.dll", arch)
    tools = [next(path for path in (host / "bin" / f"{name}.exe",
                                    host / "libexec" / f"{name}.exe") if path.is_file())
             for name in TOOLS]
    for tool in tools:
        require_machine(tool, "x64")
    env = os.environ.copy()
    require_machine(Path(env["LIBCLANG_PATH"]) / "libclang.dll", "x64")
    env["PATH"] = os.pathsep.join([*(str(path) for path in dict.fromkeys(tool.parent for tool in tools)),
                                  env["PATH"]])
    env["CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER"] = str(tool_dir.parent / "x64/link.exe")
    if arch == "arm64":
        env["CARGO_TARGET_AARCH64_PC_WINDOWS_MSVC_LINKER"] = str(tool_dir / "link.exe")
    manifests = [REPO / "native" / crate / "Cargo.toml"
                 for crate in ("opennow-core", "opennow-streamer")]
    for manifest in manifests:
        run("cargo", "fetch", "--locked", "--manifest-path", manifest, env=env)
    env["CARGO_NET_OFFLINE"] = "true"
    for manifest in manifests:
        run("cargo", "metadata", "--locked", "--format-version", "1",
            "--manifest-path", manifest, capture=True, env=env)
    args = [
        f"-DQt6_DIR={target.as_posix()}/lib/cmake/Qt6",
        f"-DSDL3_DIR={sdl.as_posix()}/lib/cmake/SDL3",
        f"-DWINDEPLOYQT_EXECUTABLE={host.as_posix()}/bin/windeployqt.exe",
        f"-DCMAKE_PROJECT_OpenNOWQt_INCLUDE={Path(__file__).with_name('windows_sdk_check.cmake').as_posix()}",
        f"-DQUALIFICATION_TARGET={target.as_posix()}",
        f"-DCMAKE_INSTALL_PREFIX={payload.as_posix()}",
        f"-DBUILD_TESTING={'ON' if arch == 'x64' else 'OFF'}",
    ]
    if arch == "arm64":
        args += [f"-DQT_HOST_PATH={host.as_posix()}", f"-DQT_HOST_PATH_CMAKE_DIR={host.as_posix()}/lib/cmake",
                 "-DOPENNOW_RUST_TARGET=aarch64-pc-windows-msvc"]
    run("cmake", "-S", REPO / "opennow-qt", "-B", build, *base, *cross,
        *msvc_cmake_options(tool_dir, ("CXX",)), *args, env=env)
    require_msvc_cmake(build, tool_dir, ("CXX",))
    check_cache(build / "CMakeCache.txt", host, target, sdl, qtpaths)
    check_sdk_paths(build / "windows-sdk-paths.txt", host, target)
    run("cmake", "--build", build, "--target", "opennow-qt", "--parallel", JOBS, env=env)
    run("git", "diff", "--exit-code", "--",
        *(manifest.with_name("Cargo.lock") for manifest in manifests), cwd=REPO)
    run("cmake", "--install", build, env=env)
    inspect_payload(payload, arch, target, sdl, Path(env["VCINSTALLDIR"]))
    if arch == "x64":
        run("ctest", "--test-dir", build, "--output-on-failure", "--no-tests=error",
            "-R", "^(qml-account-shortcuts|qml-stream-stats-v2-compact)$")
    result = ("native x64 build, deployment inspection and two QML smoke tests" if arch == "x64"
              else "ARM64 cross-build and deployment inspection; no ARM64 binaries executed")
    print(f"Windows Qt {VERSION}: {result}", flush=True)
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a", encoding="utf-8") as stream:
        stream.write(f"- Windows Qt {VERSION}: {result}.\n")


def main():
    parser = argparse.ArgumentParser(description="Qualify unsigned Windows builds against patched Qt")
    parser.add_argument("phase", choices=("stage", "sdk", "app"))
    parser.add_argument("arch", nargs="?", choices=MACHINES, default="x64")
    args = parser.parse_args()
    if os.name != "nt" or pe_machine(Path(sys.executable)) != MACHINES["x64"]:
        parser.error("Requires a Windows x64 runner and x64 Python")
    work = Path(Path(os.environ["RUNNER_TEMP"]).anchor) / "oq"
    if args.phase == "stage":
        stage(work)
    elif args.phase == "sdk":
        build_sdk(work, args.arch)
    else:
        build_app(work, args.arch)


if __name__ == "__main__":
    main()
