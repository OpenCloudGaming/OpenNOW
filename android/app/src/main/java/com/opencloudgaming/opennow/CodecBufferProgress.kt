package com.opencloudgaming.opennow

import java.util.concurrent.atomic.AtomicLong

/** Codec input and output run on different threads. No locks or per-buffer allocations. */
internal class CodecBufferProgress {
    private val inputs = AtomicLong()
    private val outputs = AtomicLong()
    private val configs = AtomicLong()
    private val textureReleases = AtomicLong()
    private val discarded = AtomicLong()
    private val superseded = AtomicLong()
    private val textureWaits = AtomicLong()
    private val rescuedTextures = AtomicLong()
    private val lastReportAtMs = AtomicLong(Long.MIN_VALUE)

    // Codec reconfiguration can abandon old inputs. Keep lifetime diagnostics but only use
    // the current codec's inputs as a hint to poll. The codec must confirm a newer picture.
    private var pendingAtStart = 0L
    private fun pendingInputs() = inputs.get() - outputs.get() + configs.get()
    fun codecStarting() { pendingAtStart = pendingInputs() }
    fun hasPendingInput() = pendingInputs() > pendingAtStart
    fun textureHandoffBudgetMs(fps: Int): Int {
        // Avoid holding an output with multiple later frames in the decoder. At
        // 60/120 Hz cap the requested wait at roughly one eighth of a frame.
        if (pendingInputs() - pendingAtStart > 1L || fps !in 1..120) return 0
        return minOf(2, 125 / fps)
    }
    fun textureHandoff(submitted: Boolean) {
        textureWaits.incrementAndGet()
        if (submitted) rescuedTextures.incrementAndGet()
    }
    fun textureSuperseded() { superseded.incrementAndGet() }
    fun inputQueued() { inputs.incrementAndGet() }
    fun outputDequeued(codecConfig: Boolean) {
        outputs.incrementAndGet()
        if (codecConfig) configs.incrementAndGet()
    }
    fun outputReleased(render: Boolean) {
        if (render) textureReleases.incrementAndGet() else discarded.incrementAndGet()
    }

    fun report(nowMs: Long, force: Boolean = false): String? {
        val previous = lastReportAtMs.get()
        if (!force && previous != Long.MIN_VALUE && nowMs - previous < 5_000) return null
        if (!lastReportAtMs.compareAndSet(previous, nowMs)) return null
        // A rendered release submits to SurfaceTexture; it does not prove display presentation.
        // Discarded buffers can include codec configuration, reported separately.
        val waits = textureWaits.get()
        val handoffs = if (waits == 0L) "" else " textureWaits=$waits rescuedTextures=${rescuedTextures.get()}"
        return "inputBuffers=${inputs.get()} outputBuffers=${outputs.get()} " +
            "codecConfigBuffers=${configs.get()} textureSubmissions=${textureReleases.get()} " +
            "discardedOutputBuffers=${discarded.get()} supersededTextures=${superseded.get()}$handoffs"
    }
}
