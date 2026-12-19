package com.opencloudgaming.opennow

/** Output boundary for finger mouse gestures; button ownership stays in NativeStreamClient. */
internal interface TouchMouseOutput {
    val settings: StreamSettings
    fun setTouchMouseButton(pressed: Boolean): Boolean
    fun setDirectClickMouseButton(pressed: Boolean): Boolean
    fun sendDirectClickMousePosition(position: AbsoluteMousePosition): Boolean
    fun sendDirectClickMouseClick(position: AbsoluteMousePosition)
    fun sendRawMouseMove(dx: Int, dy: Int): Boolean
    fun sendTouchMouseClick()
    fun sendTouchMouseRightClick()
    fun sendTouchMouseWheel(delta: Int)
}

internal fun MouseMotionAccumulator.sendTouchMouseDelta(
    dx: Float,
    dy: Float,
    eventTimeMs: Long,
    output: TouchMouseOutput,
    force: Boolean = false,
) {
    val delta = add(
        dx = dx,
        dy = dy,
        eventTimeMs = eventTimeMs,
        sensitivity = output.settings.effectiveTouchMouseSensitivity(),
        acceleration = output.settings.mouseAcceleration,
        force = force,
    ) ?: return
    output.sendRawMouseMove(delta.dx, delta.dy)
}

internal class NativeTouchMouseOutput(private val client: NativeStreamClient) : TouchMouseOutput {
    override val settings: StreamSettings get() = client.settings
    override fun setTouchMouseButton(pressed: Boolean) = client.setTouchMouseButton(pressed)
    override fun setDirectClickMouseButton(pressed: Boolean) = client.setDirectClickMouseButton(pressed)
    override fun sendDirectClickMousePosition(position: AbsoluteMousePosition) = client.sendDirectClickMousePosition(position)
    override fun sendDirectClickMouseClick(position: AbsoluteMousePosition) = client.sendDirectClickMouseClick(position)
    override fun sendRawMouseMove(dx: Int, dy: Int) = client.sendRawMouseMove(dx, dy)
    override fun sendTouchMouseClick() = client.sendTouchMouseClick()
    override fun sendTouchMouseRightClick() = client.sendTouchMouseRightClick()
    override fun sendTouchMouseWheel(delta: Int) = client.sendTouchMouseWheel(delta)
}

/** Keep fractional notches across move events, including direction changes. */
internal class TouchWheelAccumulator {
    private var remaining = 0f

    fun reset() { remaining = 0f }

    fun move(dy: Float, output: TouchMouseOutput) {
        val step = output.settings.mouseScrollSensitivity.coerceIn(10, 100)
        remaining -= dy
        val notches = (remaining / step).toInt()
        if (notches != 0) {
            output.sendTouchMouseWheel(notches * 120)
            remaining -= notches * step
        }
    }
}
