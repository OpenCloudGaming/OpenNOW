#!/usr/bin/env python3
"""Checks `v4l2/uapi.blood` against the kernel's own headers.

Turns every constant, size and field offset into a C `_Static_assert` and compiles the result, so a
wrong number fails the compile. Pass each compiler to check with, native and cross:
`python3 tools/v4l2_layout.py cc aarch64-linux-gnu-gcc`.
"""
import pathlib
import re
import subprocess
import sys

SOURCE = (pathlib.Path(__file__).resolve().parent.parent / "v4l2/uapi.blood").read_text()
STRUCTS = {
    "Capability": "v4l2_capability",
    "FormatDescription": "v4l2_fmtdesc",
    "PixFormat": "v4l2_pix_format",
    "PlanePixFormat": "v4l2_plane_pix_format",
    "PixFormatMplane": "v4l2_pix_format_mplane",
    "RequestBuffers": "v4l2_requestbuffers",
    "Plane": "v4l2_plane",
    "Timecode": "v4l2_timecode",
    "Buffer": "v4l2_buffer",
    "Event": "v4l2_event",
    "EventSubscription": "v4l2_event_subscription",
    "DecoderCommand": "v4l2_decoder_cmd",
    "Selection": "v4l2_selection",
    "FrameSizeEnum": "v4l2_frmsizeenum",
    "MediaTopology": "media_v2_topology",
    "MediaInterface": "media_v2_interface",
}
# Blood fields whose C name differs. An empty name is padding C has no field for.
FIELDS = {
    "kind": "type",
    "private": "priv",
    "Buffer.seconds": "timestamp.tv_sec",
    "Buffer.microseconds": "timestamp.tv_usec",
    "Event.padding": "",
    "Event.changes": "u.src_change.changes",
    "Event.data": "u.data[4]",
    "Event.seconds": "timestamp.tv_sec",
    "Event.nanoseconds": "timestamp.tv_nsec",
    "DecoderCommand.raw": "raw.data",
    "Selection.left": "r.left",
    "Selection.top": "r.top",
    "Selection.width": "r.width",
    "Selection.height": "r.height",
    "FrameSizeEnum.sizes": "stepwise",
    "MediaInterface.major": "devnode.major",
    "MediaInterface.minor": "devnode.minor",
    "MediaInterface.raw": "raw[2]",
}
# (size, alignment) of each Blood type, by the C rules `@repr(C)` follows.
TYPES = {"u8": (1, 1), "u16": (2, 2), "u32": (4, 4), "i32": (4, 4), "u64": (8, 8), "i64": (8, 8)}

checks = []
for name, value in re.findall(r"^pub const (\w+): u\d+ = (\w+)", SOURCE, re.M):
    if name.startswith("FORMAT_"):
        continue
    checks.append((f"{name} == {value.replace('_', '')}", name))
format_bytes = re.search(r"FORMAT_BYTES: u64 = (\d+)", SOURCE).group(1)
format_pixel = re.search(r"FORMAT_PIXEL: u64 = (\d+)", SOURCE).group(1)
checks.append((f"sizeof(struct v4l2_format) == {format_bytes}", "FORMAT_BYTES"))
for member in ("pix", "pix_mp"):
    checks.append((f"offsetof(struct v4l2_format, fmt.{member}) == {format_pixel}", "FORMAT_PIXEL"))

seen = set()
for name, body in re.findall(r"^@repr\(C\)[^\n]*\npub struct (\w+) \{\n(.*?)^\}", SOURCE, re.M | re.S):
    struct = STRUCTS[name]
    seen.add(name)
    offset, widest = 0, 1
    for field, kind, count in re.findall(r"pub (\w+): \[?(\w+)(?:; (\d+)\])?", body):
        size, alignment = TYPES[kind]
        offset = (offset + alignment - 1) // alignment * alignment
        widest = max(widest, alignment)
        label = f"{name}.{field}"
        member = FIELDS.get(label, FIELDS.get(field, field))
        if member:
            checks.append((f"offsetof(struct {struct}, {member}) == {offset}", label))
            if "[" not in member:
                checks.append((f"sizeof(((struct {struct} *)0)->{member}) == {size * int(count or 1)}", label + " size"))
        offset += size * int(count or 1)
    total = (offset + widest - 1) // widest * widest
    TYPES[name] = (total, widest)
    checks.append((f"sizeof(struct {struct}) == {total}", name))
if seen != set(STRUCTS):
    sys.exit(f"structs without a check: {set(STRUCTS) ^ seen}")

program = "#include <stddef.h>\n#include <linux/media.h>\n#include <linux/videodev2.h>\n"
program += "".join(f'_Static_assert({test}, "{label}");\n' for test, label in checks)
for compiler in sys.argv[1:] or ["cc"]:
    built = subprocess.run([compiler, "-std=gnu11", "-fsyntax-only", "-xc", "-"], input=program, text=True)
    if built.returncode:
        sys.exit(f"{compiler}: uapi.blood does not match the headers")
    target = subprocess.run([compiler, "-dumpmachine"], capture_output=True, text=True).stdout.strip()
    print(f"{target}: {len(checks)} checks passed")
