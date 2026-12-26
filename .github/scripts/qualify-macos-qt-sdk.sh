set -euo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd -P)
arch=${OPENNOW_MACOS_ARCH:?}
rust_target=${OPENNOW_RUST_TARGET:?}
case "$arch:$rust_target" in
  arm64:aarch64-apple-darwin|x86_64:x86_64-apple-darwin) ;;
  *) echo "Invalid macOS architecture and Rust target: $arch, $rust_target" >&2; exit 1 ;;
esac

host=$(uname -m)
if [[ "$(uname -s):$host" != "Darwin:$arch" ]] ||
    [[ "$(sysctl -in sysctl.proc_translated)" == 1 ]]; then
  echo "Qualification requires a native $arch macOS host" >&2
  exit 1
fi

requested=${1:?Pass a new absolute work directory outside the repository}
phase=${2:-all}
cache_hit=${3:-false}
case "$phase:$cache_hit" in
  all:false|init:false|sdk:false|sdk:true|app:false) ;;
  *) echo "Invalid qualification phase or SDK cache status" >&2; exit 1 ;;
esac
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
if [[ "$phase" == all || "$phase" == init ]]; then
  mkdir -m 700 "$work"
  mkdir "$work"/{evidence,packages,empty-pkgconfig}
elif [[ ! -d "$work" || -L "$work" || ! -O "$work" ]]; then
  echo "Qualification requires its initialized private work directory" >&2
  exit 1
fi
evidence="$work/evidence"
exec > >(tee -a "$evidence/qualification.log") 2>&1

source "$repo/.github/scripts/build-macos-qt-sdk.sh"
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-1.99.0}"
rust_linker="CARGO_TARGET_$(printf '%s' "$rust_target" | tr '[:lower:]-' '[:upper:]_')_LINKER"
export "$rust_linker=$CC"
audit="$repo/opennow-qt/packaging/qt-sdk/macos_qualification.py"
cache_tool="$repo/opennow-qt/packaging/qt-sdk/macos_sdk_cache.py"
jobs=4

sdk="$work/sdk-cache"
sdl="$sdk/sdl"
qt="$sdk/qt-relocated"
build="$work/app-build"

validate_tools() {
  git -C "$repo" rev-parse HEAD 'HEAD^{tree}'
  sw_vers
  xcodebuild -version | tee "$evidence/xcode.txt"
  grep -Fx 'Build version 16F6' "$evidence/xcode.txt"
  sdk_version=$(xcrun --sdk macosx --show-sdk-version)
  [[ "$sdk_version" == 15.5 ]]
  printf 'SDK=%s\nhost=%s\ntarget=%s\nRust target=%s\nminimum macOS=%s\npkg-config=%s\n' \
    "$SDKROOT" "$host" "$arch" "$rust_target" "$MACOSX_DEPLOYMENT_TARGET" "$pkg_config"
  "$CC" --version | tee "$evidence/clang.txt"
  "$CXX" --version | tee "$evidence/clangxx.txt"
  cmake --version | tee "$evidence/cmake.txt"
  grep -Fx 'cmake version 3.31.10' "$evidence/cmake.txt"
  "$ninja" --version | tee "$evidence/ninja.txt"
  grep -Ex '1\.13\.0(\.git\.kitware\.jobserver-pipe-1)?' "$evidence/ninja.txt"
  "$python" --version | tee "$evidence/python.txt"
  grep -Fx 'Python 3.12.10' "$evidence/python.txt"
  "$pkg_config" --version | tee "$evidence/pkg-config.txt"
  rustc -vV | tee "$evidence/rustc.txt"
  grep -Fx "host: $rust_target" "$evidence/rustc.txt"
  grep -Fx "release: $RUSTUP_TOOLCHAIN" "$evidence/rustc.txt"
  cargo --version
}

identify_sdk() {
  local output=$1
  local flags=() flag sdk_settings sdk_build host_os_build pkg_config_sha make_version
  for flag in "${target[@]}"; do
    flags+=("--cmake-flag=$flag")
  done
  sdk_settings=$(shasum -a 256 -- "$SDKROOT/SDKSettings.json")
  sdk_build=$(xcrun --sdk macosx --show-sdk-build-version)
  host_os_build=$(sw_vers -buildVersion)
  pkg_config_sha=$(shasum -a 256 -- "$pkg_config")
  make_version=$(make --version)
  "$python" "$cache_tool" identity "$repo" "$output" \
    "host=$host" "target=$arch" "deployment=$MACOSX_DEPLOYMENT_TARGET" \
    "host_os_build=$host_os_build" "developer_dir=$DEVELOPER_DIR" \
    "xcode=$(cat "$evidence/xcode.txt")" "sdk_path=$SDKROOT" "sdk_version=$sdk_version" \
    "sdk_build=$sdk_build" "sdk_settings=${sdk_settings%% *}" \
    "cc=$CC" "cc_version=$(cat "$evidence/clang.txt")" \
    "cxx=$CXX" "cxx_version=$(cat "$evidence/clangxx.txt")" \
    "cmake=$(cat "$evidence/cmake.txt")" "ninja=$(cat "$evidence/ninja.txt")" \
    "python=$(cat "$evidence/python.txt")" "pkg_config=$(cat "$evidence/pkg-config.txt")" \
    "pkg_config_sha=${pkg_config_sha%% *}" "make=$make_version" "${flags[@]}"
}

