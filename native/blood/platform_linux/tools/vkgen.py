#!/usr/bin/env python3
"""Write vk/generated.blood from the Vulkan headers bundled with FFmpeg.

Usage: tools/vkgen.py [INCLUDE_DIR]   (run from native/blood/platform_linux)

Only what the package uses is emitted: the structs, enum values and functions named in
tools/vk_items.txt, plus the structs those structs embed.
"""
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT = HERE.parents[3] / "native/opennow-streamer/vendor/ffmpeg-sys-next/bundled-headers/include"
inc = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT

text = ""
for name in ("vulkan/vulkan_core.h", "vulkan/vulkan_wayland.h", "vulkan/vulkan_xlib.h"):
    text += (inc / name).read_text()
text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
text = re.sub(r"//[^\n]*", "", text)

defines = dict(re.findall(r"#define\s+(VK_[A-Z0-9_]+)\s+(\(?~?[0-9A-Fa-fx.UL]+\)?)\s*$", text, flags=re.M))
strings = dict(re.findall(r'#define\s+(VK_[A-Z0-9_]+_EXTENSION_NAME)\s+"([^"]+)"', text))
handles = set(re.findall(r"VK_DEFINE(?:_NON_DISPATCHABLE)?_HANDLE\((\w+)\)", text))
flags32 = set(re.findall(r"typedef\s+VkFlags\s+(\w+);", text))
flags64 = set(re.findall(r"typedef\s+VkFlags64\s+(\w+);", text))
enum_names, values = set(), {}
for body, name in re.findall(r"typedef\s+enum\s+\w+\s*\{(.*?)\}\s*(\w+)\s*;", text, flags=re.S):
    enum_names.add(name)
    for entry in body.split(","):
        m = re.match(r"\s*(\w+)\s*=\s*(\S+)\s*$", entry, flags=re.S)
        if m:
            values[m[1]] = (m[2], "u32" if "FlagBits" in name else "i32")
for name, value in re.findall(r"static const VkFlagBits64\w*\s+(VK_\w+)\s*=\s*(\w+);", text):
    values[name] = (value, "u64")
for name, value in re.findall(r"static const Vk\w+FlagBits2\w*\s+(VK_\w+)\s*=\s*(\w+);", text):
    values[name] = (value, "u64")
aliases = dict((b, a) for a, b in re.findall(r"typedef\s+(Vk\w+)\s+(Vk\w+)\s*;", text))
structs = {n: b for b, n in re.findall(r"typedef\s+struct\s+\w+\s*\{(.*?)\}\s*(\w+)\s*;", text, flags=re.S)}
functions = {
    n: (r, a)
    for r, n, a in re.findall(r"VKAPI_ATTR\s+(\w+)\s+VKAPI_CALL\s+(\w+)\((.*?)\);", text, flags=re.S)
}


def resolve(name):
    while name in aliases and name not in structs and name not in flags32 and name not in flags64:
        name = aliases[name]
    return name


def value(name, seen=()):
    if name in values:
        raw, ty = values[name]
        return (value(raw)[0], ty) if raw in values else (int(raw.rstrip("ULul"), 0), ty)
    if name in defines:
        raw = defines[name].strip("()")
        if raw.startswith("~"):
            wide = raw.endswith("ULL")
            mask = (1 << (64 if wide else 32)) - 1
            return (~int(raw[1:].rstrip("UL"), 0) & mask, "u64" if wide else "u32")
        return (int(raw.rstrip("UL"), 0), "u32")
    raise SystemExit(f"unknown value {name}")


def snake(name):
    name = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name)
    return re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name).lower()


KEYWORDS = {"type": "kind", "view": "view_", "layout": "layout", "move": "move_"}
SCALARS = {
    "uint32_t": ("u32", 4), "int32_t": ("i32", 4), "uint64_t": ("u64", 8), "size_t": ("u64", 8),
    "float": ("f32", 4), "uint8_t": ("u8", 1), "char": ("u8", 1), "int": ("i32", 4), "VkBool32": ("u32", 4),
    "VkDeviceSize": ("u64", 8), "VkDeviceAddress": ("u64", 8), "VkSampleMask": ("u32", 4), "VkFlags": ("u32", 4),
    "VkResult": ("i32", 4), "uint16_t": ("u16", 2), "VkClearColorValue": ("[u32; 4]", 16),
    "VkClearValue": ("[u32; 4]", 16), "Window": ("u64", 8),
}


def scalar(ty):
    ty = resolve(ty)
    if ty in SCALARS:
        return SCALARS[ty][0]
    if ty in handles or ty in flags64:
        return "u64"
    if ty in flags32:
        return "u32"
    if ty.startswith("PFN_"):
        return "u64"
    if ty in enum_names or ty.startswith("StdVideo"):
        return "u32" if "FlagBits" in ty else "i32"
    return None


