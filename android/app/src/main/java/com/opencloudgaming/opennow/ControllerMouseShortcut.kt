package com.opencloudgaming.opennow

import android.view.KeyEvent

/** Defer Select until release so a mouse-mode hold never presses Select in the game. */
internal class ControllerMouseShortcut(
    private val schedule: (Runnable) -> Unit,
    private val cancel: (Runnable) -> Unit,
) {
    private class Press(val forwardDown: () -> Unit, val toggle: () -> Unit) : Runnable {
        var pending = true
        override fun run() {
            if (!pending) return
            pending = false
            toggle()
        }
    }

    private val presses = mutableMapOf<Int, Press>()
    private val startHeld = mutableSetOf<Int>()

    fun route(
        keyCode: Int,
        deviceId: Int,
        action: Int,
        repeat: Int,
        canceled: Boolean,
        toggle: () -> Unit,
        forwardDown: () -> Unit,
    ): Boolean {
        if (keyCode == KeyEvent.KEYCODE_BUTTON_START) {
            if (action == KeyEvent.ACTION_UP) startHeld.remove(deviceId)
            if (action == KeyEvent.ACTION_DOWN && repeat == 0) {
                startHeld.add(deviceId)
                // Preserve the Start + Select Steam chord in either order.
                finish(deviceId, forward = true)
            }
            return false
        }
        if (keyCode != KeyEvent.KEYCODE_BUTTON_SELECT) return false
        if (action == KeyEvent.ACTION_UP) return finish(deviceId, forward = !canceled)
        if (action != KeyEvent.ACTION_DOWN || repeat != 0) return deviceId in presses
        finish(deviceId, forward = false)
        if (deviceId in startHeld) return false
        val press = Press(forwardDown, toggle)
        presses[deviceId] = press
        schedule(press)
        return true
    }

    // A short press forwards its DOWN here, then lets the physical UP follow the normal route.
    private fun finish(deviceId: Int, forward: Boolean): Boolean {
        val press = presses.remove(deviceId) ?: return false
        if (!press.pending) return true
        cancel(press)
        press.pending = false
        if (forward) press.forwardDown()
        return !forward
    }

    fun reset() {
        presses.values.forEach {
            it.pending = false
            cancel(it)
        }
        presses.clear()
        startHeld.clear()
    }
}
