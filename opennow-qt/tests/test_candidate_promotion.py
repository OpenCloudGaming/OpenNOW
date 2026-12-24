import base64
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "opennow-qt/packaging"))
from nightly_release import expected_packages
from promote_candidate import assemble
from update_signing import digest, verify_manifests


@unittest.skipUnless(sys.platform.startswith("linux") and shutil.which("jq"), "Requires Linux candidate signing tools")
class CandidatePromotionTest(unittest.TestCase):
    version = "1.2.3"

    macos = ("x64", "arm64")
    linux = True

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.source = self.root / "candidate"
        self.destination = self.root / "release"
        packages = self.source / "packages"
        packages.mkdir(parents=True)
        self.commit = "a" * 40
        names = expected_packages(self.version, self.commit, "stable") | {
            f"OpenNOW-Qt-{self.version}-Darwin-{arch}.{extension}"
            for arch in ("x64", "arm64") for extension in ("dmg", "zip")
        }
        names = {name for name in names if "-Darwin-" not in name
                 or name.split("-Darwin-", 1)[1].split(".", 1)[0] in self.macos}
        if not self.linux:
            names = {name for name in names if "-Linux-" not in name}
        if self.version == "1.0.7":
            names = {name for name in names if not name.endswith(".flatpak")}
        for name in names:
            (packages / name).write_bytes(name.encode())
        (packages / "SHA256SUMS").write_text("".join(
            f"{digest(path)}  {path.name}\n" for path in sorted(packages.iterdir())))
        seed = os.urandom(32)
        private = self.root / "private.der"
        private.write_bytes(bytes.fromhex("302e020100300506032b657004220420") + seed)
        public = subprocess.check_output(["openssl", "pkey", "-inform", "DER", "-in", str(private),
                                          "-pubout", "-outform", "DER"])
        self.public = base64.b64encode(public[-32:]).decode()
        private.unlink()
        workflow = (ROOT / ".github/workflows/qt-release-candidate.yml").read_text()
        step = workflow.split("      - name: Verify complete platform artifact set and produce inventory\n", 1)[1]
        script = textwrap.dedent(step.split("        run: |\n", 1)[1].split("      - uses:", 1)[0])
        result = subprocess.run(["bash", "-euo", "pipefail", "-c", script], cwd=self.root,
                                env={**os.environ, "RELEASE_VERSION": self.version, "SOURCE_SHA": self.commit,
                                     "WINDOWS_SIGNING_MODE": "unsigned", "RUNNER_TEMP": str(self.root),
                                     "UPDATE_PUBLIC_KEY": self.public,
                                     "ALL_PLATFORMS": "true" if self.linux else "",
                                     "UPDATE_PRIVATE_KEY": base64.b64encode(seed).decode()}, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr.decode())

    def promote(self):
        assemble(self.source, self.destination, self.version, self.commit, self.public)

    def rehash(self):
        inventory = self.source / "RELEASE-CANDIDATE-INVENTORY.txt"
        header = inventory.read_text().splitlines()[:4]
        sums = [f"{digest(path)}  candidate/{path.relative_to(self.source).as_posix()}"
                for path in sorted(self.source.rglob("*")) if path.is_file() and path != inventory]
        inventory.write_text("\n".join(header + sums) + "\n")

    def test_promotes_exact_signed_candidate_bytes_and_preserves_platform_identity(self):
        self.promote()
        info = json.loads((self.destination / "RELEASE-INFO.json").read_text())
        self.assertEqual(info["platformSigning"], "macos-developer-id")
        self.assertEqual(info["windowsSigningMode"], "unsigned")
        self.assertEqual(info["updates"], "signed-manifest")
        self.assertEqual([asset["name"] for asset in info["assets"] if asset["name"].endswith("-setup.exe")], [
            "OpenNOW-Qt-1.2.3-Windows-arm64-setup.exe",
            "OpenNOW-Qt-1.2.3-Windows-x64-setup.exe",
        ])
        self.assertEqual(len(info["assets"]), 15)
        self.assertEqual(len(list(self.destination.iterdir())), 32)
        self.assertEqual([asset["name"] for asset in info["assets"] if "-Darwin-" in asset["name"]], [
            "OpenNOW-Qt-1.2.3-Darwin-arm64.dmg",
            "OpenNOW-Qt-1.2.3-Darwin-arm64.zip",
            "OpenNOW-Qt-1.2.3-Darwin-x64.dmg",
        ])
        self.assertEqual([asset["name"] for asset in info["assets"] if asset["name"].endswith(".flatpak")], [
            "OpenNOW-Qt-1.2.3-Linux-arm64.flatpak",
            "OpenNOW-Qt-1.2.3-Linux-x64.flatpak",
        ])
        verify_manifests(self.destination, self.version, info["assets"], self.public)
        for asset in info["assets"]:
            self.assertEqual((self.source / "packages" / asset["name"]).read_bytes(),
                             (self.destination / asset["name"]).read_bytes())
        sums = (self.destination / "SHA256SUMS").read_text().splitlines()
        self.assertEqual(len(sums), 31)
        for line in sums:
            expected, name = line.split("  ")
            self.assertEqual(digest(self.destination / name), expected)

    def test_documented_counts_match_the_platform_candidate_and_promoted_release(self):
        packages = self.source / "packages"
        (packages / "SHA256SUMS").unlink()
        for path in packages.iterdir():
            platform, arch = path.name.split(f"OpenNOW-Qt-{self.version}-", 1)[1].split("-", 1)
            arch = arch.split(".", 1)[0].split("-", 1)[0]
            suffix = "-flatpak" if ".flatpak" in path.name else ""
            group = self.source / f"{platform}-{arch}{suffix}"
            group.mkdir(exist_ok=True)
            path.rename(group / path.name)
        packages.rmdir()
        for group in self.source.iterdir():
            if group.is_dir() and not group.name.endswith("-flatpak"):
                assets = [path for path in group.iterdir()
                          if not path.name.endswith(".manifest.json")]
                (group / "SHA256SUMS").write_text("".join(
                    f"{digest(path)}  {path.name}\n" for path in sorted(assets)))
        self.rehash()
        self.promote()
        documentation = (ROOT / "docs/update-signing.md").read_text()
        for label, directory in (("Signed candidate", self.source), ("Promoted stable", self.destination)):
            files = [path for path in directory.rglob("*") if path.is_file()]
            manifests = [path for path in files if path.name.endswith(".manifest.json")]
            other = [path for path in files if path.name in (
                "SHA256SUMS", "RELEASE-INFO.json", "RELEASE-CANDIDATE-INVENTORY.txt")]
            assets = len(files) - len(manifests) - len(other)
            self.assertIn(f"| {label} | {assets} | {len(manifests)} | {len(other)} | {len(files)} |",
                          documentation)

    def test_intel_zip_and_manifest_are_validated_but_never_published(self):
        self.promote()
        name = f"OpenNOW-Qt-{self.version}-Darwin-x64.zip"
        info = json.loads((self.destination / "RELEASE-INFO.json").read_text())
        public_names = {asset["name"] for asset in info["assets"]}
        self.assertIn(name.removesuffix(".zip") + ".dmg", public_names)
        self.assertFalse(any("Darwin" in name and "x64" in name and name.endswith(".zip")
                             for name in public_names))
        for suffix in ("", ".manifest.json"):
            self.assertTrue((self.source / "packages" / (name + suffix)).is_file())
            self.assertFalse((self.destination / (name + suffix)).exists())
            self.assertNotIn(name + suffix, (self.destination / "SHA256SUMS").read_text())

    def test_macos_packages_without_checks_are_verified_but_not_published(self):
        assemble(self.source, self.destination, self.version, self.commit, self.public, omit_macos=True)
        info = json.loads((self.destination / "RELEASE-INFO.json").read_text())
        self.assertEqual(len(info["assets"]), 12)
        self.assertFalse(any("Darwin" in path.name for path in self.destination.iterdir()))
        self.assertNotIn("Darwin", (self.destination / "SHA256SUMS").read_text())

    def test_rejects_tampered_candidate_only_intel_zip_manifest(self):
        path = self.source / "packages" / f"OpenNOW-Qt-{self.version}-Darwin-x64.zip.manifest.json"
        manifest = json.loads(path.read_text())
        manifest["signature"] = base64.b64encode(bytes(64)).decode()
        path.write_text(json.dumps(manifest))
        self.rehash()
        with self.assertRaises(subprocess.CalledProcessError):
            self.promote()
        self.assertFalse(self.destination.exists())

    def test_rejects_missing_sidecar_manifest_wrong_source_and_changed_checksums(self):
        sidecar = next(self.source.rglob("*.zsync.manifest.json"))
        data = sidecar.read_bytes()
        sidecar.unlink()
        with self.assertRaisesRegex(ValueError, "Missing"):
            self.promote()
        sidecar.write_bytes(data)
        self.commit = "b" * 40
        with self.assertRaisesRegex(ValueError, "identity"):
            self.promote()
        self.commit = "a" * 40
        sidecar.write_bytes(data + b" ")
        with self.assertRaisesRegex(ValueError, "checksums"):
            self.promote()
        self.assertFalse(self.destination.exists())

    def test_rejects_tampered_manifest_even_when_inventory_is_rehashed(self):
        path = next(self.source.rglob("*.manifest.json"))
        manifest = json.loads(path.read_text())
        manifest["signature"] = base64.b64encode(bytes(64)).decode()
        path.write_text(json.dumps(manifest))
        self.rehash()
        with self.assertRaises(subprocess.CalledProcessError):
            self.promote()
        self.assertFalse(self.destination.exists())

    def test_requires_both_flatpak_bundles_and_their_signed_manifests(self):
        for arch in ("x64", "arm64"):
            for suffix in (".flatpak", ".flatpak.manifest.json"):
                name = f"OpenNOW-Qt-{self.version}-Linux-{arch}{suffix}"
                with self.subTest(name=name):
                    path = self.source / "packages" / name
                    content = path.read_bytes()
                    path.unlink()
                    with self.assertRaisesRegex(ValueError, "Missing"):
                        self.promote()
                    self.assertFalse(self.destination.exists())
                    path.write_bytes(content)

    def test_requires_both_macos_architectures_formats_and_signed_manifests(self):
        for arch in ("x64", "arm64"):
            for extension in ("dmg", "zip"):
                for suffix in ("", ".manifest.json"):
                    name = f"OpenNOW-Qt-{self.version}-Darwin-{arch}.{extension}{suffix}"
                    with self.subTest(name=name):
                        path = self.source / "packages" / name
                        content = path.read_bytes()
                        path.unlink()
                        with self.assertRaisesRegex(ValueError, "Missing"):
                            self.promote()
                        self.assertFalse(self.destination.exists())
                        path.write_bytes(content)

    def test_rejects_macos_manifest_for_the_other_architecture(self):
        packages = self.source / "packages"
        target = packages / f"OpenNOW-Qt-{self.version}-Darwin-x64.dmg.manifest.json"
        source = packages / f"OpenNOW-Qt-{self.version}-Darwin-arm64.dmg.manifest.json"
        target.write_bytes(source.read_bytes())
        self.rehash()
        with self.assertRaisesRegex(ValueError, "Manifest does not match its exact package"):
            self.promote()
        self.assertFalse(self.destination.exists())

    def test_rejects_duplicate_and_linked_candidates(self):
        asset = next(self.source.rglob("*.AppImage"))
        duplicate = self.source / asset.name
        duplicate.write_bytes(asset.read_bytes())
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.promote()
        duplicate.unlink()
        duplicate.symlink_to(asset)
        with self.assertRaisesRegex(ValueError, "symbolic link"):
            self.promote()


