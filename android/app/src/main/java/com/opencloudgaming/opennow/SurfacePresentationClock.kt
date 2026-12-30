package com.opencloudgaming.opennow

internal enum class SurfacePresentationMode {
    Immediate,
    TvCadence,
    WebRtcCadence,
    MediaCadence,
}

/** Only pace direct output. Keep TV-specific behavior and very low/high rates separate. */
internal fun webRtcSurfaceMode(androidTv: Boolean, decoderName: String, fps: Int): SurfacePresentationMode =
    when {
        androidTv && fps == 60 && decoderName.startsWith("c2.amlogic.", ignoreCase = true) ->
            SurfacePresentationMode.TvCadence
        !androidTv && fps in 60..120 -> SurfacePresentationMode.WebRtcCadence
        else -> SurfacePresentationMode.Immediate
    }

/** WebRTC callbacks include network jitter. Direct NVST follows the source media clock. */
internal class SurfacePresentationClock(
    fps: Int,
    private val mode: SurfacePresentationMode = SurfacePresentationMode.MediaCadence,
) {
    private val frameNs = 1_000_000_000L / fps.coerceAtLeast(1)
    private var mediaAnchorNs = 0L
    private var localAnchorNs = 0L
    private var lastMediaNs = 0L
    private var started = false
    private var lastCallbackNs = 0L
    private var rebuildingLead = false

    fun next(mediaNs: Long, nowNs: Long): Long {
        if (mode == SurfacePresentationMode.Immediate) return nowNs
        val previous = lastMediaNs
        val first = !started
        started = true
        lastMediaNs = mediaNs
        if (mode == SurfacePresentationMode.WebRtcCadence || mode == SurfacePresentationMode.TvCadence) {
            val tv = mode == SurfacePresentationMode.TvCadence
            val desired = nowNs + if (tv) frameNs else frameNs + frameNs / 2
            // Detect pauses from actual callback spacing. A source running below
            // its negotiated FPS can miss nominal targets for the entire session.
            val paused = nowNs - lastCallbackNs > 4 * frameNs
            lastCallbackNs = nowNs
            if (first || mediaNs < previous || paused) {
                rebuildingLead = false
                localAnchorNs = desired
                return if (tv) desired else nowNs
            }
            // Release late pictures now. Once full-rate delivery returns, restore
            // jitter tolerance gradually instead of inserting a long startup gap.
            val next = localAnchorNs + frameNs
            val target = if (rebuildingLead && next < desired) minOf(next + frameNs / 8, desired) else next
            localAnchorNs = target.coerceIn(nowNs, nowNs + 2 * frameNs)
            rebuildingLead = next <= nowNs || (rebuildingLead && localAnchorNs < desired)
            return localAnchorNs
        }
        val target = localAnchorNs + (mediaNs - mediaAnchorNs)
        if (first || mediaNs <= previous || target < nowNs - frameNs) {
            mediaAnchorNs = mediaNs
            localAnchorNs = nowNs + frameNs
            return localAnchorNs
        }
        // A brief decoder stall can miss the target by just a fraction of a frame.
        // Submit now and keep the source timeline. Restarting here would add a full
        // refresh to the late frame and shift every subsequent target as well.
        if (target < nowNs) return nowNs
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

    fun reset() { started = false }
}
