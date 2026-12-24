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
    def release_notes(self, version, macos=("arm64", "x64"), linux=True):
        workflow = (ROOT / ".github/workflows/qt-release.yml").read_text()
        step = workflow.split("      - name: Prepare public release notes\n", 1)[1].split("      - name:", 1)[0]
        script = textwrap.dedent(step.split("        run: |\n", 1)[1])
        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "release").mkdir()
            for arch in macos:
                (Path(directory) / f"release/OpenNOW-Qt-{version}-Darwin-{arch}.dmg").touch()
            if linux:
                (Path(directory) / f"release/OpenNOW-Qt-{version}-Linux-x64.deb").touch()
            result = subprocess.run(
                ["bash", "-euo", "pipefail", "-c", script], cwd=directory,
                env={**os.environ, "RELEASE_VERSION": version, "SOURCE_SHA": "a" * 40},
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            return (Path(directory) / "release-notes.md").read_text()

    def test_generated_release_notes_describe_both_signed_macos_dmgs(self):
        notes = self.release_notes("1.2.3")
        for required in ("macOS 13+", "Developer ID-signed and notarized", "Apple Silicon (arm64)",
                         "Intel (x64)", "OpenNOW-Qt-1.2.3-Darwin-arm64.dmg",
                         "OpenNOW-Qt-1.2.3-Darwin-x64.dmg"):
            self.assertIn(required, notes)
        self.assertNotIn("no macOS package", notes)

    def test_release_notes_name_the_macos_packages_a_release_lacks(self):
        notes = self.release_notes("1.2.3", macos=("x64",))
        self.assertIn("no macOS package for Apple Silicon (arm64)", notes)
        self.assertIn("OpenNOW-Qt-1.2.3-Darwin-x64.dmg", notes)
        self.assertNotIn("Darwin-arm64.dmg", notes)
        self.assertNotIn("Darwin", self.release_notes("1.2.3", macos=()))

    def test_release_notes_describe_linux_only_when_it_is_released(self):
        notes = self.release_notes("1.2.3")
        for required in ("Linux AppImages include", "`sudo apt install ./OpenNOW-Qt-1.2.3-Linux-x64.deb`",
                         "`flatpak install --user ./OpenNOW-Qt-1.2.3-Linux-x64.flatpak`"):
            self.assertIn(required, notes)
        self.assertNotIn("\n ", notes)
        windows_only = self.release_notes("1.2.3", macos=(), linux=False)
        self.assertIn("This release has no Linux packages.", windows_only)
        self.assertNotIn("Linux-x64", windows_only)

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
            self.assertEqual(len(names), 14)
            self.assertIn("OpenNOW-Qt-1.0.0-Linux-x64.flatpak", names)
            self.assertIn("OpenNOW-Qt-1.0.0-Linux-arm64.flatpak", names)
            self.assertIn("OpenNOW-Qt-1.0.0-Darwin-arm64.dmg", names)
            self.assertIn("OpenNOW-Qt-1.0.0-Darwin-x64.dmg", names)
            self.assertIn("OpenNOW-Qt-1.0.0-Windows-x64-setup.exe", names)
            self.assertIn("OpenNOW-Qt-1.0.0-Windows-arm64-setup.exe", names)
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

    @unittest.skipUnless(shutil.which("jq"), "Requires jq")
    def test_a_cancelled_job_that_had_started_stops_publication(self):
        workflow = (ROOT / ".github/workflows/qt-release.yml").read_text()
        step = workflow.split("      - name: Require every cancelled job to have had no machine\n", 1)[1]
        script = textwrap.dedent(step.split("        run: |\n", 1)[1].split("      - uses:", 1)[0])
        no_machine = {"name": "macos-arm64", "conclusion": "cancelled", "runner_id": 0}
        done = {"name": "windows", "conclusion": "success", "runner_id": 7}
        for jobs, succeeds in (([done], True), ([done, no_machine], True),
                               ([done, no_machine | {"runner_id": 9}], False)):
            with self.subTest(jobs=jobs), tempfile.TemporaryDirectory() as directory:
                gh = Path(directory) / "gh"
                gh.write_text('#!/bin/bash\n[[ "$*" == *actions/runs/5/jobs* ]] || exit 3\n'
                              'printf %s "$JOBS" | jq -r "${@: -1}"\n')
                gh.chmod(0o755)
                result = subprocess.run(
                    ["bash", "-euo", "pipefail", "-c", script], capture_output=True, text=True,
                    env={**os.environ, "PATH": f"{directory}:{os.environ['PATH']}", "GITHUB_REPOSITORY": "o/r",
                         "GITHUB_RUN_ID": "5", "JOBS": json.dumps({"jobs": jobs})})
                self.assertEqual(result.returncode == 0, succeeds, result.stderr)

    def test_only_version_tags_publish_after_checks_and_signed_packages(self):
        workflow = (ROOT / ".github/workflows/qt-release.yml").read_text()
        trigger = workflow.split("on:\n", 1)[1].split("\nconcurrency:", 1)[0]
        self.assertEqual(trigger.strip(), 'push:\n    tags:\n      - "v[0-9]+.[0-9]+.[0-9]+"')
        for required in ("uses: ./.github/workflows/qt-release-candidate.yml",
                         "      source_commit: ${{ github.sha }}\n",
                         "      update_public_key: " + (ROOT / "opennow-qt/packaging/update-public-key.base64").read_text().strip(),
                         "    secrets: inherit\n",
                         "needs: [preflight, contracts, checks, checks-linux, checks-macos, candidate]",
                         "sha256sum --check --strict SHA256SUMS", "promote_candidate.py assemble",
                         "MACOS_CHECKS: ${{ needs.checks-macos.result }}", "arguments+=(--omit-macos)",
                         "--verify-tag", "--draft --latest=false", "--draft=false --prerelease=false --latest",
                         "  group: qt-release\n  cancel-in-progress: false\n"):
            self.assertIn(required, workflow)
        self.assertNotIn("continue-on-error", workflow)
        self.assertNotIn("workflow_dispatch", workflow)
        self.assertIn("uses: ./.github/actions/qt-unit-tests", workflow)
        for label in ("linux-x64", "windows-x64", "macos-arm64"):
            self.assertIn(f"label: {label}", workflow)
        for job, paused in (("checks", False), ("checks-linux", True), ("checks-macos", True)):
            header = workflow.split(f"  {job}:\n", 1)[1].split("    steps:\n", 1)[0]
            self.assertEqual("    if: vars.OPENNOW_ALL_PLATFORMS == 'true'\n" in header, paused, job)
        publisher = workflow.split("  publish:\n", 1)[1]
        for required in ("needs.preflight.result == 'success'", "needs.contracts.result == 'success'",
                         "needs.checks.result == 'success'",
                         """contains(fromJSON('["success", "skipped"]'), needs.checks-linux.result)""",
                         """contains(fromJSON('["success", "cancelled", "skipped"]'), needs.checks-macos.result)""",
                         """contains(fromJSON('["success", "cancelled"]'), needs.candidate.result)"""):
            self.assertIn(required, publisher)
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
