package com.opencloudgaming.opennow

import org.junit.Assert.*
import org.junit.Test

class RecordingVideoSlotTest {
    @Test
    fun retainsOnlyWhenWorkerIsReadyAndDoesNotQueueDuringSwap() {
        val slot = RecordingVideoSlot<Int>()
        var retained = 0
        fun offer() = slot.offer { ++retained }

        assertFalse(offer())
        slot.requestFrame()
        assertNull(slot.poll())
        assertTrue(offer())
        assertFalse(offer())
        assertEquals(1, slot.poll())
        assertTrue(slot.isEmpty())
        repeat(60) { assertFalse(offer()) }
        assertEquals(1, retained)
        slot.requestFrame()
        assertTrue(offer())
        assertEquals(2, slot.poll())
        assertNull(slot.poll())
    }
}
