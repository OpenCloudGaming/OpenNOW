package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.webrtc.EncodedImage
import org.webrtc.VideoCodecStatus
import org.webrtc.VideoDecoder

class VideoDecoderPerformanceTest {
    @Test
    fun allwinner720pCropMatchesTheFullPaddedSliceOnly() {
        assertTrue(allwinnerHevcNeeds720pCrop(1280, 736, 736, 0, 0, 1279, 735))
        assertFalse(allwinnerHevcNeeds720pCrop(1280, 736, 736, 0, 0, 1279, 719))
        assertFalse(allwinnerHevcNeeds720pCrop(1280, 720, 736, 0, 0, 1279, 719))
        assertFalse(allwinnerHevcNeeds720pCrop(1280, 736, null, 0, 0, 1279, 735))
        assertFalse(allwinnerHevcNeeds720pCrop(1280, 736, 736, 0, 16, 1279, 735))
    }

    @Test
    fun qualcommLowLatencyOperatingRateDoesNotUnderRequestHighFps() {
        assertEquals(120, vendorLowLatencyOperatingRate("c2.qti.avc.decoder", 60))
        assertEquals(120, vendorLowLatencyOperatingRate("OMX.qcom.video.decoder.avc", 120))
        assertEquals(240, vendorLowLatencyOperatingRate("c2.qti.hevc.decoder", 240))
        assertEquals(360, vendorLowLatencyOperatingRate("c2.qti.av1.decoder", 360))
    }

    @Test
    fun highFpsDecoderTuningPreservesExactUserSelection() {
        assertEquals(120, mediaCodecPerformanceTargetFps(120))
        assertEquals(240, mediaCodecPerformanceTargetFps(240))
        assertEquals(340, mediaCodecPerformanceTargetFps(340))
        assertEquals(360, mediaCodecPerformanceTargetFps(360))
    }

    @Test
    fun sixtyFpsUsesRealtimeDecoderScheduling() {
        assertEquals(60, mediaCodecPerformanceTargetFps(60))
    }

    @Test
    fun lowFpsDoesNotRequireDecoderPerformanceOverride() {
        assertNull(mediaCodecPerformanceTargetFps(30))
    }

    @Test
    fun lowFpsTvHardwareUsesStartupCleanupWithoutTuning() {
        val hardware = fakeDecoder()
        for (fps in listOf(30, 59)) {
            val guarded = protectLowFpsTvDecoder(hardware, hardware, fps, androidTv = true)
            assertTrue(guarded is LowLatencyVideoDecoder)
            assertEquals("test+opennow-untuned", guarded?.implementationName)
        }
    }

    @Test
    fun lowFpsTvCleanupLeavesPhonesFallbacksAndSixtyFpsBypassAlone() {
        val hardware = fakeDecoder()
        val fallback = fakeDecoder()
        assertSame(hardware, protectLowFpsTvDecoder(hardware, hardware, 30, androidTv = false))
        assertSame(fallback, protectLowFpsTvDecoder(fallback, hardware, 30, androidTv = true))
        assertSame(fallback, protectLowFpsTvDecoder(fallback, null, 30, androidTv = true))
        assertNull(protectLowFpsTvDecoder(null, null, 30, androidTv = true))
        for (fps in listOf(60, 120, 240)) {
            assertSame(hardware, protectLowFpsTvDecoder(hardware, hardware, fps, androidTv = true))
        }
    }

    @Test
    fun mediaTekSiblingSelectionRespectsAvailabilityAndUntunedRetry() {
        for (type in listOf("avc", "hevc", "av1")) {
            val base = "c2.mtk.$type.decoder"
            val variant = "$base.lowlatency"
            assertEquals(variant, selectMediaTekDecoder(base, true) { it })
            assertEquals(base, selectMediaTekDecoder(base, true) { null })
            assertEquals(base, selectMediaTekDecoder(base, false) { error("untuned retry") })
            assertEquals(variant, selectMediaTekDecoder(variant, true) { error("already selected") })
        }
        val other = "c2.qti.hevc.decoder"
        assertEquals(other, selectMediaTekDecoder(other, true) { error("unrelated vendor") })
    }

    @Test
    fun surfaceChecksStreamSizeAndRateBeforeCommittingToVariant() {
        val base = "c2.mtk.hevc.decoder"
        val variant = "$base.lowlatency"
        assertEquals(variant, supportedSurfaceDecoder(base, variant) { true })
        assertEquals(base, supportedSurfaceDecoder(base, variant) { it == base })
        assertNull(supportedSurfaceDecoder(base, variant) { false })
    }

    @Test
    fun mediaTekStandardLowLatencyRequiresAdvertisedSupportAtSixtyFps() {
        assertTrue(
            shouldEnableStandardLowLatency(
                decoderImplementationName = "c2.mtk.avc.decoder",
                requestedFps = 60,
                featureAdvertised = true,
            ),
        )
        assertFalse(
            shouldEnableStandardLowLatency(
                decoderImplementationName = "c2.mtk.avc.decoder",
                requestedFps = 30,
                featureAdvertised = true,
            ),
        )
        assertFalse(
            shouldEnableStandardLowLatency(
                decoderImplementationName = "c2.mtk.hevc.decoder",
                requestedFps = 60,
                featureAdvertised = false,
            ),
        )
        assertFalse(
            shouldEnableStandardLowLatency(
                decoderImplementationName = "c2.qti.avc.decoder",
                requestedFps = 60,
                featureAdvertised = true,
            ),
        )
    }

