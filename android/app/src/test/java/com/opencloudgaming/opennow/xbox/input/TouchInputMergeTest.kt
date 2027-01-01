package com.opencloudgaming.opennow.xbox.input

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TouchInputMergeTest {

    @Test
    fun onScreenInputReachesTheSameFrameAsAPad() {
        val handler = GamepadInputHandler(onMenuChord = {})
        handler.setVirtualState(GamepadFrame(a = true, leftThumbX = 0.5f))
        val frame = handler.snapshot()
        assertTrue(frame.a)
        assertEquals(0.5f, frame.leftThumbX)
    }

    @Test
    fun releasingTheTouchPadClearsTheFrame() {
        val handler = GamepadInputHandler(onMenuChord = {})
        handler.setVirtualState(GamepadFrame(b = true, leftThumbY = -0.4f))
        handler.clearVirtualState()
        assertEquals(GamepadFrame(), handler.snapshot())
    }
}
