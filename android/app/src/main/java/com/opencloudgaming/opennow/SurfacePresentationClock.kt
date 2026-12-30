package com.opencloudgaming.opennow

internal enum class SurfacePresentationMode {
    Immediate,
    TvCadence,
    MediaCadence,
}

/** Amlogic direct output on Android TV can coalesce two WebRTC callbacks in one refresh. */
internal fun webRtcSurfaceMode(androidTv: Boolean, decoderName: String, fps: Int): SurfacePresentationMode =
    if (androidTv && fps == 60 && decoderName.startsWith("c2.amlogic.", ignoreCase = true)) {
        SurfacePresentationMode.TvCadence
    } else SurfacePresentationMode.Immediate

/** WebRTC normally paces its sink callbacks. Direct NVST follows the source media clock. */
internal class SurfacePresentationClock(
    fps: Int,
    private val mode: SurfacePresentationMode = SurfacePresentationMode.MediaCadence,
) {
    private val frameNs = 1_000_000_000L / fps.coerceAtLeast(1)
    private var mediaAnchorNs = 0L
    private var localAnchorNs = 0L
    private var lastMediaNs: Long? = null

    fun next(mediaNs: Long, nowNs: Long): Long {
        if (mode == SurfacePresentationMode.Immediate) return nowNs
        val previous = lastMediaNs
        if (mode == SurfacePresentationMode.TvCadence) {
            // Timestamp the buffer instead of sleeping with a decoder slot held. Keep one
            // refresh of jitter tolerance and never accumulate more than two on a burst.
            val next = localAnchorNs + frameNs
            localAnchorNs = when {
                previous == null || mediaNs < previous || next < nowNs - frameNs -> nowNs + frameNs
                else -> next.coerceIn(nowNs, nowNs + 2 * frameNs)
            }
            lastMediaNs = mediaNs
            return localAnchorNs
        }
        val target = localAnchorNs + (mediaNs - mediaAnchorNs)
        // One frame of headroom absorbs callback jitter. A pause or a backward timestamp
        // starts a fresh timeline rather than building a queue.
        val reset = previous == null || mediaNs <= previous || target < nowNs
        lastMediaNs = mediaNs
        if (reset) {
            mediaAnchorNs = mediaNs
            localAnchorNs = nowNs + frameNs
            return localAnchorNs
        }
        if (target - nowNs > 2 * frameNs) {
            // A catch-up burst must not move presentation backwards from two frames ahead
            // to one frame ahead. Clamp the newest frame to the same bounded horizon,
            // allowing the Surface to replace stale scheduled output without sawtooth pacing.
            mediaAnchorNs = mediaNs
            localAnchorNs = nowNs + 2 * frameNs
            return localAnchorNs
        }
        return target
    }

    fun reset() { lastMediaNs = null }
}
