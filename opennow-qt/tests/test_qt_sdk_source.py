import hashlib
import io
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch


sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging" / "qt-sdk"))
import stage_source


class QtSdkSourceTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.cache = Path(directory.name)
        self.destination = self.cache / "staged"
        self.source = self.cache / f"{stage_source.SOURCE_DIR}.tar.xz"
        with tarfile.open(self.source, "w:xz") as archive:
            entry = tarfile.TarInfo(f"{stage_source.SOURCE_DIR}/qtbase/input")
            entry.size = len(b"before\n")
            archive.addfile(entry, io.BytesIO(b"before\n"))
        self.source_sha = hashlib.sha256(self.source.read_bytes()).hexdigest()
        self.diff = b"--- a/input\n+++ b/input\n@@ -1 +1 @@\n-before\n+after\n"

    def test_local_backport_has_pinned_bytes(self):
        self.assertTrue(stage_source.verified_bytes(stage_source.WAV_PATCH, stage_source.WAV_SHA256))

    def test_stage_verifies_then_applies_patch(self):
        with patch.object(stage_source, "SOURCE_SHA256", self.source_sha), \
             patch.object(stage_source, "patch_inputs", return_value=[("qtbase", "change.diff", self.diff)]):
            result = stage_source.stage(self.cache, self.destination)
        self.assertEqual((result / "qtbase/input").read_bytes(), b"after\n")

    def test_digest_failure_leaves_no_output(self):
        with patch.object(stage_source, "patch_inputs", return_value=[]):
            with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
                stage_source.stage(self.cache, self.destination)
        self.assertFalse(self.destination.exists())

    def test_patch_failure_does_not_leave_partial_source(self):
        with patch.object(stage_source, "SOURCE_SHA256", self.source_sha), \
             patch.object(stage_source, "patch_inputs", return_value=[
                 ("qtbase", "first.diff", self.diff),
                 ("qtbase", "repeated.diff", self.diff),
             ]):
            with self.assertRaisesRegex(ValueError, "repeated.diff"):
                stage_source.stage(self.cache, self.destination)
        self.assertFalse(self.destination.exists())

    def test_refuses_git_checkout(self):
        subprocess.run(["git", "init", "--quiet", str(self.cache)], check=True)
        with self.assertRaisesRegex(ValueError, "outside a Git checkout"):
            stage_source.stage(self.cache, self.destination)
        self.assertFalse(self.destination.exists())

    def test_existing_destination_is_not_replaced(self):
        self.destination.mkdir()
        marker = self.destination / "existing"
        marker.write_bytes(b"keep me")
        with patch.object(stage_source, "SOURCE_SHA256", self.source_sha), \
             patch.object(stage_source, "patch_inputs", return_value=[]):
            with self.assertRaises(FileExistsError):
                stage_source.stage(self.cache, self.destination)
        self.assertEqual(marker.read_bytes(), b"keep me")
