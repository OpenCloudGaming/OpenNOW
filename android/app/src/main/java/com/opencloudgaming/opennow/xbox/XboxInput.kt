package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.GamepadButtonMapping as Button
import com.opencloudgaming.opennow.TouchOverlayInput
import com.opencloudgaming.opennow.VirtualStickSourceState
import com.opencloudgaming.opennow.xbox.input.GamepadFrame
import com.opencloudgaming.opennow.xbox.input.GamepadInputHandler

internal class XboxInput(openMenu: () -> Unit) : TouchOverlayInput {
    val pad = GamepadInputHandler(onMenuChord = openMenu)
    private val buttons = mutableMapOf<Int, MutableSet<String>>()
    private val stick = VirtualStickSourceState()
    private var frame = GamepadFrame()

    fun reset() {
        buttons.clear()
        stick.clear()
        frame = GamepadFrame()
        pad.reset()
    }

    override fun setVirtualButton(buttonMask: Int, pressed: Boolean) =
        setVirtualButtonFromSource(buttonMask, "primary", pressed)

    override fun setVirtualButtonFromSource(buttonMask: Int, sourceId: String, pressed: Boolean) {
        val sources = buttons.getOrPut(buttonMask) { mutableSetOf() }
        if (pressed) sources.add(sourceId) else sources.remove(sourceId)
        fun down(mask: Int) = !buttons[mask].isNullOrEmpty()
        frame = frame.copy(
            a = down(Button.A), b = down(Button.B), x = down(Button.X), y = down(Button.Y),
            view = down(Button.BACK), menu = down(Button.START), nexus = down(Button.GUIDE),
            leftShoulder = down(Button.LEFT_SHOULDER), rightShoulder = down(Button.RIGHT_SHOULDER),
            leftThumb = down(Button.LEFT_THUMB), rightThumb = down(Button.RIGHT_THUMB),
            dpadUp = down(Button.DPAD_UP), dpadDown = down(Button.DPAD_DOWN),
            dpadLeft = down(Button.DPAD_LEFT), dpadRight = down(Button.DPAD_RIGHT),
            leftTrigger = if (down(-1)) 1f else 0f, rightTrigger = if (down(-2)) 1f else 0f,
        )
        pad.setVirtualState(frame)
    }

    override fun setVirtualTrigger(left: Boolean, pressed: Boolean) =
        setVirtualTriggerFromSource(left, "primary", pressed)

    override fun setVirtualTriggerFromSource(left: Boolean, sourceId: String, pressed: Boolean) =
        setVirtualButtonFromSource(if (left) -1 else -2, sourceId, pressed)

    override fun setVirtualLeftStick(x: Float, y: Float) = setVirtualLeftStickFromSource("primary", x, y)

    override fun setVirtualLeftStickFromSource(sourceId: String, x: Float, y: Float) {
        val position = stick.update(sourceId, x, y)
        frame = frame.copy(leftThumbX = position.x, leftThumbY = position.y)
        pad.setVirtualState(frame, immediate = false)
    }

    override fun setVirtualRightStick(x: Float, y: Float) {
        frame = frame.copy(rightThumbX = x, rightThumbY = y)
        pad.setVirtualState(frame, immediate = false)
    }

    // This overlay owns the gamepad. Keyboard input is sent separately on supported titles.
    override fun setVirtualKeyboardKeyFromSource(keyCode: Int, sourceId: String, pressed: Boolean) = Unit
    override fun setVirtualMouseButtonFromSource(button: Int, sourceId: String, pressed: Boolean) = false
}
