#!/usr/bin/env python3
"""Writes ../win/generated.blood from com.idl and the `windows` crate the Rust backend uses.

Run `cargo fetch` in native/opennow-streamer first. Method positions, interface ids and constants
come from the crate, and each argument list in com.idl is checked against the crate's signature.
"""
import glob, os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = glob.glob(os.path.expanduser("~/.cargo/registry/src/*/windows-0.62.2/src/Windows/Win32"))[0]
MODULES = """Foundation Graphics/Direct3D Graphics/Direct3D10 Graphics/Direct3D11 Graphics/Direct3D11on12
Graphics/Direct3D12 Graphics/Dxgi Graphics/Dxgi/Common Media Media/Audio Media/MediaFoundation System/Com
System/LibraryLoader System/Threading UI/WindowsAndMessaging""".split()
TEXT = "".join(open(f"{CRATE}/{m}/mod.rs").read() for m in MODULES)
RUST = os.path.join(HERE, "../../../opennow-streamer/crates/opennow-streamer-platform-windows/src/windows")

VTABLES = {}
for found in re.finditer(r"pub struct (\w+)_Vtbl \{\n(.*?)\n\}", TEXT, re.S):
    base, methods = None, []
    for line in found.group(2).split("\n"):
        line = line.strip()
        if b := re.match(r"pub base__: (?:[\w:]*::)?(\w+?)_Vtbl", line):
            base = b.group(1)
        elif (f := re.match(r"(?:pub )?(\w+): (.*),$", line)) and not line.startswith("#"):
            names = [name for name, _ in methods]
            if f.group(1) not in names:
                methods.append((f.group(1), f.group(2)))
            elif "extern" in f.group(2):
                methods[names.index(f.group(1))] = (f.group(1), f.group(2))
    VTABLES[found.group(1)] = (base, methods)
IIDS = dict(re.findall(r"define_interface!\(\s*(\w+),\s*\w+,\s*0x([0-9a-f_]+)", TEXT))


def chain(interface):
    if interface in ("IUnknown", None):
        return [("QueryInterface", ""), ("AddRef", ""), ("Release", "")]
    base, methods = VTABLES[interface]
    return chain(base) + methods


def guid(digits):
    d = digits.replace("_", "").rjust(32, "0")
    tail = ", ".join(f"0x{d[i:i + 2].upper()}" for i in range(16, 32, 2))
    return (f"Guid {{ data1: 0x{d[:8].upper()}, data2: 0x{d[8:12].upper()}, "
            f"data3: 0x{d[12:16].upper()}, data4: [{tail}] }}")


def upper(name):
    if not re.search("[a-z]", name):
        return name
    name = re.sub(r"^e(?=[A-Z])", "", name)
    name = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", name)
    return re.sub(r"(?<=[A-Z])(?=[A-Z][a-z])", "_", name).upper()


def split(args):
    parts, depth, start = [], 0, 0
    for i, c in enumerate(args):
        depth += (c in "(<") - (c in ")>")
        if c == "," and depth == 0:
            parts.append(args[start:i])
            start = i + 1
    return [p.strip() for p in parts + [args[start:]] if p.strip()]


def arity(signature):
    inner = signature[signature.index("fn(") + 3:]
    inner = inner[:inner.index(") -> ")] if ") -> " in inner else inner.rstrip()[:-1]
    return len(split(inner)) - 1


def scalar(kind):
    return {"raw": "u64", "guid": "Guid"}.get(kind, kind)


