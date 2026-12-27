package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class StreamFrameRateTest {
    @Test
    fun stalledDecoderOverridesTrailingWebRtcRateUntilFramesResume() {
        val stalled = streamFrameRate(360, 360, 1.0)
        assertEquals(0, stalled)
        assertEquals(0, streamPlaybackFps(60.0, stalled))
        assertEquals(0, streamPlaybackFps(null, stalled))
        assertEquals(0, streamPlaybackFps(0.0, null))
        assertEquals(60, streamPlaybackFps(0.0, streamFrameRate(390, 360, 0.5)))
        assertEquals(59, streamPlaybackFps(59.1, 60))
    }

    @Test
    fun missingOrResetCountersAreNotStalls() {
        assertNull(streamFrameRate(360, null, 1.0))
        assertNull(streamFrameRate(null, 360, 1.0))
        assertNull(streamFrameRate(1, 360, 1.0))
        assertNull(streamFrameRate(360, 360, 0.0))
        assertNull(streamPlaybackFps(null, null))
        assertNull(streamPlaybackFps(Double.NaN, null))
    }
}
