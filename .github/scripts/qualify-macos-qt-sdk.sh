set -euo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd -P)
arch=${OPENNOW_MACOS_ARCH:?}
rust_target=${OPENNOW_RUST_TARGET:?}
case "$arch:$rust_target" in
  arm64:aarch64-apple-darwin|x86_64:x86_64-apple-darwin) ;;
  *) echo "Invalid macOS architecture and Rust target: $arch, $rust_target" >&2; exit 1 ;;
esac

if [[ "$(uname -s):$(uname -m)" != "Darwin:$arch" ]] ||
    [[ "$(sysctl -in sysctl.proc_translated)" == 1 ]]; then
  echo "Qualification requires a native $arch macOS host" >&2
  exit 1
fi

requested=${1:?Pass a new absolute work directory outside the repository}
if [[ "$requested" != /* ]]; then
  echo "Qualification work directory must be absolute" >&2
  exit 1
fi
parent=$(cd "$(dirname "$requested")" && pwd -P)
work="$parent/$(basename "$requested")"
if git -C "$parent" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  echo "Qualification requires a work directory outside a Git checkout" >&2
  exit 1
fi
mkdir "$work"
mkdir "$work"/{inputs,evidence,packages,empty-pkgconfig,ffmpeg-build,qt-build}
evidence="$work/evidence"
exec > >(tee "$evidence/qualification.log") 2>&1

while IFS= read -r name; do
  case "$name" in
    QT_*|QT6_*|Qt6*|QTDIR|QML*|DYLD_*|CMAKE_*|PKG_CONFIG_*|FFMPEG_*|SDL3_*|\
    SDKROOT|CPATH|C_INCLUDE_PATH|CPLUS_INCLUDE_PATH|OBJC_INCLUDE_PATH|LIBRARY_PATH|\
    ARCHFLAGS|CFLAGS|CPPFLAGS|CXXFLAGS|OBJCFLAGS|OBJCXXFLAGS|LDFLAGS|CC|CXX|MAKEFLAGS|MFLAGS|\
    CARGO_BUILD_*|CARGO_TARGET_*|CARGO_ENCODED_RUSTFLAGS|RUSTFLAGS|RUSTDOCFLAGS|RUSTC|RUSTC_*|\
    BINDGEN_EXTRA_CLANG_ARGS*|\
    OPENNOW_DATA_DIR|OPENNOW_PICTURES_DIR|OPENNOW_CORE_PATH|OPENNOW_STREAMER_PATH)
      unset "$name" ;;
  esac
done < <(compgen -e)

export DEVELOPER_DIR=/Applications/Xcode_16.4.app/Contents/Developer
export MACOSX_DEPLOYMENT_TARGET=13.0
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.99.0}"
SDKROOT=$(xcrun --sdk macosx --show-sdk-path)
CC=$(xcrun --sdk macosx --find clang)
CXX=$(xcrun --sdk macosx --find clang++)
export SDKROOT CC CXX
rust_linker="CARGO_TARGET_$(printf '%s' "$rust_target" | tr '[:lower:]-' '[:upper:]_')_LINKER"
export "$rust_linker=$CC"
export PKG_CONFIG_LIBDIR="$work/empty-pkgconfig"
pkg_config=$(command -v pkg-config)
ninja=$(command -v ninja)
python=$(command -v python3)
audit="$repo/opennow-qt/packaging/qt-sdk/macos_qualification.py"
jobs=4

git -C "$repo" rev-parse HEAD 'HEAD^{tree}'
sw_vers
xcodebuild -version | tee "$evidence/xcode.txt"
grep -Fx 'Build version 16F6' "$evidence/xcode.txt"
[[ "$(xcrun --sdk macosx --show-sdk-version)" == 15.5 ]]
printf 'SDK=%s\narch=%s\nRust target=%s\nminimum macOS=%s\npkg-config=%s\n' \
  "$SDKROOT" "$arch" "$rust_target" "$MACOSX_DEPLOYMENT_TARGET" "$pkg_config"
"$CC" --version
cmake --version | tee "$evidence/cmake.txt"
grep -Fx 'cmake version 3.31.10' "$evidence/cmake.txt"
"$ninja" --version | tee "$evidence/ninja.txt"
grep -Ex '1\.13\.0(\.git\.kitware\.jobserver-pipe-1)?' "$evidence/ninja.txt"
"$python" --version | grep -Fx 'Python 3.12.10'
"$pkg_config" --version
rustc -vV | tee "$evidence/rustc.txt"
grep -Fx "host: $rust_target" "$evidence/rustc.txt"
grep -Fx "release: $RUSTUP_TOOLCHAIN" "$evidence/rustc.txt"
cargo --version

inputs="$work/inputs"
ffmpeg="$work/ffmpeg"
sdl="$work/sdl"
qt="$work/qt-relocated"
build="$work/app-build"
fetch() {
  curl --fail --silent --show-error --location --retry 3 --connect-timeout 30 \
    --output "$inputs/${1##*/}" "$1"
}

