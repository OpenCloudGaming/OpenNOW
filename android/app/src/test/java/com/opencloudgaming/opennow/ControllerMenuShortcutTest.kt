package com.opencloudgaming.opennow

import android.view.KeyEvent.*
import com.opencloudgaming.opennow.ControllerMenuShortcut.Route
import org.junit.Assert.assertEquals
import org.junit.Test

class ControllerMenuShortcutTest {
    private val shortcut = ControllerMenuShortcut()
    private val releases = mutableListOf<Pair<Int, Int>>()
    private val left = KEYCODE_BUTTON_THUMBL
    private val right = KEYCODE_BUTTON_THUMBR

    private fun route(
        key: Int,
        action: Int = ACTION_DOWN,
        time: Long = 1000L,
        device: Int = 1,
        repeat: Int = 0,
        enabled: Boolean = true,
    ) = shortcut.route(key, device, action, repeat, time, enabled) { releases.add(device to key) }

    @Test fun eitherOrderReleasesOnlyFirstClickAndOwnsBothButtonsUntilUp() {
        for ((first, second) in listOf(left to right, right to left)) {
            releases.clear()
            assertEquals(Route.Pass, route(first))
            assertEquals(Route.OpenMenu, route(second, time = 1120))
            shortcut.releasePending()
            assertEquals(listOf(1 to first), releases)
            assertEquals(Route.Consume, route(first, repeat = 1, enabled = false))
            assertEquals(Route.Consume, route(second, repeat = 2, enabled = false))
            assertEquals(Route.Consume, route(second, ACTION_UP, enabled = false))
            assertEquals(Route.Consume, route(first, ACTION_UP))
        }
    }

    @Test fun singleClicksLongHoldsAndRepeatsRemainGameplayInput() {
        assertEquals(Route.Pass, route(left))
        assertEquals(Route.Pass, route(left, ACTION_UP))
        assertEquals(Route.Pass, route(right))
        assertEquals(Route.Pass, route(right, time = 1380, repeat = 1))
        assertEquals(Route.Pass, route(left, time = 1400))
        assertEquals(Route.Pass, route(left, ACTION_UP))
        assertEquals(Route.Pass, route(right, ACTION_UP))
        assertEquals(emptyList<Pair<Int, Int>>(), releases)
    }

    @Test fun controllersCannotCompleteEachOthersCombo() {
        assertEquals(Route.Pass, route(left, device = 1))
        assertEquals(Route.Pass, route(right, device = 2))
        assertEquals(Route.OpenMenu, route(left, device = 2))
        assertEquals(listOf(2 to right), releases)
        assertEquals(Route.Pass, route(left, ACTION_UP, device = 1))
    }

    @Test fun disabledShortcutAndOtherButtonsLeaveNoPendingPress() {
        assertEquals(Route.Pass, route(left, enabled = false))
        assertEquals(Route.Pass, route(KEYCODE_BUTTON_START))
        assertEquals(Route.Pass, route(KEYCODE_BUTTON_SELECT))
        assertEquals(Route.Pass, route(right))
        assertEquals(Route.Pass, route(right, ACTION_UP))
    }

    @Test fun focusLossClearsChordAndFreshDownRecoversFromMissingUp() {
        assertEquals(Route.Pass, route(left))
        shortcut.releasePending()
        shortcut.releasePending()
        assertEquals(listOf(1 to left), releases)
        assertEquals(Route.Pass, route(right))
        assertEquals(Route.OpenMenu, route(left))
        shortcut.reset()
        assertEquals(Route.Pass, route(right, ACTION_UP))
        assertEquals(Route.Pass, route(left, ACTION_UP))
    }

    @Test fun androidStickScanCodeFallbackWorksForGamepadsOnly() {
        for (controller in listOf(false, true)) {
            val l3 = GamepadButtonMapping.resolveKeyCode(KEYCODE_UNKNOWN, 317, controller)
            val r3 = GamepadButtonMapping.resolveKeyCode(KEYCODE_UNKNOWN, 318, controller)
            assertEquals(Route.Pass, route(l3))
            assertEquals(if (controller) Route.OpenMenu else Route.Pass, route(r3))
        }
    }
}
