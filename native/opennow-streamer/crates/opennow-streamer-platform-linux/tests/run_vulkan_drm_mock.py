import json
import os
from pathlib import Path
import subprocess
import tempfile


WORKSPACE = Path(__file__).resolve().parents[3]
FIXTURE = Path(__file__).resolve().parent / "fixtures/vulkan_drm_mock.c"
LIMIT_S = 15


def main():
    build = subprocess.run(
        ["cargo", "test", "--manifest-path", str(WORKSPACE / "Cargo.toml"),
         "-p", "opennow-streamer-platform-linux", "--features", "ffmpeg-bundled",
         "--no-run", "--message-format=json"],
        check=True, text=True, stdout=subprocess.PIPE,
    )
    messages = [json.loads(line) for line in build.stdout.splitlines()]
    scripts = [message for message in messages
               if message.get("reason") == "build-script-executed"
               and "ffmpeg-sys-next" in message["package_id"]]
    if len(scripts) != 1:
        raise RuntimeError(f"expected one bundled FFmpeg build, got {scripts}")
    paths = [path.split("=", 1)[-1] for path in scripts[0]["linked_paths"]]
    include = [Path(path).parent / "include" for path in paths]
    include = [path for path in include if (path / "libavutil/hwcontext_vulkan.h").exists()]
    if not include:
        raise RuntimeError(f"no bundled FFmpeg headers next to {paths}")
    libraries = [library.split("=", 1)[-1] for library in scripts[0]["linked_libs"]]
    with tempfile.TemporaryDirectory(prefix="opennow-vulkan-drm-mock-") as directory:
        program = Path(directory) / "mock"
        subprocess.run(
            ["cc", "-w", "-I", str(include[0]),
             "-I", str(WORKSPACE / "vendor/ffmpeg-sys-next/bundled-headers/include"),
             str(FIXTURE), "-o", str(program), *(f"-L{path}" for path in paths),
             "-Wl,--as-needed", "-Wl,--start-group", *(f"-l{library}" for library in libraries),
             "-Wl,--end-group", "-lm", "-lpthread", "-ldl"], check=True,
        )
        try:
            subprocess.run([str(program)], check=True, timeout=LIMIT_S)
        except subprocess.TimeoutExpired:
            raise SystemExit("FFmpeg waits for a lock its own thread holds: "
                             "a picture mapped to a DMA-BUF stayed with the frames context")


if __name__ == "__main__":
    main()
