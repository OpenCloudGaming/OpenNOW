import argparse
import hashlib
import json
from pathlib import Path
import re
import stat


SCHEMA = 1
PREFIXES = {"qt-relocated", "sdl"}
PROVENANCE = "provenance.json"
SDK_INPUTS = (
    ".github/scripts/build-macos-qt-sdk.sh",
    "opennow-qt/packaging/qt-sdk/stage_source.py",
    "opennow-qt/packaging/qt-sdk/qt-6.11.3-bounded-wav.patch",
)


def json_bytes(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def file_digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def identity(repo, tools, flags):
    return {
        "schema": SCHEMA,
        "recipes": {name: file_digest(repo / name) for name in SDK_INPUTS},
        "tools": tools,
        "cmake_flags": flags,
    }


def cache_key(inputs):
    host = inputs["tools"]["host"]
    if host not in {"arm64", "x86_64"}:
        raise ValueError(f"Unsupported cache host: {host}")
    return f"opennow-qualification-macos-sdk-v{SCHEMA}-{host}-{hashlib.sha256(json_bytes(inputs)).hexdigest()}"


def inventory(root, names):
    if not stat.S_ISDIR(root.lstat().st_mode) or {item.name for item in root.iterdir()} != names:
        raise ValueError(f"Unexpected SDK cache layout at {root}")
    digest = hashlib.sha256()
    count = size = 0
    hardlinks = {}

    def walk(prefix, path):
        nonlocal count, size
        info = path.lstat()
        mode = info.st_mode
        relative = path.relative_to(root).as_posix()
        if stat.S_ISLNK(mode):
            target = path.readlink()
            if target.is_absolute() or not path.resolve(strict=True).is_relative_to(prefix):
                raise ValueError(f"SDK cache contains an escaping symlink: {relative}")
            record = ("link", relative, str(target))
        elif mode & (stat.S_ISUID | stat.S_ISGID | stat.S_ISVTX):
            raise ValueError(f"SDK cache contains a privileged mode: {relative}")
        elif stat.S_ISDIR(mode):
            record = ("dir", relative, stat.S_IMODE(mode))
        elif stat.S_ISREG(mode):
            if info.st_nlink > 1:
                key = (prefix, info.st_dev, info.st_ino)
                paths, _ = hardlinks.setdefault(key, ([], info.st_nlink))
                paths.append(relative)
            record = ("file", relative, stat.S_IMODE(mode), file_digest(path))
            size += info.st_size
        else:
            raise ValueError(f"SDK cache contains a special file: {relative}")
        digest.update(json_bytes(record) + b"\n")
        count += 1
        if stat.S_ISDIR(mode):
            for item in sorted(path.iterdir()):
                walk(prefix, item)

    for name in sorted(PREFIXES):
        prefix = root / name
        if not stat.S_ISDIR(prefix.lstat().st_mode):
            raise ValueError(f"SDK cache prefix must be a real directory: {prefix}")
        walk(prefix, prefix)
    for paths, expected in hardlinks.values():
        if len(paths) != expected:
            raise ValueError(f"SDK cache contains a hard link leaving its prefix: {paths[0]}")
    return {"sha256": digest.hexdigest(), "entries": count, "bytes": size}


def record(root, inputs, commit, tree):
    provenance = {
        "inputs": inputs,
        "key": cache_key(inputs),
        "build_commit": commit,
        "build_tree": tree,
        "inventory": inventory(root, PREFIXES),
    }
    with (root / PROVENANCE).open("x") as output:
        json.dump(provenance, output, indent=2, sort_keys=True)
        output.write("\n")
    return provenance


def verify(root, inputs):
    if not stat.S_ISDIR(root.lstat().st_mode):
        raise ValueError(f"SDK cache root must be a real directory: {root}")
    path = root / PROVENANCE
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or info.st_size > 64 * 1024:
        raise ValueError(f"Invalid SDK cache provenance file: {path}")
    provenance = json.loads(path.read_text())
    if (
        not isinstance(provenance, dict)
        or set(provenance) != {"inputs", "key", "build_commit", "build_tree", "inventory"}
        or provenance["inputs"] != inputs
        or provenance["key"] != cache_key(inputs)
        or any(not isinstance(provenance[key], str) or not re.fullmatch(r"[a-f0-9]{40}", provenance[key])
               for key in ("build_commit", "build_tree"))
    ):
        raise ValueError("SDK cache provenance does not match the selected build inputs")
    if inventory(root, PREFIXES | {PROVENANCE}) != provenance["inventory"]:
        raise ValueError("SDK cache prefix inventory does not match its provenance")
    return provenance


def main():
    parser = argparse.ArgumentParser(description="Fingerprint and verify macOS qualification SDK cache inputs")
    commands = parser.add_subparsers(dest="command", required=True)
    identify = commands.add_parser("identity")
    identify.add_argument("repo", type=Path)
    identify.add_argument("output", type=Path)
    identify.add_argument("tools", nargs="+")
    identify.add_argument("--cmake-flag", action="append", default=[])
    for name in ("record", "verify"):
        command = commands.add_parser(name)
        command.add_argument("cache", type=Path)
        command.add_argument("identity", type=Path)
        if name == "record":
            command.add_argument("commit")
            command.add_argument("tree")
    args = parser.parse_args()
    try:
        if args.command == "identity":
            inputs = identity(args.repo, dict(tool.split("=", 1) for tool in args.tools), args.cmake_flag)
            args.output.write_bytes(json_bytes(inputs) + b"\n")
            print(cache_key(inputs))
        else:
            inputs = json.loads(args.identity.read_text())
            if args.command == "record":
                provenance = record(args.cache, inputs, args.commit, args.tree)
            else:
                provenance = verify(args.cache, inputs)
            print(json.dumps(provenance, indent=2, sort_keys=True))
    except (OSError, RuntimeError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
