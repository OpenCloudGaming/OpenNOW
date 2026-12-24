package com.opencloudgaming.opennow

import android.view.KeyEvent.*
import org.junit.Assert.*
import org.junit.Test

class ControllerMouseShortcutTest {
    private val timers = mutableListOf<Runnable>()
    private val shortcut = ControllerMouseShortcut({ timers.add(it) }, { timers.remove(it) })
    private var toggles = 0
    private val forwarded = mutableListOf<Int>()

    private fun route(
        key: Int = KEYCODE_BUTTON_SELECT,
        action: Int = ACTION_DOWN,
        device: Int = 1,
        repeat: Int = 0,
        canceled: Boolean = false,
    ) = shortcut.route(key, device, action, repeat, canceled, { toggles++ }, { forwarded.add(device) })

    @Test fun shortTapForwardsDownAndPassesPhysicalUp() {
        assertTrue(route())
        assertTrue(forwarded.isEmpty())
        assertFalse(route(action = ACTION_UP))
        assertEquals(listOf(1), forwarded)
        assertTrue(timers.isEmpty())
    }

    @Test fun holdTogglesOncePerPressWithoutSendingSelect() {
        repeat(2) {
            assertTrue(route())
            assertTrue(route(repeat = 1))
            timers.removeAt(0).run()
            assertTrue(route(repeat = 2))
            assertTrue(route(action = ACTION_UP))
        }
        assertEquals(2, toggles)
        assertTrue(forwarded.isEmpty())
    }

    @Test fun cancellationLostReleaseAndLifecycleResetInvalidateTimers() {
        assertTrue(route())
        val stale = timers.single()
        assertTrue(route())
        stale.run()
        assertTrue(route(action = ACTION_UP, canceled = true))
        assertTrue(route())
        val pending = timers.single()
        shortcut.reset()
        pending.run()
        assertTrue(timers.isEmpty())
        assertEquals(0, toggles)
        assertTrue(forwarded.isEmpty())
    }

    @Test fun startSelectChordPassesInEitherOrder() {
        assertTrue(route())
        assertFalse(route(KEYCODE_BUTTON_START))
        assertEquals(listOf(1), forwarded)
        assertFalse(route(action = ACTION_UP))
        assertFalse(route(KEYCODE_BUTTON_START, ACTION_UP))
        assertFalse(route(KEYCODE_BUTTON_START))
        assertFalse(route())
        assertFalse(route(action = ACTION_UP))
        assertTrue(timers.isEmpty())
    }

    @Test fun otherDevicesAndButtonsCannotReleaseASelectHold() {
        assertTrue(route())
        assertFalse(route(KEYCODE_BUTTON_A))
        assertFalse(route(action = ACTION_UP, device = 2))
        assertTrue(route(device = 2))
        assertFalse(route(action = ACTION_UP, device = 2))
        timers.single().run()
        assertTrue(route(action = ACTION_UP))
        assertEquals(listOf(2), forwarded)
        assertEquals(1, toggles)
    }
}
