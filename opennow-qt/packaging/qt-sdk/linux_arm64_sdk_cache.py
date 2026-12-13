import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess


RECIPE_FILES = (
    ".github/scripts/build-linux-arm64-qt-sdk.sh",
    "opennow-qt/packaging/qt-sdk/stage_source.py",
    "opennow-qt/packaging/qt-sdk/qt-6.11.3-bounded-wav.patch",
)
BUILD_TOOLS = (
    "ar", "as", "ld", "nm", "strip", "cmake", "ninja", "make", "pkg-config",
    "git", "perl", "python3", "curl", "tar", "xz",
)
MANIFEST = "manifest.json"


def file_hash(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def sdk_identity(repo, sdk):
    inventory = command("dpkg-query", "-W", "-f=${db:Status-Status}\t${binary:Package}\t${Version}\n")
    packages = sorted(row for row in inventory.splitlines() if row.startswith("installed\t"))
    tools = {}
    environment = {name: os.environ[name] for name in ("CC", "CXX", "LC_ALL", "PATH")}
    for name in (*BUILD_TOOLS, environment["CC"], environment["CXX"]):
        path = shutil.which(name)
        if not path:
            raise ValueError(f"Missing SDK build tool: {name}")
        binary = Path(path).resolve(strict=True)
        tools[name] = [str(binary), file_hash(binary), command(path, "--version")]
    return {
        "prefix": str(sdk),
        "recipe": {name: file_hash(repo / name) for name in RECIPE_FILES},
        "os_release": Path("/etc/os-release").read_text(),
        "machine": command("uname", "-m"),
        "architecture": command("dpkg", "--print-architecture"),
        "glibc": command("getconf", "GNU_LIBC_VERSION"),
        "packages": packages,
        "tools": tools,
        "environment": environment,
    }


def sdk_contents(sdk):
    files = {}
    if sdk.is_symlink() or {path.name for path in sdk.iterdir()} - {MANIFEST} != {"qt", "sdl"}:
        raise ValueError(f"{sdk}: expected only the Qt and SDL installations and their manifest")
    for name in ("qt", "sdl"):
        prefix = sdk / name
        if prefix.is_symlink() or not prefix.is_dir():
            raise ValueError(f"{prefix}: expected a real SDK directory")
        directories = [prefix]
        while directories:
            for path in directories.pop().iterdir():
                mode = path.lstat().st_mode
                if stat.S_ISLNK(mode):
                    if not path.resolve(strict=True).is_relative_to(prefix):
                        raise ValueError(f"{path}: symlink leaves the selected {name} SDK")
                    value = ["link", os.readlink(path)]
                elif stat.S_ISREG(mode):
                    value = ["file", stat.S_IMODE(mode), file_hash(path)]
                elif stat.S_ISDIR(mode):
                    value = ["directory"]
                    directories.append(path)
                else:
                    raise ValueError(f"{path}: unexpected file type in the SDK")
                files[str(path.relative_to(sdk))] = value
    return files


def record(sdk, identity):
    manifest = {"identity": file_hash(identity), "files": sdk_contents(sdk)}
    with (sdk / MANIFEST).open("x", encoding="utf-8") as stream:
        json.dump(manifest, stream, sort_keys=True)


def verify(sdk, identity):
    path = sdk / MANIFEST
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"{path}: missing SDK manifest")
    manifest = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(manifest, dict) or manifest.get("identity") != file_hash(identity):
        raise ValueError("Cached SDK identity does not match the selected SDK inputs and build host")
    files = manifest.get("files")
    if not isinstance(files, dict):
        raise ValueError("Invalid SDK file manifest")
    actual = sdk_contents(sdk)
    for path in sorted(files.keys() | actual.keys()):
        if files.get(path) != actual.get(path):
            raise ValueError(f"{path}: SDK content does not match the recorded manifest")
    print(f"Verified SDK manifest ({len(actual)} paths)")


def main():
    parser = argparse.ArgumentParser(description="Identify and validate the native Linux ARM64 Qt/SDL SDK")
    parser.add_argument("command", choices=("identity", "record", "verify"))
    parser.add_argument("sdk", type=Path)
    parser.add_argument("input", type=Path, help="Checkout for identity, expected identity file otherwise")
    args = parser.parse_args()
    try:
        if args.command == "identity":
            print(json.dumps(sdk_identity(args.input, args.sdk), sort_keys=True))
        elif args.command == "record":
            record(args.sdk, args.input)
        else:
            verify(args.sdk, args.input)
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
