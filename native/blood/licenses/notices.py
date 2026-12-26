#!/usr/bin/env python3
"""Writes the third-party notices of an application with the Blood backend: notices.py BASE BLOOD OUTPUT
BASE is the repository's THIRD_PARTY_NOTICES and BLOOD the compiler, whose release brings its own notices."""
from pathlib import Path
import sys

base, compiler, output = map(Path, sys.argv[1:])
here = Path(__file__).resolve().parent
program = compiler.resolve().parent
release = next(folder for folder in (program, program.parent) if (folder / "THIRD-PARTY-NOTICES.md").is_file())
sections = [("", base), ("", here / "NOTICES"), ("OpenSSL license", here / "OpenSSL-LICENSE.txt"),
            ("Blood license", release / "LICENSE"), ("Blood third-party notices", release / "THIRD-PARTY-NOTICES.md"),
            ("Unicode license", release / "UNICODE-LICENSE.txt")]
texts = []
for title, path in sections:
    text = path.read_text(encoding="utf-8").strip()
    texts.append(f"{title}\n{'=' * len(title)}\n\n{text}" if title else text)
output.write_text("\n\n".join(texts) + "\n", encoding="utf-8", newline="\n")
