package com.opencloudgaming.opennow

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class InputDiagnosticsTest {
    @Test
    fun streamCheckpointKeepsDistinctStartupEventsDuringRepeatedDecoderFailures() {
        var now = 0L
        val buffer = InputDiagnosticsBuffer(24, 2) { now++ }
        buffer.add("media stall keyframe requested")
        repeat(12) { buffer.add("MediaCodec start failed attempt=$it") }
        buffer.add("unrelated touch event")

        assertEquals(
            listOf("media stall keyframe requested", "MediaCodec start failed attempt=11"),
            buffer.recentStreamStartupEvents().map { it.message },
        )
    }

    @Test(timeout = 10_000)
    fun stalledLogcatDoesNotBlockProducerAndBacklogIsBounded() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val drained = CountDownLatch(3)
        val written = mutableListOf<String>()
        val caller = Thread.currentThread()
        val writer = InputDiagnosticsLogWriter(maxPendingLines = 2) { line ->
            assertFalse("Logcat ran on the input caller", Thread.currentThread() === caller)
            if (line == "first") {
                started.countDown()
                check(release.await(5, TimeUnit.SECONDS))
            }
            written += line
            drained.countDown()
        }
        try {
            writer.offer("first")
            assertTrue(started.await(5, TimeUnit.SECONDS))
            repeat(100) { writer.offer("pending $it") }
            release.countDown()
            assertTrue(drained.await(5, TimeUnit.SECONDS))
            assertEquals(listOf("first", "pending 0", "pending 1"), written)
        } finally {
            release.countDown()
            writer.close()
        }
    }

    @Test
    fun logcatFailureDoesNotPreventLaterWrites() {
        val delivered = CountDownLatch(1)
        val writer = InputDiagnosticsLogWriter { line ->
            if (line == "fails") throw IllegalStateException("Logcat unavailable")
            delivered.countDown()
        }
        try {
            writer.offer("fails")
            writer.offer("next")
            assertTrue(delivered.await(5, TimeUnit.SECONDS))
        } finally {
            writer.close()
        }
    }

    @Test
    fun snapshotCanBeFormattedAfterBufferChanges() {
        val buffer = InputDiagnosticsBuffer(1, 1) { 10L }
        buffer.addRetained("state", "before")
        val captured = buffer.capture()
        buffer.addRetained("state", "after")
        assertEquals("input.state:\nstate 10 before", captured.format())
        assertFalse(captured.format().contains("after"))
    }

    @Test
    fun retainedControllerStateSurvivesRecentEventOverflow() {
        var now = 100L
        val buffer = InputDiagnosticsBuffer(
            maxRecentLines = 2,
            maxRetainedLines = 4,
            elapsedRealtime = { now++ },
        )

        buffer.addRetained("controller.axes.0", "physical gamepad axes x=1.000 y=0.000")
        buffer.add("touch event one")
        buffer.add("touch event two")
        buffer.add("touch event three")

        val snapshot = buffer.snapshot()
        assertTrue(snapshot.contains("input.state:"))
        assertTrue(snapshot.contains("controller.axes.0 100 physical gamepad axes x=1.000 y=0.000"))
        assertFalse(snapshot.contains("touch event one"))
        assertTrue(snapshot.contains("touch event two"))
        assertTrue(snapshot.contains("touch event three"))
    }

    @Test
    fun throttledStateSkipsFormattingUntilIntervalExpires() {
        var now = 1_000L
        var formatted = 0
        val buffer = InputDiagnosticsBuffer(
            maxRecentLines = 2,
            maxRetainedLines = 2,
            elapsedRealtime = { now },
        )

        buffer.retainThrottled("controller.packet.0", 1_000L) {
            formatted += 1
            "packet first"
        }
        now = 1_500L
        buffer.retainThrottled("controller.packet.0", 1_000L) {
            formatted += 1
            "packet suppressed"
        }
        now = 2_000L
        buffer.retainThrottled("controller.packet.0", 1_000L) {
            formatted += 1
            "packet latest"
        }

        assertEquals(2, formatted)
        val snapshot = buffer.snapshot()
        assertFalse(snapshot.contains("packet first"))
        assertFalse(snapshot.contains("packet suppressed"))
        assertTrue(snapshot.contains("controller.packet.0 2000 packet latest"))
    }

    @Test
    fun retainedStateRemainsBounded() {
        var now = 10L
        val buffer = InputDiagnosticsBuffer(
            maxRecentLines = 1,
            maxRetainedLines = 2,
            elapsedRealtime = { now++ },
        )

        buffer.retain("oldest", "one")
        buffer.retain("middle", "two")
        buffer.retain("newest", "three")

        val snapshot = buffer.snapshot()
        assertFalse(snapshot.contains("oldest"))
        assertTrue(snapshot.contains("middle"))
        assertTrue(snapshot.contains("newest"))
    }

    @Test
    fun countedStateAggregatesRepetitiveEventsWithoutUsingRecentCapacity() {
        var now = 50L
        val buffer = InputDiagnosticsBuffer(
            maxRecentLines = 1,
            maxRetainedLines = 2,
            elapsedRealtime = { now++ },
        )

        repeat(3) {
            buffer.retainCounted("touch-route.activity") { "touch consumed by view" }
        }

        val snapshot = buffer.snapshot()
        assertTrue(snapshot.contains("touch-route.activity 50 count=3 lastSeenUptimeMs=52 touch consumed by view"))
        assertFalse(snapshot.contains("input.diagnostics:"))
    }

    @Test
    fun resultStateRetainsLatestOutcomeAndLastSuccessAndFailure() {
        var now = 100L
        val buffer = InputDiagnosticsBuffer(
            maxRecentLines = 1,
            maxRetainedLines = 4,
            elapsedRealtime = { now },
        )

        buffer.retainResult("heartbeat.input", succeeded = false) { "path=worker" }
        now = 200L
        buffer.retainResult("heartbeat.input", succeeded = true) { "path=worker" }

        val snapshot = buffer.snapshot()
        assertTrue(snapshot.contains("heartbeat.input.last 200 count=2 success=true path=worker"))
        assertTrue(snapshot.contains("heartbeat.input.failure 100 count=1 path=worker"))
        assertTrue(snapshot.contains("heartbeat.input.success 200 count=1 path=worker"))
        assertFalse(snapshot.contains("input.diagnostics:"))
    }

    @Test
    fun thousandHzCountersPreserveEveryEventButFormatOnlyOncePerSecond() {
        var now = 0L
        var formats = 0
        val buffer = InputDiagnosticsBuffer(2, 4) { now }
        repeat(10_000) {
            buffer.retainCounted("mouse.motion") { formats++; "motion" }
            now++
        }
        assertEquals(10, formats)
        val snapshot = buffer.snapshot()
        assertTrue(snapshot.contains("count=10000"))
        assertTrue(snapshot.contains("lastSeenUptimeMs=9999"))
    }

    @Test
    fun highRateSuccessesDoNotHideImmediateFailureOrRecovery() {
        var now = 0L
        var formats = 0
        val buffer = InputDiagnosticsBuffer(2, 4) { now }
        repeat(500) {
            buffer.retainResult("input.send", true) { formats++; "accepted" }
            now++
        }
        buffer.retainResult("input.send", false) { formats++; "backpressure" }
        now++
        buffer.retainResult("input.send", true) { formats++; "recovered" }
        assertEquals(3, formats)
        val snapshot = buffer.snapshot()
        assertTrue(snapshot.contains("input.send.failure 500 count=1 backpressure"))
        assertTrue(snapshot.contains("input.send.success 501 count=501 recovered"))
        assertTrue(snapshot.contains("input.send.last 501 count=502 success=true recovered"))
    }
}