def blood_name(ty):
    return resolve(ty)[2:]


def zero(ty):
    if ty.startswith("["):
        inner, count = ty[1:-1].rsplit(";", 1)
        return f"[{zero(inner)};{count}]"
    if ty == "f32":
        return "0.0"
    if ty[0] in "ui" and ty[1:].isdigit():
        return "0"
    return f"{ty} {{}}"


STYPES = {k.replace("_", "").lower(): k for k in values if k.startswith("VK_STRUCTURE_TYPE_")}
emitted, out = {}, []


def emit_struct(name):
    name = resolve(name)
    if name in emitted:
        return
    emitted[name] = None
    if name not in structs:
        raise SystemExit(f"unknown struct {name}")
    fields = []
    for line in structs[name].split(";"):
        line = " ".join(line.split())
        if not line:
            continue
        m = re.match(r"(?:const )?(?:struct )?(\w+)\s*(\*(?:\s*const\s*\*)?|)\s*(\w+)((?:\[\w+\])*)$", line)
        if not m:
            raise SystemExit(f"cannot parse {name}: {line}")
        ty, star, field, dims = m.groups()
        if star:
            blood = "u64"
        else:
            blood = scalar(ty)
            if blood is None:
                emit_struct(ty)
                blood = blood_name(ty)
        for dim in reversed(re.findall(r"\[(\w+)\]", dims)):
            count = int(dim) if dim.isdigit() else value(dim)[0]
            blood = f"[{blood}; {count}]"
        field = snake(field)
        field = KEYWORDS.get(field, field)
        if field == "s_type":
            key = "vkstructuretype" + name[2:].lower()
            stype = STYPES.get(key)
            if stype is None:
                raise SystemExit(f"no sType for {name} ({key})")
            default = str(value(stype)[0])
        else:
            default = zero(blood)
        fields.append(f"    pub {field}: {blood} = {default},")
    out.append(f"@repr(C) @derive(Copy)\npub struct {name[2:]} {{\n" + "\n".join(fields) + "\n}\n")


ARRAY_OUT = {"pDescriptorSets", "pCommandBuffers", "pPipelines", "pData"}
# These return a status the caller tells apart, so their wrappers hand back the code.
STATUS = {
    "vkWaitForFences", "vkWaitSemaphores", "vkGetFenceStatus", "vkAcquireNextImageKHR", "vkQueuePresentKHR",
    "vkEnumerateInstanceExtensionProperties", "vkEnumeratePhysicalDevices", "vkEnumerateDeviceExtensionProperties",
    "vkGetPhysicalDeviceSurfaceFormatsKHR", "vkGetPhysicalDeviceSurfacePresentModesKHR", "vkGetSwapchainImagesKHR",
    "vkGetPhysicalDeviceVideoFormatPropertiesKHR", "vkGetPhysicalDeviceVideoCapabilitiesKHR",
}


def parse(cname):
    """(return type, [(name, kind, blood type)]) with kind in value, borrow, array, out, address."""
    ret, args = functions[cname]
    params, prev = [], ""
    for part in (" ".join(a.split()) for a in args.split(",")):
        m = re.match(r"(const )?(?:struct )?(\w+)\s*(\**)\s*(\w+)((?:\[\w+\])*)$", part)
        if not m:
            raise SystemExit(f"cannot parse {cname}: {part}")
        const, ty, stars, arg, dims = m.groups()
        name = KEYWORDS.get(snake(arg), snake(arg))
        plain = scalar(ty)
        if not stars and not dims:
            params.append((name, "value", plain, ty))
        elif ty in ("void", "VkAllocationCallbacks", "char") and stars != "**":
            params.append((name, "address", "u64", ty))
        elif stars == "**":
            params.append((name, "out", "u64", ty))
        else:
            if plain is None:
                emit_struct(ty)
            blood = plain or blood_name(ty)
            if const and re.search(r"Count$", prev):
                params.append((name, "array", blood, ty))
            elif const:
                params.append((name, "address" if plain else "borrow", blood, ty))
            elif re.search(r"^p\w*Count$", prev) or arg in ARRAY_OUT:
                params.append((name, "address", "u64", ty))
            else:
                params.append((name, "out", blood, ty))
        prev = arg
    return ret, params


SHAPE = {"value": "{n}: {t}", "borrow": "{n}: {t}", "array": "@ptr {n}: [{t}]", "out": "mut {n}: {t}", "address": "{n}: u64"}


def emit_function(cname):
    ret, params = parse(cname)
    shown = ["fp: u64"] + [SHAPE[k].format(n=n, t=t) for n, k, t, _ in params]
    result = "" if ret == "void" else f" -> {scalar(ret) or 'u64'}"
    return f"    @indirect fn {snake(cname[2:])}({', '.join(shown)}){result};"


