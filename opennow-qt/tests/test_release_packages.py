from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


class ReleasePackagesTest(unittest.TestCase):
    def test_windows_is_one_executable_that_starts_before_it_is_uploaded(self):
        for name, folder in (("qt-build.yml", "build/qt-packages"),
                             ("qt-release-candidate.yml", "build/release-artifacts")):
            workflow = (ROOT / ".github/workflows" / name).read_text()
            order = [workflow.index(step) for step in (
                "New-OpenNowExecutable -Launcher build/opennow-qt-release/opennow-launcher.exe",
                "Test-OpenNowExecutable -Path", f"            {folder}/*.exe\n")]
            self.assertEqual(order, sorted(order))
            self.assertNotIn(f"            {folder}/*.zip\n", workflow)
        packaging = (ROOT / "opennow-qt/cmake/Packaging.cmake").read_text()
        windows = packaging.split('set(CPACK_GENERATOR "ZIP")', 1)[1].split("elseif", 1)[0]
        self.assertIn("set(CPACK_INCLUDE_TOPLEVEL_DIRECTORY OFF)", windows)

    def test_publication_workflows_use_the_existing_production_key(self):
        key = (ROOT / "opennow-qt/packaging/update-public-key.base64").read_text().strip()
        self.assertEqual(key, "GsxSQqGrpFcvP+AMUdRKoTK3EMRHl8K4SwHrDxVlvUs=")
        for name in ("qt-ci.yml", "qt-release.yml"):
            self.assertIn(key, (ROOT / ".github/workflows" / name).read_text())
        for name in ("qt-ci.yml", "qt-release-candidate.yml"):
            self.assertIn("update_signing.py preflight", (ROOT / ".github/workflows" / name).read_text())
        promotion = (ROOT / "opennow-qt/packaging/promote_candidate.py").read_text()
        self.assertIn('with_name("update-public-key.base64")', promotion)

    def test_production_candidates_use_the_checksum_pinned_appimage_runtime(self):
        shared = (ROOT / ".github/actions/linux-package/action.yml").read_text()
        runtime = shared.split("        APPIMAGE_RUNTIME_SHA256:", 1)[1].splitlines()[0]
        for checksum in ("00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444",
                         "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"):
            self.assertIn(checksum, runtime)
        self.assertIn("type2-runtime/releases/download/20251108/runtime-${LINUXDEPLOY_ARCH}", shared)
        self.assertIn('echo "$APPIMAGE_RUNTIME_SHA256  build/appimage-runtime-${LINUXDEPLOY_ARCH}" '
                      '| sha256sum --check --strict', shared)
        self.assertIn('LDAI_RUNTIME_FILE="$PWD/build/appimage-runtime-${LINUXDEPLOY_ARCH}"', shared)


if __name__ == "__main__":
    unittest.main()