qt_release=https://download.qt.io/official_releases/qt/6.11
fetch "$qt_release/6.11.3/single/qt-everywhere-src-6.11.3.tar.xz"
for patch in CVE-2026-116337-qtbase-6.11-0001.diff CVE-2026-116337-qtbase-6.11-0002.diff \
  CVE-2026-131915-qtbase-6.11.zip CVE-2026-123706-qtdeclarative-6.11.diff; do
  fetch "$qt_release/$patch"
done
src=$("$python" "$repo/opennow-qt/packaging/qt-sdk/stage_source.py" --cache "$inputs" --destination "$work/staged")
printf 'Verified and staged Qt source: %s\n' "$src"
fetch https://github.com/libsdl-org/SDL/releases/download/release-3.2.30/SDL3-3.2.30.tar.gz
fetch https://ffmpeg.org/releases/ffmpeg-7.1.6.tar.xz
(
  cd "$inputs"
  shasum -a 256 -c <<'SUMS'
4c3b09330d866dc52eb65b66259a6684ad387252ca8c57901b3a2b534eb42e3d  SDL3-3.2.30.tar.gz
d1406dea139dba8b99409d78222272fe25fe30cc5dad7e11c70874f45e4ed17f  ffmpeg-7.1.6.tar.xz
SUMS
)
tar -xz -f "$inputs/SDL3-3.2.30.tar.gz" -C "$work"
tar -xJ -f "$inputs/ffmpeg-7.1.6.tar.xz" -C "$work"

target=(
  "-DCMAKE_OSX_ARCHITECTURES=$arch" "-DCMAKE_OSX_DEPLOYMENT_TARGET=$MACOSX_DEPLOYMENT_TARGET"
  "-DCMAKE_OSX_SYSROOT=$SDKROOT" "-DCMAKE_C_COMPILER=$CC" "-DCMAKE_CXX_COMPILER=$CXX"
  "-DCMAKE_MAKE_PROGRAM=$ninja" "-DPKG_CONFIG_EXECUTABLE=$pkg_config" '-DPKG_CONFIG_USE_CMAKE_PREFIX_PATH=OFF'
  '-DCMAKE_FIND_USE_PACKAGE_REGISTRY=OFF' '-DCMAKE_FIND_USE_SYSTEM_PACKAGE_REGISTRY=OFF'
  "-DCMAKE_IGNORE_PREFIX_PATH=/opt/homebrew;/usr/local;/opt/local;/Library/Frameworks;$HOME/Library/Frameworks"
)

(
  cd "$work/ffmpeg-build"
  "$work/ffmpeg-7.1.6/configure" --prefix="$ffmpeg" --target-os=darwin --arch="$arch" \
    --cc="$CC" --cxx="$CXX" --ld="$CC" --sysroot="$SDKROOT" --enable-shared --disable-static \
    --install-name-dir=@rpath --disable-autodetect --enable-videotoolbox --enable-audiotoolbox \
    --disable-programs --disable-doc --disable-x86asm \
    --extra-cflags="-arch $arch -mmacosx-version-min=$MACOSX_DEPLOYMENT_TARGET" \
    --extra-ldflags="-arch $arch -mmacosx-version-min=$MACOSX_DEPLOYMENT_TARGET"
  make -j"$jobs"
  make install
)

cmake -S "$work/SDL3-3.2.30" -B "$work/sdl-build" -G Ninja "${target[@]}" \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$sdl" \
  -DSDL_FRAMEWORK=OFF -DSDL_SHARED=ON -DSDL_STATIC=OFF -DSDL_TESTS=OFF -DSDL_TEST_LIBRARY=OFF
cmake --build "$work/sdl-build" --parallel "$jobs"
cmake --install "$work/sdl-build"

(
  cd "$work/qt-build"
  PKG_CONFIG_LIBDIR="$ffmpeg/lib/pkgconfig" "$src/configure" \
    -prefix "$work/qt-original" -cmake-generator Ninja \
    -opensource -confirm-license -release -shared -nomake examples -nomake tests \
    -submodules qtbase,qtshadertools,qtsvg,qtimageformats,qtdeclarative,qtmultimedia \
    -skip qtlanguageserver -skip qtquick3d -skip qtquicktimeline \
    -feature-relocatable -feature-ffmpeg -ffmpeg-dir "$ffmpeg" -ffmpeg-deploy -no-feature-gstreamer -- "${target[@]}"
  "$python" "$audit" ffmpeg-cache CMakeCache.txt "$ffmpeg"
  cmake --build . --parallel "$jobs"
  cmake --install .
)

