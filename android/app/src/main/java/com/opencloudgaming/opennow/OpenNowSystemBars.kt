package com.opencloudgaming.opennow

import android.os.Build
import android.view.Window
import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

@Composable
internal fun PreventImeWindowPan() {
    // On modern edge-to-edge windows the IME inset moves the bar. Suppress Android's
    // simultaneous focus pan while it animates, then restore the host's original mode.
    val window = LocalActivity.current?.window
    if (window != null && Build.VERSION.SDK_INT >= 30) {
        DisposableEffect(window) {
            val original = window.attributes.softInputMode
            val flags = original and WindowManager.LayoutParams.SOFT_INPUT_MASK_ADJUST.inv()
            window.setSoftInputMode(flags or WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING)
            onDispose { window.setSoftInputMode(original) }
        }
    }
}

/** The window owns visibility; stream input, pointer capture and keep-awake remain independent. */
internal fun applyOpenNowSystemBars(window: Window, immersive: Boolean) {
    // Keep edge-to-edge active when returning from a stream on API 24–29 too. Clearing
    // systemUiVisibility to zero restores decor fitting while Compose still applies insets.
    WindowCompat.setDecorFitsSystemWindows(window, false)
    val controller = WindowCompat.getInsetsController(window, window.decorView)
    val bars = WindowInsetsCompat.Type.statusBars() or WindowInsetsCompat.Type.navigationBars()
    if (immersive) {
        controller.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller.hide(bars)
    } else {
        controller.show(bars)
    }
}

/** The app-wide landscape lock takes priority in fullscreen, including while stream settings are open. */
internal fun openNowRequestedOrientation(defaultOrientation: Int, streamLocked: Boolean,
    streamPanelExpanded: Boolean, appLandscapeLocked: Boolean, inMultiWindow: Boolean = false,
    touchEditorOpen: Boolean = false): Int = when {
    inMultiWindow -> android.content.pm.ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    appLandscapeLocked || touchEditorOpen -> android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
    streamPanelExpanded -> android.content.pm.ActivityInfo.SCREEN_ORIENTATION_FULL_SENSOR
    streamLocked -> android.content.pm.ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
    else -> defaultOrientation
}
