import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / ".github/scripts/configure-ubuntu-apt.sh"
UPDATE = ROOT / ".github/scripts/update-ubuntu-apt.sh"


class UbuntuAptTest(unittest.TestCase):
    def test_ubuntu_sources_use_https_without_changing_trust_or_suites(self):
        for uri in ("http://archive.ubuntu.com/ubuntu/",
                    "http://us.archive.ubuntu.com/ubuntu/",
                    "https://archive.ubuntu.com/ubuntu/",
                    "https://mirrors.edge.kernel.org/ubuntu/",
                    "mirror+file:/etc/apt/blacksmith-ubuntu-mirrors.txt"):
            with self.subTest(uri=uri), tempfile.TemporaryDirectory() as directory:
                apt = Path(directory)
                sources = apt / "sources.list.d/ubuntu.sources"
                sources.parent.mkdir()
                original = (
                    f"Types: deb\nURIs: {uri}\n"
                    "Suites: noble noble-updates noble-backports\n"
                    "Components: main restricted universe multiverse\n"
                    "Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n\n"
                    "Types: deb\nURIs: http://security.ubuntu.com/ubuntu/\n"
                    "Suites: noble-security\nComponents: main restricted universe multiverse\n"
                    "Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n"
                )
                sources.write_text(original)
                mirrors = apt / "blacksmith-ubuntu-mirrors.txt"
                if uri.startswith("mirror+"):
                    mirrors.write_text("http://archive.ubuntu.com/ubuntu\nhttp://mirrors.sonic.net/ubuntu\n")
                other = sources.parent / "vendor.sources"
                other.write_text("URIs: https://packages.microsoft.com/ubuntu/24.04/prod\n")

                subprocess.run(["bash", str(SCRIPT), str(apt)], check=True)

                mirror_uri = "mirror+file:" + str(apt / "opennow-ubuntu-mirrors.txt")
                expected = original.replace("http://security.ubuntu.com/ubuntu/", mirror_uri).replace(uri, mirror_uri)
                expected = expected.replace("Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n",
                                            "Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\nBy-Hash: force\n")
                if not uri.startswith("mirror+"):
                    self.assertFalse(mirrors.exists())
                else:
                    self.assertEqual(mirrors.read_text(), "http://archive.ubuntu.com/ubuntu\nhttp://mirrors.sonic.net/ubuntu\n")
                self.assertEqual((apt / "opennow-ubuntu-mirrors.txt").read_text(),
                                 "https://archive.ubuntu.com/ubuntu\tpriority:1\n"
                                 "https://security.ubuntu.com/ubuntu\tpriority:2\n")
                self.assertEqual(sources.read_text(), expected)
                self.assertEqual(other.read_text(), "URIs: https://packages.microsoft.com/ubuntu/24.04/prod\n")
                subprocess.run(["bash", str(SCRIPT), str(apt)], check=True)
                self.assertEqual(sources.read_text(), expected)

    def test_missing_ubuntu_sources_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            result = subprocess.run(["bash", str(SCRIPT), directory])
            self.assertNotEqual(result.returncode, 0)

    def test_ci_configures_sources_before_the_first_apt_update(self):
        action = (ROOT / ".github/actions/qt-unit-tests/action.yml").read_text()
        self.assertLess(action.index("sudo bash .github/scripts/configure-ubuntu-apt.sh"),
                        action.index("sudo bash .github/scripts/update-ubuntu-apt.sh"))
        self.assertIn("sudo bash .github/scripts/update-ubuntu-apt.sh --error-on=any", action)

    def test_ci_update_only_skips_optional_desktop_and_command_indexes(self):
        with tempfile.TemporaryDirectory() as directory:
            apt_get = Path(directory) / "apt-get"
            apt_get.write_text("#!/bin/bash\nprintf '%s\\n' \"$@\"\n")
            apt_get.chmod(0o755)
            env = {**os.environ, "PATH": directory + os.pathsep + os.environ["PATH"]}
            result = subprocess.run(["bash", str(UPDATE), "--error-on=any"],
                                    env=env, check=True, text=True, capture_output=True)
            self.assertEqual(result.stdout.splitlines(), [
                "-o", "Acquire::IndexTargets::deb::DEP-11::DefaultEnabled=false",
                "-o", "Acquire::IndexTargets::deb::CNF::DefaultEnabled=false",
                "update", "--error-on=any",
            ])
