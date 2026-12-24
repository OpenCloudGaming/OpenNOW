while IFS= read -r name; do
  case "$name" in
    QT_*|QT6_*|Qt6*|QTDIR|QML*|QMAKE*|DYLD_*|CMAKE_*|PKG_CONFIG_*|FFMPEG_*|SDL3_*|\
    SDKROOT|TOOLCHAINS|CCC_*|CPATH|C_INCLUDE_PATH|CPLUS_INCLUDE_PATH|OBJC_INCLUDE_PATH|LIBRARY_PATH|COMPILER_PATH|\
    ARCHFLAGS|CFLAGS|CPPFLAGS|CXXFLAGS|OBJCFLAGS|OBJCXXFLAGS|LDFLAGS|CC|CXX|MAKEFLAGS|MFLAGS|\
    CARGO_BUILD_*|CARGO_TARGET_*|CARGO_ENCODED_RUSTFLAGS|RUSTFLAGS|RUSTDOCFLAGS|RUSTC|RUSTC_*|\
    BINDGEN_EXTRA_CLANG_ARGS*|\
    OPENNOW_DATA_DIR|OPENNOW_PICTURES_DIR|OPENNOW_CORE_PATH|OPENNOW_STREAMER_PATH)
      unset "$name" ;;
  esac
done < <(compgen -e)

export DEVELOPER_DIR=/Applications/Xcode_16.4.app/Contents/Developer
export MACOSX_DEPLOYMENT_TARGET=13.0
SDKROOT=$(xcrun --sdk macosx --show-sdk-path)
CC=$(xcrun --sdk macosx --find clang)
CXX=$(xcrun --sdk macosx --find clang++)
export SDKROOT CC CXX
export PKG_CONFIG_LIBDIR="$work/empty-pkgconfig"
pkg_config=$(command -v pkg-config)
ninja=$(command -v ninja)
python=$(command -v python3)

target=(
  "-DCMAKE_OSX_ARCHITECTURES=$arch" "-DCMAKE_OSX_DEPLOYMENT_TARGET=$MACOSX_DEPLOYMENT_TARGET"
  "-DCMAKE_OSX_SYSROOT=$SDKROOT" "-DCMAKE_C_COMPILER=$CC" "-DCMAKE_CXX_COMPILER=$CXX"
  "-DCMAKE_MAKE_PROGRAM=$ninja" "-DPKG_CONFIG_EXECUTABLE=$pkg_config" '-DPKG_CONFIG_USE_CMAKE_PREFIX_PATH=OFF'
  '-DCMAKE_FIND_USE_PACKAGE_REGISTRY=OFF' '-DCMAKE_FIND_USE_SYSTEM_PACKAGE_REGISTRY=OFF'
  "-DCMAKE_IGNORE_PREFIX_PATH=/opt/homebrew;/usr/local;/opt/local;/Library/Frameworks;$HOME/Library/Frameworks"
)

build_sdk() {
  mkdir "$work"/{inputs,ffmpeg-build,qt-build}
  local inputs="$work/inputs" ffmpeg="$work/ffmpeg" src patch prefix
  local qt_release=https://download.qt.io/official_releases/qt/6.11

  fetch() {
    curl --fail --silent --show-error --location --retry 3 --connect-timeout 30 \
      --output "$inputs/${1##*/}" "$1"
  }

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
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$work/sdl-original" \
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
    "$python" "$audit" ffmpeg-cache CMakeCache.txt "$ffmpeg" | tee "$evidence/ffmpeg-cache.log"
    cmake --build . --parallel "$jobs"
    cmake --install .
  )

  mkdir "$sdk"
  mv "$work/qt-original" "$qt"
  mv "$work/sdl-original" "$sdl"
  for prefix in "$work"/{qt-build,sdl-build,staged,SDL3-3.2.30,ffmpeg,ffmpeg-build,ffmpeg-7.1.6}; do
    mv "$prefix" "$prefix.hidden"
  done
}
