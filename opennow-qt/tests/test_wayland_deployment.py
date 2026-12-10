from pathlib import Path
import subprocess
import tempfile
import unittest


SELECT = Path(__file__).resolve().parents[1] / "packaging/SelectLinuxWaylandPlugins.cmake"
LEGACY = ("libqwayland-egl.so", "libqwayland-generic.so")
CONSOLIDATED = ("libqwayland.so",)


class WaylandDeploymentTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.sdk = self.root / "SDK plugins"
        self.appdir = self.root / "AppDir plugins"
        self.output = self.root / "platforms.txt"

    def plugins(self, root, platform):
        for name in ("platforms/libqoffscreen.so", "wayland-shell-integration/libxdg-shell.so",
                     *(f"platforms/{plugin}" for plugin in platform)):
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()

    def run_select(self, argument):
        return subprocess.run(
            ["cmake", f"-DQT_PLUGINS_DIR={self.sdk}", argument, "-P", str(SELECT)],
            capture_output=True, text=True, timeout=30,
        )

    def test_selects_and_verifies_both_supported_layouts(self):
        for index, layout in enumerate((LEGACY, CONSOLIDATED)):
            with self.subTest(layout=layout):
                self.sdk = self.root / f"SDK {index}"
                self.appdir = self.root / f"AppDir {index}"
                self.plugins(self.sdk, layout)
                self.plugins(self.appdir, layout)
                selected = self.run_select(f"-DOPENNOW_PLATFORM_PLUGINS_FILE={self.output}")
                self.assertEqual(selected.returncode, 0, selected.stderr)
                self.assertEqual(self.output.read_text().splitlines(), [";".join(("libqoffscreen.so", *layout))])
                verified = self.run_select(f"-DOPENNOW_PLUGINS_DIR={self.appdir}")
                self.assertEqual(verified.returncode, 0, verified.stderr)

    def test_rejects_a_different_layout_in_the_bundle(self):
        self.plugins(self.sdk, LEGACY)
        self.plugins(self.appdir, CONSOLIDATED)
        result = self.run_select(f"-DOPENNOW_PLUGINS_DIR={self.appdir}")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("layout differs", result.stderr)

    def test_rejects_incomplete_legacy_platform_pair(self):
        self.plugins(self.sdk, LEGACY[:1])
        result = self.run_select(f"-DOPENNOW_PLATFORM_PLUGINS_FILE={self.output}")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("libqwayland-generic.so", result.stderr)
        self.assertFalse(self.output.exists())

    def test_shell_plugin_remains_required_for_consolidated_layout(self):
        self.plugins(self.sdk, CONSOLIDATED)
        self.plugins(self.appdir, CONSOLIDATED)
        (self.appdir / "wayland-shell-integration/libxdg-shell.so").unlink()
        result = self.run_select(f"-DOPENNOW_PLUGINS_DIR={self.appdir}")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("libxdg-shell.so", result.stderr)
