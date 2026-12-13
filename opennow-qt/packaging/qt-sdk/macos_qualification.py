import argparse
from dataclasses import dataclass
import json
import os
from pathlib import Path
import plistlib
import re
import select
import subprocess
import tempfile


MACHO_MAGIC = {
    bytes.fromhex(magic) for magic in (
        "feedface", "cefaedfe", "feedfacf", "cffaedfe",
        "cafebabe", "bebafeca", "cafebabf", "bfbafeca",
    )
}
FFMPEG_LIBS = {"avcodec": 61, "avformat": 61, "avutil": 59, "swresample": 5, "swscale": 8}
LOADS = {
    "LC_LOAD_DYLIB", "LC_LOAD_WEAK_DYLIB", "LC_REEXPORT_DYLIB",
    "LC_LOAD_UPWARD_DYLIB", "LC_LAZY_LOAD_DYLIB",
}
APP_EXECUTABLES = (
    "Contents/MacOS/OpenNOW", "Contents/MacOS/opennow-core",
    "Contents/MacOS/opennow-acceptance-verify", "Contents/MacOS/opennow-update-helper",
    "Contents/MacOS/opennow-streamer", "Contents/Helpers/opennow-awdl-helper",
)


@dataclass
class MachO:
    minimum: str
    executable: bool
    rpaths: list[str]
    loads: list[str]
    identifier: str | None


def verify_floor(version):
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]+(?:\.[0-9]+){0,2}", version):
        raise ValueError(f"Invalid macOS deployment version: {version!r}")
    parts = tuple(int(part) for part in version.split("."))
    if (parts + (0, 0))[:3] > (13, 0, 0):
        raise ValueError(f"Minimum macOS {version} exceeds 13.0")


def parse_load_commands(output):
    commands = re.split(r"^Load command \d+\s*$", output, flags=re.MULTILINE)[1:]
    minimums, rpaths, loads, identifiers = [], [], [], []
    executable = False
    for command in commands:
        pairs = (line.strip().split(maxsplit=1) for line in command.splitlines())
        fields = dict(pair for pair in pairs if len(pair) == 2)
        kind = fields["cmd"]
        if kind == "LC_BUILD_VERSION":
            if fields.get("platform", "").lower() not in {"1", "macos"}:
                raise ValueError(f"Unexpected Mach-O platform: {fields.get('platform')}")
            minimums.append(fields["minos"])
        elif kind == "LC_VERSION_MIN_MACOSX":
            minimums.append(fields["version"])
        elif kind.startswith("LC_VERSION_MIN_"):
            raise ValueError(f"Unexpected Mach-O platform command: {kind}")
        elif kind == "LC_RPATH":
            rpaths.append(fields["path"].rsplit(" (offset ", 1)[0])
        elif kind in LOADS:
            loads.append(fields["name"].rsplit(" (offset ", 1)[0])
        elif kind == "LC_ID_DYLIB":
            identifiers.append(fields["name"].rsplit(" (offset ", 1)[0])
        elif kind == "LC_LOAD_DYLINKER":
            if fields["name"].rsplit(" (offset ", 1)[0] != "/usr/lib/dyld":
                raise ValueError("Unexpected dynamic linker")
            executable = True
        elif kind in {"LC_MAIN", "LC_UNIXTHREAD"}:
            executable = True
        elif kind == "LC_DYLD_ENVIRONMENT":
            raise ValueError("Embedded dyld environment override")
    if len(minimums) != 1 or len(identifiers) > 1:
        raise ValueError("Missing or ambiguous Mach-O deployment metadata")
    verify_floor(minimums[0])
    identifier = identifiers[0] if identifiers else None
    if identifier and not identifier.startswith(("@rpath/", "@loader_path/", "@executable_path/")):
        raise ValueError(f"Nonrelocatable dylib install name: {identifier}")
    return MachO(minimums[0], executable, rpaths, loads, identifier)


def within(root, path, *, strict=False):
    path = path.resolve(strict=strict)
    if not path.is_relative_to(root):
        raise ValueError(f"Path escapes {root}: {path}")
    return path


