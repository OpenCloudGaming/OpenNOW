package com.opencloudgaming.opennow

import org.junit.Assert.*
import org.junit.Test

class CodecBufferProgressTest {
    @Test fun exposesTextureDropsEvenWhenCodecProducesAllSixtyFrames() {
        val progress = CodecBufferProgress()
        repeat(60) {
            progress.inputQueued()
            progress.outputDequeued(codecConfig = false)
            progress.outputReleased(render = it < 36)
        }
        assertEquals("inputBuffers=60 outputBuffers=60 codecConfigBuffers=0 " +
            "textureSubmissions=36 discardedOutputBuffers=24 supersededTextures=0", progress.report(0))
        assertNull(progress.report(4_999))
        assertNotNull(progress.report(5_000))
    }

    @Test fun configurationOutputIsDistinguishedAndTeardownReportsBeforeInterval() {
        val progress = CodecBufferProgress()
        progress.outputDequeued(codecConfig = true)
        progress.outputReleased(render = false)
        progress.report(0)
        progress.inputQueued()
        progress.outputDequeued(codecConfig = false)
        progress.outputReleased(render = true)
        assertEquals("inputBuffers=1 outputBuffers=2 codecConfigBuffers=1 " +
            "textureSubmissions=1 discardedOutputBuffers=1 supersededTextures=0", progress.report(100, force = true))
    }

    @Test fun backlogIgnoresConfigurationAndInputsFromRetiredCodecs() {
        val progress = CodecBufferProgress()
        progress.inputQueued()
        progress.codecStarting()
        assertFalse(progress.hasPendingInput())
        progress.inputQueued()
        progress.outputDequeued(codecConfig = true)
        assertTrue(progress.hasPendingInput())
        progress.inputQueued()
        progress.outputDequeued(codecConfig = false)
        progress.textureSuperseded()
        progress.outputReleased(render = false)
        assertTrue(progress.hasPendingInput())
        progress.outputDequeued(codecConfig = false)
        assertFalse(progress.hasPendingInput())
        assertTrue(progress.report(0)!!.endsWith("discardedOutputBuffers=1 supersededTextures=1"))
    }

    @Test fun separateInputAndOutputWorkersDoNotLoseCounts() {
        val progress = CodecBufferProgress()
        val input = Thread { repeat(10_000) { progress.inputQueued() } }
        val output = Thread { repeat(10_000) {
            progress.outputDequeued(codecConfig = false)
            progress.outputReleased(render = true)
        } }
        input.start()
        output.start()
        input.join()
        output.join()
        assertEquals("inputBuffers=10000 outputBuffers=10000 codecConfigBuffers=0 " +
            "textureSubmissions=10000 discardedOutputBuffers=0 supersededTextures=0", progress.report(0))
    }

    @Test fun textureHandoffRespectsFrameBudgetAndBackpressure() {
        val progress = CodecBufferProgress()
        assertEquals(0, progress.textureHandoffBudgetMs(0))
        assertEquals(2, progress.textureHandoffBudgetMs(30))
        assertEquals(2, progress.textureHandoffBudgetMs(60))
        assertEquals(1, progress.textureHandoffBudgetMs(90))
        assertEquals(1, progress.textureHandoffBudgetMs(120))
        assertEquals(0, progress.textureHandoffBudgetMs(240))
        progress.inputQueued()
        assertEquals(2, progress.textureHandoffBudgetMs(60))
        progress.inputQueued()
        assertEquals(0, progress.textureHandoffBudgetMs(60))
        progress.outputDequeued(codecConfig = true)
        assertEquals(0, progress.textureHandoffBudgetMs(60))
        progress.codecStarting()
        assertEquals(2, progress.textureHandoffBudgetMs(60))
    }

    @Test fun reportsHandoffAttemptsAndSubmissionsSeparatelyFromDiscards() {
        val progress = CodecBufferProgress()
        progress.textureHandoff(submitted = true)
        progress.outputReleased(render = true)
        progress.textureHandoff(submitted = false)
        progress.outputReleased(render = false)
        assertTrue(progress.report(0)!!.endsWith("textureSubmissions=1 discardedOutputBuffers=1 " +
            "supersededTextures=0 textureWaits=2 rescuedTextures=1"))
    }
}
