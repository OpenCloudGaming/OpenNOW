from contextlib import redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "opennow-qt/packaging/qt-sdk"))
import macos_qualification as audit
import macos_sdk_cache as sdk_cache


def load_commands(*commands):
    return "\n".join(f"Load command {index}\n{command}" for index, command in enumerate(commands))


FLOOR = "      cmd LC_BUILD_VERSION\n  cmdsize 32\n platform macos\n    minos 13.0\n      sdk 15.5"


class MachOTest(unittest.TestCase):
    def test_parses_modern_floor_and_loads_without_confusing_sdk_or_segments(self):
        output = load_commands(
            "cmd LC_SEGMENT_64\ncmdsize 152\nSection\n sectname __text",
            FLOOR, "cmd LC_MAIN\nentryoff 123",
            "cmd LC_RPATH\npath @executable_path/../Frameworks (offset 12)",
            "cmd LC_LOAD_WEAK_DYLIB\nname /usr/lib/libSystem.B.dylib (offset 24)",
            "cmd LC_REEXPORT_DYLIB\nname @rpath/Some Framework (offset 24)",
            "cmd LC_LOAD_UPWARD_DYLIB\nname @loader_path/other.dylib (offset 24)",
        )
        binary = audit.parse_load_commands(output)
        self.assertEqual(binary.minimum, "13.0")
        self.assertTrue(binary.executable)
        self.assertEqual(binary.rpaths, ["@executable_path/../Frameworks"])
        self.assertEqual(binary.loads, ["/usr/lib/libSystem.B.dylib", "@rpath/Some Framework",
                                        "@loader_path/other.dylib"])

    def test_accepts_legacy_and_numeric_platform_forms(self):
        self.assertEqual(audit.parse_load_commands(
            load_commands("cmd LC_VERSION_MIN_MACOSX\nversion 10.15\nsdk 15.5")
        ).minimum, "10.15")
        self.assertEqual(audit.parse_load_commands(
            load_commands(FLOOR.replace("macos", "1").replace("13.0", "13.0.0"))
        ).minimum, "13.0.0")

    def test_rejects_invalid_deployment_metadata_or_dyld_override(self):
        for commands in [
            (), (FLOOR, FLOOR), (FLOOR.replace("macos", "iOS"),), (FLOOR.replace("13.0", "13.0.1"),),
            (FLOOR.replace("13.0", "14.0"),), (FLOOR.replace("13.0", "1.bad"),),
            (FLOOR, "cmd LC_ID_DYLIB\nname /opt/homebrew/lib/libavcodec.dylib (offset 24)"),
            (FLOOR, "cmd LC_DYLD_ENVIRONMENT\nname DYLD_LIBRARY_PATH=/tmp (offset 12)"),
            (FLOOR, "cmd LC_VERSION_MIN_IPHONEOS\nversion 13.0"),
        ]:
            with self.subTest(commands=commands), self.assertRaises(ValueError):
                audit.parse_load_commands(load_commands(*commands))


class BundleAuditTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.main = self.file("Contents/MacOS/OpenNOW")
        self.plugin = self.file("Contents/PlugIns/multimedia/plugin")
        self.codec = self.file("Contents/Frameworks/libavcodec.61.1.dylib")
        self.codec.with_name("libavcodec.61.dylib").symlink_to(self.codec.name)
        self.util = self.file("Contents/Frameworks/libavutil.59.dylib")
        self.images = {
            self.main: audit.MachO("13.0", True, ["@executable_path/../Frameworks"], [], None),
            self.plugin: audit.MachO("13.0", False, [], ["@rpath/libavcodec.61.dylib"], None),
            self.codec: audit.MachO("13.0", False, [], ["@loader_path/libavutil.59.dylib"], None),
            self.util: audit.MachO("13.0", False, [], ["/usr/lib/libSystem.B.dylib"], None),
        }

    def file(self, relative):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(bytes.fromhex("cffaedfe"))
        return path

    def walk(self):
        with redirect_stdout(StringIO()) as log:
            audit.audit_loads(self.root, self.images, self.main, [self.plugin])
        return log.getvalue()

    def test_resolves_dlopen_plugin_through_inherited_rpath_and_versioned_symlink(self):
        self.assertIn("libavcodec.61.dylib -> Contents/Frameworks/libavcodec.61.1.dylib", self.walk())

    def test_qml_plugins_may_be_local_or_symlinks_to_audited_plugin_images(self):
        qml = self.root / "Contents/Resources/qml"
        plugins = self.root / "Contents/PlugIns"
        local = self.file("Contents/Resources/qml/QtQuick/liblocal.dylib")
        self.images[local] = self.images[self.plugin]
        target = self.file("Contents/PlugIns/libquickplugin.dylib")
        self.images[target] = self.images[self.plugin]
        link = local.with_name(target.name)
        link.symlink_to(f"../../../PlugIns/{target.name}")
        self.assertEqual(audit.qml_plugin_images(self.root, self.images, qml, plugins), {local, target})
        link.unlink()
        link = local.with_name(self.util.name)
        link.symlink_to(f"../../../Frameworks/{self.util.name}")
        with self.assertRaisesRegex(ValueError, "QML plugin outside"):
            audit.qml_plugin_images(self.root, self.images, qml, plugins)

    @patch.object(subprocess, "run")
    @patch.object(audit, "read_mach_o")
    def test_normalize_removes_only_displaced_qt_qml_run_paths(self, read, run):
        plugin = self.file("Contents/PlugIns/libquickplugin.dylib")
        link = self.root / "Contents/Resources/qml/QtQuick" / plugin.name
        link.parent.mkdir(parents=True)
        link.symlink_to(f"../../../PlugIns/{plugin.name}")
        stale = "@loader_path/../../../lib"
        self.images[plugin] = audit.MachO("13.0", False,
                                        [stale, "@loader_path/../../lib", "/external/lib"], [], None)
        self.images[self.plugin].rpaths = [stale]
        read.return_value = self.images
        audit.normalize_qml_rpaths(self.root, "arm64")
        self.assertEqual([call.args[0] for call in run.call_args_list], [
            ["install_name_tool", "-delete_rpath", stale, plugin],
            ["codesign", "--force", "--sign", "-", plugin],
            ["codesign", "--force", "--sign", "-", "--preserve-metadata=identifier,entitlements", self.root],
        ])

    def test_rejects_unresolved_load_even_if_frameworks_contains_same_basename(self):
        self.images[self.plugin].loads = ["@loader_path/libavcodec.61.dylib"]
        with self.assertRaisesRegex(ValueError, "unresolved"):
            self.walk()

    def test_rejects_developer_roots_and_run_paths_even_without_loads(self):
        for load in ("/opt/homebrew/lib/libavcodec.61.dylib", "/usr/lib/../../tmp/not-a-system-lib",
                     "@loader_path/../../../../external.dylib", "@rpath/libmissing.dylib"):
            with self.subTest(load=load), self.assertRaises(ValueError):
                self.images[self.plugin].loads = [load]
                self.walk()
        self.images[self.main].rpaths = ["/Users/runner/Qt/lib"]
        with self.assertRaisesRegex(ValueError, "nonrelocatable"):
            self.walk()

    @patch.object(subprocess, "check_output")
    def test_rejects_extra_slice_even_if_native_slice_is_present(self, output):
        output.return_value = "arm64 x86_64\n"
        with self.assertRaisesRegex(ValueError, "Expected one arm64 slice"):
            audit.read_mach_o(self.root, "arm64")

    @patch.object(subprocess, "check_output")
    def test_inventory_reads_every_mach_o_without_following_symlinks(self, output):
        output.side_effect = lambda command, **_: (
            "arm64\n" if command[0] == "lipo" else load_commands(FLOOR)
        )
        self.assertEqual(set(audit.read_mach_o(self.root, "arm64")), set(self.images))
        self.assertEqual(output.call_count, 2 * len(self.images))

    def test_rejects_escaping_symlink_before_accessing_binary(self):
        (self.root / "000-escape").symlink_to("../external")
        with self.assertRaises(FileNotFoundError):
            audit.read_mach_o(self.root, "arm64")
        (self.root / "000-escape").unlink()
        (self.root / "000-escape").symlink_to("/")
        with self.assertRaisesRegex(ValueError, "Absolute symlink"):
            audit.read_mach_o(self.root, "arm64")
        (self.root / "000-escape").unlink()
        (self.root / "000-escape").symlink_to("..")
        with self.assertRaisesRegex(ValueError, "escapes"):
            audit.read_mach_o(self.root, "arm64")

    def test_rejects_newer_arch_specific_plist_floor(self):
        directory = self.root / "Something.app"
        directory.mkdir()
        with (directory / "Info.plist").open("wb") as file:
            plistlib.dump({"LSMinimumSystemVersionByArchitecture": {"arm64": "13.1"}}, file)
        (self.root / "Contents").rename(self.root / "Z-Contents")
        with self.assertRaisesRegex(ValueError, "exceeds 13.0"):
            audit.read_mach_o(self.root, "arm64")


