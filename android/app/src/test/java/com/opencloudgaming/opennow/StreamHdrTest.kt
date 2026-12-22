package com.opencloudgaming.opennow

import org.junit.Assert.*
import org.junit.Test

class StreamHdrTest {
    @Test fun confirmedHdrRequiresAdvancedOptionsAndDoesNotTransferInBackups() {
        val legacy = """{"nerdMode":true,"stream":{"codec":"H265","hdrEnabled":true}}"""
        assertFalse(loadAndroidSettings(legacy, false).stream.hdrEnabled)
        assertFalse(AppSettings().selectingHdr(true).stream.hdrEnabled)
        val confirmed = AppSettings(nerdMode = true).selectingHdr(true)
        assertEquals(StreamPreset.Custom, confirmed.streamPreset)
        val saved = OpenNowJson.encodeToString(AppSettings.serializer(), confirmed)
        val restored = loadAndroidSettings(saved, false)
        assertTrue(restored.stream.hdrEnabled)
        assertEquals(VideoCodec.H265, restored.stream.codec)
        assertEquals(ColorQuality.TenBit420, restored.stream.colorQuality)
        assertFalse(restored.copy(nerdMode = false).normalizedForAndroid().stream.hdrEnabled)
        assertFalse(decodeSettingsBackup(encodeSettingsBackup(confirmed).inputStream()).stream.hdrEnabled)
    }

    @Test fun hdrDowngradesDoNotKeepPqOutputOrStaleDisplayMetadata() {
        val hdr = StreamSettings().selectingHdr(true).copy(hdrDisplay = HdrDisplayProfile(650f, 0.005f, 280f))
        val session = SessionInfo("id", 2, serverIp = "", signalingServer = "", signalingUrl = "")
        val noAi = session.copy(finalizedStreamingFeatures = StreamingFeatures(bitDepth = 10, trueHdr = false))
        assertTrue(hdr.forNegotiatedHdr(session).hdrEnabled)
        assertTrue(hdr.copy(experimentalNvst = true).forNegotiatedHdr(noAi).hdrEnabled)
        for (sdr in listOf(
            hdr.forNegotiatedHdr(noAi),
            hdr.forNegotiatedHdr(session.copy(finalizedStreamingFeatures = StreamingFeatures(bitDepth = 8))),
            hdr.forStreamInputMode(StreamInputMode.NativeTouch),
            hdr.eligibleForAndroidLaunch(null, "FREE", false),
            hdr.androidSafeVideoFallback(),
        )) {
            assertFalse(sdr.hdrEnabled)
            assertNull(sdr.hdrDisplay)
            assertFalse(sdr.usesTenBitStreamProfile())
        }
    }

    @Test fun luminanceComesFromTheDisplayWithoutAWhitePointMultiplier() {
        assertEquals(HdrDisplayProfile(650f, 0.005f, 280f), hdrDisplayProfile(650f, 0.005f, 280f))
    }

    @Test fun incompleteOrInvalidDisplayLuminanceCannotEnableHdr() {
        assertNull(hdrDisplayProfile(-1f, 0f, 100f))
        assertNull(hdrDisplayProfile(1000f, -1f, 100f))
        assertNull(hdrDisplayProfile(1000f, 0f, -1f))
        assertNull(hdrDisplayProfile(Float.NaN, 0f, 100f))
        assertNull(hdrDisplayProfile(1000f, 0f, Float.POSITIVE_INFINITY))
        assertNull(hdrDisplayProfile(300f, 0f, 500f))
        assertNull(hdrDisplayProfile(300f, 300f, 100f))
    }

    @Test fun presentedFramesReturnTheirCodecSlotExactlyOnce() {
        val releases = mutableListOf<Boolean>()
        val buffer = MediaCodecSurfaceBuffer(1920, 1080) { releases += it; it }
        buffer.retain()
        assertTrue(buffer.present())
        assertFalse(buffer.present())
        buffer.release()
        buffer.release()
        assertEquals(listOf(true), releases)
        assertNull(buffer.toI420())
    }

    @Test fun droppedFramesReturnTheirCodecSlotWithoutDisplayingStalePixels() {
        val releases = mutableListOf<Boolean>()
        val buffer = MediaCodecSurfaceBuffer(3840, 2160) { releases += it; it }
        buffer.retain()
        buffer.release()
        assertTrue(releases.isEmpty())
        buffer.release()
        assertEquals(listOf(false), releases)
        assertFalse(buffer.present())
    }

    @Test fun obsoleteSurfaceFramesCannotBePresented() {
        var attempted = 0
        val buffer = MediaCodecSurfaceBuffer(1920, 1080) { attempted++; false }
        assertFalse(buffer.present())
        buffer.release()
        assertEquals(1, attempted)
    }
    @Test fun decoderCannotSilentlyConvertHdrIntoSdr() {
        assertTrue(hdrOutputColorSupported(6, 6)) // BT.2020 / ST2084
        assertTrue(hdrOutputColorSupported(null, null)) // Preserve configured format
        assertFalse(hdrOutputColorSupported(1, 6)) // BT.709
        assertFalse(hdrOutputColorSupported(6, 3)) // SDR transfer
        assertFalse(hdrOutputColorSupported(6, 7)) // HLG is not PQ
    }
}
