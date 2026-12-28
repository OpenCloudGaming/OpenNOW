#!/usr/bin/env bash
# Builds the shared FFmpeg libraries that the Linux streamer loads, from the release and patches Rust links.
# Only the decoders that platform_linux opens are in them, a small part of FFmpeg that builds much faster.
# usage: ffmpeg.sh SYS_CRATE OUTPUT_DIR
#   SYS_CRATE is native/opennow-streamer/vendor/ffmpeg-sys-next. OPENNOW_FFMPEG_ARCHIVE names an offline
#   source archive, as it does for the Rust build. CROSS_COMPILE=aarch64-linux-gnu- builds for ARM64 with that GCC.
set -euo pipefail

crate=$(cd "$1" && pwd)
out=$(mkdir -p "$2" && cd "$2" && pwd)
release=$(sed -n 's/^const FFMPEG_RELEASE: &str = "\(.*\)";$/\1/p' "$crate/build.rs")
patches=("$crate"/patches/common/*.patch)
options=()
machine=$(uname -m)
if [ -n "${CROSS_COMPILE:-}" ]; then
    machine=${CROSS_COMPILE%%-*}
    options+=(--enable-cross-compile --cross-prefix="$CROSS_COMPILE" --arch="$machine" --target-os=linux)
fi
if [ "$machine" = aarch64 ]; then
    patches+=("$crate"/patches/v4l2-request/*.patch)
    options+=(--enable-libudev --enable-v4l2-request --enable-hwaccel="$(printf '%s,' {h264,hevc,av1}_v4l2request)")
fi
libraries=(libavutil.so.61 libavcodec.so.63 libswscale.so.10)
stamp=$(cat "$0" "$crate/build.rs" "${patches[@]}" | sha256sum | cut -d' ' -f1)
[ "$(cat "$out/ffmpeg.stamp" 2>/dev/null)" = "$stamp" ] && exit 0

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/source"
if [ -n "${OPENNOW_FFMPEG_ARCHIVE:-}" ]; then
    tar -xf "$OPENNOW_FFMPEG_ARCHIVE" --strip-components=1 -C "$work/source"
else
    git clone -q --depth=1 -b "n$release" -c advice.detachedHead=false https://github.com/FFmpeg/FFmpeg "$work/source"
fi
cd "$work/source"
for patch in "${patches[@]}"; do patch -s -p1 --forward --fuzz=0 < "$patch"; done
export PKG_CONFIG_PATH="$crate/bundled-headers/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
./configure --prefix="$work/install" --enable-shared --disable-static --enable-pic --enable-pthreads \
    --disable-debug --enable-stripping --disable-autodetect --disable-programs --disable-doc \
    --disable-avdevice --disable-avfilter --disable-avformat --disable-swresample \
    --disable-everything --enable-decoder=h264,hevc,av1 \
    --enable-hwaccel="$(printf '%s,' {h264,hevc,av1}_{vaapi,nvdec,vulkan})" \
    --enable-vaapi --enable-libdrm --enable-vulkan --enable-ffnvcodec --enable-cuda --enable-cuvid --enable-nvdec \
    "${options[@]}" --extra-cflags="-w -I$crate/bundled-headers/include" >/dev/null
make -s -j"$(nproc)" >/dev/null
# CPack sets DESTDIR when it finishes a build itself.
make -s install DESTDIR= >/dev/null
for library in "${libraries[@]}"; do cp -L "$work/install/lib/$library" "$out/$library"; done
echo "$stamp" > "$out/ffmpeg.stamp"