def emit_wrapper(cname, owner):
    """The same call as a method: no allocator or counts, the output returned, a bad result failed."""
    ret, params = parse(cname)
    name = snake(cname[2:])
    receiver = {"Device": "VkDevice", "Instance": "VkInstance"}[owner]
    shown, call, body = [f"d: {owner}"], [f"d.fns.{name}"], []
    outs = [p for p in params if p[1] == "out"]
    single = outs[-1] if len(outs) == 1 and params[-1] == outs[-1] else None
    for i, (n, kind, t, ty) in enumerate(params):
        clean = n[2:] if n.startswith("p_") and kind != "value" else n
        if i == 0 and ty == receiver:
            call.append("d.handle")
        elif ty == "VkAllocationCallbacks":
            call.append("0")
        elif kind == "value" and i + 1 < len(params) and params[i + 1][1] == "array" and n.endswith("count"):
            follow = params[i + 1][0]
            call.append(f"{follow[2:]}.len().to_u32()")
        elif single and (n, kind, t, ty) == single:
            body.append(f"    let out: {t} = {zero(t)}")
            call.append("mut out")
        else:
            shown.append({"value": f"{clean}: {t}", "borrow": f"{clean}: {t}", "array": f"{clean}: [{t}]",
                          "out": f"mut {clean}: {t}", "address": f"{clean}: u64"}[kind])
            call.append(f"mut {clean}" if kind == "out" else clean)
    line = f"Raw.{name}({', '.join(call)})"
    checked = ret == "VkResult" and cname not in STATUS
    fails = " fails { Failure }" if checked else ""
    if checked:
        body.append(f"    check({line})?")
        result = f" -> {single[2]}" if single else ""
        body += ["    out"] if single else []
    elif single and ret == "VkResult":
        body.append(f"    let code = {line}")
        body.append("    (code, out)")
        result = f" -> (i32, {single[2]})"
    elif single:
        body += [f"    {line}", "    out"]
        result = f" -> {single[2]}"
    else:
        body.append(f"    {line}")
        result = "" if ret == "void" else f" -> {scalar(ret) or 'u64'}"
    return f"pub fn {owner}.{name}({', '.join(shown)}){result} needs {{ Raw }}{fails} {{\n" + "\n".join(body) + "\n}\n"


items = [l.split("#")[0].strip() for l in (HERE / "vk_items.txt").read_text().splitlines()]
constants, wanted, fns = [], [], {"global": [], "instance": [], "device": []}
section = None
for item in filter(None, items):
    if item.startswith("["):
        section = item[1:-1]
    elif section == "values":
        constants.append(item)
    elif section == "structs":
        wanted.append(item)
    else:
        fns[section].append(item)

print_out = [
    "/// Vulkan structs, constants and entry points. Written by tools/vkgen.py; edit",
    "/// tools/vk_items.txt and run it again instead of changing this file.",
    "namespace platform_linux.vk",
    "",
]
for name in constants:
    if name in strings:
        print_out.append(f'pub const {name[3:]}: str = "{strings[name]}"')
    else:
        number, ty = value(name)
        print_out.append(f"pub const {name[3:]}: {ty} = {number}")
print_out.append("")
for name in wanted:
    emit_struct(name)
service = ["/// Raw entry points. `fp` is an address from `vkGet*ProcAddr`; a count and its const array stay",
           "/// separate arguments, and output arrays are addresses.",
           "pub shareable extern service Raw {"]
for group in fns.values():
    service += [emit_function(f) for f in group]
service.append("}\n")
print_out += out + service
for title, group in (("InstanceFns", "instance"), ("DeviceFns", "device")):
    print_out.append(f"/// Addresses of the {group} functions, 0 for one the driver lacks.\npub struct {title} {{")
    print_out += [f"    pub {snake(f[2:])}: u64 = 0," for f in fns[group]]
    print_out.append("}\n")
    print_out.append(f"pub fn {title}.load(lookup: (std.ffi.CStr) -> u64) -> {title} {{\n    {title} {{")
    print_out += [f'        {snake(f[2:])}: lookup(c"{f}"),' for f in fns[group]]
    print_out.append("    }\n}\n")
print_out.append("/// A logical device and its entry points.\npub struct Device {\n    pub handle: u64,\n    pub fns: DeviceFns,\n}\n")
print_out.append("/// An instance and its entry points.\npub struct Instance {\n    pub handle: u64,\n    pub fns: InstanceFns,\n}\n")
print_out += [emit_wrapper(f, "Instance") for f in fns["instance"]] + [emit_wrapper(f, "Device") for f in fns["device"]]
dest = HERE.parent / "vk" / "generated.blood"
dest.parent.mkdir(exist_ok=True)
dest.write_text("\n".join(print_out).rstrip() + "\n")
print(f"{dest}: {len(constants)} constants, {len(out)} structs, {sum(map(len, fns.values()))} functions")
