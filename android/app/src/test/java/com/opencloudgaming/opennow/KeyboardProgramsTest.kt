package com.opencloudgaming.opennow

import org.junit.Assert.*
import org.junit.Test

class KeyboardProgramsTest {
    @Test fun optInProgramsSurvivePresetSharing() {
        val defaults = AndroidTouchSettings()
        assertTrue(defaults.keyboardButtons.none { it.actionId.contains(':') })
        val configured = defaults
            .withKeyboardButtonAdded(newKeyboardOverlayButton("chord:shift_left,mouse_wheel_up")!!)
            .withKeyboardButtonAdded(newKeyboardOverlayButton("wheel:letter_x,letter_y,letter_z,ctrl_left")!!)
        val code = exportTouchPreset(newTouchPreset("Bindings", configured))
        assertEquals(configured.keyboardButtons, importTouchPreset(code)?.controls?.keyboardButtons)
    }

    @Test fun rejectsInvalidImportedPrograms() {
        listOf("chord:letter_a", "chord:letter_b,letter_b", "chord:mouse_wheel_up,mouse_wheel_down",
            "wheel:letter_a,letter_b", "wheel:letter_a,letter_b,mouse_left,letter_c",
            "chord:ctrl_left,wheel:letter_a,letter_b,letter_c,letter_d",
            keyboardProgramId(false, keyboardButtonCatalog.take(16).map { it.id })
        ).forEach { assertNull(it, newKeyboardOverlayButton(it)) }
    }

    @Test fun directionsUseDominantAxisAndNeutralCenter() {
        assertNull(wheelSlot(10f, 10f, 100f))
        assertEquals(0, wheelSlot(10f, -70f, 100f))
        assertEquals(1, wheelSlot(150f, 40f, 100f))
        assertEquals(2, wheelSlot(-20f, 80f, 100f))
        assertEquals(3, wheelSlot(-90f, 0f, 100f))
    }

    @Test fun wheelSizesAndClockwiseSectorsRoundTrip() {
        val keys = ('a'..'m').map { "letter_$it" }
        for (count in 3..13) {
            val id = keyboardProgramId(true, keys.take(count))
            assertEquals(count in 4..12, keyboardProgram(id) != null)
            if (count !in 4..12) continue
            repeat(count) { slot ->
                val angle = 2 * Math.PI * slot / count
                assertEquals(slot, wheelSlot(Math.sin(angle).toFloat(), -Math.cos(angle).toFloat(), 1f, count))
            }
            assertNull(wheelSlot(0f, 0f, 1f, count))
        }
        val button = newKeyboardOverlayButton(keyboardProgramId(true, keys.take(12)))!!
        val appearance = TouchButtonAppearance(icon = "Shoot", sizeScale = 0.1f, opacity = 0.23f)
        val controls = AndroidTouchSettings(keyboardSprintLock = true)
            .withKeyboardButtonAdded(button).withButtonAppearance(button.appearanceKey(), appearance)
        val restored = importTouchPreset(exportTouchPreset(newTouchPreset("Wheel", controls)))!!.controls
        assertEquals(controls.keyboardButtons, restored.keyboardButtons)
        assertEquals(appearance, restored.buttonAppearances[button.appearanceKey()])
        assertTrue(restored.keyboardSprintLock)
        assertEquals(0f, appearance.copy(opacity = -1f).normalized().opacity, 0f)
        assertEquals(1f, appearance.copy(opacity = Float.NaN).normalized().opacity, 0f)
    }

    @Test fun sprintNeedsForwardOvertravelAndCancelsOnEitherSideOrBack() {
        assertFalse(AndroidTouchSettings().keyboardSprintLock)
        assertFalse(updateSprintLock(false, 0f, -1f))
        assertTrue(updateSprintLock(false, 0f, -1.2f))
        assertTrue(updateSprintLock(true, 0f, 0f))
        assertFalse(updateSprintLock(true, -0.6f, 0f))
        assertFalse(updateSprintLock(true, 0.6f, 0f))
        assertFalse(updateSprintLock(true, 0f, 0.6f))
    }
}
