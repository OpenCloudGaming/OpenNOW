#!/usr/bin/env python3
"""Export every Android English string as one translator-ready strings.xml.

The app builds part of its English resources from locales/en.json, so the
values/strings.xml shipped in the source tree is not a complete source file.
The export lives outside res/ to avoid duplicate Android resource definitions.
"""

import argparse
from html import escape
import json
from pathlib import Path
import xml.etree.ElementTree as ET

ANDROID = Path(__file__).resolve().parents[1]
REPOSITORY = ANDROID.parent
SOURCE = ANDROID / "app/src/main/res/values/strings.xml"
SHARED = REPOSITORY / "locales/en.json"
OUTPUT = ANDROID / "translations/strings.xml"


def android_xml(value: str) -> str:
    """Escape XML and Android string syntax like the Gradle generator does."""
    return (escape(value, quote=False)
            .replace('"', '\\"')
            .replace("'", "\\'")
            .replace("\n", "\\n"))


def render() -> str:
    original = SOURCE.read_text(encoding="utf-8")
    tree = ET.fromstring(original)
    names = {element.get("name") for element in tree if element.get("name")}
    shared = json.loads(SHARED.read_text(encoding="utf-8"))
    generated = []
    for group, strings in shared.items():
        if not group.startswith("android") or not isinstance(strings, dict):
            continue
        for name, value in strings.items():
            if name in names:
                raise ValueError(f"Duplicate Android string: {name}")
            if not isinstance(value, str):
                raise ValueError(f"Non-string Android resource: {name}")
            names.add(name)
            generated.append(f'    <string name="{name}">{android_xml(value)}</string>')
    assert original.rstrip().endswith("</resources>")
    return (original.rstrip()[:-len("</resources>")].rstrip()
            + "\n\n    <!-- English resources generated from locales/en.json -->\n"
            + "\n".join(generated) + "\n</resources>\n")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the committed export is stale")
    args = parser.parse_args()
    expected = render()
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != expected:
            parser.exit(1, f"Stale translation export: {OUTPUT}\n")
    else:
        OUTPUT.parent.mkdir(parents=True, exist_ok=True)
        OUTPUT.write_text(expected, encoding="utf-8")
    print(f"Android translation source OK: {len(ET.fromstring(expected))} resources in {OUTPUT}")


if __name__ == "__main__":
    main()
