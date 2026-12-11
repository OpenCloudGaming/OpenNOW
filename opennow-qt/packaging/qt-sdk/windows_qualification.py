import argparse
import hashlib
import json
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
NASM = "nasm-2.16.03"
MAKE = "make-4.4.1-3-x86_64.pkg.tar.zst"
PINNED = {
    f"{FFMPEG}.tar.xz": (
        f"https://ffmpeg.org/releases/{FFMPEG}.tar.xz",
        "d1406dea139dba8b99409d78222272fe25fe30cc5dad7e11c70874f45e4ed17f",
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
JOBS = "4"
SDK_MANIFEST = ".opennow-qualification-sdk.json"
SDK_INPUTS = (Path(__file__), Path(stage_source.__file__), stage_source.WAV_PATCH)


def run(*args, capture=False, **kwargs):
    args = [os.fspath(arg) for arg in args]
    print(subprocess.list2cmdline(args), flush=True)
    return subprocess.run(args, check=True, text=True, capture_output=capture, **kwargs).stdout


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def json_bytes(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode("utf-8")


def hash_tree(root, *, exclude=()):
    if not root.is_dir() or root.is_symlink() or root.is_junction():
        raise ValueError(f"Expected a local directory: {root}")
    files = {}
    for path in root.rglob("*"):
        if path.is_symlink() or path.is_junction():
            raise ValueError(f"Unexpected link in SDK inputs or outputs: {path}")
        relative = path.relative_to(root).as_posix()
        if path.is_file() and relative not in exclude:
            files[relative] = digest(path)
    if not files:
        raise ValueError(f"No files found in {root}")
    return files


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


def sdk_host_tools(prefix):
    tools = []
    for name in TOOLS:
        for directory in ("bin", "libexec"):
            tool = prefix / directory / f"{name}.exe"
            if tool.is_file():
                require_machine(tool, "x64")
                tools.append(tool)
                break
        else:
            raise ValueError(f"Missing x64 Qt host tool in {prefix}: {name}")
    return tools


def require_msvc(arch):
    if (os.environ.get("VisualStudioVersion") != "17.0"
            or not os.environ.get("VCToolsVersion", "").startswith("14.44.")
            or os.environ.get("WindowsSDKVersion", "").rstrip("\\/") != "10.0.26100.0"
            or os.environ.get("VSCMD_ARG_HOST_ARCH") not in ("x64", "amd64")
            or os.environ.get("VSCMD_ARG_TGT_ARCH") not in
            (("x64", "amd64") if arch == "x64" else ("arm64",))):
        raise ValueError(f"Expected VS 2022 (14.44, SDK 10.0.26100.0), x64 host / {arch} target")
    tool_dir = Path(os.environ["VCToolsInstallDir"]) / "bin/Hostx64" / arch
    for exe in ("cl.exe", "link.exe", "lib.exe"):
        require_path(Path(shutil.which(exe) or exe), tool_dir / exe)
    print(f"MSVC {os.environ['VCToolsVersion']}, Windows SDK {os.environ['WindowsSDKVersion']}", flush=True)
    run("cmake", "--version")
    return tool_dir


def msys_bin():
    return Path(os.environ["SystemDrive"] + "/msys64/usr/bin")


def sdk_toolchain(arch):
    tool_dir = require_msvc(arch)
    vc = Path(os.environ["VCToolsInstallDir"])
    sdk = Path(os.environ["WindowsSdkDir"])
    sdk_version = os.environ["WindowsSDKVersion"].rstrip("\\/")
    kit_bin = Path(os.environ["WindowsSdkVerBinPath"]) / "x64"
    commands = {name: Path(shutil.which(name) or name) for name in ("cmake.exe", "ninja.exe", "git.exe")}
    for name in ("rc.exe", "mt.exe"):
        require_path(Path(shutil.which(name) or name), kit_bin / name)
        commands[name] = kit_bin / name
    trees = {
        "msvc-bin": tool_dir,
        "msvc-include": vc / "include",
        "msvc-lib": vc / "lib" / arch,
        "windows-include": sdk / "Include" / sdk_version,
        "windows-um": sdk / "Lib" / sdk_version / "um" / arch,
        "windows-ucrt": sdk / "Lib" / sdk_version / "ucrt" / arch,
    }
    return {
        "image": [os.environ.get("ImageOS"), os.environ.get("ImageVersion"), sys.getwindowsversion().build],
        "python": sys.version,
        "msvc": os.environ["VCToolsVersion"],
        "sdk": sdk_version,
        "commands": {name: digest(path) for name, path in commands.items()},
        "trees": {name: hashlib.sha256(json_bytes(hash_tree(path))).hexdigest()
                  for name, path in trees.items()},
        "msys_packages": run(msys_bin() / "pacman.exe", "-Q", capture=True).splitlines(),
        "flags": {name: os.environ.get(name) for name in
                  ("CL", "_CL_", "LINK", "_LINK_", "CFLAGS", "CXXFLAGS", "LDFLAGS", "CMAKE_PREFIX_PATH")},
    }


def sdk_fingerprint(work, arch, host_fingerprint, toolchain):
    if arch == "arm64":
        if not host_fingerprint or not re.fullmatch(r"[0-9a-f]{64}", host_fingerprint):
            raise ValueError("The ARM64 SDK requires the exact x64 host fingerprint")
    elif host_fingerprint is not None:
        raise ValueError("The x64 SDK cannot have a host SDK dependency")
    inputs = {
        "recipe": {path.name: digest(path) for path in SDK_INPUTS},
        "prefix": sdk_prefix(work, arch).as_posix(),
        "target": arch,
        "host": host_fingerprint,
        "toolchain": toolchain,
    }
    return hashlib.sha256(json_bytes(inputs)).hexdigest()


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
    msys = msys_bin() / "bash.exe"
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


def validate_sdk_layout(prefix, arch):
    qtpaths = sdk_qtpaths(prefix, arch)
    if arch == "x64":
        require_machine(qtpaths, "x64")
        sdk_host_tools(prefix)
    validate_qtpaths(qtpaths, prefix)
    for relative in ("bin/Qt6Core.dll", "bin/Qt6Quick.dll", "bin/Qt6Multimedia.dll",
                     "plugins/platforms/qwindows.dll", "plugins/tls/qschannelbackend.dll",
                     "plugins/multimedia/ffmpegmediaplugin.dll",
                     *(f"bin/{dll}" for dll in FFMPEG_DLLS.values())):
        require_machine(prefix / relative, arch)


def seal_sdk(prefix, fingerprint):
    manifest = prefix / SDK_MANIFEST
    files = hash_tree(prefix)
    manifest.write_bytes(json_bytes({"fingerprint": fingerprint, "files": files}))
    print(f"Sealed SDK: {len(files)} files, "
          f"{sum((prefix / relative).stat().st_size for relative in files) / 2**20:.1f} MiB installed",
          flush=True)


def validate_restored_sdk(prefix, arch, fingerprint):
    actual = hash_tree(prefix, exclude=(SDK_MANIFEST,))
    record = json.loads((prefix / SDK_MANIFEST).read_bytes())
    if record["fingerprint"] != fingerprint:
        raise ValueError(f"SDK fingerprint mismatch: {prefix}")
    if record["files"] != actual:
        mismatched = sorted(name for name in record["files"].keys() | actual.keys()
                            if record["files"].get(name) != actual.get(name))
        raise ValueError(f"SDK inventory mismatch in {prefix}: {mismatched[:10]}")
    validate_sdk_layout(prefix, arch)


def build_sdk(work, arch, fingerprint):
    tool_dir = require_msvc(arch)
    if arch == "arm64":
        host = sdk_prefix(work, "x64")
        validate_qtpaths(sdk_qtpaths(host, "x64"), host)
    if not (work / "src").exists():
        stage(work)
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
    validate_sdk_layout(prefix, arch)
    for dll in FFMPEG_DLLS.values():
        target = prefix / "bin" / dll
        if digest(target) != digest(ffmpeg / "bin" / dll):
            raise ValueError(f"Qt SDK did not deploy pinned FFmpeg: {target}")
    shutil.rmtree(build)
    shutil.rmtree(ffmpeg)
    (prefix / "bin/syncqt.pdb").unlink(missing_ok=True)
    seal_sdk(prefix, fingerprint)


def qualification_args():
    parser = argparse.ArgumentParser(description="Qualify unsigned Windows builds against patched Qt")
    if os.name != "nt" or pe_machine(Path(sys.executable)) != MACHINES["x64"]:
        parser.error("Requires a Windows x64 runner and x64 Python")
    return parser


def work_root():
    return Path(Path(os.environ["RUNNER_TEMP"]).anchor) / "oq"


def main():
    parser = qualification_args()
    parser.add_argument("phase", choices=("init", "key", "sdk", "validate"))
    parser.add_argument("arch", nargs="?", choices=MACHINES, default="x64")
    parser.add_argument("--fingerprint")
    parser.add_argument("--host-fingerprint")
    args = parser.parse_args()
    work = work_root()
    prefix = sdk_prefix(work, args.arch)
    if args.phase == "init":
        work.mkdir()
    elif args.phase == "key":
        fingerprint = sdk_fingerprint(work, args.arch, args.host_fingerprint, sdk_toolchain(args.arch))
        with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as stream:
            stream.write(f"fingerprint={fingerprint}\npath={prefix.as_posix()}\n")
    elif not args.fingerprint or not re.fullmatch(r"[0-9a-f]{64}", args.fingerprint):
        parser.error(f"{args.phase} requires an exact SDK fingerprint")
    elif args.phase == "sdk":
        build_sdk(work, args.arch, args.fingerprint)
    else:
        validate_restored_sdk(prefix, args.arch, args.fingerprint)


if __name__ == "__main__":
    main()
