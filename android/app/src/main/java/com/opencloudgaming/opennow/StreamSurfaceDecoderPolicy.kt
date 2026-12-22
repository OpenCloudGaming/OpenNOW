package com.opencloudgaming.opennow

import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build

/** Reported direct 1080p and HEVC 720p offsets on Vivo Y56 running Android 15. Keep the user's output choice saved. */
internal fun needsVivoY56TextureOutput(
    settings: StreamSettings,
    manufacturer: String = Build.MANUFACTURER.orEmpty(),
    model: String = Build.MODEL.orEmpty(),
    device: String = Build.DEVICE.orEmpty(),
    sdk: Int = Build.VERSION.SDK_INT,
): Boolean = sdk == 35 && manufacturer.equals("vivo", ignoreCase = true) &&
    (model.equals("V2311", ignoreCase = true) || device.equals("V2225", ignoreCase = true)) &&
    (settings.codec == VideoCodec.H264 || settings.codec == VideoCodec.H265) &&
    when (streamResolutionPixels(settings)) {
        1920 to 1080 -> true
        1280 to 720 -> settings.codec == VideoCodec.H265
        else -> false
    }

/** Shader processing and ten-bit SDR keep the established texture/color path. */
internal fun shouldPreferDirectSdrSurface(
    settings: StreamSettings,
    playStoreRelease: Boolean = BuildConfig.PLAY_STORE_RELEASE,
    needsTextureOutput: Boolean = needsVivoY56TextureOutput(settings),
): Boolean {
    val output = if (settings.videoOutput == StreamVideoOutput.Default) {
        defaultStreamVideoOutput(playStoreRelease)
    } else settings.videoOutput
    return output == StreamVideoOutput.MediaCodecSurface && !needsTextureOutput && !settings.hdrEnabled &&
        !settings.usesTenBitStreamProfile() && !streamSharpnessShaderActive(
            streamSharpnessShaderStrength(settings.streamSharpeningEnabled, settings.streamSharpeningAmount),
        )
}

internal fun sdrSurfaceDecoderConfiguration(
    codec: VideoCodec,
    approvedDecoderName: String,
    width: Int,
    height: Int,
    fps: Int,
    tunePerformance: Boolean,
    lowLatency: Boolean,
    standardLowLatency: Boolean,
): SurfaceDecoderConfiguration? {
    if (width <= 0 || height <= 0 || fps <= 0) return null
    val mime = codec.mediaMimeType()
    val name = LowLatencyVideoDecoder.selectStreamCodecName(approvedDecoderName, lowLatency)
    val supported = runCatching {
        val info = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.firstOrNull { it.name == name }
            ?: return@runCatching false
        !info.isEncoder && CodecProbe.isOpenNowHardwareDecoderAllowed(info) &&
            info.getCapabilitiesForType(mime).videoCapabilities?.areSizeAndRateSupported(width, height, fps.toDouble()) == true
    }.getOrDefault(false)
    if (!supported) return null
    val format = MediaFormat.createVideoFormat(mime, width, height).apply {
        // Stream FPS is not capped to the display rate. 120/240/360 retain their exact hint.
        setInteger(MediaFormat.KEY_FRAME_RATE, fps)
        if (tunePerformance) LowLatencyVideoDecoder.applyStreamFormat(this, name, fps, lowLatency, standardLowLatency)
    }
    return SurfaceDecoderConfiguration(name, format) { decoder ->
        LowLatencyVideoDecoder.applyStreamParameters({ decoder.setParameters(it) }, lowLatency, standardLowLatency)
    }
}

internal fun hdrSurfaceDecoder(
    fps: Int,
    surface: () -> DecoderSurfaceTarget?,
    presentationMode: SurfacePresentationMode = SurfacePresentationMode.MediaCadence,
): MediaCodecSurfaceVideoDecoder =
    MediaCodecSurfaceVideoDecoder(fps, surface, hdr = true, presentationMode = presentationMode) { width, height, rate ->
        StreamHdr.decoderName(width, height, rate)?.let { name ->
            SurfaceDecoderConfiguration(name, StreamHdr.format(width, height, rate))
        }
    }
