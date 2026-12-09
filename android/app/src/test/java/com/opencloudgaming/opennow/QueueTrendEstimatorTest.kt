package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class QueueTrendEstimatorTest {
    @Test
    fun estimatesAWaitRangeAfterEnoughObservations() {
        val queue = QueueTrendEstimator("session")

        assertNull(queue.observe(100, 0))
        assertNull(queue.observe(90, 20_000))
        assertNull(queue.observe(80, 40_000))
        assertEquals(
            QueueWaitUpdate("session", QueueWaitStatus.Estimate(1, 4), 150_000),
            queue.observe(70, 60_000),
        )
    }

    @Test
    fun repeatedPollsDoNotKeepAnEstimateAliveWhenTheQueueStalls() {
        val queue = QueueTrendEstimator("session")
        queue.observe(100, 0)
        queue.observe(90, 30_000)
        val moving = queue.observe(80, 60_000)

        assertEquals(150_000L, moving?.expiresAtMs)
        queue.observe(80, 100_000)
        assertEquals(150_000L, queue.observe(80, 140_000)?.expiresAtMs)
        assertEquals(QueueWaitStatus.Holding, queue.observe(80, 150_000)?.status)
    }

    @Test
    fun dropsTheOldRateAfterAReversalMissingPositionOrPollGap() {
        val queue = QueueTrendEstimator("session")
        queue.observe(100, 0)
        queue.observe(90, 30_000)
        assertEquals(QueueWaitStatus.Estimate(2, 6), queue.observe(80, 60_000)?.status)

        assertNull(queue.observe(85, 65_000))
        assertNull(queue.observe(80, 70_000))
        assertNull(queue.observe(null, 75_000))
        assertNull(queue.observe(75, 80_000))
        assertNull(queue.observe(65, 110_000))
        assertNull(queue.observe(60, 205_000))
    }
}
