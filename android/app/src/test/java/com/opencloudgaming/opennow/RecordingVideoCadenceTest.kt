package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RecordingVideoCadenceTest {
    private val startNs = 10_000_000_000L

    @Test
    fun keepsSixtyFpsWhenAlternateFramesArriveSlightlyEarly() {
        val cadence = RecordingVideoCadence(60)

        repeat(120) { frame ->
            val scheduledNs = startNs + frame * 1_000_000_000L / 60
            val arrivalNs = scheduledNs - if (frame % 2 == 1) 3_000_000L else 0L
            assertEquals(scheduledNs, cadence.presentationTimeNs(arrivalNs))
        }
    }

    @Test
    fun samplesSixtyFpsToTwentyFourEvenly() {
        val cadence = RecordingVideoCadence(24)
        val timestamps = (0 until 60).mapNotNull { frame ->
            cadence.presentationTimeNs(startNs + frame * 1_000_000_000L / 60)
        }

        assertEquals((0 until 24).map { startNs + it * 1_000_000_000L / 24 }, timestamps)
    }

    @Test
    fun preservesElapsedTimeWhenSourceFramesAreMissing() {
        val cadence = RecordingVideoCadence(30)

        assertEquals(startNs, cadence.presentationTimeNs(startNs))
        assertNull(cadence.presentationTimeNs(startNs + 5_000_000L))
        assertEquals(startNs + 2_000_000_000L, cadence.presentationTimeNs(startNs + 2_003_000_000L))
        assertNull(cadence.presentationTimeNs(startNs + 2_001_000_000L))
        assertEquals(startNs + 2_033_333_333L, cadence.presentationTimeNs(startNs + 2_031_000_000L))
    }
}
