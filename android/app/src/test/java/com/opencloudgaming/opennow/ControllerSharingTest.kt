package com.opencloudgaming.opennow

import org.junit.Assert.*
import org.junit.Test

class ControllerSharingTest {
    @Test fun viewportMetadataSurvivesFileAndPublicTransfers() {
        val source = TouchViewport(900f, 420f)
        val controls = AndroidTouchSettings(
            keyboardModeEnabled = true,
            buttonAppearances = mapOf("A" to TouchButtonAppearance("Jump", toggle = true)),
        ).let { it.copy(offsets = it.offsets + ("face_landscape" to TouchOffset(-120f, 42f, source))) }
        val preset = newTouchPreset("Pocket Arcade", controls, TouchPresetGenre.Action, "Jump and run")
        val json = publicTouchPresetJson(preset)
        for (code in listOf(json, exportTouchPreset(preset))) {
            val imported = checkNotNull(importTouchPreset(code))
            val offset = imported.controls.offsets.getValue("face_landscape")
            assertEquals(TouchOffset(-80f, 35f), offset.forViewport(TouchViewport(600f, 350f)))
            assertEquals(controls.keyboardButtons, imported.controls.keyboardButtons)
            assertEquals("Jump", imported.controls.buttonAppearances["A"]?.label)
        }
        val legacy = TouchOffset(50f, 12f)
        assertEquals(legacy, legacy.forViewport(source))
    }

    @Test fun oldOffsetsAcquireOrientationOnceAndPublicCopiesOmitArtwork() {
        val icon = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        val base = AndroidTouchSettings(buttonAppearances = mapOf("A" to TouchButtonAppearance("Go", customIcon = icon)))
        val edited = base.copy(offsets = base.offsets + ("face_landscape" to TouchOffset(-73f, 25f)))
        val original = newTouchPreset("Arcade", edited)
        val tagged = original.withSourceViewport(TouchViewport(420f, 900f))
        val offset = tagged.controls.offsets.getValue("face_landscape")
        assertEquals(TouchViewport(900f - 2 * edited.edgePaddingDp, 410f - edited.bottomPaddingDp), offset.viewport)
        assertEquals(tagged, tagged.withSourceViewport(TouchViewport(800f, 360f)))
        assertNull(original.controls.offsets.getValue("face_landscape").viewport)
        val local = checkNotNull(importTouchPreset(exportTouchPreset(tagged)))
        val public = checkNotNull(importTouchPreset(publicTouchPresetJson(tagged)))
        assertEquals(icon, local.controls.buttonAppearances.getValue("A").customIcon)
        assertNull(public.controls.buttonAppearances.getValue("A").customIcon)
        assertEquals("Go", public.controls.buttonAppearances.getValue("A").label)
    }
}
