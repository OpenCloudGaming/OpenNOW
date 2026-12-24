import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import zipfile


SOURCE_DIR = "qt-everywhere-src-6.11.3"
SOURCE_SHA256 = "ad0112f2aef1b94b42a7ab653cebda2f7fc9ba88ef509ec456b17be80b0bfdab"
BASE_PATCHES = (
    ("CVE-2026-116337-qtbase-6.11-0001.diff", "2a5cc5a016bd41b8487555d68ccbbd808a9a418bc457486e9c779d217cb7e31a"),
    ("CVE-2026-116337-qtbase-6.11-0002.diff", "ea58081d0999d6e3ea0e40277631fec26589c3e436922bfcfef7f771c626a4f3"),
)
BASE_BUNDLE = "CVE-2026-131915-qtbase-6.11.zip"
BASE_BUNDLE_SHA256 = "a843cc876a7820b787cf987dc731dd811e978570958becb96dd0bffb617b5f93"
DECLARATIVE_PATCH = "CVE-2026-123706-qtdeclarative-6.11.diff"
DECLARATIVE_SHA256 = "349aac40ffe117770c18a6a3c13996a7ecd666422e4dd6e275df88f4f1d711f1"
WAV_PATCH = Path(__file__).with_name("qt-6.11.3-bounded-wav.patch")
WAV_SHA256 = "b7c8ef8a1523f1033ee662fc93e95c566236b24bacc6d863531e40d1ac2d9201"


def verified_bytes(path, expected_sha256):
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != expected_sha256:
        raise ValueError(f"SHA-256 mismatch: {path.name}")
    return data


def patch_inputs(cache):
    patches = [
        ("qtbase", name, verified_bytes(cache / name, sha))
        for name, sha in BASE_PATCHES
    ]
    bundle_path = cache / BASE_BUNDLE
    with bundle_path.open("rb") as bundle:
        if hashlib.file_digest(bundle, "sha256").hexdigest() != BASE_BUNDLE_SHA256:
            raise ValueError(f"SHA-256 mismatch: {bundle_path.name}")
        bundle.seek(0)
        with zipfile.ZipFile(bundle) as archive:
            for number in range(1, 14):
                name = f"CVE-2026-131915-qtbase-6.11-{number:04d}.diff"
                patches.append(("qtbase", name, archive.read(name)))
    patches.append(("qtdeclarative", DECLARATIVE_PATCH,
                    verified_bytes(cache / DECLARATIVE_PATCH, DECLARATIVE_SHA256)))
    patches.append(("qtmultimedia", WAV_PATCH.name, verified_bytes(WAV_PATCH, WAV_SHA256)))
    return patches


def stage(cache, destination):
    destination = destination.parent.resolve() / destination.name
    if subprocess.run(["git", "rev-parse", "--git-dir"], cwd=destination.parent,
                      capture_output=True, check=False).returncode == 0:
        raise ValueError("Stage the SDK outside a Git checkout")

    patches = patch_inputs(cache)
    source_path = cache / f"{SOURCE_DIR}.tar.xz"
    with source_path.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != SOURCE_SHA256:
            raise ValueError(f"SHA-256 mismatch: {source_path.name}")
        source.seek(0)
        destination.mkdir()
        try:
            with tarfile.open(fileobj=source, mode="r:xz") as archive:
                archive.extractall(destination, filter="data")
            root = destination / SOURCE_DIR
            for module, name, data in patches:
                result = subprocess.run(
                    ["git", "-c", "core.autocrlf=false", "apply", "--whitespace=nowarn", "-"],
                    cwd=root / module, input=data, capture_output=True, check=False,
                )
                if result.returncode:
                    raise ValueError(f"{module}/{name}: {result.stderr.decode(errors='replace').strip()}")
        except BaseException:
            shutil.rmtree(destination)
            raise
    return root


def main():
    parser = argparse.ArgumentParser(description="Stage the pinned Qt 6.11.3 qualification source")
    parser.add_argument("--cache", required=True, type=Path, help="Directory containing the pinned inputs")
    parser.add_argument("--destination", required=True, type=Path, help="New directory outside a Git checkout")
    args = parser.parse_args()
    if sys.version_info < (3, 12):
        parser.error("Python 3.12 or newer is required")
    try:
        print(stage(args.cache, args.destination))
    except (OSError, ValueError, KeyError, tarfile.TarError, zipfile.BadZipFile) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
