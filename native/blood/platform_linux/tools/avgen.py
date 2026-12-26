#!/usr/bin/env python3
"""Write av/generated.blood: field offsets and constants of the FFmpeg OpenNOW ships.

Usage: tools/avgen.py FFMPEG_INCLUDE_DIR   (run from native/blood/platform_linux)

FFMPEG_INCLUDE_DIR is the `include` folder of the bundled FFmpeg build. The offsets are those of a
64-bit Linux build, and are the same on x86-64 and aarch64.
"""
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
VULKAN = HERE.parents[3] / "native/opennow-streamer/vendor/ffmpeg-sys-next/bundled-headers/include"

HEADERS = """libavcodec/avcodec.h libavutil/hwcontext.h libavutil/hwcontext_vulkan.h libavutil/hwcontext_drm.h
libavutil/pixdesc.h libavutil/frame.h libavutil/error.h libavutil/log.h libswscale/swscale.h""".split()

FIELDS = {
    "AVBufferRef": "data",
    "AVPacket": "data size pts dts flags",
    "AVFrame": "data linesize width height format pts buf flags decode_error_flags crop_left crop_top crop_bottom"
    " hw_frames_ctx color_range color_primaries color_trc colorspace chroma_location",
    "AVCodecContext": "opaque flags width height get_format thread_count thread_type hw_frames_ctx hw_device_ctx"
    " extra_hw_frames apply_cropping codec",
    "AVCodec": "name",
    "AVCodecHWConfig": "pix_fmt methods device_type",
    "AVHWDeviceContext": "hwctx",
    "AVHWFramesContext": "device_ctx hwctx sw_format width height",
    "AVVulkanDeviceContext": "inst phys_dev act_dev enabled_dev_extensions nb_enabled_dev_extensions lock_queue"
    " unlock_queue qf nb_qf",
    "AVVulkanDeviceQueueFamily": "idx num flags video_caps",
    "AVVulkanFramesContext": "tiling usage flags img_flags format nb_layers lock_frame unlock_frame",
    "AVVkFrame": "img layout access sem sem_value queue_family",
    "AVDRMFrameDescriptor": "nb_objects objects nb_layers layers",
    "AVDRMObjectDescriptor": "fd size format_modifier",
    "AVDRMLayerDescriptor": "format nb_planes planes",
    "AVDRMPlaneDescriptor": "object_index offset pitch",
    "AVPixFmtDescriptor": "name nb_components log2_chroma_w log2_chroma_h flags comp",
    "AVComponentDescriptor": "depth",
}
SIZES = """AVFrame AVHWFramesContext AVVkFrame AVVulkanDeviceQueueFamily AVDRMFrameDescriptor AVDRMObjectDescriptor
AVDRMLayerDescriptor AVDRMPlaneDescriptor AVComponentDescriptor""".split()

CONSTANTS = """LIBAVCODEC_VERSION_MAJOR LIBAVUTIL_VERSION_MAJOR LIBSWSCALE_VERSION_MAJOR
AVERROR_EOF AVERROR_INVALIDDATA AVERROR_BUG AVERROR_DECODER_NOT_FOUND AV_NOPTS_VALUE
AV_CODEC_ID_H264 AV_CODEC_ID_HEVC AV_CODEC_ID_AV1 AV_CODEC_FLAG_LOW_DELAY FF_THREAD_SLICE FF_THREAD_FRAME
AV_PKT_FLAG_KEY AV_FRAME_FLAG_CORRUPT AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX AV_PIX_FMT_FLAG_RGB
AV_HWFRAME_MAP_READ AV_HWFRAME_MAP_DIRECT AV_VK_FRAME_FLAG_DISABLE_MULTIPLANE SWS_FAST_BILINEAR
AV_HWDEVICE_TYPE_NONE AV_HWDEVICE_TYPE_VULKAN AV_HWDEVICE_TYPE_CUDA AV_HWDEVICE_TYPE_VAAPI
AV_PIX_FMT_NONE AV_PIX_FMT_NV12 AV_PIX_FMT_P010LE AV_PIX_FMT_NV24 AV_PIX_FMT_P410LE AV_PIX_FMT_YUV420P
AV_PIX_FMT_YUVJ420P AV_PIX_FMT_YUV420P10LE AV_PIX_FMT_YUV444P AV_PIX_FMT_VULKAN AV_PIX_FMT_VAAPI AV_PIX_FMT_CUDA
AV_PIX_FMT_DRM_PRIME AV_PIX_FMT_NB AV_LOG_VERBOSE AV_LOG_DEBUG
AVCOL_RANGE_UNSPECIFIED AVCOL_RANGE_MPEG AVCOL_RANGE_JPEG
AVCOL_SPC_UNSPECIFIED AVCOL_SPC_BT709 AVCOL_SPC_BT470BG AVCOL_SPC_SMPTE170M AVCOL_SPC_BT2020_NCL AVCOL_SPC_BT2020_CL
AVCOL_TRC_UNSPECIFIED AVCOL_TRC_BT709 AVCOL_TRC_SMPTE170M AVCOL_TRC_IEC61966_2_1 AVCOL_TRC_BT2020_10
AVCOL_TRC_BT2020_12 AVCOL_TRC_SMPTE2084 AVCOL_TRC_ARIB_STD_B67 AVCOL_TRC_LINEAR
AVCOL_PRI_UNSPECIFIED AVCOL_PRI_BT709 AVCOL_PRI_BT2020 AVCOL_PRI_SMPTE432 AVCOL_PRI_EBU3213
AVCHROMA_LOC_UNSPECIFIED AVCHROMA_LOC_LEFT AVCHROMA_LOC_CENTER AVCHROMA_LOC_TOPLEFT AVCHROMA_LOC_BOTTOM""".split()

lines = [f"#include <{h}>" for h in HEADERS] + ["#include <stddef.h>", "#include <stdio.h>", "int main(void) {"]


def emit(name, kind, value):
    fmt, cast = ("%lld", "(long long)") if kind.startswith("i") else ("%llu", "(unsigned long long)")
    lines.append(f'printf("pub const {name}: {kind} = {fmt}\\n", {cast}({value}));')


for struct, fields in FIELDS.items():
    for field in fields.split():
        emit(f"{struct.upper()}_{field.upper()}", "u64", f"offsetof({struct}, {field})")
for struct in SIZES:
    emit(f"SIZEOF_{struct.upper()}", "u64", f"sizeof({struct})")
for name in CONSTANTS:
    kind = "i64" if name == "AV_NOPTS_VALUE" else "u64" if name == "AV_PIX_FMT_FLAG_RGB" else "i32"
    emit(name, kind, name)
lines.append("}")

with tempfile.TemporaryDirectory() as scratch:
    source, program = Path(scratch, "avgen.c"), Path(scratch, "avgen")
    source.write_text("\n".join(lines))
    subprocess.run(["cc", "-w", "-I", sys.argv[1], "-I", str(VULKAN), "-o", program, source], check=True)
    body = subprocess.run([program], check=True, capture_output=True, text=True).stdout
version = Path(sys.argv[1], "libavutil/ffversion.h").read_text().split('"')[1]
(HERE.parent / "av/generated.blood").write_text(
    f"/// Field offsets and constants of FFmpeg {version} on 64-bit Linux. Written by tools/avgen.py; run it\n"
    "/// again instead of changing this file.\nnamespace platform_linux.av\n\n" + body)