verify_sdk() {
  "$python" "$audit" sdk "$qt" "$arch" | tee "$evidence/sdk-mach-o.log"
  "$python" "$audit" sdl-sdk "$sdl" "$arch" | tee "$evidence/sdl-mach-o.log"
  [[ "$("$qt/bin/qtpaths" --qt-version)" == 6.11.3 ]]
  [[ "$("$qt/bin/qtpaths" --query QT_INSTALL_PREFIX)" == "$qt" ]]

  mkdir "$work/sdk-probe"
  cat > "$work/sdk-probe/CMakeLists.txt" <<'EOF'
cmake_minimum_required(VERSION 3.24)
project(QualificationSdkProbe LANGUAGES CXX)
find_package(Qt6 6.11.3 EXACT REQUIRED COMPONENTS Quick QuickControls2 Gui Network Multimedia Test ShaderTools Svg)
find_package(SDL3 3.2.30 EXACT REQUIRED CONFIG)
add_executable(sdk-probe probe.cpp)
target_link_libraries(sdk-probe PRIVATE Qt6::Core SDL3::SDL3)
EOF
  cat > "$work/sdk-probe/probe.cpp" <<'EOF'
#include <QtCore/qglobal.h>
#include <SDL3/SDL_version.h>
#include <cstring>

int main() {
    return std::strcmp(qVersion(), "6.11.3") == 0 && SDL_GetVersion() == SDL_VERSIONNUM(3, 2, 30) ? 0 : 1;
}
EOF
  cmake -S "$work/sdk-probe" -B "$work/sdk-probe-build" -G Ninja "${target[@]}" \
    -DCMAKE_BUILD_TYPE=Release "-DCMAKE_PREFIX_PATH=$qt;$sdl" \
    -DQt6_DIR="$qt/lib/cmake/Qt6" -DSDL3_DIR="$sdl/lib/cmake/SDL3"
  "$python" "$audit" app-cache "$work/sdk-probe-build/CMakeCache.txt" "$qt" "$sdl"
  cmake --build "$work/sdk-probe-build" --parallel "$jobs"
  "$work/sdk-probe-build/sdk-probe"
}

if [[ "$phase" == all || "$phase" == init ]]; then
  validate_tools
  identify_sdk "$evidence/sdk-inputs.json" | tee "$evidence/sdk-key.txt"
fi
if [[ "$phase" == init ]]; then
  exit 0
fi
if [[ "$phase" == all || "$phase" == sdk ]]; then
  identity="$evidence/sdk-inputs.json"
  if [[ "$phase" == sdk ]]; then
    validate_tools
    identify_sdk "$evidence/sdk-current-inputs.json"
    if ! cmp -s "$identity" "$evidence/sdk-current-inputs.json"; then
      echo "SDK build inputs changed after cache lookup" >&2
      exit 1
    fi
    rm "$evidence/sdk-current-inputs.json"
  fi
  if [[ "$cache_hit" == true ]]; then
    echo "Revalidating an exact SDK cache hit"
    "$python" "$cache_tool" verify "$sdk" "$identity" | tee "$evidence/sdk-provenance.json"
  else
    if [[ -e "$sdk" || -L "$sdk" ]]; then
      echo "Refusing to use an SDK cache without an exact hit" >&2
      exit 1
    fi
    echo "Building the SDK from pinned sources"
    build_sdk
  fi
  verify_sdk
  if [[ "$cache_hit" != true ]]; then
    "$python" "$cache_tool" record "$sdk" "$identity" \
      "$(git -C "$repo" rev-parse HEAD)" "$(git -C "$repo" rev-parse 'HEAD^{tree}')" \
      | tee "$evidence/sdk-provenance.json"
  fi
  du -sh "$sdk" "$qt" "$sdl" | tee "$evidence/sdk-cache-size.log"
  touch "$work/sdk-verified"
fi
if [[ "$phase" == sdk ]]; then
  exit 0
fi
test -f "$work/sdk-verified"

cd "$repo"
cargo test --manifest-path native/opennow-core/Cargo.toml --locked --jobs "$jobs" --target "$rust_target" \
  --target-dir "$work/core-tests"
cargo test --manifest-path native/opennow-streamer/Cargo.toml --locked --jobs "$jobs" --target "$rust_target" \
  --target-dir "$work/streamer-tests" -p opennow-streamer-platform-macos \
  -p opennow-streamer-protocol -p opennow-streamer-ffi -p opennow-awdl-helper

cmake -S opennow-qt -B "$build" -G Ninja "${target[@]}" -DCMAKE_BUILD_TYPE=Release \
  -DOPENNOW_BLOOD_BACKEND=OFF -DOPENNOW_RUST_TARGET="$rust_target" -DQt6_DIR="$qt/lib/cmake/Qt6" -DSDL3_DIR="$sdl/lib/cmake/SDL3" \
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

for prefix in "$sdk" "$build" "$work/stage" "$work/sdk-probe-build"; do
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
