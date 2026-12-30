package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SurfacePresentationClockTest {
    @Test fun tvPacingOnlyAppliesToAmlogicWebRtcAt60Fps() {
        val name = "c2.amlogic.avc.decoder"
        assertEquals(SurfacePresentationMode.TvCadence, webRtcSurfaceMode(true, name, 60))
        assertEquals(SurfacePresentationMode.WebRtcCadence, webRtcSurfaceMode(false, name, 60))
        assertEquals(SurfacePresentationMode.Immediate, webRtcSurfaceMode(true, "c2.mtk.avc.decoder", 60))
        for (rate in listOf(30, 90, 120, 240)) {
            assertEquals(SurfacePresentationMode.Immediate, webRtcSurfaceMode(true, name, rate))
        }
    }

    @Test fun handheldDirectPacingOnlyAppliesAtInteractiveStreamRates() {
        for (fps in listOf(60, 90, 120)) {
            for (name in listOf("c2.exynos.h264.decoder", "c2.qti.hevc.decoder", "c2.mtk.avc.decoder")) {
                assertEquals(SurfacePresentationMode.WebRtcCadence, webRtcSurfaceMode(false, name, fps))
                assertEquals(SurfacePresentationMode.Immediate, webRtcSurfaceMode(true, name, fps))
            }
        }
        for (fps in listOf(30, 45, 144, 240, 360)) {
            assertEquals(SurfacePresentationMode.Immediate, webRtcSurfaceMode(false, "c2.qti.avc.decoder", fps))
        }
    }

    @Test fun handheldWebRtcToleratesJitterWithoutDriftingOrDelayingStartup() {
        for (fps in listOf(60, 90, 120)) {
            val clock = SurfacePresentationClock(fps, SurfacePresentationMode.WebRtcCadence)
            val period = 1_000_000_000L / fps
            val start = 42_000_000_000L
            assertEquals(start, clock.next(0, start))
            var last = 0L
            for (i in 1..600) {
                // WebRTC delivery can vary even when the codec produces every picture.
                val now = start + period * i + (i % 7 - 3) * period / 8
                val target = clock.next(period * i, now)
                assertTrue(target in now..(now + 2 * period))
                if (i == 1) assertEquals(start + 2 * period + period / 2, target)
                else assertEquals(period, target - last)
                last = target
            }
        }
    }

    @Test fun handheldHalfRateVideoDoesNotAlternateEarlyAndLateReleases() {
        for (fps in listOf(60, 90, 120)) {
            val clock = SurfacePresentationClock(fps, SurfacePresentationMode.WebRtcCadence)
            val period = 1_000_000_000L / fps
            for (frame in 0..120) {
                val now = frame * period * 2
                val target = clock.next(now, now)
                if (frame >= 2) assertEquals(now, target)
            }
            assertSmoothRecovery(clock, period, 240 * period, period + period / 2)
        }
    }

    @Test fun tvHalfRateAtThirtyAndFractionalFpsDoesNotAlternateOneAndThreeRefreshes() {
        for (denominator in listOf(1000L, 1001L)) {
            val clock = SurfacePresentationClock(60, SurfacePresentationMode.TvCadence)
            val period = 1_000_000_000L / 60
            var now = 0L
            for (i in 0..120) {
                // Do not round a 60 FPS period before doubling it. Even one
                // nanosecond of drift could previously retrigger the TV startup delay.
                now = i * 1_000_000_000L * denominator / 30_000L
                val target = clock.next(now, now)
                if (i >= 2) assertEquals(now, target)
            }
            assertSmoothRecovery(clock, period, now, period)
        }
    }

    @Test fun threeQuarterRateDeliveryDoesNotReprimeEveryFifthPicture() {
        for (fps in listOf(60, 120)) {
            val clock = SurfacePresentationClock(fps, SurfacePresentationMode.WebRtcCadence)
            val actualFps = fps * 3 / 4
            for (i in 0..120) {
                val now = i * 1_000_000_000L / actualFps
                val target = clock.next(now, now)
                if (i >= 5) assertEquals(now, target)
            }
        }
    }

    @Test fun isolatedMissDoesNotPermanentlyRemoveJitterTolerance() {
        val period = 1_000_000_000L / 60
        for (mode in listOf(SurfacePresentationMode.WebRtcCadence, SurfacePresentationMode.TvCadence)) {
            val clock = SurfacePresentationClock(60, mode)
            val lead = if (mode == SurfacePresentationMode.TvCadence) period else period + period / 2
            for (i in 0..6) clock.next(i * period, i * period)
            val late = 9 * period
            assertEquals(late, clock.next(7 * period, late))
            assertSmoothRecovery(clock, period, late, lead)
        }
    }

    private fun assertSmoothRecovery(clock: SurfacePresentationClock, period: Long, start: Long, lead: Long) {
        var last = start
        for (i in 1..20) {
            val now = start + i * period
            val target = clock.next(now, now)
            assertTrue("recovery gap=${target - last}", target - last in period..(period + period / 8))
            if (i >= 14) assertEquals(now + lead, target)
            last = target
        }
    }

    @Test fun handheldCatchUpHasABoundedHorizonAndDiscontinuitiesRestartImmediately() {
        val clock = SurfacePresentationClock(60, SurfacePresentationMode.WebRtcCadence)
        val period = 1_000_000_000L / 60
        var last = 0L
        repeat(240) {
            val now = 1_000_000L + it * 100_000L
            val target = clock.next(period * it, now)
            assertTrue(target in now..(now + 2 * period))
            assertTrue(target >= last)
            last = target
        }
        val resume = 1_000_000_000L
        assertEquals(resume, clock.next(300 * period, resume))
        assertEquals(resume + period, clock.next(0, resume + period))
        clock.reset()
        assertEquals(resume + period * 2, clock.next(period, resume + period * 2))
    }

    @Test fun tvSmoothsUnevenCallbacksAndDoesNotAccumulateLatencyOnBurstsOrPauses() {
        val clock = SurfacePresentationClock(60, SurfacePresentationMode.TvCadence)
        val frame = 1_000_000_000L / 60
        val start = 2_000_000_000L
        val jitter = listOf(0L, 6L, -5L, 8L, -4L, 2L, -6L)
        jitter.forEachIndexed { i, ms ->
            val now = start + frame * i + ms * 1_000_000L
            assertEquals(start + (i + 1) * frame, clock.next(now, now))
        }
        val burst = start + 7 * frame
        repeat(100) {
            val scheduled = clock.next(burst + it, burst)
            assertTrue(scheduled in burst..(burst + 2 * frame))
        }
        val resumed = start + 4_000_000_000L
        assertEquals(resumed + frame, clock.next(resumed, resumed))
        assertEquals(resumed + 100 + frame, clock.next(0, resumed + 100))
        clock.reset()
        assertEquals(resumed + 200 + frame, clock.next(100, resumed + 200))
    }

    @Test fun webRtcPacedFramesDoNotGainAnotherFrameOfPresentationDelay() {
        for (fps in listOf(30, 60, 120, 240, 360)) {
            val clock = SurfacePresentationClock(fps, SurfacePresentationMode.Immediate)
            val interval = 1_000_000_000L / fps
            val now = 40_000_000_000_000L
            val media = 100_000_000_000L
            assertEquals(now, clock.next(media, now))
            assertEquals(now + interval + 4_000_000,
                clock.next(media + interval, now + interval + 4_000_000))
            assertEquals(now + 2 * interval - 4_000_000,
                clock.next(media + 2 * interval, now + 2 * interval - 4_000_000))
        }
    }

    @Test fun webRtcCatchupPauseAndResetNeverBuildAnotherPresentationQueue() {
        val clock = SurfacePresentationClock(60, SurfacePresentationMode.Immediate)
        val interval = 1_000_000_000L / 60
        for (frame in 0..100) {
            val now = 1000L + frame * 100_000L
            assertEquals(now, clock.next(frame * interval, now))
        }
        assertEquals(1_000_000_000L, clock.next(0, 1_000_000_000L))
        clock.reset()
        assertEquals(2_000_000_000L, clock.next(100, 2_000_000_000L))
    }

    @Test fun callbackJitterDoesNotChangeMediaCadence() {
        val clock = SurfacePresentationClock(60)
        val interval = 1_000_000_000L / 60
        val now = 40_000_000_000_000L
        val media = 100_000_000_000L
        val first = clock.next(media, now)
        val second = clock.next(media + interval, now + interval + 4_000_000)
        val third = clock.next(media + 2 * interval, now + 2 * interval - 4_000_000)
        assertEquals(interval, second - first)
        assertEquals(interval, third - second)
    }

    @Test fun aLateNvstFrameDoesNotAddASecondRefreshOfLatency() {
        for (fps in listOf(30, 60, 120, 240, 360)) {
            val interval = 1_000_000_000L / fps
            val clock = SurfacePresentationClock(fps)
            val start = 30_000_000_000L
            val first = clock.next(0, start)
            val late = first + interval + interval / 4
            assertEquals(late, clock.next(interval, late))
            // The next picture is already decoded. Keep its original deadline.
            assertEquals(first + 2 * interval, clock.next(2 * interval, late))
            assertEquals(first + 3 * interval, clock.next(3 * interval, start + 3 * interval))
        }
    }

    @Test fun repeatedlyMissingNvstDeadlinesDoesNotMoveTheClockOrHideAPause() {
        val clock = SurfacePresentationClock(60)
        val interval = 1_000_000_000L / 60
        val first = clock.next(0, 0)
        for (i in 1..120) {
            val now = first + i * interval + 1
            assertEquals(now, clock.next(i * interval, now))
        }
        val resumed = first + 123 * interval
        assertEquals(resumed + interval, clock.next(121 * interval, resumed))
    }

    @Test fun pauseAndBackwardTimestampReanchorWithoutAccumulatedDelay() {
        val clock = SurfacePresentationClock(60)
        val interval = 1_000_000_000L / 60
        clock.next(0, 0)
        assertEquals(1_000_000_000L + interval, clock.next(interval, 1_000_000_000L))
        assertEquals(1_010_000_000L + interval, clock.next(0, 1_010_000_000L))
        clock.reset()
        assertEquals(2_000_000_000L + interval, clock.next(100, 2_000_000_000L))
    }

    @Test fun catchupCannotQueueUnboundedFutureFrames() {
        val clock = SurfacePresentationClock(60)
        val interval = 1_000_000_000L / 60
        for (frame in 0..500) {
            val target = clock.next(frame * interval, 1000)
            assertTrue(target >= 1000)
            assertTrue(target <= 1000 + 2 * interval)
        }
    }

    @Test fun catchupBurstNeverSchedulesANewerFrameBeforeAnOlderFrame() {
        val clock = SurfacePresentationClock(60)
        val interval = 1_000_000_000L / 60
        var previous = 0L
        for (frame in 0..100) {
            val now = 1000L + frame * 100_000L
            val target = clock.next(frame * interval, now)
            assertTrue("frame $frame: $target before $previous", target >= previous)
            assertTrue(target <= now + 2 * interval)
            previous = target
        }
    }

    @Test fun highFpsRetainsItsOwnSchedulingInterval() {
        for (fps in listOf(120, 240, 360)) {
            val clock = SurfacePresentationClock(fps)
            val interval = 1_000_000_000L / fps
            val first = clock.next(100, 1000)
            assertEquals(1000 + interval, first)
            assertEquals(interval, clock.next(100 + interval, 1000 + interval) - first)
        }
    }
}
