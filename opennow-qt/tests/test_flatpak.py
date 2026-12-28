import base64
import fnmatch
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import textwrap
import tomllib
import unittest
from unittest.mock import Mock, patch


ROOT = Path(__file__).resolve().parents[2]
PACKAGING = ROOT / "opennow-qt/packaging/flatpak"
SPEC = importlib.util.spec_from_file_location("prepare_sources", PACKAGING / "prepare_sources.py")
PREPARE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PREPARE)
sys.path.insert(0, str(ROOT / "opennow-qt/packaging"))
import verify_flatpak


class FlatpakTests(unittest.TestCase):
    def test_core_ad_report_identity_is_required_before_launching_flatpak(self):
        for supported in (False, True):
            with self.subTest(supported=supported):
                capabilities = [
                    "catalog.libraryPages.v1", "catalog.metadata.v1", "account.syncObservation.v1",
                    "catalog.languages.v1", "queue.servers.v1", "auth.accountPicker.v1",
                    "session.terminalCleanup.v1", "session.allocationSettlement.v1",
                    "account.mutations.scoped.v1", "catalog.storeLocal.v2",
                ]
                if supported:
                    capabilities.append("session.adReportIdentity.v1")
                hello = {"id":"package-core", "ok":True,
                         "result":{"protocolVersion":6, "capabilities":capabilities}}
                updater = {"id":"flatpak-updater", "ok":True, "result":{
                    "updateSource":"flatpak", "status":"unsupported", "canCheck":False,
                    "canDownload":False, "canInstall":False, "exitRequired":False}}
                core = Mock(stdin=io.StringIO(), stdout=io.StringIO(json.dumps(hello) + "\n" + json.dumps(updater) + "\n"))
                with patch.object(verify_flatpak, "verify_capabilities"), \
                        patch.object(verify_flatpak.subprocess, "run", return_value=subprocess.CompletedProcess(
                            [], 0, stdout=json.dumps({"id":"package-probe"}) + "\n")) as run, \
                        patch.object(verify_flatpak.subprocess, "Popen", return_value=core), \
                        patch.object(verify_flatpak.select, "select", return_value=([core.stdout], [], [])):
                    if supported:
                        verify_flatpak.verify_flatpak()
                    else:
                        with self.assertRaisesRegex(ValueError, "ad report identity"):
                            verify_flatpak.verify_flatpak()
                self.assertEqual(run.call_count, 3 if supported else 2)
                core.kill.assert_called_once_with()
                core.communicate.assert_called_once_with(timeout=5)

    def test_sticky_state_keeps_sdk_build_cache_and_app_on_one_filesystem(self):
        workflow = (ROOT / ".github/workflows/qt-flatpak.yml").read_text()
        mount = workflow.split("      - name: Mount Flatpak SDK and build state\n", 1)[1].split("      - name:", 1)[0]
        self.assertIn("uses: useblacksmith/stickydisk@3f6be1451e3cad893b778bc93495c80452a5da26", mount)
        self.assertIn("key: opennow-flatpak-v1-${{ inputs.arch }}-", mount)
        self.assertIn("          path: build/flatpak\n", mount)
        self.assertIn("github.event_name == 'push' || github.event_name == 'workflow_dispatch'", mount)
        self.assertIn("github.ref == 'refs/heads/dev' || github.ref == 'refs/heads/main'", mount)
        self.assertIn("FLATPAK_USER_DIR: ${{ github.workspace }}/build/flatpak/user", workflow)
        self.assertIn("CARGO_HOME: ${{ github.workspace }}/build/flatpak/cargo-home", workflow)
        self.assertLess(workflow.index("Mount Flatpak SDK and build state"), workflow.index("Install Flatpak tools and SDK"))
        self.assertIn("flatpak update --user --noninteractive -y", workflow)
        self.assertIn("--state-dir=build/flatpak/state --repo=build/flatpak/repo", workflow)
        self.assertIn("build/flatpak/app opennow-qt/packaging/flatpak/", workflow)
        self.assertIn("flatpak-builder --user --force-clean", workflow)
        self.assertNotIn("--disable-cache", workflow)

    def test_release_manifest_pins_version_and_public_key_without_changing_sources(self):
        public_key = base64.b64encode(bytes(range(32))).decode()
        original = (PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_bytes()
        for version in ("1.2.3", "1.2.3-nightly.123.2", "1.2.3-supporter.123.2"):
            with self.subTest(version=version), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                packaging = root / "opennow-qt/packaging/flatpak"
                packaging.mkdir(parents=True)
                template = packaging / "io.github.opencloudgaming.OpenNOW.json"
                template.write_bytes(original)
                destination = PREPARE.prepare_manifest(root, version, public_key)
                manifest = json.loads(destination.read_text())
                application = manifest["modules"][-1]
                self.assertEqual(application["config-opts"], [
                    "-DCMAKE_BUILD_TYPE=Release",
                    "-DBUILD_TESTING=OFF",
                    f"-DOPENNOW_BUILD_VERSION={version}",
                    f"-DOPENNOW_UPDATE_ED25519_PUBLIC_KEY={public_key}",
                ])
                self.assertEqual(destination.parent, template.parent)
                del application["config-opts"][2:]
                self.assertEqual(manifest, json.loads(original))
                self.assertEqual(template.read_bytes(), original)
                generated = destination.read_bytes()
                PREPARE.prepare_manifest(root, version, public_key)
                self.assertEqual(destination.read_bytes(), generated)

    def test_release_manifest_rejects_invalid_identity_before_writing(self):
        public_key = base64.b64encode(bytes(32)).decode()
        for version, key in (("01.2.3", public_key), ("1.2.3-nightly.0.1", public_key),
                             ("1.2.3\n", public_key), ("1.2.3", "invalid"),
                             ("1.2.3", base64.b64encode(bytes(31)).decode())):
            with self.subTest(version=version, key=key), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                with self.assertRaises(ValueError):
                    PREPARE.prepare_manifest(root, version, key)
                self.assertEqual(list(root.iterdir()), [])

    def test_release_workflows_require_both_flatpak_architectures_except_v107_candidate(self):
        for workflow, dependency, version in (
                ("qt-build.yml", "metadata", "needs.metadata.outputs.version"),
                ("qt-release-candidate.yml", "preflight", "inputs.version")):
            with self.subTest(workflow=workflow):
                contents = (ROOT / ".github/workflows" / workflow).read_text()
                inventory_header = "  artifact-inventory:\n" if workflow == "qt-build.yml" else "  inventory:\n"
                flatpak = contents.split("  flatpak:\n", 1)[1].split(inventory_header, 1)[0]
                self.assertIn(f"needs: {dependency}", flatpak)
                self.assertIn("arch: [x86_64, aarch64]", flatpak)
                self.assertIn("uses: ./.github/workflows/qt-flatpak.yml", flatpak)
                self.assertIn("version: ${{ " + version + " }}", flatpak)
                self.assertIn("update_public_key: ${{ inputs.update_public_key }}", flatpak)
                inventory = contents.split(inventory_header, 1)[1]
                self.assertIn(", flatpak]", inventory)
                self.assertNotIn("continue-on-error", flatpak + inventory)
                if workflow == "qt-release-candidate.yml":
                    self.assertIn("if: inputs.version != '1.0.7'", flatpak)
                    self.assertIn("inputs.version == '1.0.7' && needs.flatpak.result == 'skipped'", inventory)
                    self.assertIn("inputs.version != '1.0.7' && needs.flatpak.result == 'success'", inventory)
                    for job in ("preflight", "linux", "windows", "macos"):
                        self.assertIn(f"needs.{job}.result == 'success'", inventory)
        reusable = (ROOT / ".github/workflows/qt-flatpak.yml").read_text()
        self.assertIn("  workflow_call:\n", reusable)
        self.assertIn("  workflow_dispatch:\n", reusable)
        self.assertIn("ref: ${{ github.sha }}", reusable)
        self.assertNotIn("secrets.", reusable)
        self.assertIn("--version \"$RELEASE_VERSION\" --update-public-key \"$OPENNOW_UPDATE_PUBLIC_KEY\"", reusable)
        self.assertIn("name: opennow-qt-${{ steps.identity.outputs.version }}-linux-${{ steps.identity.outputs.package_arch }}-flatpak-unsigned", reusable)
        self.assertIn("path: ${{ steps.identity.outputs.bundle }}", reusable)
        self.assertLess(reusable.index("Install and verify the exported bundle"),
                        reusable.index("actions/upload-artifact"))

    def test_workflow_bundle_identity_matches_release_inventory_on_each_architecture(self):
        workflow = (ROOT / ".github/workflows/qt-flatpak.yml").read_text()
        step = workflow.split("      - name: Verify native build architecture\n", 1)[1]
        script = textwrap.dedent(step.split("        run: |\n", 1)[1].split("      - uses:", 1)[0])
        for arch, package_arch in (("x86_64", "x64"), ("aarch64", "arm64")):
            for version in ("1.2.3", "1.2.3-nightly.123.2", ""):
                with self.subTest(arch=arch, version=version), tempfile.TemporaryDirectory() as directory:
                    root = Path(directory)
                    uname = root / "uname"
                    uname.write_text('#!/bin/sh\nprintf "%s\\n" "$FLATPAK_ARCH"\n')
                    uname.chmod(0o700)
                    output = root / "output"
                    subprocess.run(["bash", "-euo", "pipefail", "-c", script], check=True, cwd=ROOT,
                                   env={**os.environ, "PATH": str(root) + os.pathsep + os.environ["PATH"],
                                        "FLATPAK_ARCH": arch, "RELEASE_VERSION": version,
                                        "GITHUB_RUN_NUMBER": "123", "GITHUB_RUN_ATTEMPT": "2",
                                        "GITHUB_OUTPUT": str(output)})
                    identity = dict(line.split("=", 1) for line in output.read_text().splitlines())
                    project = (ROOT / "opennow-qt/CMakeLists.txt").read_text()
                    resolved = version or project.split("project(OpenNOWQt VERSION ", 1)[1].split()[0]
                    self.assertEqual(identity, {
                        "version": resolved, "package_arch": package_arch,
                        "bundle": f"build/flatpak/OpenNOW-Qt-{resolved}-Linux-{package_arch}.flatpak",
                    })

    def test_every_architecture_uses_the_ffmpeg_release_the_request_patches_target(self):
        manifest = json.loads((PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_text())
        sources = manifest["modules"][-1]["sources"]
        archives = [source for source in sources if source.get("dest-filename") == "ffmpeg-source.tar"]
        self.assertEqual(len(archives), 1)
        archive = archives[0]
        self.assertNotIn("only-arches", archive)
        self.assertEqual(archive["url"], "https://ffmpeg.org/releases/ffmpeg-9.0.3.tar.xz")
        self.assertEqual(archive["sha256"], "ca9648b3add91f598ae8fecdddc18d8e58adc210efff22fd14a3ed39664aa7da")
        patches = ROOT / "native/opennow-streamer/vendor/ffmpeg-sys-next/patches/v4l2-request"
        self.assertTrue(sorted(patches.glob("*.patch")))

    def test_blood_sources_match_the_versions_the_other_builds_use(self):
        manifest = json.loads((PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_text())
        application = manifest["modules"][-1]
        sources = {(source["dest-filename"] if "dest-filename" in source else source.get("dest"),
                    *source.get("only-arches", [])): source for source in application["sources"]}
        blood = ROOT / "native/blood"
        action = (ROOT / ".github/actions/setup-blood/action.yml").read_text()
        versions = set(re.findall(r'BLOOD_VERSION: "([^"]+)"', action))
        self.assertEqual(len(versions), 1)
        version = versions.pop()
        for arch, name in (("x86_64", "x86_64"), ("aarch64", "arm64")):
            self.assertEqual(sources["blood-toolchain", arch]["url"],
                             "https://github.com/anomalyco/blood/releases/download/"
                             f"v{version}/blood-{version}-linux-{name}.tar.gz")
        lock = (blood / "package.lock").read_text()
        packages = sources["blood-packages",]
        self.assertEqual(set(re.findall(r'url: "([^"]+)"', lock)), {packages["url"]})
        self.assertEqual(set(re.findall(r'commit: "([^"]+)"', lock)), {packages["commit"]})
        self.assertEqual(set(re.findall(r'ref: "([^"]+)"', lock)), {f"refs/tags/{packages['tag']}"})
        self.assertEqual(packages["tag"], f"v{version}")
        openssl = (blood / "base/openssl/build.sh").read_text()
        self.assertIn(f"\nversion={sources['openssl-source.tar.gz',]['url'].split('openssl-')[-1][:-7]}\n", openssl)
        self.assertIn(f"\nsha256={sources['openssl-source.tar.gz',]['sha256']}\n", openssl)
        libraries = (blood / "platform/libraries/CMakeLists.txt").read_text()
        self.assertIn(f"SHA256={sources['openh264-source',]['sha256']} ", libraries)
        self.assertIn(f'"SDL {sources["sdl2-source",]["url"].split("SDL2-")[-1][:-7]}, or empty', libraries)
        environment = application["build-options"]["env"]
        self.assertEqual(environment["BLOOD_OFFLINE"], "1")
        for variable, source in (("BLOOD_PKG_OFFICIAL_REPO", "blood-packages"),
                                 ("OPENNOW_OPENSSL_ARCHIVE", "openssl-source.tar.gz"),
                                 ("OPENNOW_SDL2_SOURCE", "sdl2-source"),
                                 ("OPENNOW_OPENH264_SOURCE", "openh264-source")):
            self.assertEqual(environment[variable], f"/run/build/opennow/{source}")

    def test_every_downloaded_source_is_pinned(self):
        manifest = json.loads((PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_text())
        for module in manifest["modules"]:
            for source in module["sources"]:
                if "url" in source:
                    with self.subTest(url=source["url"]):
                        kind, length = ("commit", 40) if source["type"] == "git" else ("sha256", 64)
                        self.assertRegex(source[kind], rf"\A[0-9a-f]{{{length}}}\Z")

    def test_sdl3_uses_the_pinned_release_archive(self):
        manifest = json.loads((PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_text())
        sdl = next(module for module in manifest["modules"] if module["name"] == "sdl3")
        self.assertEqual(sdl["sources"], [{
            "type": "archive",
            "url": "https://github.com/libsdl-org/SDL/releases/download/release-3.2.30/SDL3-3.2.30.tar.gz",
            "sha256": "4c3b09330d866dc52eb65b66259a6684ad387252ca8c57901b3a2b534eb42e3d",
        }])

    def test_export_excludes_oversized_icons_and_preserves_supported_icons(self):
        manifest = json.loads((PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_text())
        cleanup = manifest.get("cleanup", [])
        for size in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
            path = f"/share/icons/hicolor/{size}x{size}/apps/{manifest['app-id']}.png"
            removed = any(fnmatch.fnmatch(path, pattern.rstrip("/") + "/*") for pattern in cleanup)
            self.assertEqual(removed, size > 512, path)

    def test_manifest_preserves_application_identity_and_offline_build(self):
        manifest = json.loads((PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_text())
        self.assertEqual(manifest["app-id"], "io.github.opencloudgaming.OpenNOW")
        self.assertEqual(manifest["command"], "opennow-qt")
        application = manifest["modules"][-1]
        self.assertEqual(application["build-options"]["env"]["CARGO_NET_OFFLINE"], "true")
        self.assertEqual(application["build-options"]["env"]["CARGO_HOME"], "/run/build/opennow/cargo")
        self.assertNotIn("--share=network", application["build-options"].get("build-args", []))
        self.assertTrue(any(source.get("dest") == "cargo" for source in application["sources"]))
        archive = application["sources"][-1]
        self.assertEqual(archive["dest-filename"], "ffmpeg-source.tar")
        self.assertEqual(application["build-options"]["env"]["OPENNOW_FFMPEG_ARCHIVE"],
                         "/run/build/opennow/ffmpeg-source.tar")
        self.assertEqual(len(archive["sha256"]), 64)

    def test_sandbox_supports_native_streaming_without_host_filesystem_access(self):
        manifest = json.loads((PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_text())
        permissions = set(manifest["finish-args"])
        self.assertTrue({"--share=network", "--device=all", "--socket=wayland",
                         "--socket=fallback-x11", "--socket=pulseaudio",
                         "--filesystem=xdg-run/pipewire-0",
                         "--filesystem=xdg-pictures/OpenNOW:create",
                         "--talk-name=org.freedesktop.secrets"}.issubset(permissions))
        self.assertFalse({"--filesystem=host", "--filesystem=home",
                          "--socket=session-bus", "--socket=system-bus"} & permissions)

    def test_platform_selection_ignores_host_qt_qpa_platform(self):
        manifest = json.loads((PACKAGING / "io.github.opencloudgaming.OpenNOW.json").read_text())
        self.assertIn("--env=QT_QPA_PLATFORM=wayland;xcb", manifest["finish-args"])

    def test_vendor_uses_both_lockfiles_and_sandbox_relative_sources(self):
        config = '[source.crates-io]\nreplace-with = "vendored-sources"\n' \
                 '[source.vendored-sources]\ndirectory = "vendor"\n'
        with tempfile.TemporaryDirectory() as directory, patch.object(PREPARE.subprocess, "run") as run:
            root = Path(directory)
            run.return_value = subprocess.CompletedProcess([], 0, stdout=config)
            PREPARE.vendor_sources(root)
            command = run.call_args.args[0]
            self.assertIn("--locked", command)
            self.assertIn(str(root / "native/opennow-core/Cargo.toml"), command)
            self.assertIn(str(root / "native/opennow-streamer/Cargo.toml"), command)
            generated = tomllib.loads((root / "build/flatpak/cargo/config.toml").read_text())
            self.assertEqual(generated["source"]["vendored-sources"]["directory"],
                             "/run/build/opennow/cargo/vendor")

    def test_vendor_failure_does_not_publish_configuration(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(PREPARE.subprocess, "run") as run:
            root = Path(directory)
            run.side_effect = subprocess.CalledProcessError(1, ["cargo", "vendor"])
            with self.assertRaises(subprocess.CalledProcessError):
                PREPARE.vendor_sources(root)
            self.assertFalse((root / "build/flatpak/cargo/config.toml").exists())

    def test_unexpected_cargo_config_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(PREPARE.subprocess, "run") as run:
            run.return_value = subprocess.CompletedProcess([], 0, stdout="")
            with self.assertRaises(ValueError):
                PREPARE.vendor_sources(Path(directory))


if __name__ == "__main__":
    unittest.main()
