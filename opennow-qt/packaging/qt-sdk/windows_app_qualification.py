import os
from pathlib import Path
import re
import shutil
import tarfile

from windows_qualification import (
    FFMPEG_DLLS, JOBS, REPO, VERSION, digest, fetch, msvc_cmake_options,
    prefix_path, qualification_args, require_machine, require_msvc, require_msvc_cmake,
    require_path, run, sdk_host_tools, sdk_prefix, sdk_qtpaths, validate_qtpaths, work_root,
)


SDL = "SDL3-3.2.30"
SDL_SHA256 = "4c3b09330d866dc52eb65b66259a6684ad387252ca8c57901b3a2b534eb42e3d"
HOST_PACKAGES = {"Qt6CoreTools", "Qt6DBusTools", "Qt6GuiTools", "Qt6HostInfo",
                 "Qt6QmlCompilerPlusPrivateTools", "Qt6QmlTools", "Qt6QuickTools",
                 "Qt6ShaderToolsTools", "Qt6WidgetsTools"}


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
    download = work / "sdl-download"
    download.mkdir()
    archive = fetch(download, f"{SDL}.tar.gz",
                    f"https://github.com/libsdl-org/SDL/releases/download/release-3.2.30/{SDL}.tar.gz")
    if digest(archive) != SDL_SHA256:
        raise ValueError(f"SHA-256 mismatch: {archive.name}")
    with tarfile.open(archive) as source:
        source.extractall(work, filter="data")
    shutil.rmtree(download)
    run("cmake", "-S", work / SDL, "-B", work / "sb", *base, *cross, *msvc_cmake_options(tool_dir, ("C",)),
        "-DSDL_SHARED=ON", "-DSDL_STATIC=OFF", "-DSDL_TEST_LIBRARY=OFF",
        "-DSDL_INSTALL_CMAKEDIR_ROOT=lib/cmake/SDL3",
        f"-DCMAKE_INSTALL_PREFIX={sdl.as_posix()}")
    require_msvc_cmake(work / "sb", tool_dir, ("C",))
    run("cmake", "--build", work / "sb", "--parallel", JOBS)
    run("cmake", "--install", work / "sb")
    require_machine(sdl / "bin/SDL3.dll", arch)
    tools = sdk_host_tools(host)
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
        "-DOPENNOW_BLOOD_BACKEND=OFF",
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


if __name__ == "__main__":
    parser = qualification_args()
    parser.add_argument("arch", choices=("x64", "arm64"))
    build_app(work_root(), parser.parse_args().arch)
