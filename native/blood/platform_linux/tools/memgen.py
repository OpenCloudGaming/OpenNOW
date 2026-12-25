#!/usr/bin/env python3
"""Writes `memory.blood` beside every namespace that declares `@repr(C)` structs.

Blood reads raw memory only through `std.Unsafe`, which no worker thread may hold. A C `memcpy` typed
per struct needs no such grant, so each struct gets its own copy functions. Run this after adding or
renaming an `@repr(C)` struct: `python3 tools/memgen.py` from `platform_linux`.
"""
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parent.parent
STRUCT = re.compile(r"^@repr\(C\)[^\n]*\n(?:@[^\n]*\n)*pub struct (\w+)", re.M)


def snake(name):
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Z])(?=[A-Z][a-z])", "_", name).lower()


found = {}
for path in sorted(ROOT.rglob("*.blood")):
    if path.name == "memory.blood" or path.name.endswith("_tests.blood"):
        continue
    text = path.read_text()
    names = STRUCT.findall(text)
    if names:
        space = re.search(r"^namespace (\S+)", text, re.M).group(1)
        found.setdefault((path.parent, space), []).extend(names)

for (folder, space), names in found.items():
    sys = "" if space == "platform_linux.sys" else "platform_linux.sys."
    lines = [
        "/// Copies between Blood values and C memory. Written by tools/memgen.py; run it again instead",
        "/// of changing this file.",
        f"namespace {space}",
        "",
        "pub shareable extern service Memory {",
    ]
    for name in names:
        op = snake(name)
        lines += [
            f'    fn load_{op}(mut to: {name}, from: u64, bytes: u64) -> u64 = "memcpy";',
            f'    fn store_{op}(to: u64, from: {name}, bytes: u64) -> u64 = "memcpy";',
            f'    fn load_{op}_all(@ptr mut to: [{name}], from: u64, bytes: u64) -> u64 = "memcpy";',
            f'    fn store_{op}_all(to: u64, @ptr from: [{name}], bytes: u64) -> u64 = "memcpy";',
        ]
    lines.append("}")
    for name in names:
        op = snake(name)
        size = f"std.mem.size_of<{name}>()"
        lines.append(f"""
pub fn {name}.load(address: u64) -> {name} needs {{ Memory }} {{
    let out = {name} {{}}
    if address != 0 {{ let _ = Memory.load_{op}(mut out, address, {size}) }}
    out
}}

pub fn {name}.load_all(address: u64, count: u64) -> Vec<{name}> needs {{ Memory }} {{
    let out: Vec<{name}> = Vec.filled<{name}>(if address == 0 {{ 0 }} else {{ count }}, {name} {{}})
    if out.len() > 0 {{ let _ = Memory.load_{op}_all(mut out.view_of_mut(), address, count * {size}) }}
    out
}}

pub fn {name}.store(x: {name}, address: u64) needs {{ Memory }} {{
    let _ = Memory.store_{op}(address, x, {size})
}}

pub fn {name}.put(x: {name}, mut s: {sys}Scratch) -> u64 needs {{ Memory, {sys}C }} {{
    let address = s.reserve({size})
    x.store(address)
    address
}}

pub fn {name}.put_all(xs: [{name}], mut s: {sys}Scratch) -> u64 needs {{ Memory, {sys}C }} {{
    if xs.len() == 0 {{ return 0 }}
    let address = s.reserve(xs.len() * {size})
    let _ = Memory.store_{op}_all(address, xs, xs.len() * {size})
    address
}}""")
    dest = folder / "memory.blood"
    dest.write_text("\n".join(lines) + "\n")
    print(f"{dest.relative_to(ROOT)}: {len(names)} structs")
