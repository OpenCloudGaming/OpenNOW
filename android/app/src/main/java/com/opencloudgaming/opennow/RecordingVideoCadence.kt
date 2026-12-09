package com.opencloudgaming.opennow

internal class RecordingVideoCadence(private val fps: Int) {
    private var originNs = 0L
    private var lastSlot = -1L

    /** Returns the presentation time for a new frame slot, or null if it was already filled. */
    fun presentationTimeNs(arrivalNs: Long): Long? {
        if (lastSlot < 0L) originNs = arrivalNs
        // Give each slot a small early window to absorb delivery jitter. Keep unfilled slots
        // as real time gaps so the video stays aligned with audio.
        val slot = (arrivalNs - originNs + EARLY_FRAME_TOLERANCE_NS) * fps / NANOS_PER_SECOND
        if (slot <= lastSlot) return null
        lastSlot = slot
        return originNs + slot * NANOS_PER_SECOND / fps
    }

    private companion object {
        const val NANOS_PER_SECOND = 1_000_000_000L
        const val EARLY_FRAME_TOLERANCE_NS = 5_000_000L
    }
}