class BuildContractTest(unittest.TestCase):
    def test_ffmpeg_cache_requires_every_component_and_its_headers_inside_private_prefix(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            prefix = root / "ffmpeg"
            includes = prefix / "include"
            libs = prefix / "lib"
            includes.mkdir(parents=True)
            libs.mkdir()
            cache = root / "CMakeCache.txt"
            entries = []
            for name in audit.FFMPEG_LIBS:
                dylib = libs / f"lib{name}.dylib"
                dylib.touch()
                entries.extend([f"{name.upper()}_INCLUDE_DIR:PATH={includes}",
                                f"{name.upper()}_LIBRARY:FILEPATH={dylib}"])
            cache.write_text("\n".join(entries))
            with redirect_stdout(StringIO()):
                audit.verify_ffmpeg_cache(cache, prefix)
            outside = root / "external.dylib"
            outside.touch()
            (libs / "libswscale.dylib").unlink()
            (libs / "libswscale.dylib").symlink_to(outside)
            with redirect_stdout(StringIO()), self.assertRaisesRegex(ValueError, "escapes"):
                audit.verify_ffmpeg_cache(cache, prefix)

    def test_workflow_uses_distinct_native_runners_without_release_credentials(self):
        workflow = (ROOT / ".github/workflows/qt-sdk-macos-qualification.yml").read_text()
        self.assertIn("arch: arm64\n            runner: blacksmith-6vcpu-macos-15", workflow)
        self.assertIn("arch: x86_64\n            runner: macos-15-intel", workflow)
        self.assertIn("contents: read", workflow)
        self.assertNotIn("secrets.", workflow)
        self.assertNotIn("install-qt-action", workflow)

    def test_workflow_only_restores_exact_matches_and_saves_before_package_work(self):
        workflow = (ROOT / ".github/workflows/qt-sdk-macos-qualification.yml").read_text()
        lookup, restore, sdk, save, app = (
            workflow.index(f"- name: {name}") for name in (
                "Look up the exact qualification SDK", "Restore the exact qualification SDK",
                "Build or reverify the relocated Qt and SDL SDK", "Save the verified qualification SDK",
                "Build and verify the relocated OpenNOW packages",
            )
        )
        self.assertLess(lookup, restore)
        self.assertLess(restore, sdk)
        self.assertLess(sdk, save)
        self.assertLess(save, app)
        self.assertIn("lookup-only: true", workflow[lookup:restore])
        self.assertIn("steps.sdk-lookup.outputs.cache-hit == 'true'", workflow[restore:sdk])
        self.assertIn("steps.sdk-restore.outputs.cache-hit", workflow[sdk:save])
        self.assertIn("steps.sdk-restore.outputs.cache-hit != 'true'", workflow[save:app])
        self.assertIn("uses: actions/cache/save@v4", workflow[save:app])
        self.assertNotIn("restore-keys", workflow)
        self.assertEqual(workflow.count("path: ${{ runner.temp }}/opennow-qt-sdk-qualification/sdk-cache"), 3)
        self.assertEqual(workflow.count("key: ${{ steps.sdk-identity.outputs.key }}"), 3)

    def test_app_cache_rejects_one_preinstalled_qt_tool_package(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            sdk = root / "qt"
            sdl = root / "sdl"
            outside = root / "system-qt"
            for path in (sdk, sdl, outside):
                path.mkdir()
            cache = root / "CMakeCache.txt"
            entries = [
                f"Qt6{component}_DIR:PATH={sdk}"
                for component in ("", "Core", "Gui", "Quick", "Multimedia")
            ]
            entries.append(f"SDL3_DIR:PATH={sdl}")
            cache.write_text("\n".join(entries))
            with redirect_stdout(StringIO()):
                audit.verify_app_cache(cache, sdk, sdl)
            entries.append(f"Qt6QmlTools_DIR:PATH={outside}")
            cache.write_text("\n".join(entries))
            with redirect_stdout(StringIO()), self.assertRaisesRegex(ValueError, "escapes"):
                audit.verify_app_cache(cache, sdk, sdl)

    def test_runner_rejects_mismatching_target_before_creating_work(self):
        script = ROOT / ".github/scripts/qualify-macos-qt-sdk.sh"
        with tempfile.TemporaryDirectory() as temporary:
            target = Path(temporary) / "not-created"
            result = subprocess.run(
                ["bash", script, target], text=True, capture_output=True,
                env={"PATH": "/usr/bin:/bin", "OPENNOW_MACOS_ARCH": "arm64",
                     "OPENNOW_RUST_TARGET": "x86_64-apple-darwin"},
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("Invalid macOS architecture and Rust target", result.stderr)
            self.assertFalse(target.exists())

    def test_runner_rejects_rosetta_even_with_expected_intel_uname(self):
        script = ROOT / ".github/scripts/qualify-macos-qt-sdk.sh"
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for name, body in (
                ("uname", 'case "$1" in -s) echo Darwin;; -m) echo x86_64;; esac'),
                ("sysctl", "echo 1"),
            ):
                stub = root / name
                stub.write_text(f"#!/bin/sh\n{body}\n")
                stub.chmod(0o755)
            target = root / "not-created"
            result = subprocess.run(
                ["bash", script, target], text=True, capture_output=True,
                env={"PATH": f"{root}:/usr/bin:/bin", "OPENNOW_MACOS_ARCH": "x86_64",
                     "OPENNOW_RUST_TARGET": "x86_64-apple-darwin"},
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("requires a native x86_64 macOS host", result.stderr)
            self.assertFalse(target.exists())


class SdkCacheTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.cache = self.root / "sdk-cache"
        self.cache.mkdir()
        self.qt = self.cache / "qt-relocated"
        self.sdl = self.cache / "sdl"
        self.qt.mkdir()
        self.sdl.mkdir()
        self.qtpaths = self.qt / "qtpaths"
        self.qtpaths.write_bytes(b"Qt tool")
        self.qtpaths.chmod(0o755)
        (self.qt / "qtpaths-link").symlink_to("qtpaths")
        (self.sdl / "libSDL3.0.dylib").write_bytes(b"SDL dylib")
        self.tools = {"host": "arm64", "target": "arm64", "deployment": "13.0",
                      "cc": "/Xcode/clang", "sdk_path": "/Xcode/MacOSX15.5.sdk", "sdk_build": "24F74"}
        self.flags = ["-DCMAKE_OSX_ARCHITECTURES=arm64"]
        self.inputs = sdk_cache.identity(ROOT, self.tools, self.flags)

    def test_fingerprint_changes_with_native_tools_flags_and_every_pinned_recipe(self):
        key = sdk_cache.cache_key(self.inputs)
        self.assertIn("-arm64-", key)
        for field, value in (("host", "x86_64"), ("deployment", "14.0"), ("cc", "/other/clang"),
                             ("sdk_path", "/other/MacOSX.sdk"), ("sdk_build", "different")):
            with self.subTest(field=field):
                self.assertNotEqual(key, sdk_cache.cache_key(
                    sdk_cache.identity(ROOT, {**self.tools, field: value}, self.flags)))
        self.assertNotEqual(key, sdk_cache.cache_key(
            sdk_cache.identity(ROOT, self.tools, [*self.flags, "-DCMAKE_CXX_FLAGS=-O1"])))

        repo = self.root / "repo"
        for name in sdk_cache.SDK_INPUTS:
            path = repo / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes((ROOT / name).read_bytes())
        for unrelated in ("opennow-qt/packaging/qt-sdk/macos_qualification.py",
                          ".github/scripts/qualify-macos-qt-sdk.sh", "opennow-qt/CMakeLists.txt"):
            path = repo / unrelated
            path.write_text("app or audit-only changes")
        self.assertEqual(key, sdk_cache.cache_key(sdk_cache.identity(repo, self.tools, self.flags)))
        for name in sdk_cache.SDK_INPUTS:
            path = repo / name
            original = path.read_bytes()
            path.write_bytes(original + b"\n")
            with self.subTest(recipe=name):
                self.assertNotEqual(key, sdk_cache.cache_key(sdk_cache.identity(repo, self.tools, self.flags)))
            path.write_bytes(original)

    def test_relocated_record_keeps_builder_provenance_and_rejects_other_inputs(self):
        original = sdk_cache.record(self.cache, self.inputs, "a" * 40, "b" * 40)
        relocated = self.cache.rename(self.root / "restored-sdk")
        self.assertEqual(sdk_cache.verify(relocated, self.inputs), original)
        self.assertEqual(original["build_commit"], "a" * 40)
        self.assertEqual(original["build_tree"], "b" * 40)
        with self.assertRaisesRegex(ValueError, "does not match the selected build inputs"):
            sdk_cache.verify(relocated, {**self.inputs, "cmake_flags": []})

    def test_rejects_missing_manifest_and_mutated_content_or_mode(self):
        with self.assertRaises(FileNotFoundError):
            sdk_cache.verify(self.cache, self.inputs)
        sdk_cache.record(self.cache, self.inputs, "a" * 40, "b" * 40)
        self.qtpaths.chmod(0o644)
        with self.assertRaisesRegex(ValueError, "inventory does not match"):
            sdk_cache.verify(self.cache, self.inputs)
        self.qtpaths.chmod(0o755)
        self.qtpaths.write_bytes(b"other tool")
        with self.assertRaisesRegex(ValueError, "inventory does not match"):
            sdk_cache.verify(self.cache, self.inputs)

    def test_rejects_escaped_symlink_roots_prefixes_and_manifests(self):
        escaped = self.qt / "escape"
        escaped.symlink_to("../sdl/libSDL3.0.dylib")
        with self.assertRaisesRegex(ValueError, "escaping symlink"):
            sdk_cache.record(self.cache, self.inputs, "a" * 40, "b" * 40)
        escaped.unlink()
        original = sdk_cache.record(self.cache, self.inputs, "a" * 40, "b" * 40)
        link = self.root / "link"
        link.symlink_to(self.cache, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "root must be a real directory"):
            sdk_cache.verify(link, self.inputs)
        provenance = self.cache / "provenance.json"
        provenance.unlink()
        external = self.root / "external-provenance.json"
        external.write_text(json.dumps(original))
        provenance.symlink_to(external)
        with self.assertRaisesRegex(ValueError, "Invalid SDK cache provenance"):
            sdk_cache.verify(self.cache, self.inputs)
        provenance.unlink()
        provenance.write_text(json.dumps(original))
        relocated_qt = self.qt.rename(self.root / "external-qt")
        self.qt.symlink_to(relocated_qt, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "prefix must be a real directory"):
            sdk_cache.verify(self.cache, self.inputs)

    def test_rejects_unexpected_top_level_entry(self):
        (self.cache / "workspace").mkdir()
        with self.assertRaisesRegex(ValueError, "Unexpected SDK cache layout"):
            sdk_cache.record(self.cache, self.inputs, "a" * 40, "b" * 40)

    def test_allows_qt_tool_aliases_but_rejects_hardlinks_leaving_the_prefix(self):
        (self.qt / "qtpaths6").hardlink_to(self.qtpaths)
        provenance = sdk_cache.record(self.cache, self.inputs, "a" * 40, "b" * 40)
        self.assertEqual(sdk_cache.verify(self.cache, self.inputs), provenance)
        (self.root / "external").hardlink_to(self.qtpaths)
        with self.assertRaisesRegex(ValueError, "hard link leaving"):
            sdk_cache.verify(self.cache, self.inputs)
        (self.root / "external").unlink()
        (self.sdl / "cross-prefix").hardlink_to(self.qtpaths)
        with self.assertRaisesRegex(ValueError, "hard link leaving"):
            sdk_cache.verify(self.cache, self.inputs)

    @unittest.skipUnless(hasattr(os, "mkfifo"), "requires POSIX special files")
    def test_rejects_special_files(self):
        os.mkfifo(self.qt / "fifo")
        with self.assertRaisesRegex(ValueError, "special file"):
            sdk_cache.record(self.cache, self.inputs, "a" * 40, "b" * 40)


if __name__ == "__main__":
    unittest.main()
