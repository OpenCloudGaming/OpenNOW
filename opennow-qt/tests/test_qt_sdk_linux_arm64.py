import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
VERIFIER = ROOT / "opennow-qt/packaging/qt-sdk/verify_linux_arm64.py"
spec = importlib.util.spec_from_file_location("verify_linux_arm64", VERIFIER)
verify_linux_arm64 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify_linux_arm64)


class LinuxArm64QualificationTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.app, self.qt, self.sdl = (self.root / name for name in ("app", "qt", "sdl"))
        self.binary = self.app / "bin/opennow-qt"
        self.qt_lib = self.qt / "lib/libQt6Core.so.6"
        self.qt_lib.parent.mkdir(parents=True)
        self.qt_lib.touch()
        self.loader_output = (
            "\tlinux-vdso.so.1 (0x0000ffffa742e000)\n"
            f"\tlibQt6Core.so.6 => {self.qt_lib} (0x0000ffffa7100000)\n"
        )

    def verify_elf(self, machine, versions, runpath="$ORIGIN/../lib"):
        header = f"  Machine: {machine}\nVersion needs section '.gnu.version_r'\n"
        header += "\n".join(f"  0x0020: Name: GLIBC_{version} Flags: none" for version in versions)
        dynamic = f"  0x000000000000001d (RUNPATH)  Library runpath: [{runpath}]\n"
        with patch.object(verify_linux_arm64, "output", side_effect=[header, dynamic, self.loader_output]):
            return verify_linux_arm64.verify_elf(self.binary, (self.app, self.qt, self.sdl))

    def test_accepts_noble_or_older_numeric_symbol_versions(self):
        libraries, glibc = self.verify_elf("AArch64", ["2.9", "2.39", "2.3.4"])
        self.assertEqual(glibc, (2, 39))
        self.assertEqual(libraries, {"libQt6Core.so.6": self.qt_lib})

    def test_cache_allows_absent_optional_qt_package_but_requires_in_sdk_paths(self):
        cache = self.root / "CMakeCache.txt"
        entries = {}
        for name in (*verify_linux_arm64.REQUIRED_QT_PACKAGES, "SDL3"):
            prefix = self.sdl if name == "SDL3" else self.qt
            path = prefix / "lib/cmake" / name
            path.mkdir(parents=True)
            entries[f"{name}_DIR"] = str(path)
        optional = "Qt6QmlCompilerPlusPrivateTools_DIR"
        entries[optional] = f"{optional}-NOTFOUND"

        def verify():
            cache.write_text("\n".join(f"{key}:PATH={value}" for key, value in entries.items()))
            verify_linux_arm64.verify_cache(cache, self.qt, self.sdl)

        verify()
        entries[optional] = str(self.sdl / "lib/cmake/SDL3")
        with self.assertRaisesRegex(ValueError, "Unexpected package source"):
            verify()
        del entries[optional]
        gui = self.qt / "lib/cmake/Qt6GuiPrivate"
        gui.rmdir()
        gui.symlink_to(self.sdl / "lib/cmake/SDL3", target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "Unexpected package source"):
            verify()
        entries["Qt6GuiPrivate_DIR"] = "Qt6GuiPrivate_DIR-NOTFOUND"
        with self.assertRaisesRegex(ValueError, "Unexpected package source"):
            verify()
        del entries["Qt6GuiPrivate_DIR"]
        with self.assertRaisesRegex(ValueError, "Missing required CMake packages: Qt6GuiPrivate_DIR"):
            verify()

    def test_rejects_newer_glibc_and_non_arm64_objects(self):
        with self.assertRaisesRegex(ValueError, "GLIBC_2.40"):
            self.verify_elf("AArch64", ["2.9", "2.40"])
        with self.assertRaisesRegex(ValueError, "not an AArch64 ELF"):
            self.verify_elf("Advanced Micro Devices X86-64", ["2.39"])

    def test_rejects_build_paths_and_relative_search_paths(self):
        for runpath in (str(self.root / "qt-ffmpeg/lib"), ":$ORIGIN/../lib", "$ORIGIN/../../app-build"):
            with self.subTest(runpath=runpath), self.assertRaisesRegex(ValueError, "unexpected runtime search path"):
                self.verify_elf("AArch64", ["2.39"], runpath)

    def test_rejects_unresolved_dependencies_and_sdk_symlink_escapes(self):
        with self.assertRaisesRegex(ValueError, "libQt6Core.so.6 => not found"):
            verify_linux_arm64.dependencies(self.binary, "libQt6Core.so.6 => not found\n")
        self.qt_lib.unlink()
        outside = self.root / "host-lib.so"
        outside.write_bytes(b"\x7fELF")
        self.qt_lib.symlink_to(outside)
        with self.assertRaisesRegex(ValueError, "ELF symlink leaves"):
            list(verify_linux_arm64.binaries_in(self.qt, ("lib",)))

    def test_rejects_system_qt_sdl_and_ffmpeg_and_wrong_ffmpeg_abi(self):
        for name, prefix in (("libQt6Core.so.6", self.qt), ("libSDL3.so.0", self.sdl),
                             ("libavcodec.so.61", self.qt)):
            with self.subTest(name=name):
                verify_linux_arm64.verify_dependency_origin(
                    self.binary, name, prefix / "lib" / name, self.app, self.qt, self.sdl)
                with self.assertRaisesRegex(ValueError, "resolved to unexpected"):
                    verify_linux_arm64.verify_dependency_origin(
                        self.binary, name, Path("/usr/lib/aarch64-linux-gnu") / name,
                        self.app, self.qt, self.sdl)
        with self.assertRaisesRegex(ValueError, "unexpected FFmpeg ABI"):
            verify_linux_arm64.verify_dependency_origin(
                self.binary, "libavcodec.so.63", self.qt / "lib/libavcodec.so.63",
                self.app, self.qt, self.sdl)


if __name__ == "__main__":
    unittest.main()
