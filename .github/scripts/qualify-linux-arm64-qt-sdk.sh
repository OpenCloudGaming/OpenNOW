#!/usr/bin/env bash
set -euo pipefail

[[ $# == 1 && -d "$1" && -z "$(ls -A -- "$1")" ]] || {
  echo "Usage: $0 NEW_EMPTY_DIRECTORY" >&2
  exit 1
}
source /etc/os-release
if [[ "$ID/$VERSION_ID/$VERSION_CODENAME" != ubuntu/24.04/noble ||
      "$(uname -m)/$(dpkg --print-architecture)" != aarch64/arm64 ||
      "$(getconf GNU_LIBC_VERSION)" != "glibc 2.39" ||
      "$(rustc -vV | sed -n 's/^host: //p')" != aarch64-unknown-linux-gnu ]]; then
  echo "Qualification requires native Ubuntu 24.04 ARM64 (glibc 2.39) and a native Rust toolchain" >&2
  exit 1
fi
export LC_ALL=C CC=/usr/bin/gcc CXX=/usr/bin/g++
unset CMAKE_PREFIX_PATH LD_LIBRARY_PATH LD_PRELOAD PKG_CONFIG_PATH PKG_CONFIG_LIBDIR PKG_CONFIG_SYSROOT_DIR
unset QT_PLUGIN_PATH QT_QPA_PLATFORM_PLUGIN_PATH QML_IMPORT_PATH QML2_IMPORT_PATH QT_HOST_PATH

repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
root="$(realpath -- "$1")"
inputs="$root/inputs"
sdl="$root/sdl"
ffmpeg="$root/qt-ffmpeg"
qt="$root/qt"
app="$root/app"
jobs=4
cpus="$(python3 -c 'import os, sys; print(",".join(map(str, sorted(os.sched_getaffinity(0))[:int(sys.argv[1])])))' "$jobs")"
mkdir "$inputs" "$root/qt-build"
printf 'Qualification checkout: %s\n' "$(git -C "$repo" rev-parse HEAD)"
gcc --version | sed -n '1p'
rustc -V

download() {
  curl --fail --location --silent --show-error \
    --retry 3 --retry-all-errors --connect-timeout 20 --max-time 600 --retry-max-time 900 \
    --output "$inputs/${1##*/}" "$1"
}

verify_sha256() {
  printf '%s  %s\n' "$1" "$inputs/$2" | sha256sum --check --strict
}

qt_download=https://download.qt.io/official_releases/qt/6.11
download "$qt_download/6.11.3/single/qt-everywhere-src-6.11.3.tar.xz"
for patch in CVE-2026-116337-qtbase-6.11-0001.diff CVE-2026-116337-qtbase-6.11-0002.diff \
    CVE-2026-131915-qtbase-6.11.zip CVE-2026-123706-qtdeclarative-6.11.diff; do
  download "$qt_download/$patch"
done
src="$(python3 "$repo/opennow-qt/packaging/qt-sdk/stage_source.py" \
  --cache "$inputs" --destination "$root/qt-source")"

download https://github.com/libsdl-org/SDL/releases/download/release-3.2.30/SDL3-3.2.30.tar.gz
verify_sha256 4c3b09330d866dc52eb65b66259a6684ad387252ca8c57901b3a2b534eb42e3d SDL3-3.2.30.tar.gz
tar -xzf "$inputs/SDL3-3.2.30.tar.gz" -C "$root"
cmake -G Ninja -S "$root/SDL3-3.2.30" -B "$root/sdl-build" \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$sdl" -DCMAKE_INSTALL_LIBDIR=lib \
  -DSDL_SHARED=ON -DSDL_STATIC=OFF -DSDL_TESTS=OFF -DSDL_EXAMPLES=OFF
cmake --build "$root/sdl-build" --parallel "$jobs"
cmake --install "$root/sdl-build"
[[ "$(PKG_CONFIG_PATH="$sdl/lib/pkgconfig" pkg-config --modversion sdl3)" == 3.2.30 ]]

download https://ffmpeg.org/releases/ffmpeg-7.1.6.tar.xz
verify_sha256 d1406dea139dba8b99409d78222272fe25fe30cc5dad7e11c70874f45e4ed17f ffmpeg-7.1.6.tar.xz
tar -xJf "$inputs/ffmpeg-7.1.6.tar.xz" -C "$root"
(
  cd "$root/ffmpeg-7.1.6"
  ./configure --prefix="$ffmpeg" --enable-shared --disable-static \
    --disable-doc --disable-programs --disable-autodetect
  make -j"$jobs"
  make install
)

(
  cd "$root/qt-build"
  export PKG_CONFIG_PATH="$ffmpeg/lib/pkgconfig"
  "$src/configure" \
    -prefix "$qt" -libdir lib -opensource -confirm-license -release -shared \
    -nomake examples -nomake tests \
    -submodules qtbase,qtshadertools,qtsvg,qtimageformats,qtdeclarative,qtmultimedia,qtwayland \
    -skip qtlanguageserver -skip qtquick3d -skip qtquicktimeline \
    -xcb -feature-vulkan -feature-brotli \
    -feature-ffmpeg -no-feature-gstreamer -ffmpeg-dir "$ffmpeg" -ffmpeg-deploy
  cmake --build . --parallel "$jobs"
  cmake --install .
)
[[ "$("$qt/bin/qmake" -query QT_VERSION)" == 6.11.3 ]]
[[ "$("$qt/bin/qmake" -query QT_INSTALL_PREFIX)" == "$qt" ]]
for library in libavcodec.so.61 libavformat.so.61 libavutil.so.59 libswresample.so.5 libswscale.so.8; do
  cmp "$ffmpeg/lib/$library" "$qt/lib/$library"
done
mv "$ffmpeg" "$ffmpeg.unavailable"
cmake "-DQT_PLUGINS_DIR=$qt/plugins" "-DOPENNOW_PLATFORM_PLUGINS_FILE=$root/platform-plugins.txt" \
  -P "$repo/opennow-qt/packaging/SelectLinuxWaylandPlugins.cmake"

download https://ffmpeg.org/releases/ffmpeg-9.0.3.tar.xz
verify_sha256 ca9648b3add91f598ae8fecdddc18d8e58adc210efff22fd14a3ed39664aa7da ffmpeg-9.0.3.tar.xz
cmake -G Ninja -S "$repo/opennow-qt" -B "$root/app-build" \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$app" -DCMAKE_INSTALL_LIBDIR=lib \
  "-DCMAKE_PREFIX_PATH=$qt;$sdl" "-DQt6_DIR=$qt/lib/cmake/Qt6" "-DSDL3_DIR=$sdl/lib/cmake/SDL3" \
  -DCMAKE_FIND_USE_PACKAGE_REGISTRY=OFF -DCMAKE_FIND_USE_SYSTEM_PACKAGE_REGISTRY=OFF \
  -DBUILD_TESTING=OFF -DOPENNOW_UPDATE_ED25519_PUBLIC_KEY=
grep -E '^(Qt6[A-Za-z0-9]*|SDL3)_DIR:[^=]+=' "$root/app-build/CMakeCache.txt" |
  while IFS='=' read -r key path; do
    case "$key" in
      Qt6*) [[ "$path/" == "$qt/lib/cmake/"* ]] ;;
      SDL3*) [[ "$path" == "$sdl/lib/cmake/SDL3" ]] ;;
    esac || { echo "Unexpected package source: $key=$path" >&2; exit 1; }
  done
