#!/usr/bin/env python3
"""Rewrites roots_data.blood from a webpki-roots crate: update_roots.py path/to/webpki-roots-X.Y.Z"""
import pathlib
import re
import sys

crate = pathlib.Path(sys.argv[1])
version = crate.name.rsplit("-", 1)[1]
source = (crate / "src/lib.rs").read_text()
blocks = re.findall(r"\* -----BEGIN CERTIFICATE-----\n(.*?)\* -----END CERTIFICATE-----", source, re.S)
certificates = ["".join(line.strip().lstrip("*").strip() for line in block.splitlines()) for block in blocks]
anchors = source.count("TrustAnchor {")
if not certificates or len(certificates) != anchors:
    sys.exit(f"found {len(certificates)} certificates for {anchors} trust anchors")
target = pathlib.Path(__file__).with_name("roots_data.blood")
target.write_text(
    f"/// Mozilla's TLS server roots, taken from the `webpki-roots` {version} crate opennow-core uses, one DER\n"
    "/// certificate per line in base64. Regenerate it from a newer crate with `base/tls/update_roots.py`.\n"
    "/// The list is Mozilla's, under the Mozilla Public License 2.0.\n"
    "namespace base.tls\n\n"
    'const WEBPKI_ROOTS: str = r"' + "\n".join(certificates) + '"\n'
)
print(f"{len(certificates)} roots from {crate.name}")
