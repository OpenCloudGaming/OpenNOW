from pathlib import Path, PureWindowsPath
import shlex
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch


sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging" / "qt-sdk"))
import windows_qualification as windows


def binary(path, arch, content=b""):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"MZ" + b"\0" * 58 + struct.pack("<I", 64) + b"PE\0\0"
                     + struct.pack("<H", windows.MACHINES[arch]) + content)
    return path


class WindowsSdkQualificationTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.work = Path(work.name)
        self.target = self.work / "qt-arm64"
        self.host = self.work / "qt-x64"
        self.sdl = self.work / "sdl"

    def test_qtpaths_must_report_exact_version_and_target_paths(self):
        dirs = dict(PREFIX=".", BINS="bin", PLUGINS="plugins", QML="qml")
        for relative in dirs.values():
            (self.target / relative).mkdir(parents=True, exist_ok=True)
            (self.host / relative).mkdir(parents=True, exist_ok=True)
        qtpaths = self.target / "bin/qtpaths.bat"
        output = "\n".join(f"QT_INSTALL_{key}:{self.target / relative}"
                           for key, relative in dirs.items())
        with patch.object(windows, "run", return_value=f"QT_VERSION:6.11.3\n{output}") as run:
            windows.validate_qtpaths(qtpaths, self.target)
            run.assert_called_once_with(qtpaths, "-query", capture=True)
        with patch.object(windows, "run", return_value=f"QT_VERSION:6.11.2\n{output}"):
            with self.assertRaisesRegex(ValueError, "unexpected Qt version"):
                windows.validate_qtpaths(qtpaths, self.target)
        with patch.object(windows, "run", return_value=f"QT_VERSION:6.11.3\n"
                          + output.replace(str(self.target), str(self.host))):
            with self.assertRaisesRegex(ValueError, "Expected"):
                windows.validate_qtpaths(qtpaths, self.target)

    def test_ffmpeg_build_enters_build_directory_after_msys_login(self):
        build = PureWindowsPath(r"D:\qualification outputs\ff-build")
        prefix = PureWindowsPath(r"D:\qualification outputs\ff-x64")
        configure = ["sh", "../ffmpeg-7.1.6/configure", f"--prefix={windows.msys_path(prefix)}"]
        self.assertEqual(shlex.split(windows.ffmpeg_build_command(build, configure)),
                         ["cd", "--", "/d/qualification outputs/ff-build", "&&", "sh",
                          "../ffmpeg-7.1.6/configure", "--prefix=/d/qualification outputs/ff-x64",
                          "&&", "../usr/bin/make.exe", "-j4", "install"])

    def test_cmake_requires_the_selected_msvc_compiler(self):
        tool_dir = self.work / "VS 2022/bin/Hostx64/arm64"
        cl = binary(tool_dir / "cl.exe", "x64")
        self.assertEqual(windows.msvc_cmake_options(tool_dir, ("C", "CXX")),
                         [f"-DCMAKE_C_COMPILER={cl.as_posix()}", f"-DCMAKE_CXX_COMPILER={cl.as_posix()}"])
        build = self.work / "build"
        compiler = build / "CMakeFiles/3.31.6/CMakeCXXCompiler.cmake"
        compiler.parent.mkdir(parents=True)

        def configure(path, compiler_id):
            compiler.write_text(f'set(CMAKE_CXX_COMPILER "{path}")\n'
                                f'set(CMAKE_CXX_COMPILER_ID "{compiler_id}")\n')

        configure(cl, "MSVC")
        windows.require_msvc_cmake(build, tool_dir, ("CXX",))
        with self.assertRaisesRegex(ValueError, "Expected one CMake C compiler record"):
            windows.require_msvc_cmake(build, tool_dir, ("C",))
        configure(cl, "Clang")
        with self.assertRaisesRegex(ValueError, "Expected MSVC"):
            windows.require_msvc_cmake(build, tool_dir, ("CXX",))
        configure(binary(self.work / "x64/cl.exe", "x64"), "MSVC")
        with self.assertRaisesRegex(ValueError, "Expected .*arm64"):
            windows.require_msvc_cmake(build, tool_dir, ("CXX",))

    def test_cmake_cannot_resolve_tools_from_target_or_libraries_from_host(self):
        cache = self.work / "CMakeCache.txt"
        wrapper = self.target / "bin/qtpaths6.bat"
        deploy = binary(self.host / "bin/windeployqt.exe", "x64")
        wrapper.parent.mkdir(parents=True)
        wrapper.touch()
        packages = {
            "Qt6": self.target, "Qt6GuiPrivate": self.target,
            "Qt6QuickPrivate": self.target, "Qt6ShaderTools": self.target,
            "Qt6QmlTools": self.host, "Qt6ShaderToolsTools": self.host, "SDL3": self.sdl,
        }
        for package, root in packages.items():
            (root / "lib/cmake" / package).mkdir(parents=True)

        def write_cache():
            content = [f"{package}_DIR:PATH={root / 'lib/cmake' / package}"
                       for package, root in packages.items()]
            cache.write_text("\n".join([*content, f"WINDEPLOYQT_EXECUTABLE:FILEPATH={deploy}",
                                       f"OPENNOW_TARGET_QTPATHS_EXECUTABLE:FILEPATH={wrapper}"]))

        self.assertEqual(windows.sdk_qtpaths(self.target, "arm64"), wrapper)
        write_cache()
        windows.check_cache(cache, self.host, self.target, self.sdl, wrapper)
        for package, wrong in (("Qt6QmlTools", self.target), ("Qt6QuickPrivate", self.host),
                               ("Qt6ShaderTools", self.host), ("Qt6ShaderToolsTools", self.target)):
            with self.subTest(package=package):
                original = packages[package]
                packages[package] = wrong
                (wrong / "lib/cmake" / package).mkdir()
                write_cache()
                with self.assertRaisesRegex(ValueError, "Expected"):
                    windows.check_cache(cache, self.host, self.target, self.sdl, wrapper)
                packages[package] = original

    def test_sdk_path_manifest_handles_empty_conditional_private_includes(self):
        include = self.target / "include"
        include.mkdir(parents=True)
        host_tool = binary(self.host / "bin/rcc.exe", "x64")
        target_lib = binary(self.target / "bin/Qt6Gui.dll", "arm64")
        manifest = self.work / "windows-sdk-paths.txt"
        base = f"host={host_tool}\ntarget={target_lib}\ninclude:GuiPrivate={include}\n"
        manifest.write_text(base + f"include:QuickPrivate=\ninclude:QuickPrivate=;{include};\n")
        windows.check_sdk_paths(manifest, self.host, self.target)
        manifest.write_text(base + "include:QuickPrivate=\n")
        with self.assertRaisesRegex(ValueError, "Missing concrete private header paths"):
            windows.check_sdk_paths(manifest, self.host, self.target)
        manifest.write_text(base + f"include:QuickPrivate={self.host}\n")
        with self.assertRaisesRegex(ValueError, "outside the selected prefix"):
            windows.check_sdk_paths(manifest, self.host, self.target)

    def test_deployment_rejects_wrong_machine_and_wrong_ffmpeg(self):
        payload = self.work / "payload"
        binaries = (windows.REPO / "opennow-qt/packaging/windows-release-binaries.txt").read_text()
        for name in (*binaries.splitlines(), "Qt6Core.dll", "Qt6Quick.dll", "Qt6Multimedia.dll",
                     "SDL3.dll"):
            binary(payload / "bin" / name, "arm64")
        binary(self.sdl / "bin/SDL3.dll", "arm64")
        for relative in ("plugins/platforms/qwindows.dll", "plugins/tls/qschannelbackend.dll",
                         "plugins/multimedia/ffmpegmediaplugin.dll",
                         *(f"bin/{name}" for name in windows.FFMPEG_DLLS.values())):
            binary(self.target / relative, "arm64")
            binary(payload / relative, "arm64")
        qml = payload / "qml/QtQuick/qmldir"
        qml.parent.mkdir(parents=True)
        qml.touch()
        vc = self.work / "VC"
        source = binary(vc / "Redist/MSVC/14.44/vc_redist.arm64.exe", "x64")
        redist = binary(payload / "bin/vc_redist.arm64.exe", "x64", b"unrelated executable")
        with self.assertRaisesRegex(ValueError, "does not match a Visual Studio arm64 redistributable"):
            windows.inspect_payload(payload, "arm64", self.target, self.sdl, vc)
        redist.write_bytes(source.read_bytes())
        windows.inspect_payload(payload, "arm64", self.target, self.sdl, vc)
        redist.unlink()
        with self.assertRaisesRegex(ValueError, r"Missing arm64 Visual C\+\+ runtime"):
            windows.inspect_payload(payload, "arm64", self.target, self.sdl, vc)
        binary(payload / "bin/vcruntime140.dll", "arm64")
        windows.inspect_payload(payload, "arm64", self.target, self.sdl, vc)
        unexpected = binary(payload / "bin/windeployqt.exe", "x64")
        with self.assertRaisesRegex(ValueError, "PE machine"):
            windows.inspect_payload(payload, "arm64", self.target, self.sdl, vc)
        unexpected.unlink()
        dependency = binary(payload / "bin/avcodec-61.dll", "arm64", b"wrong build")
        with self.assertRaisesRegex(ValueError, "not from the target SDK"):
            windows.inspect_payload(payload, "arm64", self.target, self.sdl, vc)
        dependency.unlink()
        with self.assertRaisesRegex(ValueError, "Expected exactly one deployed avcodec"):
            windows.inspect_payload(payload, "arm64", self.target, self.sdl, vc)


if __name__ == "__main__":
    unittest.main()
