#!/usr/bin/env python3
"""Writes `shaders/shaders.blood` from the SPIR-V the Rust crate ships. Blood cannot embed a file.

Run from `native/blood/platform_linux`: `python3 tools/spvgen.py [SHADER_DIR]`.
"""
import pathlib
import struct
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
RUST = ROOT.parents[2] / "native/opennow-streamer/crates/opennow-streamer-platform-linux/shaders"
source = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else RUST

out = [
    "/// The SPIR-V modules. Written by tools/spvgen.py; run it again instead of changing this file.",
    "namespace platform_linux.shaders",
]
for path in sorted(source.glob("*.spv")):
    data = path.read_bytes()
    words = struct.unpack(f"<{len(data) // 4}I", data)
    assert words[0] == 0x07230203, path
    name = path.name.removesuffix(".spv").replace(".", "_").upper()
    out += ["", f"pub const {name}: [u32; {len(words)}] = ["]
    out += ["    " + ", ".join(map(str, words[i:i + 12])) + "," for i in range(0, len(words), 12)]
    out.append("]")
dest = ROOT / "shaders/shaders.blood"
dest.parent.mkdir(exist_ok=True)
dest.write_text("\n".join(out) + "\n")
print(dest.relative_to(ROOT))
