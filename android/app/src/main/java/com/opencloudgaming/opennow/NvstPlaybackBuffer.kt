package com.opencloudgaming.opennow

import java.nio.ByteBuffer

/** 48 kHz, stereo PCM16. Keep only the latest 100 ms when the route stalls. */
internal class NvstPlaybackBuffer(private val limitBytes: Int = 19_200) {
    // Spare tail space avoids compacting on every packet when nearly full.
    val readable: ByteBuffer = ByteBuffer.allocateDirect(limitBytes * 2).apply { limit(0) }
    val size get() = readable.remaining()
    var peakBytes = 0
        private set
    var droppedBytes = 0L
        private set

    fun append(pcm: ByteBuffer): Boolean {
        val excess = (size + pcm.remaining() - limitBytes).coerceAtLeast(0)
        if (excess > 0) {
            droppedBytes += excess
            val queued = minOf(size, excess)
            readable.position(readable.position() + queued)
            pcm.position(pcm.position() + excess - queued)
        }
        if (readable.capacity() - readable.limit() < pcm.remaining()) {
            readable.compact()
            readable.flip()
        }
        val start = readable.position()
        readable.position(readable.limit())
        readable.limit(readable.capacity())
        readable.put(pcm)
        readable.flip()
        readable.position(start)
        peakBytes = maxOf(peakBytes, size)
        return excess > 0
    }
}

internal const val NVST_MAX_TRACK_FRAMES = 2880

/** Ignore a single startup underrun. Grow by 10 ms per additional underrun, up to 60 ms. */
internal fun nvstTrackFrames(initialFrames: Int, underruns: Int): Int =
    maxOf(initialFrames, minOf(NVST_MAX_TRACK_FRAMES, initialFrames + 480 * (underruns.coerceIn(1, 5) - 1)))