@unittest.skipUnless(sys.platform.startswith("linux") and shutil.which("jq"), "Requires Linux candidate signing tools")
class MissingMacosCandidatePromotionTest(unittest.TestCase):
    version = "1.2.3"
    macos = ()
    linux = True
    setUp = CandidatePromotionTest.setUp
    promote = CandidatePromotionTest.promote

    def test_promotes_the_other_platforms_when_github_had_no_mac(self):
        self.promote()
        info = json.loads((self.destination / "RELEASE-INFO.json").read_text())
        self.assertEqual(len(info["assets"]), 12)
        self.assertFalse(any("Darwin" in path.name for path in self.destination.iterdir()))
        verify_manifests(self.destination, self.version, info["assets"], self.public)

    def test_still_requires_every_windows_package(self):
        next(self.source.rglob("*-Windows-x64-setup.exe")).unlink()
        with self.assertRaisesRegex(ValueError, "Missing"):
            self.promote()


@unittest.skipUnless(sys.platform.startswith("linux") and shutil.which("jq"), "Requires Linux candidate signing tools")
class WindowsOnlyCandidatePromotionTest(unittest.TestCase):
    version = "1.2.3"
    macos = ()
    linux = False
    setUp = CandidatePromotionTest.setUp
    promote = CandidatePromotionTest.promote

    def test_promotes_only_windows_while_the_other_platforms_are_paused(self):
        assemble(self.source, self.destination, self.version, self.commit, self.public, omit_macos=True)
        info = json.loads((self.destination / "RELEASE-INFO.json").read_text())
        self.assertEqual([asset["name"] for asset in info["assets"]], [
            f"OpenNOW-Qt-1.2.3-Windows-{arch}{suffix}"
            for arch in ("arm64", "x64") for suffix in ("-setup.exe", ".zip")])
        verify_manifests(self.destination, self.version, info["assets"], self.public)

    def test_still_requires_every_windows_package(self):
        next(self.source.rglob("*-Windows-x64-setup.exe")).unlink()
        with self.assertRaisesRegex(ValueError, "Missing"):
            self.promote()


