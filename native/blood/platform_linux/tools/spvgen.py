#!/usr/bin/env python3
"""Compiles the GLSL in `shaders/` and writes `shaders/shaders.blood`. Blood cannot embed a file.

Run from `native/blood/platform_linux`: `python3 tools/spvgen.py`. Needs `glslangValidator`.
"""
import pathlib
import struct
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent

out = [
    "/// The SPIR-V modules. Written by tools/spvgen.py; run it again instead of changing this file.",
    "namespace platform_linux.shaders",
]
for path in sorted([*(ROOT / "shaders").glob("*.frag"), *(ROOT / "shaders").glob("*.vert")]):
    with tempfile.NamedTemporaryFile(suffix=".spv") as compiled:
        subprocess.run(["glslangValidator", "-V", "-o", compiled.name, path], check=True, stdout=subprocess.DEVNULL)
        data = pathlib.Path(compiled.name).read_bytes()
    words = struct.unpack(f"<{len(data) // 4}I", data)
    assert words[0] == 0x07230203, path
    name = path.name.replace(".", "_").upper()
    out += ["", f"pub const {name}: [u32; {len(words)}] = ["]
    out += ["    " + ", ".join(map(str, words[i:i + 12])) + "," for i in range(0, len(words), 12)]
    out.append("]")
dest = ROOT / "shaders/shaders.blood"
dest.parent.mkdir(exist_ok=True)
dest.write_text("\n".join(out) + "\n")
print(dest.relative_to(ROOT))
