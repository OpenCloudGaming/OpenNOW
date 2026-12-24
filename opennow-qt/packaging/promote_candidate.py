import argparse
import json
from pathlib import Path
import re
import shutil
import tempfile

from nightly_release import BASE_VERSION
from update_signing import digest, verify_manifests


PACKAGES = ("Darwin-arm64.dmg", "Linux-x64.AppImage", "Windows-x64.exe")


def assemble(source, destination, version, commit, public_key):
    """Writes the packages to destination and returns their manifests for the release notes.

    The app reads the manifests from that comment, so a release holds nothing but its packages.
    """
    if not re.fullmatch(BASE_VERSION, version) or not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("Expected a release version and an immutable source commit")
    assets = {f"OpenNOW-Qt-{version}-{package}" for package in PACKAGES}
    expected = assets | {name + ".manifest.json" for name in assets}
    files = {}
    paths = {}
    if source.is_symlink() or not source.is_dir():
        raise ValueError("Expected a regular candidate directory")
    for path in source.rglob("*"):
        if path.is_symlink():
            raise ValueError("Candidate contains a symbolic link")
        if not path.is_file():
            continue
        if not path.stat().st_size:
            raise ValueError("Candidate contains an empty file")
        paths["candidate/" + path.relative_to(source).as_posix()] = path
        if path.name in ("SHA256SUMS", "RELEASE-CANDIDATE-INVENTORY.txt"):
            continue
        if path.name not in expected or path.name in files:
            raise ValueError("Unexpected or duplicate candidate asset")
        files[path.name] = path
    if files.keys() != expected:
        raise ValueError("Missing candidate asset or manifest")
    inventory = source / "RELEASE-CANDIDATE-INVENTORY.txt"
    lines = inventory.read_text().splitlines()
    if (len(lines) < 4 or lines[:3] != ["OpenNOW Qt release candidate",
                                      f"version={version}", f"sourceCommit={commit}"]
            or lines[3] not in ("windowsSigningMode=unsigned", "windowsSigningMode=authenticode")):
        raise ValueError("Candidate inventory identity does not match the release")
    checksums = {f"{digest(path)}  {name}" for name, path in paths.items() if path != inventory}
    if len(lines[4:]) != len(checksums) or set(lines[4:]) != checksums:
        raise ValueError("Candidate checksums do not match its complete inventory")
    if destination.exists() or destination.is_symlink():
        raise ValueError("Promotion destination must not exist")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".opennow-promotion-", dir=destination.parent) as directory:
        staged = Path(directory) / "release"
        staged.mkdir()
        for name, path in files.items():
            shutil.copyfile(path, staged / name)
        asset_info = [{"name": name, "size": (staged / name).stat().st_size,
                       "sha256": digest(staged / name)} for name in sorted(assets)]
        verify_manifests(staged, version, asset_info, public_key)
        manifests = []
        for name in sorted(assets):
            manifest = staged / (name + ".manifest.json")
            manifests.append(json.loads(manifest.read_text()))
            manifest.unlink()
        staged.rename(destination)
    return f"<!-- opennow-update-manifests\n{json.dumps(manifests, indent=1)}\n-->\n"


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    promote = commands.add_parser("assemble")
    promote.add_argument("--source", type=Path, required=True)
    promote.add_argument("--destination", type=Path, required=True)
    promote.add_argument("--manifests", type=Path, required=True)
    promote.add_argument("--version", required=True)
    promote.add_argument("--commit", required=True)
    args = parser.parse_args()
    public_key = Path(__file__).with_name("update-public-key.base64").read_text().strip()
    args.manifests.write_text(assemble(args.source, args.destination, args.version, args.commit, public_key))


if __name__ == "__main__":
    main()
