package com.opencloudgaming.opennow

import kotlinx.serialization.json.Json
import org.junit.Assert.*
import org.junit.Test

class OfflineCustomizationTest {
    @Test fun presetsKeepIndividualControlsAndCalibrationAcrossScreens() {
        val templates = (2..4).map(::clawControls)
        assertEquals(3, templates.map { it.offsets }.distinct().size)
        val viewport = TouchViewport(800f, 400f)
        val touch = templates.last().copy(
            offsets = templates.last().offsets + ("faceA_landscape" to TouchOffset(12f, 20f, viewport)),
            hiddenButtons = setOf("X", "LT", "unknown"),
            cameraSensitivityX = 2f,
            cameraSensitivityY = .5f,
        )
        val preset = newTouchPreset("Claw", touch)
        for (code in listOf(exportTouchPreset(preset), exportTouchPresetJson(preset))) {
            val controls = requireNotNull(importTouchPreset(code)).controls
            assertEquals(setOf("X", "LT"), controls.hiddenButtons)
            assertEquals(2f, controls.cameraSensitivityX)
            assertEquals(.5f, controls.cameraSensitivityY)
            assertEquals(TouchOffset(6f, 15f), controls.offsets.getValue("faceA_landscape")
                .forViewport(TouchViewport(400f, 300f)))
        }
    }

    @Test fun invalidValuesAreBoundedAndThresholdsAreInclusive() {
        val touch = AndroidTouchSettings(cameraSensitivityX = Float.NaN, cameraSensitivityY = 12f).normalizedTouchControls()
        assertEquals(1f, touch.cameraSensitivityX)
        assertEquals(3f, touch.cameraSensitivityY)
        val appearance = OverlayAppearance(textScale = 6f, customAlerts = true, pingMs = 55, lossPercent = .3f).normalized()
        assertEquals(1.75f, appearance.textScale)
        assertEquals(StreamQualityLevel.Good, appearance.pingLevel(54))
        assertEquals(StreamQualityLevel.Poor, appearance.pingLevel(55))
        assertEquals(StreamQualityLevel.Good, appearance.lossLevel(.29))
        assertEquals(StreamQualityLevel.Poor, appearance.lossLevel(.3))
    }

    @Test fun lockedMonitorAndGameSelectionSurviveReload() {
        val base = Json.decodeFromString(AppSettings.serializer(), "{}")
        assertFalse(base.overlay.locked)
        val customized = base.copy(streamStatsStyle = StreamStatsStyle.Vertical, streamStatsCustomX = .25f,
            overlay = OverlayAppearance(locked = true, shadow = true)).addGameTouchLayout("gfn:g", "Four", clawControls(4))
        val saved = Json.encodeToString(AppSettings.serializer(), customized)
        val restored = Json.decodeFromString(AppSettings.serializer(), saved)
        assertEquals(customized.overlay, restored.overlay)
        assertEquals(.25f, restored.overlayX())
        assertEquals(StreamStatsStyle.Vertical, restored.streamStatsStyle)
        assertEquals(base.androidTouch, restored.androidTouch)
        assertEquals("Four", restored.gameTouchLayouts.getValue("gfn:g").selected?.name)
    }
}
