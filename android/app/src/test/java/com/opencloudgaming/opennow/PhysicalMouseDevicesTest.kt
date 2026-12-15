package com.opencloudgaming.opennow

import android.view.InputDevice
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PhysicalMouseDevicesTest {
    @Test
    fun builtInAndVirtualInputDevicesDoNotCountAsConnectedPeripherals() {
        assertFalse(isConnectedPhysicalInputDevice(isVirtual = false, isExternal = false))
        assertFalse(isConnectedPhysicalInputDevice(isVirtual = true, isExternal = true))
        assertTrue(isConnectedPhysicalInputDevice(isVirtual = false, isExternal = true))
    }

    @Test
    fun recognizesAbsoluteAndCapturedRelativeMouseSources() {
        assertTrue(isMouseInputSource(InputDevice.SOURCE_MOUSE))
        assertTrue(isMouseInputSource(InputDevice.SOURCE_MOUSE_RELATIVE))
    }

    @Test
    fun doesNotTreatTouchscreenOrControllerAsAMouse() {
        assertFalse(isMouseInputSource(InputDevice.SOURCE_TOUCHSCREEN))
        assertFalse(isMouseInputSource(InputDevice.SOURCE_GAMEPAD or InputDevice.SOURCE_JOYSTICK))
    }

    @Test
    fun compositeGamepadDoesNotTriggerKeyboardModeButTypingDevicesStillDo() {
        val sources = InputDevice.SOURCE_KEYBOARD or InputDevice.SOURCE_GAMEPAD
        assertFalse(isKeyboardInputSource(sources, InputDevice.KEYBOARD_TYPE_ALPHABETIC, "Generic Gamepad"))
        assertTrue(isKeyboardInputSource(sources, InputDevice.KEYBOARD_TYPE_ALPHABETIC, "USB Keyboard"))
    }

    @Test
    fun recognizesOnlyAlphabeticKeyboardSourcesAsPhysicalTypingDevices() {
        assertTrue(
            isKeyboardInputSource(InputDevice.SOURCE_KEYBOARD, InputDevice.KEYBOARD_TYPE_ALPHABETIC, null),
        )
        assertFalse(
            isKeyboardInputSource(InputDevice.SOURCE_KEYBOARD, InputDevice.KEYBOARD_TYPE_NON_ALPHABETIC, null),
        )
        assertFalse(
            isKeyboardInputSource(InputDevice.SOURCE_GAMEPAD, InputDevice.KEYBOARD_TYPE_ALPHABETIC, null),
        )
    }
}
