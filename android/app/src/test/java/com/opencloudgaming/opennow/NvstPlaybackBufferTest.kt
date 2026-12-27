package com.opencloudgaming.opennow

import java.nio.ByteBuffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NvstPlaybackBufferTest {
    private fun frames(vararg values: Int) = ByteBuffer.allocate(values.size * 4).apply {
        values.forEach { putInt(it) }
        flip()
    }

    @Test fun partialWritesPreserveOrderAcrossCompaction() {
        val buffer = NvstPlaybackBuffer(12)
        assertFalse(buffer.append(frames(0, 1)))
        repeat(100) {
            assertEquals(it, buffer.readable.int)
            assertFalse(buffer.append(frames(it + 2)))
        }
        assertEquals(100, buffer.readable.int)
        assertEquals(101, buffer.readable.int)
        assertEquals(0, buffer.size)
        assertEquals(0L, buffer.droppedBytes)
    }

    @Test fun overflowDropsOnlyExcessFramesEvenForOversizedPackets() {
        val buffer = NvstPlaybackBuffer(12)
        buffer.append(frames(0, 1, 2))
        assertTrue(buffer.append(frames(3)))
        assertEquals(4L, buffer.droppedBytes)
        assertEquals(1, buffer.readable.int)
        assertTrue(buffer.append(frames(4, 5, 6, 7)))
        assertEquals(16L, buffer.droppedBytes)
        assertEquals(12, buffer.peakBytes)
        assertEquals(listOf(5, 6, 7), List(3) { buffer.readable.int })
    }

    @Test fun headroomGrowsOnlyAfterRepeatedUnderrunsAndHonorsDeviceMinimum() {
        assertEquals(960, nvstTrackFrames(960, 0))
        assertEquals(960, nvstTrackFrames(960, 1))
        assertEquals(1440, nvstTrackFrames(960, 2))
        assertEquals(2880, nvstTrackFrames(2400, 337))
        assertEquals(4096, nvstTrackFrames(4096, 337))
    }
}
