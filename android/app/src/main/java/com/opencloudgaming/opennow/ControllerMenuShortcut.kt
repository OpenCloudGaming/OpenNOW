package com.opencloudgaming.opennow

import android.view.KeyEvent

/** Recognize a simultaneous L3 + R3 without delaying normal stick clicks. */
internal class ControllerMenuShortcut {
    enum class Route { Pass, Consume, OpenMenu }

    private class Press(val time: Long, val release: () -> Unit) {
        var consumed = false
    }

    private val left = mutableMapOf<Int, Press>()
    private val right = mutableMapOf<Int, Press>()

    fun route(
        keyCode: Int,
        deviceId: Int,
        action: Int,
        repeat: Int,
        eventTime: Long,
        enabled: Boolean,
        release: () -> Unit,
    ): Route {
        val stick = when (keyCode) {
            KeyEvent.KEYCODE_BUTTON_THUMBL -> left
            KeyEvent.KEYCODE_BUTTON_THUMBR -> right
            else -> return Route.Pass
        }
        if (action != KeyEvent.ACTION_DOWN || repeat != 0) {
            val press = if (action == KeyEvent.ACTION_UP) stick.remove(deviceId) else stick[deviceId]
            return if (press?.consumed == true) Route.Consume else Route.Pass
        }
        // A new DOWN replaces a lost UP, including while navigating the menu.
        if (!enabled) {
            stick.remove(deviceId)
            return Route.Pass
        }
        val press = Press(eventTime, release)
        stick[deviceId] = press
        val other = (if (stick === left) right else left)[deviceId] ?: return Route.Pass
        // Holding sprint and later clicking the other stick is ordinary gameplay.
        if (other.consumed || eventTime - other.time !in 0L..250L) return Route.Pass

        press.consumed = true
        other.consumed = true
        other.release()
        return Route.OpenMenu
    }

    fun releasePending() {
        left.values.forEach { it.releaseIfHeld() }
        right.values.forEach { it.releaseIfHeld() }
    }

    private fun Press.releaseIfHeld() {
        if (consumed) return
        consumed = true
        release()
    }

    fun reset() {
        releasePending()
        left.clear()
        right.clear()
    }
}
