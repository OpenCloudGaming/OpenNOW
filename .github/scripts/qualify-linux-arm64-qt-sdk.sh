#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "Usage: $0 NEW_EMPTY_DIRECTORY | {prepare|build-sdk|verify-sdk|app} DIRECTORY" >&2
  exit 1
}
case "$#" in
  1) phase=all ;;
  2) phase="$1"; shift ;;
  *) usage ;;
esac
[[ -d "$1" ]] || usage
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
sdk="$root/sdk"
sdl="$sdk/sdl"
qt="$sdk/qt"
app="$root/app"
audit="$repo/opennow-qt/packaging/qt-sdk/verify_linux_arm64.py"
cache="$repo/opennow-qt/packaging/qt-sdk/linux_arm64_sdk_cache.py"
identity="$root/sdk-identity.json"
sdk_env=(env -i PATH=/usr/local/bin:/usr/bin:/bin "HOME=$root/sdk-home" LC_ALL=C CC=/usr/bin/gcc CXX=/usr/bin/g++)
sdk_runtime=("${sdk_env[@]}" "LD_LIBRARY_PATH=$qt/lib:$sdl/lib")

prepare() {
  [[ -z "$(ls -A -- "$root")" ]] || usage
  mkdir "$root/sdk-home"
  "${sdk_env[@]}" python3 "$cache" identity "$sdk" "$repo" > "$identity"
  sha256sum "$identity" | cut -d ' ' -f 1
}

build_sdk() {
  [[ -s "$identity" && ! -e "$sdk" && ! -L "$sdk" ]] || {
    echo "SDK build requires a prepared directory without existing or inexact SDK contents" >&2
    exit 1
  }
  "${sdk_env[@]}" bash "$repo/.github/scripts/build-linux-arm64-qt-sdk.sh" "$root"
  "${sdk_env[@]}" python3 "$cache" record "$sdk" "$identity"
}

verify_sdk() {
  local started=$SECONDS
  rm -f "$root/sdk-verified"
  "${sdk_env[@]}" python3 "$cache" verify "$sdk" "$identity"
  [[ "$("${sdk_runtime[@]}" "$qt/bin/qmake" -query QT_VERSION)" == 6.11.3 ]]
  [[ "$("${sdk_runtime[@]}" "$qt/bin/qmake" -query QT_INSTALL_PREFIX)" == "$qt" ]]
  [[ "$("${sdk_env[@]}" pkg-config --modversion "$sdl/lib/pkgconfig/sdl3.pc")" == 3.2.30 ]]
  "${sdk_env[@]}" cmake "-DQT_PLUGINS_DIR=$qt/plugins" \
    "-DOPENNOW_PLATFORM_PLUGINS_FILE=$root/platform-plugins.txt" \
    -P "$repo/opennow-qt/packaging/SelectLinuxWaylandPlugins.cmake"
  "${sdk_runtime[@]}" python3 "$audit" sdk "$qt" "$sdl" "$root/platform-plugins.txt"
  touch "$root/sdk-verified"
  printf 'SDK verification: %ss\n' "$((SECONDS - started))"
  du -sh "$sdk"
  df -h "$root"
}

case "$phase" in
  all) prepare; build_sdk; verify_sdk ;;
  prepare) prepare; exit ;;
  build-sdk) build_sdk; exit ;;
  verify-sdk) verify_sdk; exit ;;
  app) ;;
  *) usage ;;
esac

[[ -f "$root/sdk-verified" ]] || {
  echo "Verify the selected SDK before qualifying OpenNOW" >&2
  exit 1
}
[[ ! -e "$root/app-build" && ! -e "$app" ]] || {
  echo "OpenNOW qualification requires a fresh app build and install" >&2
  exit 1
}
started=$SECONDS
printf 'Qualification checkout: %s\n' "$(git -C "$repo" rev-parse HEAD)"
gcc --version | sed -n '1p'
rustc -V
jobs=4
cpus="$(python3 -c 'import os, sys; print(",".join(map(str, sorted(os.sched_getaffinity(0))[:int(sys.argv[1])])))' "$jobs")"
archive="$root/ffmpeg-9.0.3.tar.xz"
curl --fail --location --silent --show-error \
  --retry 3 --retry-all-errors --connect-timeout 20 --max-time 600 --retry-max-time 900 \
  --output "$archive" https://ffmpeg.org/releases/ffmpeg-9.0.3.tar.xz
printf '%s  %s\n' ca9648b3add91f598ae8fecdddc18d8e58adc210efff22fd14a3ed39664aa7da "$archive" \
  | sha256sum --check --strict
cmake -G Ninja -S "$repo/opennow-qt" -B "$root/app-build" \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$app" -DCMAKE_INSTALL_LIBDIR=lib \
  "-DCMAKE_PREFIX_PATH=$qt;$sdl" "-DQt6_DIR=$qt/lib/cmake/Qt6" "-DSDL3_DIR=$sdl/lib/cmake/SDL3" \
  -DCMAKE_FIND_USE_PACKAGE_REGISTRY=OFF -DCMAKE_FIND_USE_SYSTEM_PACKAGE_REGISTRY=OFF \
  -DBUILD_TESTING=OFF -DOPENNOW_BLOOD_BACKEND=OFF -DOPENNOW_UPDATE_ED25519_PUBLIC_KEY=
python3 "$audit" cache "$root/app-build/CMakeCache.txt" "$qt" "$sdl"
OPENNOW_FFMPEG_ARCHIVE="$archive" CARGO_BUILD_JOBS=2 \
  taskset --cpu-list "$cpus" cmake --build "$root/app-build" --parallel "$jobs"
cmake --install "$root/app-build"
mv "$root/app-build" "$root/app-build.unavailable"
printf 'OpenNOW download, configure, build and install: %ss\n' "$((SECONDS - started))"
du -sh "$app" "$root/app-build.unavailable"
df -h "$root"

started=$SECONDS
mkdir -m 700 "$root/smoke-home" "$root/smoke-runtime"
runtime=(
  env -i "PATH=/usr/bin:/bin" "HOME=$root/smoke-home" "XDG_RUNTIME_DIR=$root/smoke-runtime" LC_ALL=C
  "LD_LIBRARY_PATH=$app/lib:$qt/lib:$sdl/lib" "QT_PLUGIN_PATH=$qt/plugins" "QML_IMPORT_PATH=$qt/qml"
  QT_QPA_PLATFORM=offscreen QT_MEDIA_BACKEND=ffmpeg QT_QUICK_BACKEND=software
  SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy
)
"${runtime[@]}" python3 "$audit" installed \
  "$app" "$qt" "$sdl" "$root/platform-plugins.txt"
"${runtime[@]}" python3 "$repo/opennow-qt/packaging/verify_linux_package.py" "$app/bin" --libdir lib
"${runtime[@]}" timeout --kill-after=10s 90s "$app/bin/opennow-qt" \
  --smoke-test --allow-multiple-instances --route home --reduced-motion
printf 'Installed OpenNOW audit and smoke: %ss\n' "$((SECONDS - started))"
echo "Unsigned native Linux ARM64 Qt SDK and installed app qualification passed"
