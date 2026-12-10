#!/usr/bin/env bash
set -euo pipefail
umask 022

repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
root="$1"
qt="$root/sdk/qt"
sdl="$root/sdk/sdl"
work="$root/sdk-work"
inputs="$work/inputs"
ffmpeg="$work/qt-ffmpeg"
jobs=4
mkdir "$root/sdk" "$work" "$inputs" "$work/qt-build"
cd "$work"

download() {
  curl --fail --location --silent --show-error \
    --retry 3 --retry-all-errors --connect-timeout 20 --max-time 600 --retry-max-time 900 \
    --output "$inputs/${1##*/}" "$1"
}

verify_sha256() {
  printf '%s  %s\n' "$1" "$inputs/$2" | sha256sum --check --strict
}

started=$SECONDS
qt_download=https://download.qt.io/official_releases/qt/6.11
download "$qt_download/6.11.3/single/qt-everywhere-src-6.11.3.tar.xz"
for patch in CVE-2026-116337-qtbase-6.11-0001.diff CVE-2026-116337-qtbase-6.11-0002.diff \
    CVE-2026-131915-qtbase-6.11.zip CVE-2026-123706-qtdeclarative-6.11.diff; do
  download "$qt_download/$patch"
done
src="$(python3 "$repo/opennow-qt/packaging/qt-sdk/stage_source.py" \
  --cache "$inputs" --destination "$work/qt-source")"
printf 'Qt download and staging: %ss\n' "$((SECONDS - started))"

started=$SECONDS
download https://github.com/libsdl-org/SDL/releases/download/release-3.2.30/SDL3-3.2.30.tar.gz
verify_sha256 4c3b09330d866dc52eb65b66259a6684ad387252ca8c57901b3a2b534eb42e3d SDL3-3.2.30.tar.gz
tar -xzf "$inputs/SDL3-3.2.30.tar.gz" -C "$work"
cmake -G Ninja -S "$work/SDL3-3.2.30" -B "$work/sdl-build" \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$sdl" -DCMAKE_INSTALL_LIBDIR=lib \
  -DSDL_SHARED=ON -DSDL_STATIC=OFF -DSDL_TESTS=OFF -DSDL_EXAMPLES=OFF
cmake --build "$work/sdl-build" --parallel "$jobs"
cmake --install "$work/sdl-build"
printf 'SDL SDK download, build and install: %ss\n' "$((SECONDS - started))"

started=$SECONDS
download https://ffmpeg.org/releases/ffmpeg-7.1.6.tar.xz
verify_sha256 d1406dea139dba8b99409d78222272fe25fe30cc5dad7e11c70874f45e4ed17f ffmpeg-7.1.6.tar.xz
tar -xJf "$inputs/ffmpeg-7.1.6.tar.xz" -C "$work"
(
  cd "$work/ffmpeg-7.1.6"
  ./configure --prefix="$ffmpeg" --enable-shared --disable-static \
    --disable-doc --disable-programs --disable-autodetect --disable-debug \
    --cc="$CC" --cxx="$CXX"
  make -j"$jobs"
  make install
)
printf 'Qt FFmpeg download, build and install: %ss\n' "$((SECONDS - started))"

(
  cd "$work/qt-build"
  export PKG_CONFIG_PATH="$ffmpeg/lib/pkgconfig"
  started=$SECONDS
  "$src/configure" \
    -prefix "$qt" -libdir lib -opensource -confirm-license -release -shared \
    -nomake examples -nomake tests \
    -submodules qtbase,qtshadertools,qtsvg,qtimageformats,qtdeclarative,qtmultimedia,qtwayland \
    -skip qtlanguageserver -skip qtquick3d -skip qtquicktimeline \
    -xcb -feature-vulkan -feature-brotli \
    -feature-ffmpeg -no-feature-gstreamer -ffmpeg-dir "$ffmpeg" -ffmpeg-deploy
  printf 'Qt configure: %ss\n' "$((SECONDS - started))"
  started=$SECONDS
  cmake --build . --parallel "$jobs"
  printf 'Qt build: %ss\n' "$((SECONDS - started))"
  started=$SECONDS
  cmake --install .
  printf 'Qt install: %ss\n' "$((SECONDS - started))"
)
for library in libavcodec.so.61 libavformat.so.61 libavutil.so.59 libswresample.so.5 libswscale.so.8; do
  cmp "$ffmpeg/lib/$library" "$qt/lib/$library"
done
du -sh "$qt" "$sdl" "$work"
df -h "$root"
cd "$root"
rm -rf -- "$work"