def read_mach_o(root, arch):
    images = {}
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            if path.readlink().is_absolute():
                raise ValueError(f"Absolute symlink: {path}")
            within(root, path, strict=True)
            continue
        if not path.is_file():
            continue
        if path.name == "Info.plist":
            with path.open("rb") as file:
                plist = plistlib.load(file)
            if "LSMinimumSystemVersion" in plist:
                verify_floor(plist["LSMinimumSystemVersion"])
            for version in plist.get("LSMinimumSystemVersionByArchitecture", {}).values():
                verify_floor(version)
        with path.open("rb") as file:
            if file.read(4) not in MACHO_MAGIC:
                continue
        try:
            slices = subprocess.check_output(["lipo", "-archs", path], text=True).split()
            if slices != [arch]:
                raise ValueError(f"Expected one {arch} slice, got {slices}")
            output = subprocess.check_output(["otool", "-arch", arch, "-l", path], text=True)
            images[path] = parse_load_commands(output)
        except (KeyError, ValueError) as error:
            raise ValueError(f"{path.relative_to(root)}: {error}") from error
    if not images:
        raise ValueError(f"No Mach-O files in {root}")
    return images


def expand(root, value, loader, executable):
    for keyword, base in (("@loader_path", loader.parent), ("@executable_path", executable.parent)):
        if value == keyword or value.startswith(keyword + "/"):
            return within(root, base / value.removeprefix(keyword).lstrip("/"))
    raise ValueError(f"{loader.relative_to(root)}: nonrelocatable run path {value}")


def audit_loads(root, images, main, dynamic_roots):
    visited = set()
    reached = set()

    def walk(image, executable, inherited=()):
        binary = images[image]
        paths = tuple(dict.fromkeys(
            [expand(root, item, image, executable) for item in binary.rpaths] + list(inherited)
        ))
        context = image, executable, paths
        if context in visited:
            return
        visited.add(context)
        reached.add(image)
        print(f"{image.relative_to(root)}: macOS {binary.minimum}, id={binary.identifier}, rpaths={binary.rpaths}")
        for load in binary.loads:
            if load.startswith(("/System/Library/", "/usr/lib/")) and ".." not in Path(load).parts:
                continue
            if load.startswith("@rpath/"):
                choices = (within(root, base / load.removeprefix("@rpath/")) for base in paths)
            else:
                choices = (expand(root, load, image, executable),)
            dependency = next((candidate for candidate in choices if candidate.exists()), None)
            if dependency not in images:
                raise ValueError(f"{image.relative_to(root)}: unresolved or non-Mach-O load {load}")
            print(f"  {load} -> {dependency.relative_to(root)}")
            walk(dependency, executable, paths)

    for path, binary in images.items():
        if binary.executable:
            walk(path, path)
    main_paths = tuple(expand(root, item, main, main) for item in images[main].rpaths)
    for path in dynamic_roots:
        walk(path, main, main_paths)
    for path in images:
        if path not in reached:
            walk(path, main, main_paths)


def require_image(root, images, path):
    path = within(root, path, strict=True)
    if path not in images:
        raise ValueError(f"Expected bundled Mach-O: {path}")
    return path