@unittest.skipUnless(sys.platform.startswith("linux") and shutil.which("jq"), "Requires Linux candidate signing tools")
class IntelOnlyMacosCandidatePromotionTest(unittest.TestCase):
    version = "1.2.3"
    macos = ("x64",)
    linux = True
    setUp = CandidatePromotionTest.setUp
    promote = CandidatePromotionTest.promote

    def test_promotes_the_architecture_that_was_built(self):
        self.promote()
        self.assertEqual([path.name for path in sorted(self.destination.glob("*Darwin*"))], [
            "OpenNOW-Qt-1.2.3-Darwin-x64.dmg", "OpenNOW-Qt-1.2.3-Darwin-x64.dmg.manifest.json"])


@unittest.skipUnless(sys.platform.startswith("linux") and shutil.which("jq"), "Requires Linux candidate signing tools")
class NativeOnlyCandidatePromotionTest(unittest.TestCase):
    version = "1.0.7"
    macos = CandidatePromotionTest.macos
    linux = True
    setUp = CandidatePromotionTest.setUp
    promote = CandidatePromotionTest.promote
    rehash = CandidatePromotionTest.rehash

    def test_promotes_v107_without_flatpak_and_preserves_every_native_signature(self):
        self.promote()
        info = json.loads((self.destination / "RELEASE-INFO.json").read_text())
        self.assertEqual(len(info["assets"]), 13)
        self.assertEqual(len(list(self.destination.iterdir())), 28)
        self.assertFalse(any(".flatpak" in path.name for path in self.destination.iterdir()))
        self.assertEqual(len(list(self.source.rglob("*.manifest.json"))), 14)
        verify_manifests(self.destination, self.version, info["assets"], self.public)

    def test_v107_rejects_unexpected_flatpak_asset_or_manifest(self):
        for suffix in (".flatpak", ".flatpak.manifest.json"):
            with self.subTest(suffix=suffix):
                path = self.source / "packages" / f"OpenNOW-Qt-{self.version}-Linux-x64{suffix}"
                path.write_bytes(b"not part of v1.0.7")
                self.rehash()
                with self.assertRaisesRegex(ValueError, "Unexpected"):
                    self.promote()
                path.unlink()

    def test_v107_rejects_missing_native_manifest(self):
        next(self.source.rglob("*-setup.exe.manifest.json")).unlink()
        with self.assertRaisesRegex(ValueError, "Missing"):
            self.promote()


if __name__ == "__main__":
    unittest.main()
