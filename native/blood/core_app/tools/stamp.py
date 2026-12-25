#!/usr/bin/env python3
"""Write the build version and update key into a copy of the Blood workspace."""
import argparse
import base64
import binascii
from pathlib import Path
import re

VERSION = re.compile(
    r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-(nightly|supporter)\.[1-9][0-9]*\.[1-9][0-9]*)?"
)


def version(value):
    if not VERSION.fullmatch(value):
        raise argparse.ArgumentTypeError(
            "must be major.minor.patch or major.minor.patch-{nightly,supporter}.run.attempt"
        )
    return value


def public_key(value):
    value = value.strip()
    if not value:
        return value
    try:
        key = base64.b64decode(value, validate=True)
    except binascii.Error as error:
        raise argparse.ArgumentTypeError(f"is not valid base64: {error}")
    if len(key) != 32:
        raise argparse.ArgumentTypeError("must be a 32-byte Ed25519 public key")
    return base64.b64encode(key).decode("ascii")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("workspace", type=Path, help="copy of native/blood to stamp")
    parser.add_argument("--version", type=version, required=True)
    parser.add_argument("--public-key", type=public_key, default="")
    arguments = parser.parse_args()
    path = arguments.workspace / "core_app/build_identity.blood"
    text = path.read_text(encoding="utf-8")
    for name, value in (("VERSION", arguments.version), ("UPDATE_PUBLIC_KEY", arguments.public_key)):
        text, count = re.subn(
            rf'^pub const {name}: str = "[^"]*"$', lambda _: f'pub const {name}: str = "{value}"',
            text, flags=re.MULTILINE,
        )
        if count != 1:
            raise SystemExit(f"{path} does not declare {name} exactly once")
    path.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()