OPENNOW_FFMPEG_ARCHIVE="$inputs/ffmpeg-9.0.3.tar.xz" CARGO_BUILD_JOBS=2 \
  taskset --cpu-list "$cpus" cmake --build "$root/app-build" --parallel "$jobs"
cmake --install "$root/app-build"
mv "$root/app-build" "$root/app-build.unavailable"

mkdir -m 700 "$root/smoke-home" "$root/smoke-runtime"
runtime=(
  env -i "PATH=/usr/bin:/bin" "HOME=$root/smoke-home" "XDG_RUNTIME_DIR=$root/smoke-runtime" LC_ALL=C
  "LD_LIBRARY_PATH=$app/lib:$qt/lib:$sdl/lib" "QT_PLUGIN_PATH=$qt/plugins" "QML_IMPORT_PATH=$qt/qml"
  QT_QPA_PLATFORM=offscreen QT_MEDIA_BACKEND=ffmpeg QT_QUICK_BACKEND=software
  SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy
)
"${runtime[@]}" python3 "$repo/opennow-qt/packaging/qt-sdk/verify_linux_arm64.py" \
  "$app" "$qt" "$sdl" "$root/platform-plugins.txt"
"${runtime[@]}" python3 "$repo/opennow-qt/packaging/verify_linux_package.py" "$app/bin" --libdir lib
"${runtime[@]}" timeout --kill-after=10s 90s "$app/bin/opennow-qt" \
  --smoke-test --allow-multiple-instances --route home --reduced-motion
echo "Unsigned native Linux ARM64 Qt SDK and installed app qualification passed"
