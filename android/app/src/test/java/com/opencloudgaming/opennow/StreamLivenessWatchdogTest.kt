package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class StreamLivenessWatchdogTest {
    @Test
    fun sustainedLossAllowsOneRequestThenRetriesOnCleanDeliveryForPhoneAndTv() {
        for (tv in listOf(false, true)) {
            val watchdog = newStreamLivenessWatchdog(tv)
            val gate = StreamPacketLossRecoveryGate()
            val healthy = StreamRuntimeStats(
                pingMs = 200, packetsLostDelta = 0, packetsReceivedDelta = 200, receivedFps = 60,
            )
            val loss = healthy.copy(packetsLostDelta = 10, packetsReceivedDelta = 190, receivedFps = 0)
            watchdog.markConnected(0)
            fun sample(second: Int, stats: StreamRuntimeStats, frames: Long): StreamLivenessAction {
                gate.observe(stats, recoveryEligible = true)
                return watchdog.observe(second * 1000L, second * 1024L, frames, true, gate.lossBlockingFrames)
            }
            for (second in 1..15) {
                assertEquals(StreamLivenessAction.None, sample(second, healthy, second * 60L))
            }
            for (second in 16..27) {
                val action = sample(second, loss, 900)
                if (second == 20) assertEquals(StreamLivenessAction.RequestKeyframe(5_000L, 1), action)
                else assertEquals(StreamLivenessAction.None, action)
            }
            assertEquals(StreamLivenessAction.RequestKeyframe(13_000L, 2), sample(28, healthy.copy(receivedFps = 0), 900))
            assertEquals(StreamLivenessAction.None, sample(29, healthy, 960))
            assertFalse(watchdog.recoveringVideo)
            assertFalse(watchdog.waitingForLossRecovery)
        }
    }

    @Test
    fun tvKeepsConnectedPeerThroughLossAndRequestsCleanFrameWhenDeliveryImproves() {
        val watchdog = newStreamLivenessWatchdog(androidTvProfile = true)
        val gate = StreamPacketLossRecoveryGate()
        watchdog.markConnected(0)
        watchdog.observe(0, bytesReceived = 100, framesDecoded = 360, connected = true)
        // Per-second raw video counters from the TV after its last decoded frame.
        val lost = listOf(102, 118, 188, 144, 151, 128, 48, 38, 37, 28, 4, 44, 41, 39)
        val received = listOf(93, 84, 63, 69, 81, 75, 112, 114, 115, 113, 126, 108, 118, 124)
        lost.indices.forEach { i ->
            gate.observe(
                StreamRuntimeStats(
                    packetsLostDelta = lost[i].toLong(), packetsReceivedDelta = received[i].toLong(), receivedFps = 0,
                ),
                recoveryEligible = true,
            )
            val action = watchdog.observe((i + 1) * 1000L, 200L + i, 360, true, gate.lossBlockingFrames)
            assertFalse(action is StreamLivenessAction.RestartTransport)
        }
        assertTrue(watchdog.waitingForLossRecovery)
        assertTrue(watchdog.recoveringVideo)
        val clean = StreamRuntimeStats(packetsLostDelta = 0, packetsReceivedDelta = 120, receivedFps = 0)
        gate.observe(clean, recoveryEligible = true)
        assertFalse(gate.lossBlockingFrames)
        assertTrue(watchdog.observe(15_000, 300, 360, true, gate.lossBlockingFrames) is StreamLivenessAction.RequestKeyframe)
        assertEquals(StreamLivenessAction.None, watchdog.observe(16_000, 400, 361, true))
        assertFalse(watchdog.waitingForLossRecovery)
        assertFalse(watchdog.recoveringVideo)
    }

    @Test
    fun firstFrameAndPlaybackShareOneBoundedLossWindow() {
        val watchdog = newStreamLivenessWatchdog(androidTvProfile = true)
        val startup = FirstVideoFrameWatchdog(firstVideoFrameRecoveryTimeoutMs(androidTvProfile = true))
        watchdog.markConnected(0)
        for (second in 0L..28L) {
            val now = second * 1000
            val bytes = (second + 1) * 1000
            val action = watchdog.observe(now, bytes, 0, true, lossBlockingFrames = second >= 2)
            assertEquals(second == 28L, action is StreamLivenessAction.RestartTransport)
            assertEquals(second == 28L, startup.shouldRecover(now, bytes, true, watchdog.waitingForLossRecovery))
        }
    }

    @Test
    fun lossGraceEndsOnDeadTransportDisconnectOrFailedKeyframe() {
        val watchdog = newStreamLivenessWatchdog(androidTvProfile = true)
        fun stall() {
            watchdog.markConnected(0)
            watchdog.observe(13_000, 100, 0, true, lossBlockingFrames = true)
            assertTrue(watchdog.waitingForLossRecovery)
        }
        stall()
        assertTrue(watchdog.observe(14_000, 100, 0, true) is StreamLivenessAction.RestartTransport)
        stall()
        watchdog.observe(14_000, 200, 0, false)
        assertFalse(watchdog.waitingForLossRecovery)
        stall()
        // The 13s request is still within the keyframe interval. Do not send a second burst.
        assertEquals(StreamLivenessAction.None, watchdog.observe(14_000, 200, 0, true))
        assertTrue(watchdog.observe(16_000, 250, 0, true) is StreamLivenessAction.RequestKeyframe)
        assertTrue(watchdog.observe(19_000, 300, 0, true) is StreamLivenessAction.RestartTransport)
    }

    @Test
    fun decodedResolutionTrackerAcceptsInitialAndRuntimeModeChanges() {
        val tracker = DecodedResolutionTracker()

        val initial = tracker.observe(width = 2560, height = 1440)
        val duplicate = tracker.observe(width = 2560, height = 1440)
        val uplayModeChange = tracker.observe(width = 1280, height = 720)

        assertEquals(true, initial?.isInitial)
        assertEquals(null, duplicate)
        assertEquals(false, uplayModeChange?.isInitial)
        assertEquals(2560, uplayModeChange?.previousWidth)
        assertEquals(1440, uplayModeChange?.previousHeight)
        assertEquals(1280, uplayModeChange?.width)
        assertEquals(720, uplayModeChange?.height)
    }

    @Test
    fun decodedResolutionTrackerIgnoresInvalidSizesWithoutLosingCurrentMode() {
        val tracker = DecodedResolutionTracker()
        tracker.observe(width = 1920, height = 1080)

        assertEquals(null, tracker.observe(width = 0, height = 720))
        val change = tracker.observe(width = 1600, height = 900)

        assertEquals(1920, change?.previousWidth)
        assertEquals(1080, change?.previousHeight)
    }

    @Test
    fun advancedCodecRestartWaitsForDecoderReleaseAfterStablePlayback() {
        assertEquals(180L, advancedCodecRestartSettleDelayMs(VideoCodec.AV1, hadStableMedia = true))
        assertEquals(180L, advancedCodecRestartSettleDelayMs(VideoCodec.H265, hadStableMedia = true))
        assertEquals(0L, advancedCodecRestartSettleDelayMs(VideoCodec.H264, hadStableMedia = true))
        assertEquals(0L, advancedCodecRestartSettleDelayMs(VideoCodec.AV1, hadStableMedia = false))
    }

    @Test
    fun androidTvAllowsSlowHardwareDecoderStartupBeforeRetry() {
        val tv = streamRecoveryTiming(androidTvProfile = true)
        val mobile = streamRecoveryTiming(androidTvProfile = false)

        assertEquals(5_000L, tv.keyframeAfterMs)
        assertEquals(2_500L, tv.keyframeIntervalMs)
        assertEquals(14_000L, tv.restartAfterMs)
        assertEquals(5_000L, mobile.keyframeAfterMs)
        assertEquals(2_500L, mobile.keyframeIntervalMs)
        assertEquals(10_000L, mobile.restartAfterMs)
        assertEquals(14_000L, firstVideoFrameRecoveryTimeoutMs(androidTvProfile = true))
        assertEquals(10_000L, firstVideoFrameRecoveryTimeoutMs(androidTvProfile = false))
    }

    @Test
    fun firstFrameRecoveryRetriesTheSelectedProfileWithoutChangingIt() {
        assertEquals(
            FirstFrameRecoveryStep.RetryRequestedProfile,
            firstFrameRecoveryStep(
                transportHasStableMedia = false,
                reconnectAttempts = 0,
                selectedProfileRetryApplied = false,
            ),
        )
        assertEquals(
            FirstFrameRecoveryStep.RetrySelectedProfile,
            firstFrameRecoveryStep(
                transportHasStableMedia = false,
                reconnectAttempts = 1,
                selectedProfileRetryApplied = false,
            ),
        )
        assertEquals(
            FirstFrameRecoveryStep.ContinueBoundedTransportRecovery,
            firstFrameRecoveryStep(
                transportHasStableMedia = false,
                reconnectAttempts = 2,
                selectedProfileRetryApplied = true,
            ),
        )
    }

    @Test
    fun networkTransportRetriesPreserveTheRequestedCodec() {
        assertFalse(
            transportRestartShouldRetrySelectedProfile(
                videoFailure = false,
                reconnectAttempts = 1,
                transportHasStableMedia = false,
            ),
        )
        assertTrue(
            transportRestartShouldRetrySelectedProfile(
                videoFailure = true,
                reconnectAttempts = 1,
                transportHasStableMedia = false,
            ),
        )
    }

    @Test
    fun repeatedStableAdvancedCodecStallsRetrySelectedProfileOnlyOnTv() {
        assertFalse(
            repeatedStableMediaStallShouldRetrySelectedProfile(
                androidTvProfile = true,
                transportCodec = VideoCodec.AV1,
                completedStableMediaStallRestarts = 1,
                selectedProfileRetryApplied = false,
            ),
        )
        assertTrue(
            repeatedStableMediaStallShouldRetrySelectedProfile(
                androidTvProfile = true,
                transportCodec = VideoCodec.AV1,
                completedStableMediaStallRestarts = 2,
                selectedProfileRetryApplied = false,
            ),
        )
        assertFalse(
            repeatedStableMediaStallShouldRetrySelectedProfile(
                androidTvProfile = false,
                transportCodec = VideoCodec.AV1,
                completedStableMediaStallRestarts = 2,
                selectedProfileRetryApplied = false,
            ),
        )
        assertFalse(
            repeatedStableMediaStallShouldRetrySelectedProfile(
                androidTvProfile = true,
                transportCodec = VideoCodec.H264,
                completedStableMediaStallRestarts = 2,
                selectedProfileRetryApplied = false,
            ),
        )
    }

    @Test
    fun requestsKeyframesBeforeRestartingStalledMedia() {
        val watchdog = StreamLivenessWatchdog(
            keyframeAfterMs = 1_000L,
            keyframeIntervalMs = 500L,
            restartAfterMs = 3_000L,
        )

        watchdog.markConnected(0L)

        assertEquals(StreamLivenessAction.None, watchdog.observe(0L, bytesReceived = 10L, framesDecoded = 1L, connected = true))

        val first = watchdog.observe(1_000L, bytesReceived = 10L, framesDecoded = 1L, connected = true)
        assertTrue(first is StreamLivenessAction.RequestKeyframe)
        assertEquals(1, (first as StreamLivenessAction.RequestKeyframe).attempt)

        assertEquals(StreamLivenessAction.None, watchdog.observe(1_200L, bytesReceived = 10L, framesDecoded = 1L, connected = true))

        val second = watchdog.observe(1_500L, bytesReceived = 10L, framesDecoded = 1L, connected = true)
        assertTrue(second is StreamLivenessAction.RequestKeyframe)
        assertEquals(2, (second as StreamLivenessAction.RequestKeyframe).attempt)

        val restart = watchdog.observe(3_000L, bytesReceived = 10L, framesDecoded = 1L, connected = true)
        assertTrue(restart is StreamLivenessAction.RestartTransport)
    }

    @Test
    fun progressClearsPendingStallRecovery() {
        val watchdog = StreamLivenessWatchdog(
            keyframeAfterMs = 1_000L,
            keyframeIntervalMs = 500L,
            restartAfterMs = 3_000L,
        )

        watchdog.markConnected(0L)
        assertEquals(StreamLivenessAction.None, watchdog.observe(0L, bytesReceived = 10L, framesDecoded = 1L, connected = true))
        assertTrue(watchdog.observe(1_000L, bytesReceived = 10L, framesDecoded = 1L, connected = true) is StreamLivenessAction.RequestKeyframe)
        assertEquals(StreamLivenessAction.None, watchdog.observe(1_200L, bytesReceived = 11L, framesDecoded = 2L, connected = true))
        assertEquals(StreamLivenessAction.None, watchdog.observe(1_900L, bytesReceived = 11L, framesDecoded = 2L, connected = true))
    }

    @Test
    fun slowButProgressingPlaybackDoesNotRestartTheTransport() {
        val watchdog = StreamLivenessWatchdog(
            keyframeAfterMs = 1_000L,
            keyframeIntervalMs = 500L,
            restartAfterMs = 3_000L,
        )

        watchdog.markConnected(0L)
        repeat(10) { sample ->
            assertEquals(
                StreamLivenessAction.None,
                watchdog.observe(
                    nowMs = sample * 1_000L,
                    bytesReceived = (sample + 1) * 1_000L,
                    framesDecoded = (sample + 1).toLong(),
                    connected = true,
                ),
            )
        }
    }

    @Test
    fun incomingBytesDoNotHideDecoderFrameStall() {
        val watchdog = StreamLivenessWatchdog(
            keyframeAfterMs = 1_000L,
            keyframeIntervalMs = 500L,
            restartAfterMs = 3_000L,
        )

        watchdog.markConnected(0L)
        assertEquals(StreamLivenessAction.None, watchdog.observe(100L, bytesReceived = 10L, framesDecoded = 0L, connected = true))
        assertEquals(StreamLivenessAction.None, watchdog.observe(900L, bytesReceived = 100L, framesDecoded = 0L, connected = true))

        val first = watchdog.observe(1_000L, bytesReceived = 200L, framesDecoded = 0L, connected = true)
        assertTrue(first is StreamLivenessAction.RequestKeyframe)
    }

    @Test
    fun fallsBackToBytesWhenFrameCounterIsMissing() {
        val watchdog = StreamLivenessWatchdog(
            keyframeAfterMs = 1_000L,
            keyframeIntervalMs = 500L,
            restartAfterMs = 3_000L,
        )

        watchdog.markConnected(0L)
        assertEquals(StreamLivenessAction.None, watchdog.observe(900L, bytesReceived = 10L, framesDecoded = null, connected = true))
        assertEquals(StreamLivenessAction.None, watchdog.observe(1_700L, bytesReceived = 20L, framesDecoded = null, connected = true))
        assertEquals(StreamLivenessAction.None, watchdog.observe(2_500L, bytesReceived = 30L, framesDecoded = null, connected = true))
    }

    @Test
    fun reportsMediaProgressSeparatelyFromTransportConnectivity() {
        val watchdog = StreamLivenessWatchdog(
            keyframeAfterMs = 1_000L,
            keyframeIntervalMs = 500L,
            restartAfterMs = 3_000L,
        )

        watchdog.markConnected(0L)
        watchdog.observe(100L, bytesReceived = 10L, framesDecoded = 0L, connected = true)
        assertEquals(false, watchdog.latestObservationProgressed)

        watchdog.observe(200L, bytesReceived = 20L, framesDecoded = 1L, connected = true)
        assertEquals(true, watchdog.latestObservationProgressed)

        watchdog.observe(300L, bytesReceived = 30L, framesDecoded = 1L, connected = true)
        assertEquals(false, watchdog.latestObservationProgressed)
    }
}
