package com.opencloudgaming.opennow

import org.junit.Assert.*
import org.junit.Test

class RecordingAudioCadenceTest {
    private val origin = 10_000_000_000L
    private val ms = 1_000_000L
    private val cadence = RecordingAudioCadence(origin)

    @Test fun timestampsStartAtFirstSampleAndIgnoreSmallJitter() {
        assertEquals(origin + 20 * ms, cadence.presentationTimeNs(origin + 30 * ms, 480))
        assertEquals(origin + 30 * ms, cadence.presentationTimeNs(origin + 45 * ms, 480))
        assertEquals(origin + 40 * ms, cadence.presentationTimeNs(origin + 48 * ms, 480))
    }

    @Test fun queueEvictionAndLongPausesLeaveRealGaps() {
        assertEquals(origin, cadence.presentationTimeNs(origin + 5 * ms, 480))
        // These two packets are evicted before the worker can encode them.
        cadence.presentationTimeNs(origin + 20 * ms, 480)
        cadence.presentationTimeNs(origin + 30 * ms, 480)
        assertEquals(origin + 30 * ms, cadence.presentationTimeNs(origin + 40 * ms, 480))
        assertEquals(origin + 500 * ms, cadence.presentationTimeNs(origin + 510 * ms, 480))
    }

    @Test fun excessDecodedPcmCannotPushSoundSecondsIntoTheFuture() {
        // An extra 10 ms every second would accumulate six seconds over ten minutes.
        var accepted = 0
        repeat(60_000) { index ->
            val received = origin + (index + 1) * 10 * ms
            repeat(if (index % 100 == 99) 2 else 1) {
                val pts = cadence.presentationTimeNs(received, 480)
                if (pts != null) {
                    assertEquals(origin + accepted * 10 * ms, pts)
                    assertTrue(pts + 10 * ms <= received + 50 * ms)
                    accepted++
                }
            }
        }
        assertEquals(60_005, accepted)
    }

    @Test fun repeatedStallsAndCatchUpBurstsCannotAccumulateDelay() {
        var previous = origin - 10 * ms
        var dropped = 0
        repeat(6000) { burst ->
            val received = origin + (burst + 1) * 100 * ms
            repeat(10) {
                val pts = cadence.presentationTimeNs(received, 480)
                if (pts == null) dropped++ else {
                    assertTrue(pts >= previous + 10 * ms)
                    assertTrue(pts + 10 * ms <= received + 50 * ms)
                    previous = pts
                }
            }
        }
        assertEquals(4, dropped)
        assertEquals(origin + 600_040 * ms, previous)
    }
}
