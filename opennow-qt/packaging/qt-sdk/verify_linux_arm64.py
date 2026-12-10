import argparse
from pathlib import Path
import re
import subprocess


GLIBC_FLOOR = (2, 39)
QT_FFMPEG_SONAMES = {
    "libavcodec.so.61", "libavformat.so.61", "libavutil.so.59",
    "libswresample.so.5", "libswscale.so.8",
}
FFMPEG_LIBRARY = re.compile(r"lib(?:avcodec|avdevice|avfilter|avformat|avutil|swresample|swscale|postproc)\.so(?:\.|$)")
HOST_LIBDIRS = (Path("/usr/lib"), Path("/lib"))
REQUIRED_QT_PACKAGES = (
    "Qt6", "Qt6Core", "Qt6Gui", "Qt6GuiPrivate", "Qt6Network", "Qt6Multimedia",
    "Qt6Qml", "Qt6Quick", "Qt6QuickPrivate", "Qt6QuickControls2", "Qt6ShaderTools", "Qt6Test",
)


def verify_cache(cache, qt, sdl):
    required = {f"{name}_DIR" for name in (*REQUIRED_QT_PACKAGES, "SDL3")}
    found = set()
    for key, value in re.findall(r"^((?:Qt6\w*|SDL3)_DIR):[^=]+=(.*)$",
                                 cache.read_text(encoding="utf-8"), re.MULTILINE):
        if key not in required and value == f"{key}-NOTFOUND":
            continue
        prefix = sdl if key == "SDL3_DIR" else qt
        expected = prefix / "lib/cmake" / key.removesuffix("_DIR")
        path = Path(value)
        if not path.is_absolute() or not path.is_dir() or path.resolve() != expected:
            raise ValueError(f"Unexpected package source: {key}={value}")
        found.add(key)
    if missing := required - found:
        raise ValueError(f"Missing required CMake packages: {', '.join(sorted(missing))}")


def output(*command):
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=30)
    if result.returncode:
        raise ValueError(f"{command[0]} failed for {command[-1]}:\n{result.stdout.rstrip()}")
    return result.stdout


def dependencies(binary, loader_output):
    resolved = {}
    for line in loader_output.strip().splitlines():
        line = line.strip()
        if line.startswith("linux-vdso.so.1 "):
            continue
        name, separator, location = line.partition(" => ")
        if not separator:
            location = name
            name = Path(location.split(" ", 1)[0]).name
        path, address, _ = location.rpartition(" (0x")
        if not address or not Path(path).is_absolute():
            raise ValueError(f"{binary}: unresolved or unexpected dependency: {line}")
        resolved[name] = Path(path).resolve(strict=True)
    return resolved


def verify_elf(binary, roots):
    header = output("readelf", "-W", "-h", "-V", binary)
    if not re.search(r"^\s*Machine:\s*AArch64\s*$", header, re.MULTILINE):
        raise ValueError(f"{binary}: not an AArch64 ELF")
    required_versions = header.partition("Version needs section")[2]
    glibc = max((tuple(map(int, version.split("."))) for version in
                 re.findall(r"Name: GLIBC_(\d+(?:\.\d+)+)\b", required_versions)), default=())
    if glibc > GLIBC_FLOOR:
        raise ValueError(f"{binary}: requires GLIBC_{'.'.join(map(str, glibc))}, newer than 2.39")
    if re.search(r"^\s*Type:\s*REL(?:\s|$)", header, re.MULTILINE):
        return {}, glibc
    dynamic = output("readelf", "-W", "-d", binary)
    for entries in re.findall(r"\((?:RPATH|RUNPATH)\).*?\[([^]]*)\]", dynamic):
        for entry in entries.split(":"):
            expanded = Path(entry.replace("${ORIGIN}", str(binary.parent)).replace("$ORIGIN", str(binary.parent)))
            if not expanded.is_absolute() or not any(expanded.resolve().is_relative_to(root) for root in roots):
                raise ValueError(f"{binary}: unexpected runtime search path {entry!r}")
    return dependencies(binary, output("ldd", binary)), glibc


def verify_dependency_origin(binary, name, location, app, qt, sdl):
    allowed = (*HOST_LIBDIRS, qt, sdl) if app is None else (*HOST_LIBDIRS, app, qt, sdl)
    if name.startswith("libQt6"):
        allowed = (qt / "lib",)
    elif name.startswith("libSDL3"):
        allowed = (sdl / "lib",)
    elif name == "libopennow_streamer_ffi.so":
        allowed = () if app is None else (app / "lib",)
    elif FFMPEG_LIBRARY.match(name):
        if name not in QT_FFMPEG_SONAMES:
            raise ValueError(f"{binary}: unexpected FFmpeg ABI {name}")
        allowed = (qt / "lib",)
    if not any(location.is_relative_to(root) for root in allowed):
        raise ValueError(f"{binary}: {name} resolved to unexpected {location}")


