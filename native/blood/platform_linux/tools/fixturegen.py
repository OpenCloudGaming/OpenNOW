#!/usr/bin/env python3
"""Write av/fixtures.blood from the Rust crate's one-frame probe streams, and av/fixtures_tests.blood from its
64x64 test stream.

Usage: tools/fixturegen.py   (run from native/blood/platform_linux)
"""
from pathlib import Path

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[3] / "native/opennow-streamer/crates/opennow-streamer-platform-linux/src/video/fixtures"
out = ["/// One 1920x1080 key frame per codec, to prove that a decoder produces pictures. Written by",
       "/// tools/fixturegen.py; run it again instead of changing this file.", "namespace platform_linux.av"]
for name, file in (("H264", "cuda_probe.h264"), ("H265", "cuda_probe.hevc"), ("AV1", "cuda_probe.obu")):
    data = (SOURCE / file).read_bytes()
    out += ["", f"pub const PROBE_{name}: [u8; {len(data)}] = ["]
    out += ["    " + ", ".join(map(str, data[i:i + 24])) + "," for i in range(0, len(data), 24)] + ["]"]
(HERE.parent / "av/fixtures.blood").write_text("\n".join(out) + "\n")

stream = (SOURCE.parents[2] / "tests/fixtures/software_decode_64x64.h264").read_bytes()
# The first access unit ends at the first slice after the key frame.
end = stream.index(b"\0\0\x01\x41")
unit = stream[:end]
lines = ["/// The Rust crate's 64x64 H.264 stream of 30 pictures, and its first key frame. Written by tools/fixturegen.py.",
         "namespace platform_linux.av"]
for name, data in (("SMALL_STREAM", stream), ("SMALL_H264", unit)):
    lines += ["", f"pub const {name}: [u8; {len(data)}] = ["]
    lines += ["    " + ", ".join(map(str, data[i:i + 24])) + "," for i in range(0, len(data), 24)] + ["]"]
(HERE.parent / "av/fixtures_tests.blood").write_text("\n".join(lines) + "\n")
