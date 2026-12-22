package com.opencloudgaming.opennow

/** Assign times before enqueueing so evicting PCM leaves a gap in the recording. */
internal class RecordingAudioCadence(private val originNs: Long) {
    private var nextFrame = 0L

    /** Callback time marks the end of a PCM block, as in the microphone mixer. */
    fun presentationTimeNs(receivedNs: Long, frames: Int): Long? {
        val endFrame = (receivedNs - originNs).coerceAtLeast(0L) * SAMPLE_RATE / 1_000_000_000L
        val arrivalFrame = (endFrame - frames).coerceAtLeast(0L)
        // Smooth scheduling jitter, but never let decoder catch-up bursts build up
        // seconds of future audio. Moving timestamps backwards cannot undo encoded PCM.
        if (nextFrame > arrivalFrame + TOLERANCE_FRAMES) return null
        val first = if (nextFrame == 0L || arrivalFrame > nextFrame + TOLERANCE_FRAMES) {
            arrivalFrame
        } else nextFrame
        nextFrame = first + frames
        return originNs + durationNs(first)
    }

    companion object {
        private const val SAMPLE_RATE = RecordingAudioMixer.SAMPLE_RATE
        private const val TOLERANCE_FRAMES = SAMPLE_RATE / 20 // 50 ms
        fun durationNs(frames: Long): Long = frames * 1_000_000_000L / SAMPLE_RATE
    }
}
