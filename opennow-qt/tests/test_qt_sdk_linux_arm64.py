import importlib.util
import os
from pathlib import Path
import shutil
import tarfile
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]


def load_qualification_module(name):
    path = ROOT / "opennow-qt/packaging/qt-sdk" / f"{name}.py"
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


verify_linux_arm64 = load_qualification_module("verify_linux_arm64")
linux_arm64_sdk_cache = load_qualification_module("linux_arm64_sdk_cache")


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

    def test_relocatable_sdk_objects_get_architecture_check_without_ldd(self):
        with patch.object(verify_linux_arm64, "output",
                          return_value="  Type: REL (Relocatable file)\n  Machine: AArch64\n") as output:
            self.assertEqual(verify_linux_arm64.verify_elf(self.binary, (self.qt,)), ({}, ()))
            output.assert_called_once_with("readelf", "-W", "-h", "-V", self.binary)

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

    def test_sdk_only_audit_rejects_app_libraries_and_missing_package(self):
        with self.assertRaisesRegex(ValueError, "libopennow_streamer_ffi.so resolved to unexpected"):
            verify_linux_arm64.verify_dependency_origin(
                self.qt_lib, "libopennow_streamer_ffi.so", self.app / "lib/libopennow_streamer_ffi.so",
                None, self.qt, self.sdl)
        with self.assertRaisesRegex(ValueError, "missing SDK CMake package Qt6"):
            verify_linux_arm64.verify_sdk(self.qt, self.sdl, [])


class LinuxArm64SdkCacheTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.sdk = self.root / "sdk"
        self.qt = self.sdk / "qt"
        self.sdl = self.sdk / "sdl"
        self.qt.mkdir(parents=True)
        self.sdl.mkdir()
        self.qmake = self.qt / "qmake"
        self.qmake.write_bytes(b"installed qmake")
        self.qmake.chmod(0o755)
        self.link = self.qt / "qmake6"
        self.link.symlink_to("qmake")
        (self.sdl / "sdl3.pc").write_bytes(b"installed sdl")
        self.identity = self.root / "identity.json"
        self.identity.write_text("pinned patched sources and native Noble host")

    def test_exact_identity_and_installed_contents(self):
        linux_arm64_sdk_cache.record(self.sdk, self.identity)
        archive = self.root / "restored.tar"
        with tarfile.open(archive, "w") as tar:
            tar.add(self.sdk, arcname="sdk")
        shutil.rmtree(self.sdk)
        with tarfile.open(archive, "r") as tar:
            tar.extractall(self.root, filter="data")
        linux_arm64_sdk_cache.verify(self.sdk, self.identity)
        self.identity.write_text("different compiler, OS or build recipe")
        with self.assertRaisesRegex(ValueError, "Cached SDK identity"):
            linux_arm64_sdk_cache.verify(self.sdk, self.identity)

    def test_rejects_mutated_mode_bytes_and_unexpected_files(self):
        linux_arm64_sdk_cache.record(self.sdk, self.identity)
        self.qmake.chmod(0o644)
        with self.assertRaisesRegex(ValueError, "qt/qmake: SDK content"):
            linux_arm64_sdk_cache.verify(self.sdk, self.identity)
        self.qmake.chmod(0o755)
        self.qmake.write_bytes(b"wrong qmake")
        with self.assertRaisesRegex(ValueError, "qt/qmake: SDK content"):
            linux_arm64_sdk_cache.verify(self.sdk, self.identity)
        self.qmake.write_bytes(b"installed qmake")
        (self.qt / "untracked").touch()
        with self.assertRaisesRegex(ValueError, "qt/untracked: SDK content"):
            linux_arm64_sdk_cache.verify(self.sdk, self.identity)

    def test_rejects_missing_files_and_prefix_escapes(self):
        linux_arm64_sdk_cache.record(self.sdk, self.identity)
        self.link.unlink()
        with self.assertRaisesRegex(ValueError, "qt/qmake6: SDK content"):
            linux_arm64_sdk_cache.verify(self.sdk, self.identity)
        self.link.symlink_to(self.sdl / "sdl3.pc")
        with self.assertRaisesRegex(ValueError, "symlink leaves the selected qt SDK"):
            linux_arm64_sdk_cache.verify(self.sdk, self.identity)

    def test_sdk_identity_depends_on_sdk_recipe_and_toolchain_not_app(self):
        recipe = self.root / linux_arm64_sdk_cache.RECIPE_FILES[0]
        for name in linux_arm64_sdk_cache.RECIPE_FILES:
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(name)
        compiler = self.root / "gcc"
        compiler.write_text("gcc first build")
        with patch.dict(os.environ, {"CC": "gcc", "CXX": "g++", "LC_ALL": "C"}), \
             patch.object(linux_arm64_sdk_cache, "BUILD_TOOLS", ()), \
             patch.object(linux_arm64_sdk_cache.shutil, "which", return_value=str(compiler)), \
             patch.object(linux_arm64_sdk_cache, "command", return_value="installed\tlibstdc++6\t14"):
            original = linux_arm64_sdk_cache.sdk_identity(self.root, self.sdk)
            (self.root / "opennow.cpp").write_text("application only")
            self.assertEqual(original, linux_arm64_sdk_cache.sdk_identity(self.root, self.sdk))
            recipe.write_text("different configure flags")
            changed = linux_arm64_sdk_cache.sdk_identity(self.root, self.sdk)
            self.assertNotEqual(original["recipe"], changed["recipe"])
            compiler.write_text("gcc rebuilt with same --version output")
            rebuilt = linux_arm64_sdk_cache.sdk_identity(self.root, self.sdk)
            self.assertNotEqual(changed["tools"], rebuilt["tools"])
            self.assertNotEqual(rebuilt["prefix"], linux_arm64_sdk_cache.sdk_identity(
                self.root, self.root / "relocated-sdk")["prefix"])

    def test_no_separate_build_tree_or_symlink_manifest(self):
        (self.sdk / "qt-build").mkdir()
        with self.assertRaisesRegex(ValueError, "expected only the Qt and SDL installations"):
            linux_arm64_sdk_cache.record(self.sdk, self.identity)
        (self.sdk / "qt-build").rmdir()
        manifest = self.sdk / linux_arm64_sdk_cache.MANIFEST
        manifest.symlink_to(self.identity)
        with self.assertRaisesRegex(ValueError, "missing SDK manifest"):
            linux_arm64_sdk_cache.verify(self.sdk, self.identity)


if __name__ == "__main__":
    unittest.main()
