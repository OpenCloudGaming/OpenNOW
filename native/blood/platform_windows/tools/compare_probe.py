#!/usr/bin/env python3
"""Compares what the Rust and Blood capability probes say about this machine.

usage: compare_probe.py RUST_OUTPUT BLOOD_OUTPUT
"""
import re, sys


def reports(path, reason):
    text = open(path, encoding="utf-8", errors="replace").read()
    found = {}
    for part in re.split(r"(?m)^\s*(?=D3d1[12]: CapabilityProbe \{)", text)[1:]:
        fields = dict(re.findall(r"(\w+): (true|false)\b", part.split("reason:")[0]))
        why = re.search(reason, part, re.S)
        fields["reason"] = why.group(1) if why else None
        found[part[:5]] = fields
    return found


rust = reports(sys.argv[1], r'reason: Some\(\s*"(.*?)",?\s*\)')
blood = reports(sys.argv[2], r"reason: Option\.Some \{ value: ([^\r\n]*?) \} \}")
for api in ("D3d11", "D3d12"):
    if len(rust.get(api, {})) != 17:
        sys.exit(f"cannot read Rust's {api} report: {rust.get(api)}")
    for field, value in rust[api].items():
        got = blood.get(api, {}).get(field)
        if got != value:
            sys.exit(f"{api} {field} differs\n  Rust:  {value}\n  Blood: {got}")
    print(f"{api}: 17 fields match, reason={rust[api]['reason']}")
