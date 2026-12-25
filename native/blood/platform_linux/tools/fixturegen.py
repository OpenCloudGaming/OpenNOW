#!/usr/bin/env python3
"""Write ffmpeg/fixtures.blood from the Rust crate's one-frame probe streams.

Usage: tools/fixturegen.py   (run from native/blood/platform_linux)
"""
from pathlib import Path

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[3] / "native/opennow-streamer/crates/opennow-streamer-platform-linux/src/video/fixtures"
out = ["/// One 1920x1080 key frame per codec, to prove that a decoder produces pictures. Written by",
       "/// tools/fixturegen.py; run it again instead of changing this file.", "namespace platform_linux.ffmpeg"]
for name, file in (("H264", "cuda_probe.h264"), ("H265", "cuda_probe.hevc"), ("AV1", "cuda_probe.obu")):
    data = (SOURCE / file).read_bytes()
    out += ["", f"pub const PROBE_{name}: [u8; {len(data)}] = ["]
    out += ["    " + ", ".join(map(str, data[i:i + 24])) + "," for i in range(0, len(data), 24)] + ["]"]
(HERE.parent / "ffmpeg/fixtures.blood").write_text("\n".join(out) + "\n")