ops, wrappers, interfaces = [], [], set()
for number, line in enumerate(open(f"{HERE}/com.idl"), 1):
    line = line.strip()
    if not line or line.startswith("#"):
        continue
    m = re.match(r"(<I>)?(\w+) (\w+) (\w+)\((.*?)\)(?: (->|=>|-out->) (\S+))?$", line)
    if not m:
        sys.exit(f"com.idl:{number}: cannot read {line!r}")
    generic, interface, name, method, args, arrow, result = m.groups()
    interfaces.add(interface)
    table = chain(interface)
    slots = [i for i, (n, _) in enumerate(table) if n == method]
    if not slots:
        sys.exit(f"com.idl:{number}: {interface} has no {method}")
    slot = slots[-1]
    raw_params, params, passed = [], [], []
    for arg in split(args):
        if arg == "iid":
            raw_params.append("iid: Guid")
            passed.append(f"IID_{result[1:].upper()}")
            continue
        mutable = arg.startswith("mut ")
        key, kind = arg.removeprefix("mut ").split(": ")
        if kind.startswith("&@"):
            raw_params.append(f"{key}: Pointer")
            params.append(f"{key}: Com<{kind[2:]}>")
            passed.append(f"Pointer {{ address: {key}.raw() }}")
            interfaces.add(kind[2:])
        elif kind.startswith("@"):
            raw_params.append(f"{key}: u64")
            params.append(f"{key}: Com<{kind[1:]}>")
            passed.append(f"{key}.raw()")
            interfaces.add(kind[1:])
        elif kind == "bool":
            raw_params.append(f"{key}: i32")
            params.append(f"{key}: bool")
            passed.append(f"if {key} {{ 1 }} else {{ 0 }}")
        elif kind.startswith("["):
            how = "mut " if mutable else ""
            raw_params.append(f"@ptr {how}{key}: {kind}")
            params.append(f"{how}{key}: {kind}")
            passed.append(f"{how}{key}")
        else:
            how = "mut " if mutable else ""
            raw_params.append(f"{how}{key}: {scalar(kind)}")
            params.append(f"{how}{key}: {scalar(kind)}")
            passed.append(f"{how}{key}")
    out = arrow in ("->", "-out->") and result != "hresult"
    com = bool(result) and result.startswith("@")
    if com:
        interfaces.add(result[1:])
    if arity(table[slot][1]) != len(raw_params) + out:
        sys.exit(f"com.idl:{number}: {interface}.{method} takes {arity(table[slot][1])} arguments")
    if out:
        kind = "u64" if com else "i32" if result == "bool" else result
        raw_params.append(f"mut out: {kind}")
    returns = {"->": " -> i32", "=>": f" -> {'i32' if result == 'bool' else scalar(result or '')}"}.get(arrow, "")
    raw_list = "".join(f", {p}" for p in raw_params)
    ops.append(f"    @indirect fn {name}(fp: u64, this: u64{raw_list}){returns};")

    this = "I" if generic else interface
    head = f"pub fn {name}{'<I>' if generic else ''}(this: Com<{this}>{''.join(f', {p}' for p in params)})"
    call = f"Methods.{name}(method(this.raw(), {slot}), this.raw(){''.join(f', {p}' for p in passed)}"
    if not arrow:
        wrappers.append(f"{head} needs {{ Calls }} {{\n    {call})\n}}")
    elif arrow == "=>":
        value = f"{call}) != 0" if result == "bool" else f"{call})"
        wrappers.append(f"{head} -> {scalar(result)} needs {{ Calls }} {{\n    {value}\n}}")
    elif result == "hresult":
        wrappers.append(f"{head} needs {{ Calls }} fails {{ ComError }} {{\n    check({call}))?\n}}")
    else:
        kind = f"Com<{result[1:]}>" if com else result
        zero = "0" if com or result in ("bool", "u32", "u64", "i32", "i64") else f"{result} {{}}"
        raw_kind = "u64" if com else "i32" if result == "bool" else result
        value = (f"Com.adopt<{result[1:]}>(out)" + ("?" if arrow == "->" else "")) if com else \
            "out != 0" if result == "bool" else "out"
        fails = " fails { ComError }" if arrow == "->" else ""
        if com and arrow == "-out->":
            fails, value = " fails { ComError }", value + "?"
        body = f"check({call}, mut out))?" if arrow == "->" else f"{call}, mut out)"
        wrappers.append(f"{head} -> {kind} needs {{ Calls }}{fails} {{\n"
                        f"    let out: {raw_kind} = {zero}\n    {body}\n    {value}\n}}")

for extra in ("IUnknown ID3D11CommandList ID3D11On12Device IMFMediaType IMFAttributes IMFSample "
              "ID3D11VideoContext1 ID3D11VideoProcessorEnumerator1 IMFDXGIBuffer IDXGISwapChain3").split():
    interfaces.add(extra)

source = "".join(open(f).read().split("#[cfg(test)]\nmod tests")[0] for f in sorted(glob.glob(f"{RUST}/*.rs")))
used = set(re.findall(r"\b(?:[A-Z][A-Z0-9]*_\w+|MF[A-Z]\w+|e[A-Z]\w+|METransform\w+|D3D\w+|MMDeviceEnumerator|HTTRANSPARENT)\b", source))
used.add("MFSampleExtension_Discontinuity")
constants = []
for name in sorted(used, key=upper):
    if g := re.search(rf"pub const {name}: (?:windows_core::)?GUID = (?:windows_core::)?GUID::from_u128\(0x([0-9a-f_]+)\)", TEXT):
        constants.append(f"pub const {upper(name)}: Guid = {guid(g.group(1))}")
    elif v := re.search(rf"pub const {name}: ([\w:]+) = (?:[\w:]+\()?(-?(?:0x[0-9A-Fa-f_]+|\d+))(?:_?[iu]\d+|_u32 as _)?(?: as _)?\)?;", TEXT):
        value = int(v.group(2).replace("_", ""), 0)
        if v.group(1).endswith("HRESULT"):
            constants.append(f"pub const {upper(name)}: i32 = {value - (1 << 32) if value >= 1 << 31 else value}")
        else:
            constants.append(f"pub const {upper(name)}: u32 = {value & 0xFFFFFFFF}")
    elif re.search(rf"pub const {name}: ", TEXT):
        print("no simple value for", name)

with open(f"{HERE}/../win/generated.blood", "w") as f:
    f.write("/// Generated by tools/comgen.py. Do not edit.\nnamespace platform_windows.win\n\n")
    f.write("\n".join(constants) + "\n\n")
    for i in sorted(interfaces):
        f.write(f"@derive(Copy) pub struct {i} {{}}\n")
        digits = IIDS.get(i, "00000000_0000_0000_c000_000000000046" if i == "IUnknown" else None)
        f.write(f"pub const IID_{i.upper()}: Guid = {guid(digits)}\n")
    f.write("\n/// One entry per method, called through the address found in the object's method table.\n")
    f.write("pub shareable extern service Methods {\n" + "\n".join(ops) + "\n}\n\n")
    f.write("\n\n".join(wrappers) + "\n")
print(f"{len(ops)} methods, {len(interfaces)} interfaces, {len(constants)} constants")