def verify_tree(root, arch, sdk):
    root = root.resolve(strict=True)
    images = read_mach_o(root, arch)
    if sdk:
        main = require_image(root, images, root / "bin/qtpaths")
        names = {path.name for path in images}
        tools = {"macdeployqt", "moc", "rcc", "qmlimportscanner", "qmlcachegen", "qsb"}
        if missing := tools - names:
            raise ValueError(f"Missing SDK tools: {sorted(missing)}")
        library_dir = root / "lib"
        plugin_dir = root / "plugins"
        qml_dir = root / "qml"
    else:
        executables = [require_image(root, images, root / name) for name in APP_EXECUTABLES]
        if any(not images[path].executable or not os.access(path, os.X_OK) for path in executables):
            raise ValueError("Expected runnable app and native helpers")
        main = executables[0]
        ffi = require_image(root, images, root / "Contents/MacOS/libopennow_streamer_ffi.dylib")
        if images[ffi].identifier != "@rpath/libopennow_streamer_ffi.dylib":
            raise ValueError("Unexpected native streamer library install name")
        library_dir = root / "Contents/Frameworks"
        require_image(root, images, library_dir / "libSDL3.0.dylib")
        plugin_dir = root / "Contents/PlugIns"
        qml_dir = root / "Contents/Resources/qml"
        for name in ("THIRD_PARTY_NOTICES", "opennow-awdl.plist"):
            path = root / "Contents/Resources" / ("licenses/" + name if name == "THIRD_PARTY_NOTICES" else name)
            if not path.is_file():
                raise ValueError(f"Missing bundle resource: {path}")

    for lib, major in FFMPEG_LIBS.items():
        require_image(root, images, library_dir / f"lib{lib}.{major}.dylib")
    for plugin in ("platforms/libqcocoa.dylib", "imageformats/libqsvg.dylib",
                   "multimedia/libffmpegmediaplugin.dylib"):
        require_image(root, images, plugin_dir / plugin)
    plugins = {path for path in images if path.is_relative_to(plugin_dir)}
    plugins.update(qml_plugin_images(root, images, qml_dir, plugin_dir))
    audit_loads(root, images, main, sorted(plugins))
    print(f"Verified {len(images)} native {arch} Mach-O images in {root}")


def verify_sdl_sdk(root, arch):
    root = root.resolve(strict=True)
    images = read_mach_o(root, arch)
    main = require_image(root, images, root / "lib/libSDL3.0.dylib")
    if images[main].identifier != "@rpath/libSDL3.0.dylib":
        raise ValueError("Unexpected SDL SDK library install name")
    audit_loads(root, images, main, [main])
    print(f"Verified {len(images)} native {arch} Mach-O images in {root}")


def qml_plugin_images(root, images, qml_dir, plugin_dir):
    plugins = set()
    for path in qml_dir.rglob("*.dylib"):
        image = require_image(root, images, path)
        if not (image.is_relative_to(qml_dir) or image.is_relative_to(plugin_dir)):
            raise ValueError(f"QML plugin outside the QML and plugin directories: {path}")
        plugins.add(image)
    if not plugins:
        raise ValueError(f"No QML plugins in {qml_dir}")
    return plugins


def normalize_qml_rpaths(root, arch):
    root = root.resolve(strict=True)
    images = read_mach_o(root, arch)
    plugins = root / "Contents/PlugIns"
    qml = root / "Contents/Resources/qml"
    changed = False
    for path in sorted(qml_plugin_images(root, images, qml, plugins)):
        if path.parent != plugins:
            continue
        stale = [rpath for rpath in images[path].rpaths
                 if re.fullmatch(r"@loader_path/(?:\.\./)+lib/?", rpath)
                 and not (path.parent / rpath.removeprefix("@loader_path/")).resolve().is_relative_to(root)]
        if not stale:
            continue
        args = [arg for rpath in stale for arg in ("-delete_rpath", rpath)]
        subprocess.run(["install_name_tool", *args, path], check=True)
        subprocess.run(["codesign", "--force", "--sign", "-", path], check=True)
        changed = True
    if changed:
        subprocess.run(["codesign", "--force", "--sign", "-", "--preserve-metadata=identifier,entitlements",
                        root], check=True)


def read_cmake_cache(path):
    entries = {}
    for line in path.read_text().splitlines():
        if line and not line.startswith(("//", "#")) and "=" in line:
            key, value = line.split("=", 1)
            entries[key.split(":", 1)[0]] = value
    return entries


def verify_cache_path(entries, key, prefix):
    value = Path(entries.get(key, ""))
    if not value.is_absolute():
        raise ValueError(f"Missing or invalid CMake cache entry {key}: {value}")
    print(f"{key}={within(prefix, value, strict=True)}")


def verify_ffmpeg_cache(cache, prefix):
    entries = read_cmake_cache(cache)
    prefix = prefix.resolve(strict=True)
    for lib in FFMPEG_LIBS:
        verify_cache_path(entries, f"{lib.upper()}_INCLUDE_DIR", prefix / "include")
        verify_cache_path(entries, f"{lib.upper()}_LIBRARY", prefix / "lib")


