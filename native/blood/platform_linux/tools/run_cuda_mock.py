#!/usr/bin/env python3
"""Run the CUDA capability test against tools/cuda_mock.c, a driver that checks how it is called.

Usage: tools/run_cuda_mock.py   (run from native/blood/platform_linux)
"""
import os
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
HEADERS = HERE.parents[3] / "native/opennow-streamer/vendor/ffmpeg-sys-next/bundled-headers/include"
TEST = "the CUDA driver is asked on the selected context"

with tempfile.TemporaryDirectory(prefix="opennow-cuda-mock-") as directory:
    library = Path(directory, "libcuda.so.1")
    subprocess.run(["cc", "-shared", "-fPIC", "-I", HEADERS, HERE / "cuda_mock.c", "-o", library], check=True)
    Path(directory, "libnvcuvid.so.1").symlink_to(library.name)
    path = os.pathsep.join(filter(None, [directory, os.environ.get("LD_LIBRARY_PATH")]))
    result = subprocess.run(
        ["blood", "test", "platform_linux", "-k", TEST, "--show-output"], cwd=HERE.parents[1],
        env={**os.environ, "LD_LIBRARY_PATH": path, "BLOOD_NO_VERDICT_CACHE": "1"}, capture_output=True, text=True)
    output = result.stdout + result.stderr
    print(output)
    result.check_returncode()
    if "passed=1 failed=0" not in output or "SKIPPED" in output:
        raise SystemExit("the CUDA mock test did not run")
