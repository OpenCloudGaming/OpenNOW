package com.opencloudgaming.opennow

import kotlinx.serialization.encodeToString
import org.junit.Assert.*
import org.junit.Test

class TouchIconCompatibilityTest {
    @Test fun oldImagesFillTheButtonAndExplicitChoicesSurviveReload() {
        val image = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        val controls = OpenNowJson.decodeFromString<AndroidTouchSettings>(
            """{"buttonAppearances":{
                "keyboard_lmb":{"customIcon":"$image"},
                "keyboard_rmb":{"customIcon":"$image","fullSizeIcon":false},
                "A":{"customIcon":"$image","fullSizeIcon":true},
                "B":{"icon":"Jump"}
            }}"""
        ).normalizedTouchControls()
        val saved = controls.buttonAppearances
        assertTrue(saved.getValue("keyboard_lmb").fullSizeIcon)
        assertEquals(image, saved.getValue("keyboard_lmb").customIcon)
        assertFalse(saved.getValue("keyboard_rmb").fullSizeIcon)
        assertTrue(saved.getValue("A").fullSizeIcon)
        assertFalse(saved.getValue("B").fullSizeIcon)
        assertEquals(controls, OpenNowJson.decodeFromString<AndroidTouchSettings>(OpenNowJson.encodeToString(controls)))
        val preset = newTouchPreset("Test", controls)
        assertEquals(saved, importTouchPreset(exportTouchPreset(preset))!!.controls.buttonAppearances)
        assertEquals(setOf("B"), importCommunityPreset(publicTouchPresetJson(preset))!!.controls.buttonAppearances.keys)
    }
}