def binaries_in(prefix, directories):
    for directory in directories:
        for path in sorted((prefix / directory).rglob("*")):
            if path.is_file():
                with path.open("rb") as stream:
                    if stream.read(4) != b"\x7fELF":
                        continue
                target = path.resolve(strict=True)
                if not target.is_relative_to(prefix):
                    raise ValueError(f"{path}: ELF symlink leaves {prefix}")
                yield target


def require_dependencies(binary, libraries, required):
    missing = required - libraries.keys()
    if missing:
        raise ValueError(f"{binary}: missing runtime libraries {', '.join(sorted(missing))}")


def sdk_binaries(qt, sdl, platform_plugins):
    required = {
        qt / "bin/qmake", qt / "libexec/qmlcachegen", qt / "libexec/qmlimportscanner",
        qt / "plugins/multimedia/libffmpegmediaplugin.so",
        qt / "plugins/imageformats/libqsvg.so", qt / "plugins/platforms/libqxcb.so",
        qt / "plugins/wayland-shell-integration/libxdg-shell.so",
        sdl / "lib/libSDL3.so.0",
        *(qt / "plugins/platforms" / name for name in platform_plugins),
    }
    for module in ("QtQuick", "QtQuick/Controls", "QtMultimedia"):
        if not (qt / "qml" / module / "qmldir").is_file():
            raise ValueError(f"{qt}: missing QML module {module}")

    elfs = set(binaries_in(qt, ("bin", "lib", "libexec", "plugins", "qml")))
    elfs.update(binaries_in(sdl, ("lib",)))
    return required, elfs


def verify_closures(required, elfs, qt, sdl, app=None):
    for binary in sorted(required):
        if binary.resolve() not in elfs:
            raise ValueError(f"{binary}: missing qualification ELF")

    roots = (qt, sdl) if app is None else (app, qt, sdl)
    closures = {}
    highest_glibc = ()
    for binary in sorted(elfs):
        libraries, glibc = verify_elf(binary, roots)
        for name, location in libraries.items():
            verify_dependency_origin(binary, name, location, app, qt, sdl)
        closures[binary] = libraries
        highest_glibc = max(highest_glibc, glibc)
    multimedia = qt / "plugins/multimedia/libffmpegmediaplugin.so"
    require_dependencies(multimedia, closures[multimedia.resolve()], QT_FFMPEG_SONAMES)
    print(f"Verified {len(elfs)} AArch64 ELF objects, maximum GLIBC_{'.'.join(map(str, highest_glibc))}")
    return closures


def verify_sdk(qt, sdl, platform_plugins):
    for package in (*REQUIRED_QT_PACKAGES, "SDL3"):
        prefix = sdl if package == "SDL3" else qt
        if not (prefix / "lib/cmake" / package / f"{package}Config.cmake").is_file():
            raise ValueError(f"{prefix}: missing SDK CMake package {package}")
    required, elfs = sdk_binaries(qt, sdl, platform_plugins)
    verify_closures(required, elfs, qt, sdl)


def verify(app, qt, sdl, platform_plugins):
    app_binary = app / "bin/opennow-qt"
    streamer = app / "bin/opennow-streamer"
    streamer_ffi = app / "lib/libopennow_streamer_ffi.so"
    required, elfs = sdk_binaries(qt, sdl, platform_plugins)
    required.update({
        app_binary, streamer, streamer_ffi, app / "bin/opennow-core",
        app / "bin/opennow-update-helper", app / "bin/opennow-acceptance-verify",
    })
    elfs.update(binaries_in(app, ("bin", "lib")))
    closures = verify_closures(required, elfs, qt, sdl, app)
    require_dependencies(app_binary, closures[app_binary.resolve()], {
        "libQt6Core.so.6", "libQt6Quick.so.6", "libQt6Qml.so.6", "libQt6Multimedia.so.6",
        "libSDL3.so.0", "libopennow_streamer_ffi.so",
    })
    for binary in (app_binary, streamer, streamer_ffi):
        if any(FFMPEG_LIBRARY.match(name) for name in closures[binary.resolve()]):
            raise ValueError(f"{binary}: shared FFmpeg leaked into the OpenNOW native link closure")
    print("Qt Multimedia resolves all five FFmpeg 7.1 SONAMEs from the Qt SDK; the streamer does not link them")


def main():
    parser = argparse.ArgumentParser(description="Verify the native Noble ARM64 qualification link closure")
    commands = parser.add_subparsers(dest="command", required=True)
    for command, arguments in (("cache", ("cache", "qt", "sdl")),
                               ("sdk", ("qt", "sdl", "platform_plugins")),
                               ("installed", ("app", "qt", "sdl", "platform_plugins"))):
        subparser = commands.add_parser(command)
        for argument in arguments:
            subparser.add_argument(argument, type=Path)
    args = parser.parse_args()
    try:
        if args.command == "cache":
            verify_cache(args.cache, args.qt.resolve(), args.sdl.resolve())
        elif args.command == "sdk":
            verify_sdk(args.qt.resolve(), args.sdl.resolve(),
                       args.platform_plugins.read_text().strip().split(";"))
        else:
            verify(args.app.resolve(), args.qt.resolve(), args.sdl.resolve(),
                   args.platform_plugins.read_text().strip().split(";"))
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