def verify_app_cache(cache, qt, sdl):
    entries = read_cmake_cache(cache)
    qt = qt.resolve(strict=True)
    mandatory = {"Qt6_DIR", "Qt6Core_DIR", "Qt6Gui_DIR", "Qt6Quick_DIR", "Qt6Multimedia_DIR"}
    for key in sorted(mandatory | {key for key in entries if re.fullmatch(r"Qt6\w*_DIR", key)}):
        if key in mandatory or not entries[key].endswith("-NOTFOUND"):
            verify_cache_path(entries, key, qt)
    verify_cache_path(entries, "SDL3_DIR", sdl.resolve(strict=True))


def smoke(app):
    bin_dir = app / "Contents/MacOS"
    subprocess.run([bin_dir / "opennow-acceptance-verify", "--help"], check=True, timeout=30)
    probe = subprocess.run(
        [bin_dir / "opennow-streamer"],
        input='{"id":"qualification","type":"hello","protocolVersion":8}\n'
              '{"id":"shutdown","type":"shutdown"}\n',
        text=True, stdout=subprocess.PIPE, check=True, timeout=30,
    )
    messages = [json.loads(line) for line in probe.stdout.splitlines()]
    if not any(
        message.get("id") == "qualification" and message.get("type") == "ready"
        and any(item.get("backend") == "videotoolbox"
                for item in message["capabilities"]["videoBackends"])
        for message in messages
    ):
        raise ValueError(f"Missing native streamer hello/VideoToolbox capability: {messages}")
    print("Relocated streamer hello: VideoToolbox advertised")

    with tempfile.TemporaryDirectory() as state:
        with subprocess.Popen(
            [bin_dir / "opennow-core", "--data-dir", Path(state) / "core"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        ) as core:
            try:
                core.stdin.write('{"type":"request","id":"qualification","method":"core.hello",'
                                 '"params":{"protocolVersion":6}}\n')
                core.stdin.flush()
                if not select.select([core.stdout], [], [], 30)[0]:
                    raise ValueError("Relocated core hello timed out")
                response = json.loads(core.stdout.readline())
                if response.get("id") != "qualification" or response.get("ok") is not True:
                    raise ValueError(f"Relocated core hello failed: {response}")
            finally:
                core.kill()
                core.communicate(timeout=5)
        print("Relocated core hello: protocol 6")
        subprocess.run(
            [bin_dir / "OpenNOW", "--smoke-test", "--allow-multiple-instances",
             "--desktop", "--route", "home", "--reduced-motion"],
            env={**os.environ, "QT_QPA_PLATFORM": "cocoa", "OPENNOW_DATA_DIR": str(Path(state) / "app"),
                 "DYLD_PRINT_LIBRARIES": "1"},
            check=True, timeout=30,
        )


def main():
    parser = argparse.ArgumentParser(description="Verify native macOS Qt SDK qualification inputs and packages")
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("sdk", "sdl-sdk", "bundle", "normalize-bundle"):
        command = commands.add_parser(name)
        command.add_argument("tree", type=Path)
        command.add_argument("arch", choices=("arm64", "x86_64"))
    for name in ("ffmpeg-cache", "app-cache"):
        command = commands.add_parser(name)
        command.add_argument("cache", type=Path)
        command.add_argument("prefix", type=Path)
        if name == "app-cache":
            command.add_argument("sdl", type=Path)
    commands.add_parser("smoke").add_argument("app", type=Path)
    args = parser.parse_args()
    try:
        if args.command in {"sdk", "bundle"}:
            verify_tree(args.tree, args.arch, sdk=args.command == "sdk")
        elif args.command == "sdl-sdk":
            verify_sdl_sdk(args.tree, args.arch)
        elif args.command == "normalize-bundle":
            normalize_qml_rpaths(args.tree, args.arch)
        elif args.command == "ffmpeg-cache":
            verify_ffmpeg_cache(args.cache, args.prefix)
        elif args.command == "app-cache":
            verify_app_cache(args.cache, args.prefix, args.sdl)
        else:
            smoke(args.app)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
