package com.opencloudgaming.opennow

import kotlin.math.roundToInt

/** Equal counters measure a stall. Missing or reset counters give no measurement. */
internal fun streamFrameRate(current: Long?, previous: Long?, elapsedSeconds: Double?): Int? {
    if (current == null || previous == null || current < previous || previous < 0L) return null
    if (elapsedSeconds == null || !elapsedSeconds.isFinite() || elapsedSeconds <= 0.0) return null
    return ((current - previous) / elapsedSeconds).roundToInt()
}

internal fun streamPlaybackFps(reportedFps: Double?, decodedFps: Int?): Int? {
    // WebRTC's trailing rate can still describe the last frame before a stall.
    if (decodedFps == 0) return 0
    val reported = reportedFps?.takeIf { it.isFinite() && it >= 0.0 }?.roundToInt()
    return reported?.takeIf { it > 0 } ?: decodedFps ?: reported
}
