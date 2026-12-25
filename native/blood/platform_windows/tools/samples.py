#!/usr/bin/env python3
"""Writes ../probe_samples.blood from the Rust crate's fixtures/probe. Its README says how they were made."""
import base64
import gzip
import os

HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURES = os.path.join(HERE, "../../../opennow-streamer/crates/opennow-streamer-platform-windows/fixtures/probe")
SAMPLES = [("H265", "P010", False, "hevc-p010-sdr.hevc"), ("H265", "P010", True, "hevc-p010-pq.hevc"),
           ("Av1", "P010", False, "av1-p010-sdr.obu"), ("Av1", "P010", True, "av1-p010-pq.obu"),
           ("H265", "Ayuv", False, "hevc-ayuv-sdr.hevc"), ("H265", "Y410", False, "hevc-y410-sdr.hevc"),
           ("H265", "Y410", True, "hevc-y410-pq.hevc")]

out = ["/// Written by tools/samples.py. One black 1920x1080 keyframe for each format the probe decodes.",
       "namespace platform_windows", ""]
arms = []
for codec, pixels, hdr, name in SAMPLES:
    data = open(os.path.join(FIXTURES, name), "rb").read()
    const = name.split(".")[0].replace("-", "_").upper()
    out.append(f"const {const}: [u8; {len(data)}] = [")
    for i in range(0, len(data), 24):
        end = "," if i + 24 < len(data) else ""
        out.append("    " + ", ".join(map(str, data[i:i + 24])) + end)
    out += ["]", ""]
    arms.append(f"        (.{codec}, .{pixels}, {str(hdr).lower()}) => .Some({const}.to_vec())")
out += ["fn probe_sample(codec: VideoCodec, pixel_format: VideoPixelFormat, hdr: bool) -> Option<Vec<u8>> {",
        "    match (codec, pixel_format, hdr) {", *arms, "        _ => .None", "    }", "}"]
open(os.path.join(HERE, "../probe_samples.blood"), "w").write("\n".join(out) + "\n")

# The sharper samples for the hardware checks, gzip in base64.
PRECISION = [("HevcP010Pq", "hevc-p010-pq-precision.hevc"), ("HevcP010PqLuma", "hevc-p010-pq-precision-luma.bin"),
             ("HevcY410", "hevc-y410-precision.hevc"), ("HevcY410Pq", "hevc-y410-pq-precision.hevc")]
out = ["/// Written by tools/samples.py. The samples the hardware checks compare pixel by pixel.",
       "namespace platform_windows", "",
       "enum PrecisionSample { " + ", ".join(name for name, _ in PRECISION) + " }", ""]
for name, file in PRECISION:
    packed = base64.b64encode(gzip.compress(open(os.path.join(FIXTURES, file), "rb").read(), 9, mtime=0)).decode()
    out += [f'const {name.upper()}: str = "{packed}"', ""]
out += ["fn precision_sample(sample: PrecisionSample) -> Vec<u8> fails { win.WinError } {",
        "    let packed = match sample {", *(f"        .{n} => {n.upper()}" for n, _ in PRECISION), "    }",
        "    unpack(packed)?", "}"]
open(os.path.join(HERE, "../precision_samples.blood"), "w").write("\n".join(out) + "\n")