mv "$work/qt-original" "$qt"
mv "$work/qt-build" "$work/qt-build.hidden"
mv "$work/staged" "$work/staged.hidden"
mv "$ffmpeg" "$ffmpeg.hidden"
"$python" "$audit" sdk "$qt" "$arch" | tee "$evidence/sdk-mach-o.log"
[[ "$("$qt/bin/qtpaths" --qt-version)" == 6.11.3 ]]
[[ "$("$qt/bin/qtpaths" --query QT_INSTALL_PREFIX)" == "$qt" ]]

cd "$repo"
cargo test --manifest-path native/opennow-core/Cargo.toml --locked --target "$rust_target" \
  --target-dir "$work/core-tests"
cargo test --manifest-path native/opennow-streamer/Cargo.toml --locked --target "$rust_target" \
  --target-dir "$work/streamer-tests" -p opennow-streamer-platform-macos \
  -p opennow-streamer-protocol -p opennow-streamer-ffi -p opennow-awdl-helper

cmake -S opennow-qt -B "$build" -G Ninja "${target[@]}" -DCMAKE_BUILD_TYPE=Release \
  -DOPENNOW_RUST_TARGET="$rust_target" -DQt6_DIR="$qt/lib/cmake/Qt6" -DSDL3_DIR="$sdl/lib/cmake/SDL3" \
  "-DCMAKE_PREFIX_PATH=$qt;$sdl" -DOPENNOW_MACOS_ADHOC_SIGN=ON
"$python" "$audit" app-cache "$build/CMakeCache.txt" "$qt" "$sdl"
cmake --build "$build" --parallel "$jobs"
ctest --test-dir "$build" --output-on-failure --parallel 2 --no-tests=error -LE interactive-desktop \
  -R '^opennow-.*-tests$|^opennow-acceptance-verifier-help$|^qml-(desktop-route-(home|settings|stream)|fullscreen-.*stats-shortcut|desktop-stream-.*|streamer-event-contract)$'
QT_MEDIA_BACKEND=ffmpeg QT_LOGGING_RULES=qt.multimedia.ffmpeg.info=true \
  ctest --test-dir "$build" -V --no-tests=error -R '^opennow-thumbnail-tests$' \
  | tee "$evidence/qt-media.log"
grep -E 'Using Qt multimedia with FFmpeg version "?7\.1\.6("? |$)' "$evidence/qt-media.log"

cmake --install "$build" --prefix "$work/stage"
app="$work/stage/OpenNOW.app"
test -d "$app"
"$python" "$audit" normalize-bundle "$app" "$arch"
codesign --verify --deep --strict "$app"
name="OpenNOW-macos-$arch-Qt-6.11.3-qualification"
zip="$work/$name.zip"
dmg="$work/$name.dmg"
ditto -c -k --keepParent "$app" "$zip"
hdiutil create -fs HFS+ -format UDZO -volname OpenNOW -srcfolder "$work/stage" "$dmg"

mkdir "$work"/{unpacked-zip,unpacked-dmg,mount}
ditto -x -k "$zip" "$work/unpacked-zip"
hdiutil verify "$dmg"
hdiutil attach "$dmg" -readonly -nobrowse -mountpoint "$work/mount"
trap 'hdiutil detach "$work/mount"' EXIT
ditto "$work/mount/OpenNOW.app" "$work/unpacked-dmg/OpenNOW.app"
hdiutil detach "$work/mount"
trap - EXIT

for prefix in "$qt" "$sdl" "$build" "$work/stage" "$work/sdl-build" "$work/ffmpeg-build"; do
  mv "$prefix" "$prefix.hidden"
done
for format in zip dmg; do
  app="$work/unpacked-$format/OpenNOW.app"
  "$python" "$audit" bundle "$app" "$arch" | tee "$evidence/$format-mach-o.log"
  codesign --verify --deep --strict "$app"
  codesign --display --verbose=4 "$app" 2>&1 | grep -Fx 'Signature=adhoc'
  "$python" "$audit" smoke "$app" 2>&1 | tee "$evidence/$format-smoke.log"
  grep -E 'Using Qt multimedia with FFmpeg version "?7\.1\.6("? |$)' "$evidence/$format-smoke.log"
done
git diff --exit-code -- native/opennow-{core,streamer}/Cargo.lock
mv "$zip" "$dmg" "$work/packages/"
(
  cd "$work/packages"
  shasum -a 256 -- "$name.zip" "$name.dmg" > SHA256SUMS
)