    @Test
    fun onlyAdvertisedExynosAvcAndHevcGetThePlatformHint() {
        for (name in listOf("c2.exynos.h264.decoder", "C2.EXYNOS.HEVC.DECODER")) {
            assertTrue(shouldEnableStandardLowLatency(name, 60, true))
            assertTrue(shouldEnableStandardLowLatency(name, 120, true))
            assertFalse(shouldEnableStandardLowLatency(name, 30, true))
            assertFalse(shouldEnableStandardLowLatency(name, 60, false))
        }
        assertFalse(shouldEnableStandardLowLatency("c2.exynos.av1.decoder", 60, true))
        assertFalse(shouldEnableStandardLowLatency("c2.exynos.h264.decoder.secure", 60, true))
        assertFalse(shouldEnableStandardLowLatency(null, 60, true))
    }

    @Test
    fun approvedHardwareDecoderGetsMediaCodecTuning() {
        val hardwareDecoder = fakeDecoder()

        assertTrue(
            shouldUseMediaCodecDecoderTuning(
                selectedDecoder = hardwareDecoder,
                approvedHardwareDecoder = hardwareDecoder,
                requestedFps = 60,
                lowLatencyEnabled = false,
            ),
        )
    }

    @Test
    fun qualcommH264SixtyFpsBypassesPerformanceWrapper() {
        val hardwareDecoder = fakeDecoder()

        assertFalse(
            shouldUseMediaCodecDecoderTuning(
                selectedDecoder = hardwareDecoder,
                approvedHardwareDecoder = hardwareDecoder,
                requestedFps = 60,
                lowLatencyEnabled = false,
                codec = VideoCodec.H264,
                decoderImplementationName = "c2.qti.avc.decoder",
            ),
        )
    }

    @Test
    fun qualcommGuardDoesNotDisableOtherPerformanceTuning() {
        val hardwareDecoder = fakeDecoder()

        assertTrue(
            shouldUseMediaCodecDecoderTuning(
                selectedDecoder = hardwareDecoder,
                approvedHardwareDecoder = hardwareDecoder,
                requestedFps = 120,
                lowLatencyEnabled = false,
                codec = VideoCodec.H264,
                decoderImplementationName = "c2.qti.avc.decoder",
            ),
        )
        assertTrue(
            shouldUseMediaCodecDecoderTuning(
                selectedDecoder = hardwareDecoder,
                approvedHardwareDecoder = hardwareDecoder,
                requestedFps = 60,
                lowLatencyEnabled = false,
                codec = VideoCodec.H265,
                decoderImplementationName = "c2.qti.hevc.decoder",
            ),
        )
        assertTrue(
            shouldUseMediaCodecDecoderTuning(
                selectedDecoder = hardwareDecoder,
                approvedHardwareDecoder = hardwareDecoder,
                requestedFps = 60,
                lowLatencyEnabled = false,
                codec = VideoCodec.H264,
                decoderImplementationName = "c2.mtk.avc.decoder",
            ),
        )
    }

    @Test
    fun explicitLowLatencyStillUsesQualcommWrapper() {
        val hardwareDecoder = fakeDecoder()

        assertTrue(
            shouldUseMediaCodecDecoderTuning(
                selectedDecoder = hardwareDecoder,
                approvedHardwareDecoder = hardwareDecoder,
                requestedFps = 60,
                lowLatencyEnabled = true,
                codec = VideoCodec.H264,
                decoderImplementationName = "OMX.qcom.video.decoder.avc",
            ),
        )
    }

    @Test
    fun nativeFallbackIsNotWrappedForPerformanceTuning() {
        assertFalse(
            shouldUseMediaCodecDecoderTuning(
                selectedDecoder = fakeDecoder(),
                approvedHardwareDecoder = null,
                requestedFps = 60,
                lowLatencyEnabled = false,
            ),
        )
    }

    @Test
    fun nativeFallbackIsNotWrappedForLowLatencyTuning() {
        assertFalse(
            shouldUseMediaCodecDecoderTuning(
                selectedDecoder = fakeDecoder(),
                approvedHardwareDecoder = null,
                requestedFps = 30,
                lowLatencyEnabled = true,
            ),
        )
    }

    private fun fakeDecoder(): VideoDecoder =
        object : VideoDecoder {
            override fun initDecode(
                settings: VideoDecoder.Settings?,
                decodeCallback: VideoDecoder.Callback?,
            ): VideoCodecStatus = error("unused")

            override fun release(): VideoCodecStatus = error("unused")

            override fun decode(
                frame: EncodedImage?,
                info: VideoDecoder.DecodeInfo?,
            ): VideoCodecStatus = error("unused")

            override fun getImplementationName(): String = "test"
        }
}
