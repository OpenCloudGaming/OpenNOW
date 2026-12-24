from pathlib import Path
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from unittest import mock


ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github/workflows"
LINUX_RELEASE = ROOT / ".github/actions/linux-release-build/action.yml"
WINDOWS_RELEASE = ROOT / ".github/actions/windows-release-build/action.yml"


def jobs(workflow):
    sections = re.split(r"^  ([a-z][a-z0-9-]*):\n", workflow.split("jobs:\n", 1)[1], flags=re.MULTILINE)
    return dict(zip(sections[1::2], sections[2::2]))


def mac_service():
    specification = importlib.util.spec_from_file_location("serve", ROOT / ".github/mac-runner/serve.py")
    service = importlib.util.module_from_spec(specification)
    specification.loader.exec_module(service)
    return service


def release_steps(action):
    # The release builds are shared actions; indent them like the steps of a job.
    return action.read_text().replace("\n", "\n  ").replace("inputs.arch", "matrix.arch")


class CIWorkflowTest(unittest.TestCase):
    def test_main_is_the_only_push_and_pull_request_branch(self):
        ci = (WORKFLOWS / "qt-ci.yml").read_text()
        pull = ci.split("  pull_request:\n", 1)[1].split("  push:\n", 1)[0]
        push = ci.split("  push:\n", 1)[1].split("\nconcurrency:", 1)[0]
        # main requires these checks, so every pull request has to start them.
        self.assertEqual(pull, "    branches:\n      - main\n")
        self.assertIn("    branches:\n      - main\n    paths:\n", push)
        self.assertNotIn("pull_request_target:", ci)

    def test_linux_appimages_deploy_wayland_platform_and_shell_plugins(self):
        for name in ("qt-build.yml", "qt-release-candidate.yml"):
            with self.subTest(workflow=name):
                workflow = (WORKFLOWS / name).read_text()
                self.assertIn("uses: ./.github/actions/linux-package", workflow)
                workflow += (ROOT / ".github/actions/linux-package/action.yml").read_text()
                if name == "qt-release-candidate.yml":
                    workflow = LINUX_RELEASE.read_text() + workflow
                self.assertIn("qtwaylandcompositor", workflow)
                self.assertIn("EXTRA_QT_MODULES: waylandcompositor", workflow)
                deploy = workflow.index("--plugin qt")
                self.assertIn('"$QT_ROOT_DIR/bin/qmake" -query QT_INSTALL_PLUGINS', workflow[:deploy])
                self.assertIn("SelectLinuxWaylandPlugins.cmake", workflow[:deploy])
                self.assertIn('EXTRA_PLATFORM_PLUGINS=$(cat "$platform_plugins_file")', workflow[:deploy])
                self.assertIn('-DOPENNOW_PLUGINS_DIR=$PWD/build/AppDir/usr/plugins', workflow[deploy:])
                self.assertIn("SelectLinuxWaylandPlugins.cmake", workflow[deploy:])

    def test_automatic_events_run_checks_without_packages(self):
        ci = (WORKFLOWS / "qt-ci.yml").read_text()
        entries = jobs(ci)
        self.assertEqual(set(entries), {"preflight", "changes", "contracts", "checks", "checks-linux",
                                        "checks-macos", "required", "release-cache", "build"})
        self.assertIn("uses: ./.github/workflows/qt-checks.yml", entries["contracts"])
        self.assertIn("    if: github.event_name == 'workflow_dispatch'\n", entries["build"])
        self.assertIn("    needs: [contracts, preflight]\n", entries["build"])
        self.assertIn("uses: ./.github/workflows/qt-build.yml", entries["build"])
        self.assertIn("    if: github.event_name == 'push' && github.ref == 'refs/heads/main'\n", entries["release-cache"])
        self.assertNotIn("upload-artifact", entries["release-cache"])
        self.assertIn("  pull_request:\n", ci)
        self.assertIn("  push:\n", ci)
        self.assertEqual(ci.count('      - ".github/workflows/qt-checks.yml"'), 1)

    def test_manual_packages_cannot_bypass_dispatch_gate(self):
        entries = jobs((WORKFLOWS / "qt-build.yml").read_text())
        self.assertEqual(set(entries), {"metadata", "linux-arm64-cross", "packages", "flatpak", "artifact-inventory"})
        self.assertIn("    if: github.event_name == 'workflow_dispatch'\n", entries["metadata"])
        self.assertIn("    needs: metadata\n", entries["linux-arm64-cross"])
        self.assertIn("    if: inputs.linux_arm64_host == 'x64'\n", entries["linux-arm64-cross"])
        self.assertIn("    needs: metadata\n", entries["packages"])
        self.assertNotIn("always()", entries["packages"])
        self.assertIn("    needs: metadata\n", entries["flatpak"])
        self.assertIn("    needs: [metadata, packages, flatpak]\n", entries["artifact-inventory"])
        self.assertIn("        if: inputs.upload_complete\n", entries["artifact-inventory"])

    def test_all_platforms_share_one_packaging_matrix(self):
        entries = jobs((WORKFLOWS / "qt-build.yml").read_text())
        labels = re.findall(r"^          - label: (.+)$", entries["packages"], re.MULTILINE)
        self.assertCountEqual(labels, ["linux-x64", "linux-arm64", "windows-x64", "macos-arm64"])
        self.assertIn("name: Package ${{ matrix.label }}", entries["packages"])
        self.assertIn("Create Linux AppImage", entries["packages"])
        self.assertIn("Test relocated bundle without development libraries", entries["packages"])

    def test_pull_requests_test_every_released_platform_and_main_only_compiles(self):
        entries = jobs((WORKFLOWS / "qt-ci.yml").read_text())
        checks, linux = entries["checks"], entries["checks-linux"]
        self.assertCountEqual(re.findall(r"^          - label: (.+)$", checks, re.MULTILINE), ["windows-x64"])
        self.assertIn("      fail-fast: false\n", checks)
        self.assertIn("uses: ./.github/actions/qt-unit-tests", checks)
        self.assertIn("          test: ${{ github.event_name != 'push' }}\n", checks)
        self.assertIn("    name: linux-x64\n", linux)
        self.assertIn("uses: ./.github/actions/linux-release-build", linux)
        self.assertIn("          test: ${{ github.event_name == 'push' && 'build' || 'true' }}\n", linux)
        for job in (checks, linux):
            self.assertIn("    if: ${{ !cancelled() && (github.event_name == 'push' || needs.changes.outputs.desktop == 'true') }}\n", job)
            self.assertNotIn("continue-on-error", job)
        for name in ("changes", "contracts"):
            self.assertIn("    if: github.event_name != 'push'\n", entries[name])

    def test_releases_do_not_repeat_tests(self):
        release = (WORKFLOWS / "qt-release.yml").read_text()
        candidate = (WORKFLOWS / "qt-release-candidate.yml").read_text()
        self.assertEqual(set(jobs(release)), {"preflight", "candidate", "publish"})
        for source in (release, candidate):
            for test in ("cargo test", "ctest", "unittest", "qt-unit-tests", 'test: "'):
                self.assertNotIn(test, source)
        self.assertIn("-DBUILD_TESTING=OFF", jobs(candidate)["macos"])

    def test_linux_and_windows_checks_match_four_core_hosted_runners(self):
        entries = jobs((WORKFLOWS / "qt-ci.yml").read_text())
        checks = entries["checks"]
        entry = checks.split("          - label: windows-x64\n", 1)[1].split("          - label:", 1)[0]
        self.assertIn("            os: windows-2022\n", entry)
        self.assertIn('            parallel: "4"\n', entry)
        self.assertIn("    runs-on: ubuntu-24.04\n", entries["checks-linux"])
        self.assertNotIn("CARGO_BUILD_JOBS:", checks)
        action = (ROOT / ".github/actions/qt-unit-tests/action.yml").read_text()
        self.assertNotIn("CARGO_BUILD_JOBS:", action.split("    - name: Lint Rust", 1)[0])
        for step in ("Lint Rust", "Test Rust"):
            entry = action.split(f"    - name: {step}\n", 1)[1].split("    - name:", 1)[0]
            self.assertIn("CARGO_BUILD_JOBS: ${{ inputs.parallel }}", entry)
        self.assertIn("parallel: ${{ matrix.parallel }}", checks)

    def test_linux_and_windows_packages_use_four_core_build_parallelism(self):
        packages = jobs((WORKFLOWS / "qt-build.yml").read_text())["packages"]
        for label, runner in (("linux-x64", "ubuntu-24.04"), ("linux-arm64", "ubuntu-24.04-arm"),
                              ("windows-x64", "windows-2022")):
            with self.subTest(label=label):
                entry = packages.split(f"          - label: {label}\n", 1)[1].split("          - label:", 1)[0]
                self.assertIn(f"            os: {runner}\n", entry)
                self.assertIn("            build-parallel: 4\n", entry)

    def test_manual_packages_overlap_checks_without_bypassing_publication_gates(self):
        entries = jobs((WORKFLOWS / "qt-ci.yml").read_text())
        self.assertIn("    needs: [contracts, preflight]\n", entries["build"])
        self.assertIn("    if: github.event_name == 'workflow_dispatch'\n", entries["build"])
        self.assertNotIn("always()", entries["build"])
        self.assertNotIn("continue-on-error", entries["checks"])
        self.assertNotIn("continue-on-error", entries["build"])

    def test_the_required_check_passes_only_when_every_needed_check_passed(self):
        required = jobs((WORKFLOWS / "qt-ci.yml").read_text())["required"]
        self.assertIn("    name: Pull request checks\n", required)
        # A skipped required check counts as passed on GitHub, so this one must always run.
        self.assertIn("    if: always() && github.event_name == 'pull_request'\n", required)
        self.assertIn("    needs: [changes, contracts, checks, checks-linux, checks-macos]\n", required)
        script = textwrap.dedent(required.split("        run: |\n", 1)[1])
        for shared, desktop, platforms, passes in (
                ("success success", "true", "success success success", True),
                ("success success", "false", "skipped skipped skipped", True),
                ("success success", "true", "success success skipped", False),
                ("success success", "true", "success success failure", False),
                ("success success", "true", "cancelled success success", False),
                ("success failure", "true", "success success success", False),
                ("failure success", "", "skipped skipped skipped", False),
                ("success success", "", "skipped skipped skipped", False)):
            with self.subTest(shared=shared, desktop=desktop, platforms=platforms):
                process = subprocess.run(["bash", "-e", "-c", script], capture_output=True, env={
                    **os.environ, "SHARED": shared, "DESKTOP": desktop, "PLATFORMS": platforms})
                self.assertEqual(process.returncode == 0, passes)

    def test_only_documentation_and_ios_changes_skip_the_platform_checks(self):
        changes = jobs((WORKFLOWS / "qt-ci.yml").read_text())["changes"]
        self.assertIn("          fetch-depth: 2\n", changes)
        script = textwrap.dedent(changes.split("        run: |\n", 1)[1])
        for files, event, desktop in (
                (["docs/ci.md", "README.md", "ios/App/View.swift"], "pull_request", "false"),
                (["docs/ci.md", "native/opennow-core/src/main.rs"], "pull_request", "true"),
                (["opennow-qt/README.md"], "pull_request", "true"),
                ([".github/workflows/qt-ci.yml"], "pull_request", "true"),
                (["docs/ci.md"], "workflow_dispatch", "true")):
            with self.subTest(files=files, event=event), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)

                def git(*args):
                    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
                                   cwd=root, check=True, capture_output=True)

                git("init", "-q")
                git("commit", "-q", "--allow-empty", "-m", "base")
                for name in files:
                    (root / name).parent.mkdir(parents=True, exist_ok=True)
                    (root / name).write_text("changed")
                git("add", ".")
                git("commit", "-q", "-m", "change")
                output = root / "output"
                subprocess.run(["bash", "-e", "-c", script], cwd=root, check=True, env={
                    **os.environ, "EVENT_NAME": event, "GITHUB_OUTPUT": str(output)})
                self.assertEqual(output.read_text(), f"desktop={desktop}\n")

    def test_checks_compile_tests_without_packaging_or_runtime_targets(self):
        contracts = (WORKFLOWS / "qt-checks.yml").read_text()
        checks = (ROOT / ".github/actions/qt-unit-tests/action.yml").read_text()
        entries = jobs(contracts)
        self.assertEqual(set(entries), {"contracts"})
        self.assertIn("runs-on: ubuntu-24.04\n", entries["contracts"])
        runner = (ROOT / ".github/scripts/run-native-checks.py").read_text()
        for forbidden in ("matrix:", "cpack ", "linuxdeploy", "--release",
                          "uses: ./.github/workflows/qt-build.yml"):
            self.assertNotIn(forbidden, checks)
        self.assertIn('"--target", "opennow-ci-unit-tests"', runner)
        self.assertIn('"--no-tests=error"', runner)
        self.assertIn('"-L", "ci-unit", "--output-junit", "qt-unit-tests.xml"', runner)
        self.assertIn('"LastTestsFailed.log", "LastTest.log"', runner)
        self.assertIn('["cargo", "clippy", *core, "--all-targets", "--", "-D", "warnings"]', runner)
        self.assertIn('["cargo", "clippy", *streamer, "--workspace", "--all-targets", "--", "-D", "warnings"]', runner)
        self.assertIn('["cargo", "test", *core]', runner)
        self.assertIn('["cargo", "test", *streamer, "--workspace"]', runner)
        self.assertIn('"--locked", "--manifest-path", "native/opennow-core/Cargo.toml"', runner)
        self.assertIn('"--locked", "--manifest-path", "native/opennow-streamer/Cargo.toml"', runner)
        self.assertIn('tasks[-1].extend(["--parallel", str(jobs)])', runner)
        self.assertIn('name: native-check-diagnostics-${{ inputs.label }}', checks)
        self.assertNotIn("build/qt-packages", checks)
        for phase in ("lint", "build", "test"):
            self.assertIn(f'run-native-checks.py {phase} --parallel "$CARGO_BUILD_JOBS"', checks)
        for setup in ("name: Install Qt", "name: Build and cache SDL3 test dependency", "name: Cache complete Rust build state"):
            self.assertLess(checks.index(setup), checks.index("    - name: Lint Rust"))
        self.assertIn('"$QT_ROOT_DIR/bin/qmlformat"', checks)
        self.assertNotIn("ensure-windows-test-desktop.ps1", checks)
        self.assertIn("ensure-windows-media-foundation.ps1", checks)
        cmake = (ROOT / "opennow-qt/cmake/Tests.cmake").read_text()
        targets = re.search(r"set\(OPENNOW_CI_UNIT_TEST_TARGETS\s+(.*?)\)", cmake, re.DOTALL)[1].split()
        self.assertEqual(len(targets), 46)
        self.assertEqual(len(set(targets)), 46)
        self.assertIn("opennow-controllermapping-tests", targets)
        self.assertIn("opennow-steaminput-tests", targets)
        self.assertIn("opennow-steamlayoutlibrary-tests", targets)
        self.assertIn("opennow-steamlayoutsearch-tests", targets)
        self.assertIn("opennow-framegenerationbenchmark-tests", targets)
        self.assertIn("opennow-flyhighpolicy-tests", targets)
        self.assertIn("opennow-windowsmoveloop-tests", targets)
        self.assertIn("opennow-generichidinput-tests", targets)
        self.assertIn("opennow-windowtheme-tests", targets)
        self.assertIn("opennow-updatefailure-tests", targets)
        self.assertIn('add_test(NAME opennow-updatefailure-tests COMMAND opennow-updatefailure-tests', cmake)
        self.assertIn('-input "${CMAKE_CURRENT_SOURCE_DIR}/tests/qml-updater"', cmake)
        self.assertIn("opennow-applicationicons-tests", targets)
        self.assertIn("opennow-streampresenttimings-tests", targets)
        self.assertIn("opennow-streampresentation-tests", targets)
        self.assertIn("opennow-streampresentationfeedback-tests", targets)
        self.assertIn("opennow-senderpacing-tests", targets)
        self.assertIn("opennow-fsrupscaler-tests", targets)
        self.assertRegex(cmake, r'if\(WIN32 OR CMAKE_SYSTEM_NAME STREQUAL "Linux"\)\s+'
                         r'set_tests_properties\(opennow-frameinterpolator-tests opennow-fsrupscaler-tests\s+'
                         r'PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen"\)')
        self.assertIn("opennow-tenbitwarning-tests", targets)
        self.assertIn("opennow-consoleactions-tests", targets)
        self.assertIn("opennow-controllernavigation-tests", targets)
        self.assertIn("opennow-graphicsdevices-tests", targets)
        self.assertIn("opennow-consolelayout-tests", targets)
        self.assertIn("opennow-consolecontrols-tests", targets)
        self.assertIn("opennow-consolelaunch-tests", targets)
        self.assertIn("opennow-consolelaunchinput-tests", targets)
        self.assertIn("opennow-macawdl-tests", targets)
        self.assertIn("opennow-controllericons-tests", targets)
        self.assertIn("opennow-streamtoasts-tests", targets)
        self.assertIn("opennow-waylandhdroutput-tests", targets)
        self.assertIn("opennow-queueselector-tests", targets)
        for forbidden in ("opennow-qt", "opennow-streamvideo-tests", "opennow-nativestreamruntime-tests",
                          "opennow-nativeframegeneration-tests", "opennow-linuxvulkangraphics-tests"):
            self.assertNotIn(forbidden, targets)
        self.assertIn("add_custom_target(opennow-ci-unit-tests DEPENDS ${OPENNOW_CI_UNIT_TEST_TARGETS})", cmake)
        self.assertIn('set_tests_properties(${OPENNOW_CI_UNIT_TEST_TARGETS} PROPERTIES LABELS "ci-unit")', cmake)
        self.assertIn('ENVIRONMENT "QT_QPA_PLATFORM=cocoa" RUN_SERIAL TRUE TIMEOUT 30 LABELS "interactive-desktop"', cmake)

    def test_windows_move_loop_regression_runs_in_the_unit_lane_without_a_desktop(self):
        cmake = (ROOT / "opennow-qt/cmake/Tests.cmake").read_text()
        targets = re.search(r"set\(OPENNOW_CI_UNIT_TEST_TARGETS\s+(.*?)\)", cmake, re.DOTALL)[1].split()
        self.assertIn("opennow-windowsmoveloop-tests", targets)
        registration = cmake.split("qt_add_executable(opennow-windowsmoveloop-tests", 1)[1]
        registration = registration.split("qt_add_executable(opennow-waylandpointer-tests", 1)[0]
        self.assertIn("tests/tst_windowswindowmoveloop.cpp", registration)
        self.assertIn("opennow-platform-input Qt6::Test", registration)
        self.assertIn("add_test(NAME opennow-windowsmoveloop-tests COMMAND opennow-windowsmoveloop-tests", registration)
        self.assertIn('Testing/Temporary/windows-move-loop-results.xml,junitxml', registration)
        self.assertRegex(registration, r'if\(WIN32\)\s+'
                         r'add_test\(NAME opennow-windowsmoveloop-native-tests\s+'
                         r'COMMAND opennow-streamvideo-tests nativeWindowMoveLoopOwnsTheCursorUntilItExits -o -,txt\s+'
                         r'-o "\$\{CMAKE_CURRENT_BINARY_DIR\}/Testing/Temporary/native-stream-item-move-loop-results.xml,junitxml"\)')
        self.assertIn('set_tests_properties(opennow-windowsmoveloop-native-tests PROPERTIES\n'
                      '            ENVIRONMENT "QT_QPA_PLATFORM=windows;QT_QUICK_BACKEND=software"\n'
                      '            RUN_SERIAL TRUE TIMEOUT 30 LABELS "ci-unit")', registration)
        self.assertRegex(cmake, r'if\(WIN32\)\s+'
                         r'add_dependencies\(opennow-ci-unit-tests opennow-streamvideo-tests\)')
        self.assertRegex(registration, r'set_tests_properties\(opennow-windowsmoveloop-tests PROPERTIES\s+'
                         r'ENVIRONMENT "QT_QPA_PLATFORM=windows" RUN_SERIAL TRUE TIMEOUT 30\)')
        native = (ROOT / "opennow-qt/tests/tst_windowswindowmoveloop.cpp").read_text()
        self.assertIn("void sentSystemCommandsSuspendBeforeQtDispatch()", native)
        self.assertIn('QCOMPARE(QGuiApplication::platformName(), QStringLiteral("windows"))', native)
        self.assertIn("SendMessageW(hwnd, WM_SYSCOMMAND, command, position)", native)
        self.assertIn("QVERIFY(!IsWindowVisible(hwnd))", native)
        self.assertNotIn("QSKIP", native)

    def test_signed_helper_integration_runs_on_every_platform_check_not_signers(self):
        action = (ROOT / ".github/actions/qt-unit-tests/action.yml").read_text()
        marker = "    - name: Test Rust\n"
        before, after = action.split(marker, 1)
        step = after.split("    - name:", 1)[0]
        for setup in ("uses: ilammy/msvc-dev-cmd@v1", "uses: dtolnay/rust-toolchain@1.101.0",
                      "name: Install Linux test dependencies", "name: Build Rust and Qt tests concurrently"):
            self.assertIn(setup, before)
        self.assertIn("      if: inputs.test == 'true'\n", step)
        self.assertNotIn("continue-on-error", step)
        self.assertIn("working-directory: ${{ env.OPENNOW_CHECKOUT }}", step)
        self.assertIn("CARGO_BUILD_JOBS: ${{ inputs.parallel }}", step)
        self.assertIn('run-native-checks.py test --parallel "$CARGO_BUILD_JOBS"', step)
        runner = (ROOT / ".github/scripts/run-native-checks.py").read_text()
        self.assertIn('["cargo", "test", *core], [sys.executable, "opennow-qt/tests/run_update_helper_integration.py"]', runner)
        self.assertIn('env["OPENNOW_UPDATE_TEST_TARGET_DIR"] = str(Path(environment["OPENNOW_CHECKOUT"]) / "native/opennow-core/target")', runner)
        self.assertNotIn("secrets.", step)
        ci = jobs((WORKFLOWS / "qt-ci.yml").read_text())
        self.assertIn("uses: ./.github/actions/qt-unit-tests", ci["checks"])
        candidate = jobs((WORKFLOWS / "qt-release-candidate.yml").read_text())
        self.assertNotIn("run_update_helper_integration.py", candidate["inventory"])

    def test_windows_checks_use_verified_llvm_fallback(self):
        action = (ROOT / ".github/actions/qt-unit-tests/action.yml").read_text()
        llvm = (ROOT / ".github/scripts/ensure-windows-llvm.ps1").read_text()
        self.assertIn(".github/scripts/ensure-windows-llvm.ps1", action)
        self.assertNotIn("choco install llvm", action)
        self.assertIn("key: windows-nasm-3.2.0", action)
        self.assertIn("choco install nasm --version=3.2.0 -y --no-progress", action)
        self.assertIn("NASM_CACHE_HIT: ${{ steps.windows-nasm.outputs.cache-hit }}", action)
        self.assertIn("NASM installation failed with exit code", action)
        self.assertIn("Expected NASM 3.02 from Chocolatey package 3.2.0", action)
        self.assertIn("NASM installation is missing nasm.exe", action)
        self.assertIn("LLVM-22.1.8-win64.exe", llvm)
        self.assertIn("16e5709785fef73c854646241c4a92c5cd574318d1b33c63330dd7721903e55c", llvm)
        self.assertIn("LLVM-22.1.8-woa64.exe", llvm)
        self.assertIn("76f44ef1ba6eeb5a65904e9500f042f588fade49952778ce48f0374daa934396", llvm)
        self.assertIn("Get-FileHash -Algorithm SHA256", llvm)
        self.assertIn("libclang.dll", llvm)
        self.assertIn("LIBCLANG_PATH=$llvmBin", llvm)
        self.assertIn("Unsupported Windows LLVM runner architecture", llvm)

    def test_interactive_tests_remain_registered_outside_headless_ci(self):
        cmake = (ROOT / "opennow-qt/cmake/Tests.cmake").read_text()
        self.assertIn("list(REMOVE_ITEM OPENNOW_CI_UNIT_TEST_TARGETS opennow-hdrcolor-tests)", cmake)
        self.assertIn('set_tests_properties(opennow-hdrcolor-tests PROPERTIES LABELS "interactive-desktop")', cmake)
        self.assertIn("add_custom_target(opennow-interactive-tests DEPENDS opennow-hdrcolor-tests)", cmake)
        self.assertIn("add_custom_target(opennow-interactive-tests DEPENDS opennow-macpointer-tests)", cmake)
        self.assertIn("add_test(NAME opennow-hdrcolor-tests", cmake)
        self.assertIn("add_test(NAME opennow-macpointer-native-tests", cmake)
        runtime_consumers = cmake.split("foreach(test_target IN ITEMS", 1)[1]
        self.assertIn("opennow-hdrcolor-tests", runtime_consumers)
        packages = (WORKFLOWS / "qt-build.yml").read_text()
        self.assertEqual(packages.count("--no-tests=error -LE interactive-desktop"), 2)

    def test_general_purpose_runners_are_pinned_github_hosted_images(self):
        hosted = {"ubuntu-24.04", "ubuntu-24.04-arm", "windows-2022", "macos-15", "xcode-27"}
        for workflow in WORKFLOWS.glob("*.yml"):
            source = workflow.read_text()
            self.assertNotIn("blacksmith", source.lower())
            runners = re.findall(r"^\s+(?:runs-on|os|runner): (.+)$", source, re.MULTILINE)
            for runner in runners:
                with self.subTest(workflow=workflow.name, runner=runner):
                    if runner == "macos-15-intel":
                        self.assertEqual(workflow.name, "qt-sdk-macos-qualification.yml")
                        self.assertIn("- macos-arch: x86_64\n            runner: macos-15-intel\n", source)
                        continue
                    if runner == "opennow-mac":
                        self.assertIn(workflow.name, ("ios-testflight.yml", "qt-release-candidate.yml"))
                        continue
                    if runner == "opennow-mac-checks":
                        self.assertEqual(workflow.name, "qt-ci.yml")
                        continue
                    if runner.startswith("${{"):
                        labels = set(re.findall(r"'((?:ubuntu|windows|macos|xcode|blacksmith)[a-z0-9.-]*)'", runner))
                        self.assertLessEqual(labels, hosted)
                        continue
                    self.assertIn(runner, hosted)

    def test_windows_packages_do_not_build_tests(self):
        for path in (WORKFLOWS / "qt-build.yml", WINDOWS_RELEASE):
            with self.subTest(file=path):
                configures = [line for line in path.read_text().splitlines()
                              if "-DCMAKE_C_COMPILER=cl" in line]
                self.assertEqual(len(configures), 1)
                self.assertIn("-DBUILD_TESTING=OFF", configures[0])

    def test_main_prepares_the_release_caches_that_releases_read(self):
        ci = jobs((WORKFLOWS / "qt-ci.yml").read_text())
        candidate = (WORKFLOWS / "qt-release-candidate.yml").read_text()
        for action, prepare, release, runner in (
                (WINDOWS_RELEASE, ci["release-cache"], jobs(candidate)["windows"], "windows-2022"),
                (LINUX_RELEASE, ci["checks-linux"], jobs(candidate)["linux"], "ubuntu-24.04")):
            with self.subTest(runner=runner):
                source = action.read_text()
                self.assertIn("if: steps.rust-cache.outputs.save == 'true'\n      uses: actions/cache/save@v4", source)
                self.assertIn("save: ${{ github.event_name == 'push' && github.ref == 'refs/heads/main' }}", source)
                self.assertNotIn("secrets.", source)
                for job in (prepare, release):
                    self.assertIn(f"uses: ./.github/actions/{action.parent.name}\n", job)
                    self.assertIn(f"runs-on: {runner}\n", job)
                    self.assertEqual("map-windows-workspace.ps1" in job, runner == "windows-2022")
                # Both are part of what decides whether the cache matches.
                for name in ("QT_VERSION", "SDL_VERSION"):
                    setting = rf"^ +{name}: (\S+)$"
                    self.assertEqual(re.search(setting, prepare, re.MULTILINE)[1],
                                     re.search(setting, candidate, re.MULTILINE)[1])
                self.assertIn((ROOT / "opennow-qt/packaging/update-public-key.base64").read_text().strip(), prepare)

    def test_mac_releases_keep_sdl_on_the_runner_disk(self):
        candidate = (WORKFLOWS / "qt-release-candidate.yml").read_text()
        self.assertIn("local-directory: ${{ runner.tool_cache }}/opennow-sdl/${{ matrix.arch }}\n",
                      jobs(candidate)["macos"])
        action = (ROOT / ".github/actions/sdl3/action.yml").read_text()
        steps = {step.split("\n", 1)[0]: step for step in action.split("    - name: ")[1:]}
        reuse, keep = steps["Reuse SDL3 from this machine"], steps["Keep SDL3 on this machine"]
        # Both places must agree on what makes a saved SDL3 usable.
        self.assertEqual(re.search(r"SDL_LOCAL: .*?/(sdl3-.*)", reuse)[1],
                         re.search(r"key: (sdl3-.*)", steps["Cache SDL3 installation"])[1])
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            installed, saved = root / "temp/SDL-install", root / "tools/arm64/sdl3-key"
            installed.mkdir(parents=True)
            (installed / "library").write_text("built")
            (saved.parent / "sdl3-older").mkdir(parents=True)

            def run(step):
                script = textwrap.dedent(step.split("      run: |\n", 1)[1])
                output = root / "output"
                output.write_text("")
                subprocess.run(["bash", "-euo", "pipefail", "-c", script], check=True, env={
                    **os.environ, "SDL_LOCAL": str(saved), "RUNNER_TEMP": str(root / "temp"),
                    "GITHUB_OUTPUT": str(output)})
                return output.read_text()

            self.assertNotIn("hit=true", run(reuse))
            run(keep)
            self.assertEqual([path.name for path in saved.parent.iterdir()], ["sdl3-key"])
            shutil.rmtree(installed)
            self.assertIn("hit=true", run(reuse))
            self.assertEqual((installed / "library").read_text(), "built")

    def test_linux_pull_requests_run_every_test_and_main_saves_them_compiled(self):
        action = LINUX_RELEASE.read_text()
        steps = {step.split("\n", 1)[0]: step for step in action.split("    - name: ")[1:]}
        test = steps["Test the Linux release"]
        self.assertIn("if: inputs.test == 'true'", test)
        for command in ("cargo test --locked --manifest-path native/opennow-core/Cargo.toml\n",
                        "python3 opennow-qt/tests/run_update_helper_integration.py\n",
                        "cargo test --locked --manifest-path native/opennow-streamer/Cargo.toml --workspace\n",
                        "--no-tests=error -LE interactive-desktop"):
            self.assertIn(command, test)
        self.assertIn("if: inputs.test != 'false'", steps["Compile the Rust tests"])
        self.assertIn("inputs.test != 'false' && 'ON' || 'OFF'", steps["Configure and build release"])
        order = [action.index(name) for name in ("Compile the Rust tests", "Save Rust build state", "Test the Linux release")]
        self.assertEqual(order, sorted(order))

    def test_mac_pull_requests_run_on_the_owners_mac_apart_from_release_builds(self):
        ci = jobs((WORKFLOWS / "qt-ci.yml").read_text())["checks-macos"]
        candidate = (WORKFLOWS / "qt-release-candidate.yml").read_text()
        release = jobs(candidate)["macos"]
        self.assertIn("    runs-on: opennow-mac-checks\n", ci)
        self.assertIn("github.event_name == 'pull_request' && needs.changes.outputs.desktop == 'true' &&\n"
                      "      github.event.pull_request.head.repo.full_name == github.repository\n", ci)
        for forbidden in ("secrets.", "environment:", "sudo", "continue-on-error"):
            self.assertNotIn(forbidden, ci)
        # What a pull request compiled must never end up in a signed release.
        self.assertEqual(ci.count("/arm64-checks\n"), 2)
        self.assertNotIn("arm64-checks", release)
        for command in ("-p 'test_macos_*.py'", "-p test_macos_awdl.py", "opennow-core/Cargo.toml --locked",
                        "-p opennow-streamer-platform-macos", "--no-tests=error -LE interactive-desktop"):
            self.assertIn(command, ci)
        packages = (WORKFLOWS / "qt-build.yml").read_text()
        pattern = r"-R '(\^opennow-.+)'"
        self.assertEqual(re.search(pattern, ci)[1], re.search(pattern, packages)[1])

    def test_every_job_uses_the_same_fixed_rust_version(self):
        # A new Rust release must not add lints, or empty the caches, in the middle of a release.
        # The opt-in macOS and Windows Qt SDK qualifications set their own version.
        own_version = {"qt-sdk-macos-qualification.yml", "qt-sdk-windows-qualification.yml"}
        sources = [path.read_text() for path in (ROOT / ".github").rglob("*.yml") if path.name not in own_version]
        versions = [version for source in sources for version in re.findall(r"dtolnay/rust-toolchain@(\S+)", source)]
        for source in sources:
            self.assertNotRegex(source, r"rustup (toolchain|default|update)|RUSTUP_TOOLCHAIN|\n\s+toolchain:")
        self.assertGreater(len(versions), 1)
        self.assertEqual(len(set(versions)), 1, versions)
        self.assertRegex(versions[0], r"^\d+\.\d+\.\d+$")

    def test_the_self_hosted_mac_takes_no_pull_requests_from_forks(self):
        # The repository is public: only its own branches may reach this machine.
        for workflow in WORKFLOWS.glob("*.yml"):
            source = workflow.read_text()
            if "opennow-mac" not in source:
                continue
            with self.subTest(workflow=workflow.name):
                triggers = source.split("\non:\n", 1)[1].split("\njobs:", 1)[0]
                self.assertNotIn("pull_request_target", triggers)
                for job in jobs(source).values():
                    if "runs-on: opennow-mac" not in job:
                        continue
                    self.assertNotIn("sudo", job)
                    if "pull_request" in triggers:
                        self.assertIn("github.event.pull_request.head.repo.full_name == github.repository", job)
        callers = [workflow.name for workflow in WORKFLOWS.glob("*.yml")
                   if "uses: ./.github/workflows/qt-release-candidate.yml" in workflow.read_text()]
        self.assertEqual(callers, ["qt-release.yml"])

    def test_the_self_hosted_mac_refuses_every_other_run(self):
        service, own = mac_service(), "volturine/OpenNOW"
        ios, release, checks = "ios-testflight.yml", "qt-release.yml", "qt-ci.yml"
        for event, branch, workflow, label in (
                ("push", "main", ios, "opennow-mac"),
                ("workflow_dispatch", "main", ios, "opennow-mac"),
                ("push", "v1.2.3", release, "opennow-mac"),
                ("pull_request", "feature", checks, "opennow-mac-checks"),
                ("push", "feature", ios, None),
                ("pull_request", "main", ios, None),
                ("push", "main", "other.yml", None),
                ("push", "main", checks, None),
                ("workflow_dispatch", "main", checks, None),
                ("push", "v1.2.3-rc.1", release, None),
                ("push", "main", release, None),
                ("pull_request", "v1.2.3", release, None)):
            for repository in (own, "someone/OpenNOW", None):
                for on_main in (True, False):
                    with self.subTest(event=event, branch=branch, workflow=workflow, repository=repository, on_main=on_main):
                        run = {"path": f".github/workflows/{workflow}", "event": event, "head_branch": branch,
                               "head_sha": "a" * 40, "head_repository": repository and {"full_name": repository}}
                        with mock.patch.object(service, "on_main", return_value=on_main):
                            accepted = service.accepted_label(run)
                        # A release or TestFlight build must also be code that main contains.
                        reachable = repository == own and (on_main or label == "opennow-mac-checks")
                        self.assertEqual(accepted, label if reachable else None)

    def test_the_self_hosted_mac_builds_releases_first_and_ignores_borrowed_labels(self):
        service = mac_service()
        def run(number, workflow, event, branch):
            return {"id": number, "path": f".github/workflows/{workflow}", "event": event, "head_branch": branch,
                    "head_sha": "a" * 40, "head_repository": {"full_name": "volturine/OpenNOW"}}
        def job(number, label, status="queued"):
            return {"id": number, "status": status, "labels": [label], "created_at": f"2026-01-01T00:00:{number:02}Z"}
        jobs = {1: [job(10, "opennow-mac-checks", "completed"), job(11, "ubuntu-24.04"), job(12, "opennow-mac")],
                2: [job(20, "opennow-mac-checks")], 3: [job(30, "opennow-mac-checks")], 4: [job(40, "opennow-mac")]}
        runs = [run(1, "qt-ci.yml", "pull_request", "a"), run(3, "qt-ci.yml", "pull_request", "b"),
                run(2, "qt-ci.yml", "pull_request", "c"), run(4, "qt-release.yml", "push", "v1.2.3")]
        for available, expected in ((runs, ("opennow-mac", 40)), (runs[:3], ("opennow-mac-checks", 20)), (runs[:1], None)):
            answers = [{"workflow_runs": available}, {"workflow_runs": []}]
            with mock.patch.object(service, "github", side_effect=answers), \
                    mock.patch.object(service, "on_main", return_value=True), \
                    mock.patch.object(service, "jobs_of", side_effect=lambda run: jobs[run["id"]]):
                found = service.next_job()
            self.assertEqual(found and (found[0], found[1]["id"]), expected)

    def test_the_self_hosted_mac_ends_a_job_that_took_another_jobs_virtual_mac(self):
        service = mac_service()
        run = {"id": 1, "path": ".github/workflows/qt-ci.yml", "event": "pull_request", "head_branch": "a",
               "head_sha": "a" * 40, "head_repository": {"full_name": "volturine/OpenNOW"}}
        job = {"id": 10, "runner_name": "opennow-vm-1", "html_url": "job"}
        with mock.patch.object(service, "github", return_value={"workflow_runs": [run]}), \
                mock.patch.object(service, "jobs_of", return_value=[job]):
            self.assertEqual(service.job_on("opennow-vm-1", "opennow-mac-checks"), job)
            self.assertIsNone(service.job_on("opennow-vm-2", "opennow-mac-checks"))
            with self.assertRaisesRegex(PermissionError, "may not run here"):
                service.job_on("opennow-vm-1", "opennow-mac")

    def test_virtual_macs_cannot_reach_the_mac_or_its_network(self):
        source = (ROOT / ".github/mac-runner/serve.py").read_text()
        for required in ('"--net-softnet", f"--net-softnet-block={BLOCKED}"', 'BLOCKED = "@host,100.64.0.0/10"',
                         '"--no-clipboard"', '"--no-audio"'):
            self.assertIn(required, source)
        self.assertNotIn('"--dir', source)

    def test_sdk_qualification_is_opt_in_and_has_no_release_credentials(self):
        for platform, label in (("linux", "Linux"), ("macos", "macOS"), ("windows", "Windows")):
            with self.subTest(platform=platform):
                text = (WORKFLOWS / f"qt-sdk-{platform}-qualification.yml").read_text()
                self.assertIn("  workflow_dispatch:", text)
                self.assertIn("  pull_request:\n    types: [labeled]\n", text)
                self.assertIn("github.event.label.name == 'Testing'", text)
                self.assertIn(f"github.event.label.name == '{label}'", text)
                self.assertIn("github.event.pull_request.head.repo.full_name == github.repository", text)
                self.assertIn("      cancel-in-progress: true\n", text)
                self.assertIn(f"qt-sdk-{platform}-qualification-${{{{ github.event.pull_request.number || github.ref }}}}", text)
                self.assertIn("permissions:\n  contents: read\n", text)
                for forbidden in ("  push:", "pull_request_target:", "environment:", "secrets.", "contents: write"):
                    self.assertNotIn(forbidden, text)

    def test_rust_caches_survive_job_renames_and_later_test_failures(self):
        for path in (ROOT / ".github/actions/qt-unit-tests/action.yml", WORKFLOWS / "qt-build.yml"):
            with self.subTest(path=path):
                cache = re.split(r"\n\s+- (?:name:|uses:)", path.read_text().split("uses: ./.github/actions/rust-build-cache", 1)[1], 1)[0]
                self.assertIn("shared-key:", cache)
                self.assertIn("native/opennow-core -> target", cache)
                self.assertIn("native/opennow-streamer -> target", cache)
        action = (ROOT / ".github/actions/rust-build-cache/action.yml").read_text()
        self.assertNotIn("stickydisk", action)
        self.assertNotIn("runner.os", action)
        self.assertIn("      if: steps.identity.outputs.save == 'true'\n      uses: actions/cache@", action)
        self.assertIn("      if: steps.identity.outputs.save != 'true'\n      uses: actions/cache/restore@", action)
        self.assertIn("restore-keys: ${{ steps.identity.outputs.restore-keys }}", action)
        self.assertNotIn("Swatinem/rust-cache", action)
        self.assertLess(action.index("actions/cache/restore@"), action.index('"timestamps"'))
        checks = (ROOT / ".github/actions/qt-unit-tests/action.yml").read_text()
        self.assertIn("native/opennow-streamer -> ../../build/opennow-qt-checks/streamer-rust-target", checks)
        save = checks.split("    - name: Save Rust build state\n", 1)[1].split("    - name:", 1)[0]
        self.assertIn("if: steps.rust-cache.outputs.save == 'true'\n", save)
        self.assertLess(checks.index("run-native-checks.py build"), checks.index("name: Save Rust build state"))
        self.assertLess(checks.index("name: Save Rust build state"), checks.index("run-native-checks.py test"))

    def test_qt_compile_cache_restores_previous_timestamped_entries(self):
        action = (ROOT / ".github/actions/qt-unit-tests/action.yml").read_text()
        cache = action.split("uses: hendrikmuhs/ccache-action@", 1)[1].split("\n    - name:", 1)[0]
        self.assertIn("key: qt-checks-${{ inputs.label }}", cache)
        self.assertIn("restore-keys: qt-checks-${{ inputs.label }}", cache)
        self.assertIn("verbose: 1", cache)
        cmake = (ROOT / "opennow-qt/CMakeLists.txt").read_text()
        self.assertIn("cmake_policy(SET CMP0141 NEW)", cmake)
        self.assertIn('set(CMAKE_MSVC_DEBUG_INFORMATION_FORMAT "$<$<CONFIG:Debug,RelWithDebInfo>:Embedded>")', cmake)
        tests = (ROOT / "opennow-qt/cmake/Tests.cmake").read_text()
        self.assertIn("set_property(TARGET opennow-hdrcolor-tests PROPERTY MSVC_DEBUG_INFORMATION_FORMAT Embedded)", tests)
        self.assertIn("target_compile_options(opennow-hdrcolor-tests PRIVATE /Zi)", tests)

    def test_package_compile_caches_restore_their_own_timestamped_entries(self):
        for workflow_name, job_names in (
            ("qt-build.yml", ("packages",)),
            ("qt-release-candidate.yml", ("linux", "windows")),
        ):
            workflow_jobs = jobs((WORKFLOWS / workflow_name).read_text())
            workflow_jobs["linux"] = release_steps(LINUX_RELEASE)
            workflow_jobs["windows"] = release_steps(WINDOWS_RELEASE)
            for job_name in job_names:
                with self.subTest(workflow=workflow_name, job=job_name):
                    cache = workflow_jobs[job_name].split("uses: hendrikmuhs/ccache-action@", 1)[1].split("\n      -", 1)[0]
                    key = re.search(r"^\s+key: (.+)$", cache, re.MULTILINE).group(1)
                    self.assertIn(f"restore-keys: {key}\n", cache)
                    self.assertIn("verbose: 1", cache)
                    self.assertNotIn("append-timestamp: false", cache)

    def test_release_candidates_reuse_the_nightly_package_caches(self):
        def block(job, action):
            return job.split(f"uses: {action}", 1)[1].split("\n      -", 1)[0]

        def key_expression(cache, name):
            return re.search(rf"^\s+{name}: (.+)$", cache, re.MULTILINE).group(1)

        nightly = jobs((WORKFLOWS / "qt-build.yml").read_text())["packages"]
        candidates = jobs((WORKFLOWS / "qt-release-candidate.yml").read_text())
        windows_arches = re.findall(r"- arch: (\S+)\n", candidates["windows"])
        candidates["linux"] = release_steps(LINUX_RELEASE)
        candidates["windows"] = release_steps(WINDOWS_RELEASE)

        # Resolve the nightly package job's own key expression per matrix entry,
        # so a rename in either workflow has to move both sides together.
        nightly_rust = block(nightly, "./.github/actions/rust-build-cache")
        self.assertEqual(key_expression(nightly_rust, "shared-key"),
                         key_expression(block(nightly, "hendrikmuhs/ccache-action"), "key"))
        expression = key_expression(nightly_rust, "shared-key")
        macos = re.search(r"runner\.os == 'macOS' && format\('(\S+)', matrix\.label\)", expression)
        template = re.search(r"format\('(\S+)', matrix\.os, matrix\.label\)", expression)
        self.assertIsNotNone(macos, expression)
        self.assertIsNotNone(template, expression)
        platforms = {
            label: macos[1].replace("{0}", label) if label.startswith("macos-")
            else template[1].replace("{0}", image).replace("{1}", label)
            for label, image in re.findall(r"- label: (\S+)\n\s+os: (\S+)\n", nightly)
        }
        self.assertEqual(set(platforms), {
            "linux-x64", "linux-arm64", "windows-x64", "macos-arm64",
        })
        # The self-hosted Mac keeps compiled Rust code on its own disk.
        self.assertNotIn("actions/cache", candidates["macos"])
        self.assertNotIn("./.github/actions/rust-build-cache", candidates["macos"])
        platforms = {label: platforms[label] for label in ("linux-x64", "windows-x64")}
        # A candidate restores the nightly cache only when its own key pattern
        # resolves to that platform's key.
        linux = key_expression(block(candidates["linux"], "./.github/actions/rust-build-cache"), "shared-key")
        windows = key_expression(block(candidates["windows"], "./.github/actions/rust-build-cache"), "shared-key")
        self.assertEqual({
            "linux-x64": linux,
            **{
                f"windows-{arch}": windows.replace("${{ matrix.arch }}", arch)
                for arch in windows_arches
            },
        }, platforms)

        nightly_workspaces = nightly_rust.split("workspaces: |", 1)[1].strip()
        self.assertIn("native/opennow-core -> ../../build/opennow-qt-release/rust-target", nightly_workspaces)
        self.assertIn("native/opennow-streamer -> ../../build/opennow-qt-release/peer-probe-rust-target", nightly_workspaces)
        for name in ("linux", "windows"):
            with self.subTest(candidate=name):
                rust = block(candidates[name], "./.github/actions/rust-build-cache")
                ccache = block(candidates[name], "hendrikmuhs/ccache-action")
                self.assertEqual(key_expression(rust, "shared-key"), key_expression(ccache, "key"))
                self.assertEqual(rust.split("workspaces: |", 1)[1].strip(), nightly_workspaces)
                self.assertEqual(key_expression(ccache, "restore-keys"), key_expression(ccache, "key"))
                self.assertIn("max-size: 1G", ccache)

        self.assertEqual(re.search(r"cache-key-prefix: (qt-target-.+)$", nightly, re.MULTILINE).group(1),
                         "qt-target-${{ matrix.label }}")
        for name, prefix in (("linux", "qt-target-linux-x64"),
                             ("windows", "qt-target-windows-${{ matrix.arch }}")):
            with self.subTest(candidate=name):
                self.assertIn(f"cache-key-prefix: {prefix}\n", candidates[name])

    def test_relocated_core_probe_matches_shell_protocol(self):
        header = (ROOT / "opennow-qt/src/core/CoreClient.h").read_text()
        version = int(re.search(r"CurrentProtocolVersion = (\d+);", header).group(1))
        core = (ROOT / "native/opennow-core/src/main.rs").read_text()
        self.assertEqual(int(re.search(r"const PROTOCOL_VERSION: i64 = (\d+);", core).group(1)), version)
        client = (ROOT / "opennow-qt/src/core/CoreClient.cpp").read_text()
        required = re.search(r"for \(const auto &capability : \{(.*?)\}\)", client, re.DOTALL)[1]
        capabilities = re.findall(r'u"([^"]+)"_s', required)
        self.assertTrue(capabilities)
        for name in ("qt-build.yml", "qt-release-candidate.yml"):
            with self.subTest(workflow=name):
                workflow = (WORKFLOWS / name).read_text()
                probe = workflow.split('"id":"package-core"', 1)[1].split("core.stdin.flush()", 1)[0]
                self.assertEqual(int(re.search(r'"protocolVersion":(\d+)', probe).group(1)), version)
                assertion = next(line for line in workflow.splitlines() if '.issubset(response["result"]["capabilities"])' in line)
                for capability in capabilities:
                    self.assertIn(f'"{capability}"', assertion)

    def test_native_streamer_probes_match_shell_protocol(self):
        protocol = (ROOT / "native/opennow-streamer/crates/opennow-streamer-protocol/src/lib.rs").read_text()
        version = int(re.search(r"pub const PROTOCOL_VERSION: u64 = (\d+);", protocol).group(1))
        shell = (ROOT / "opennow-qt/qml/state/ShellStore.qml").read_text()
        self.assertEqual(int(re.search(r"nativeProtocolVersion: (\d+)", shell).group(1)), version)
        core = (ROOT / "native/opennow-core/src/streamer.rs").read_text()
        self.assertEqual(int(re.search(r"const STREAMER_PROTOCOL_VERSION: u64 = (\d+);", core).group(1)), version)
        for name in ("qt-build.yml", "qt-release-candidate.yml"):
            with self.subTest(workflow=name):
                workflow = (WORKFLOWS / name).read_text()
                probe = workflow.split('"id":"package-probe"', 1)[1].split("communicate(", 1)[0]
                self.assertEqual(int(re.search(r'"protocolVersion":\s*(\d+)', probe).group(1)), version)
        for name in ("verify_linux_package.py", "verify_flatpak.py"):
            with self.subTest(package=name):
                probe = (ROOT / "opennow-qt/packaging" / name).read_text()
                self.assertEqual(int(re.search(r'"protocolVersion":\s*(\d+)', probe).group(1)), version)

    def test_ci_never_publishes_or_signs_updates(self):
        ci = (WORKFLOWS / "qt-ci.yml").read_text()
        for forbidden in ("publish_nightly", "contents: write", "qt-update-signing",
                          "OPENNOW_UPDATE_ED25519_PRIVATE_KEY", "gh release"):
            self.assertNotIn(forbidden, ci)

if __name__ == "__main__":
    unittest.main()
