import argparse
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile


def verify_capabilities(message):
    if message.get("type") != "ready":
        raise ValueError("The packaged probe did not return ready")
    backends = message["capabilities"]["videoBackends"]
    vaapi = next(backend for backend in backends if backend["backend"] == "vaapi")
    codecs = {codec["codec"]: codec for codec in vaapi["codecs"]}
    if "without the vaapi feature" in json.dumps(vaapi):
        raise ValueError("The packaged probe was built without native VAAPI")
    if set(codecs) != {"h264", "h265", "av1"}:
        raise ValueError("Unexpected native VAAPI codec contract")
    if codecs["h265"]["available"] or codecs["av1"]["available"]:
        raise ValueError("Native VAAPI must not advertise HEVC or AV1 support")
    software = next(backend for backend in backends if backend["backend"] == "ffmpeg")
    fallback_codecs = {codec["codec"]: codec["available"] for codec in software["codecs"]}
    if (set(fallback_codecs) != {"h264", "h265", "av1"}
            or any(type(available) is not bool for available in fallback_codecs.values())
            or not all(fallback_codecs[codec] for codec in ("h264", "h265"))):
        raise ValueError("The packaged FFmpeg software fallback is unavailable")


def verify_core_capabilities(message):
    result = message.get("result", {})
    required_capabilities = {
        "catalog.libraryPages.v1", "catalog.metadata.v1", "account.syncObservation.v1",
        "catalog.languages.v1", "queue.servers.v1", "auth.accountPicker.v1",
        "session.terminalCleanup.v1", "session.allocationSettlement.v1",
        "session.adReportIdentity.v1", "account.mutations.scoped.v1", "catalog.storeLocal.v2",
    }
    if (message.get("id") != "package-core" or message.get("ok") is not True
            or result.get("protocolVersion") != 6
            or not required_capabilities.issubset(result.get("capabilities", []))):
        raise ValueError(f"The packaged core lacks protocol 6 Store replacement support, scoped account mutations, allocation settlement, ad report identity, or another required shell capability: {message}")


def verify_apprun(appdir):
    hook = "opennow-vaapi-hook.sh"
    deployed = appdir / "apprun-hooks" / hook
    if not deployed.is_file() or deployed.read_bytes() != Path(__file__).with_name(hook).read_bytes():
        raise ValueError("The deployed VAAPI driver-search hook is missing or stale")
    if f'source "$this_dir"/apprun-hooks/"{hook}"' not in (appdir / "AppRun").read_text():
        raise ValueError("AppRun does not source the VAAPI driver-search hook")
    for library in ("libva.so.2", "libva-drm.so.2"):
        if (appdir / "usr/lib" / library).exists():
            raise ValueError(f"{library} must not shadow the host libva in usr/lib")
        if not (appdir / "usr/lib/libva-fallback" / library).is_file():
            raise ValueError(f"The AppDir is missing its fallback {library}")
    for library in ("libglib-2.0.so.0", "libgthread-2.0.so.0"):
        if (appdir / "usr/lib" / library).exists():
            raise ValueError(f"{library} must not replace the host's, which the host's video drivers need")


def verify_package(bin_dir, lib_dir=None):
    if lib_dir is None:
        lib_dir = bin_dir.parent / "lib"
    helper = bin_dir / "opennow-update-helper"
    if not helper.is_file() or not os.access(helper, os.X_OK):
        raise ValueError("The package is missing its executable update helper")
    for binary in (bin_dir / "opennow-streamer", lib_dir / "libopennow_streamer_ffi.so"):
        name = binary.name
        # The Rust streamer links FFmpeg in. The Blood one opens the copy the package brings, which then links to VA-API.
        ffmpeg = [lib_dir / "libavutil.so.61", lib_dir / "libavcodec.so.63"]
        linked = [binary, *(library for library in ffmpeg if library.is_file())]
        dependencies = subprocess.check_output(["readelf", "-d", *linked], text=True)
        for library in ("libva.so.2", "libva-drm.so.2"):
            if f"[{library}]" not in dependencies:
                raise ValueError(f"{name} is missing its {library} dependency")
        resolved = subprocess.check_output(["ldd", binary], text=True)
        if "not found" in resolved:
            raise ValueError(f"{name} has unresolved runtime dependencies:\n{resolved}")
    commands = [
        {"id": "package-probe", "type": "hello", "protocolVersion": 8},
        {"id": "package-shutdown", "type": "shutdown"},
    ]
    probe = subprocess.run(
        [bin_dir / "opennow-streamer"],
        input="".join(json.dumps(command) + "\n" for command in commands),
        text=True,
        capture_output=True,
        check=True,
        timeout=30,
        env={**os.environ, "SDL_VIDEODRIVER": "dummy", "SDL_AUDIODRIVER": "dummy"},
    )
    messages = [json.loads(line) for line in probe.stdout.splitlines()]
    verify_capabilities(next(message for message in messages if message.get("id") == "package-probe"))
    verify_core(bin_dir)


def verify_core(bin_dir):
    with tempfile.TemporaryDirectory(prefix="opennow-core-check-") as directory:
        core = subprocess.Popen(
            [bin_dir / "opennow-core", "--data-dir", directory],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        )
        try:
            core.stdin.write('{"type":"request","id":"package-core","method":"core.hello",'
                             '"params":{"protocolVersion":6}}\n')
            core.stdin.flush()
            if not select.select([core.stdout], [], [], 30)[0]:
                raise TimeoutError("The packaged core handshake timed out")
            verify_core_capabilities(json.loads(core.stdout.readline()))
        finally:
            core.kill()
            core.communicate(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("bin_dir", type=Path)
    parser.add_argument("--libdir", type=Path, default=Path("lib"),
                        help="Library directory relative to bin_dir's parent and the DEB's /usr prefix")
    parser.add_argument("--deb", type=Path)
    parser.add_argument("--appdir", type=Path)
    args = parser.parse_args()
    if args.libdir.is_absolute():
        parser.error("--libdir must be relative to the install prefix")
    if args.appdir:
        verify_apprun(args.appdir.resolve())
    verify_package(args.bin_dir.resolve(), args.bin_dir.resolve().parent / args.libdir)
    if args.deb:
        dependencies = subprocess.check_output(["dpkg-deb", "-f", args.deb, "Depends"], text=True)
        for dependency in ("libva2", "libva-drm2", "qt6-svg-plugins"):
            if not any(item.strip().split()[0] == dependency for item in dependencies.split(",")):
                raise ValueError(f"The DEB does not require {dependency}")
        with tempfile.TemporaryDirectory(prefix="opennow-deb-check-") as directory:
            subprocess.run(["dpkg-deb", "-x", args.deb, directory], check=True)
            root = Path(directory)
            verify_package(root / "usr/bin", root / "usr" / args.libdir)
    print("Linux package VAAPI H.264 and FFmpeg capability checks passed")
