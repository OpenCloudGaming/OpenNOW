package com.opencloudgaming.opennow

import kotlin.math.ceil
import kotlin.math.floor

internal sealed interface QueueWaitStatus {
    data class Estimate(val lowMinutes: Int, val highMinutes: Int) : QueueWaitStatus
    data object Holding : QueueWaitStatus
}

internal data class QueueWaitUpdate(
    val sessionId: String,
    val status: QueueWaitStatus,
    val expiresAtMs: Long,
)

/** Estimates from the current launch's observed GFN positions using the iOS wait bands. */
internal class QueueTrendEstimator(private val sessionId: String) {
    private data class Sample(val position: Int, val timeMs: Long)

    private val samples = ArrayDeque<Sample>()
    private var lastMovementMs = 0L

    fun observe(position: Int?, nowMs: Long): QueueWaitUpdate? {
        if (position == null || position <= 0) {
            samples.clear()
            return null
        }

        val previous = samples.lastOrNull()
        if (previous != null && nowMs <= previous.timeMs) return null
        if (previous == null || nowMs - previous.timeMs >= STALL_MS || position > previous.position) {
            // A gap in polling or a backward jump makes the old rate unreliable.
            samples.clear()
            lastMovementMs = nowMs
        } else if (position < previous.position) {
            lastMovementMs = nowMs
        }

        val last = samples.lastOrNull()
        if (last == null || position != last.position || nowMs - last.timeMs >= SAMPLE_INTERVAL_MS) {
            samples.addLast(Sample(position, nowMs))
        }
        while (nowMs - samples.first().timeMs > WINDOW_MS) samples.removeFirst()

        val first = samples.first()
        val elapsedMs = samples.last().timeMs - first.timeMs
        if (samples.size < 3 || elapsedMs < MIN_OBSERVATION_MS) return null

        val consumed = first.position - position
        if (nowMs - lastMovementMs >= STALL_MS || consumed == 0) {
            return QueueWaitUpdate(sessionId, QueueWaitStatus.Holding, samples.last().timeMs + STALL_MS)
        }

        val minutes = position.toDouble() * elapsedMs / consumed / 60_000
        val low = floor(minutes * 0.7).toInt().coerceIn(1, 61)
        val high = ceil(minutes * 1.4).toInt().coerceIn(low, 61)
        return QueueWaitUpdate(sessionId, QueueWaitStatus.Estimate(low, high), lastMovementMs + STALL_MS)
    }

    private companion object {
        const val STALL_MS = 90_000L
        const val WINDOW_MS = 600_000L
        const val MIN_OBSERVATION_MS = 45_000L
        const val SAMPLE_INTERVAL_MS = 5_000L
    }
}
