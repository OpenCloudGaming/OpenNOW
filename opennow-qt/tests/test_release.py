import hashlib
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
from nightly_release import assemble, expected_packages, nightly_version


class ReleaseTest(unittest.TestCase):
    def release_notes(self, version):
        workflow = (ROOT / ".github/workflows/qt-release.yml").read_text()
        step = workflow.split("      - name: Prepare public release notes\n", 1)[1].split("      - name:", 1)[0]
        script = textwrap.dedent(step.split("        run: |\n", 1)[1])
        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "update-manifests.md").write_text("<!-- opennow-update-manifests\n[]\n-->\n")
            result = subprocess.run(
                ["bash", "-euo", "pipefail", "-c", script], cwd=directory,
                env={**os.environ, "RELEASE_VERSION": version, "SOURCE_SHA": "a" * 40},
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            return (Path(directory) / "release-notes.md").read_text()

    def test_generated_release_notes_describe_the_signed_macos_dmg(self):
        notes = self.release_notes("1.2.3")
        for required in ("macOS 13 or later", "Signed and notarized", "Apple silicon",
                         "`OpenNOW-Qt-1.2.3-Darwin-arm64.dmg`", "`OpenNOW-Qt-1.2.3-Windows-x64.exe`",
                         "uninstall the old OpenNOW first"):
            self.assertIn(required, notes)

    def test_release_notes_describe_the_only_linux_package(self):
        notes = self.release_notes("1.2.3")
        self.assertIn("`OpenNOW-Qt-1.2.3-Linux-x64.AppImage`", notes)
        self.assertNotIn("\n ", notes)
        self.assertTrue(notes.endswith("\n\n<!-- opennow-update-manifests\n[]\n-->\n"))
        for absent in (".deb`", ".flatpak`", "Linux-arm64"):
            self.assertNotIn(absent, notes)

    def test_stable_version_uses_project_version_without_nightly_suffix(self):
        with tempfile.TemporaryDirectory() as directory:
            cmake = Path(directory) / "CMakeLists.txt"
            cmake.write_text("project(OpenNOWQt VERSION 1.2.3 LANGUAGES CXX)\n")
            self.assertEqual(nightly_version(cmake, 1, 1, "stable"), "1.2.3")
            self.assertEqual(nightly_version(cmake, 620, 1), "1.2.3-nightly.620.1")

    def test_channels_cannot_relabel_each_others_versions(self):
        for version, channel in (("1.0.0-nightly.1.1", "stable"), ("1.0.0", "nightly"),
                                 ("1.0.0-supporter.1.1", "stable"), ("01.0.0", "stable"),
                                 ("1.0.0\n", "stable")):
            with self.subTest(version=version, channel=channel):
                with self.assertRaises(ValueError):
                    expected_packages(version, "a" * 40, channel)

    def test_complete_stable_inventory_is_unsigned_with_manual_updates(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "source"
            source.mkdir()
            names = expected_packages("1.0.0", "a" * 40, "stable")
            self.assertEqual(len(names), 8)
            self.assertIn("OpenNOW-Qt-1.0.0-Linux-x64.flatpak", names)
            self.assertIn("OpenNOW-Qt-1.0.0-Linux-arm64.flatpak", names)
            self.assertIn("OpenNOW-Qt-1.0.0-Darwin-arm64.dmg", names)
            self.assertFalse(any("Darwin-x64" in name for name in names))
            self.assertIn("OpenNOW-Qt-1.0.0-Windows-x64.exe", names)
            self.assertFalse(any("Windows-arm64" in name for name in names))
            for name in names:
                (source / name).write_bytes(name.encode())
            destination = root / "release"
            assemble(source, destination, "1.0.0", "a" * 40, "stable")
            metadata = json.loads((destination / "RELEASE-INFO.json").read_text())
            self.assertEqual(metadata["version"], "1.0.0")
            self.assertEqual(metadata["sourceCommit"], "a" * 40)
            self.assertEqual(metadata["platformSigning"], "unsigned")
            self.assertEqual(metadata["updates"], "manual-download")
            for line in (destination / "SHA256SUMS").read_text().splitlines():
                digest, name = line.split("  ")
                self.assertEqual(hashlib.sha256((destination / name).read_bytes()).hexdigest(), digest)
            (source / next(iter(names))).unlink()
            with self.assertRaisesRegex(ValueError, "Missing release artifacts"):
                assemble(source, root / "incomplete", "1.0.0", "a" * 40, "stable")

    def run_preflight(self, ref, sha, on_main=True):
        workflow = (ROOT / ".github/workflows/qt-release.yml").read_text()
        step = workflow.split("      - name: Require a version tag on a main commit\n", 1)[1]
        script = textwrap.dedent(step.split("        run: |\n", 1)[1].split("\n      - name:", 1)[0])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "README").write_text("fixture\n")
            git = lambda *args: subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
                                               cwd=root, check=True, capture_output=True, text=True).stdout.strip()
            git("init", "-q", "-b", "main")
            git("add", ".")
            git("commit", "-q", "-m", "earlier")
            git("commit", "-q", "--allow-empty", "-m", "release")
            if not on_main:
                git("checkout", "-q", "-b", "side")
                git("commit", "-q", "--allow-empty", "-m", "side")
            head = git("rev-parse", "HEAD")
            git("update-ref", "refs/remotes/origin/main", "main")
            output = root / "output"
            result = subprocess.run(
                ["bash", "-euo", "pipefail", "-c", script], cwd=root, capture_output=True, text=True,
                env={**os.environ, "GITHUB_REF": ref, "GITHUB_REF_NAME": ref.removeprefix("refs/tags/"),
                     "GITHUB_SHA": head if sha is None else git("rev-parse", "HEAD~1") if sha == "parent" else sha,
                     "GITHUB_OUTPUT": str(output)})
            return result, output.read_text() if output.exists() else ""

    def test_matching_version_tag_on_main_is_released(self):
        result, output = self.run_preflight("refs/tags/v1.2.3", None)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(output, "version=1.2.3\n")

    def test_the_tag_alone_sets_the_version(self):
        result, output = self.run_preflight("refs/tags/v1.4.0", None)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(output, "version=1.4.0\n")

    def test_tag_must_point_at_main(self):
        result, _ = self.run_preflight("refs/tags/v1.2.3", None, on_main=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Release tags must point at a commit on main.", result.stderr)

    def test_branches_prereleases_and_other_commits_are_rejected(self):
        for ref, sha in (("refs/heads/main", None), ("refs/tags/v1.2.3-rc.1", None),
                         ("refs/tags/v01.2.3", None), ("refs/tags/v1.02.3", None),
                         ("refs/tags/v1.2.03", None), ("refs/tags/v1.2.3x", None), ("refs/tags/1.2.3", None),
                         ("refs/tags/v1.2.3", "b" * 40), ("refs/tags/v1.2.3", "parent")):
            with self.subTest(ref=ref, sha=sha):
                result, output = self.run_preflight(ref, sha)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(output, "")

    def test_release_needs_a_passed_pull_request_with_the_same_files(self):
        workflow = (ROOT / ".github/workflows/qt-release.yml").read_text()
        step = workflow.split("      - name: Require a pull request that passed its checks with these exact files\n", 1)[1]
        script = textwrap.dedent(step.split("        run: |\n", 1)[1].split("\n\n", 1)[0])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)

            def git(*args):
                return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
                                      cwd=root, check=True, capture_output=True, text=True).stdout.strip()

            git("init", "-q", "-b", "main")
            (root / "file").write_text("tested")
            git("add", "file")
            git("commit", "-q", "-m", "tested")
            tested = git("rev-parse", "HEAD")
            git("commit", "-q", "--allow-empty", "-m", "merge")
            same = git("rev-parse", "HEAD")
            (root / "file").write_text("changed after the tests")
            git("commit", "-q", "-a", "-m", "stale merge")
            stale = git("rev-parse", "HEAD")
            tools = root / "tools"
            tools.mkdir()
            # The fixture already has every commit, so only the download is replaced.
            (tools / "git").write_text(f'#!/bin/bash\n[[ "$1" == fetch ]] && exit 0\nexec {shutil.which("git")} "$@"\n')
            (tools / "gh").write_text('#!/bin/bash\ncase "$2" in\n  */pulls) echo "$PULL" ;;\n'
                                      '  *"head_sha=$TESTED&event=pull_request&status=success") echo "$PASSED" ;;\n'
                                      '  *) exit 1 ;;\nesac\n')
            for tool in tools.iterdir():
                tool.chmod(0o755)
            for commit, pull, passed, error in (
                    (same, f"7 {tested}", "1", None),
                    (same, f"7 {tested}", "0", "did not pass"),
                    (same, f"7 {tested}", "", "did not pass"),
                    (same, "", "1", "merge of a pull request"),
                    (stale, f"7 {tested}", "1", "not up to date")):
                with self.subTest(pull=pull, passed=passed, error=error):
                    result = subprocess.run(["bash", "-euo", "pipefail", "-c", script], cwd=root, capture_output=True,
                                            text=True, env={**os.environ, "PATH": f"{tools}:{os.environ['PATH']}",
                                                            "GITHUB_REPOSITORY": "owner/app", "GITHUB_SHA": commit,
                                                            "PULL": pull, "PASSED": passed, "TESTED": tested})
                    self.assertEqual(result.returncode == 0, error is None, result.stderr)
                    self.assertIn(error or "", result.stderr)

    def test_only_version_tags_publish_after_checks_and_signed_packages(self):
        workflow = (ROOT / ".github/workflows/qt-release.yml").read_text()
        trigger = workflow.split("on:\n", 1)[1].split("\nconcurrency:", 1)[0]
        self.assertEqual(trigger.strip(), 'push:\n    tags:\n      - "v[0-9]+.[0-9]+.[0-9]+"')
        for required in ("uses: ./.github/workflows/qt-release-candidate.yml",
                         "      source_commit: ${{ github.sha }}\n",
                         "      update_public_key: " + (ROOT / "opennow-qt/packaging/update-public-key.base64").read_text().strip(),
                         "    secrets: inherit\n",
                         "    needs: [preflight, candidate]\n    runs-on",
                         "promote_candidate.py assemble",
                         "--verify-tag", "--draft --latest=false", "--draft=false --prerelease=false --latest",
                         "  group: qt-release\n  cancel-in-progress: false\n"):
            self.assertIn(required, workflow)
        self.assertNotIn("continue-on-error", workflow)
        self.assertNotIn("workflow_dispatch", workflow)
        publisher = workflow.split("  publish:\n", 1)[1]
        self.assertIn("environment: qt-production-release", publisher)
        self.assertIn("persist-credentials: false", publisher)
        self.assertNotIn("secrets.", workflow)
        self.assertNotIn("qt-build.yml", workflow)
        self.assertNotIn("complete-unsigned", publisher)
        self.assertIn("complete-candidate", publisher)
        self.assertLess(publisher.index("verify_release_tag.py"), publisher.index("gh release create"))
        self.assertLess(publisher.index("promote_candidate.py assemble"), publisher.index("gh release create"))
        self.assertNotIn("Updates require a manual download", publisher)

if __name__ == "__main__":
    unittest.main()
