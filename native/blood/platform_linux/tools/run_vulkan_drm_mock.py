#!/usr/bin/env python3
"""Check on any Vulkan device that FFmpeg does not keep, and then wait for, a picture mapped to a DMA-BUF.

Usage: tools/run_vulkan_drm_mock.py FFMPEG_INCLUDE_DIR   (with the shipped FFmpeg on LD_LIBRARY_PATH)
"""
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
HEADERS = HERE.parents[3] / "native/opennow-streamer/vendor/ffmpeg-sys-next/bundled-headers/include"
LIMIT_S = 15

if len(sys.argv) != 2:
    raise SystemExit(__doc__)
folders = filter(None, os.environ.get("LD_LIBRARY_PATH", "").split(os.pathsep))
libraries = [path for path in (Path(folder, "libavutil.so.61") for folder in folders) if path.exists()]
if not libraries:
    raise SystemExit("LD_LIBRARY_PATH has no libavutil.so.61")
with tempfile.TemporaryDirectory(prefix="opennow-vulkan-drm-mock-") as directory:
    program = Path(directory, "mock")
    subprocess.run(
        ["cc", "-w", "-rdynamic", "-I", sys.argv[1], "-I", HEADERS, HERE / "vulkan_drm_mock.c", libraries[0], "-o", program],
        check=True)
    try:
        subprocess.run([program], check=True, timeout=LIMIT_S)
    except subprocess.TimeoutExpired:
        raise SystemExit("FFmpeg waits for a lock its own thread holds: a mapped picture stayed with the frames context")
