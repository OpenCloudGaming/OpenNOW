package com.opencloudgaming.opennow.xbox

import android.os.SystemClock
import android.widget.Toast
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.SESSION_WARNING_THRESHOLDS_SECONDS
import com.opencloudgaming.opennow.formatSessionTimerDuration
import com.opencloudgaming.opennow.sessionElapsedSeconds
import com.opencloudgaming.opennow.sessionWarningThresholdCrossed
import com.opencloudgaming.opennow.ui.controls.ControlRow
import kotlinx.coroutines.delay
import org.json.JSONObject

// Game Pass hours are a shared balance. Only Xbox knows the remaining paid, trial or ad time.
internal data class XboxPlaytime(val seconds: Int, val active: Boolean, val receivedAtMs: Long) {
    fun remaining(nowMs: Long): Int = if (active) {
        (seconds - sessionElapsedSeconds(receivedAtMs, nowMs)).coerceAtLeast(0)
    } else seconds

    companion object {
        fun parse(content: String, nowMs: Long): XboxPlaytime? {
            val message = runCatching { JSONObject(content) }.getOrNull() ?: return null
            val seconds = message.opt("SecondsLeft")?.toString()?.toIntOrNull() ?: return null
            val active = message.opt("IsTimerActive") as? Boolean ?: return null
            if (seconds < -1) return null
            return XboxPlaytime(seconds, active, nowMs)
        }
    }
}

internal class XboxWarningTracker {
    private var previous: Int? = null
    private val sent = mutableSetOf<Int>()

    fun shouldWarn(seconds: Int): Boolean {
        // An initial notification can arrive with only a few minutes left.
        val threshold = sessionWarningThresholdCrossed(previous ?: Int.MAX_VALUE, seconds)
        previous = seconds
        return seconds > 0 && threshold != null && sent.add(threshold)
    }
}

@Composable
internal fun XboxTimeWarnings(time: XboxPlaytime, hidden: Boolean) {
    val context = LocalContext.current
    val warnings = remember { XboxWarningTracker() }
    val muted by rememberUpdatedState(hidden)
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(time, lifecycle) {
        if (!time.active) return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                val remaining = time.remaining(SystemClock.elapsedRealtime())
                if (remaining <= 0) break
                if (warnings.shouldWarn(remaining) && !muted) {
                    val text = context.getString(R.string.xbox_playtime_remaining, formatSessionTimerDuration(remaining))
                    Toast.makeText(context, text, Toast.LENGTH_SHORT).show()
                }
                val next = SESSION_WARNING_THRESHOLDS_SECONDS.firstOrNull { it < remaining } ?: break
                // Recalculate on a server update or resume, otherwise sleep until the next warning.
                val deadline = time.receivedAtMs + (time.seconds - next) * 1000L
                delay(deadline - SystemClock.elapsedRealtime())
            }
        }
    }
}

@Composable
internal fun XboxTimeRow(time: XboxPlaytime) {
    var remaining by remember(time) { mutableIntStateOf(time.remaining(SystemClock.elapsedRealtime())) }
    LaunchedEffect(time) {
        while (time.active && remaining > 0) {
            delay(1000)
            remaining = time.remaining(SystemClock.elapsedRealtime())
        }
    }
    ControlRow {
        Text(stringResource(
            if (time.active) R.string.xbox_playtime_remaining else R.string.xbox_playtime_paused,
            formatSessionTimerDuration(remaining),
        ))
    }
}
