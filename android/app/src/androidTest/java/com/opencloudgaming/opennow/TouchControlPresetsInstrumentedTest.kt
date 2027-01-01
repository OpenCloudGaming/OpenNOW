package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.dp
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test

class TouchControlPresetsInstrumentedTest {
    @get:Rule val compose = createComposeRule()

    @Test fun shapeAndToggleSaveWithAnIcon() {
        var touch by mutableStateOf(AndroidTouchSettings())
        compose.setContent { MaterialTheme { TouchButtonAppearanceEditor(touch) { touch = it } } }
        compose.onNodeWithText("Customize buttons").performClick()
        compose.onNodeWithText("A").performClick()
        compose.onNodeWithText("Square").performScrollTo().performClick()
        compose.onNodeWithContentDescription("Tap to toggle").performScrollTo().performClick()
        compose.onNodeWithContentDescription("Flashlight").performScrollTo().performClick()
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle {
            assertEquals(TouchButtonAppearance(icon = "Flashlight", shape = TouchButtonShape.Square, toggle = true), touch.buttonAppearances["A"])
        }
    }

    @Test fun saveLoadReplaceAndDeleteGamePreset() {
        var touch by mutableStateOf(AndroidTouchSettings().withOffset("aimzone_landscape", -80f, -20f))
        var presets by mutableStateOf(emptyList<TouchControlPreset>())
        compose.setContent { MaterialTheme {
            OnScreenControlsSettings(touch, StreamSettings(), {}, presets, false, { touch = it }, { presets = it }, {},
                onPresetImport = {})
        } }
        val list = compose.onNode(hasScrollToIndexAction())
        list.performScrollToNode(hasText("Presets and themes"))
        compose.onNodeWithText("Presets and themes").performClick()
        compose.onNode(isDialog()).assertDoesNotExist()
        compose.onNodeWithText("Save current controls").performScrollTo().performClick()
        compose.onNode(hasSetTextAction() and hasText("Game or preset name")).performScrollTo().performTextInput("My game")
        compose.onNodeWithText("Save preset").performScrollTo().performClick()
        list.performScrollToNode(hasText("My game"))
        compose.runOnIdle { touch = touch.withOffset("aimzone_landscape", 0f, 0f) }
        compose.onNodeWithText("Load").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(TouchOffset(-80f, -20f), touch.getOffset("aimzone_landscape")) }
        compose.runOnIdle { touch = touch.withButtonAppearance("RT", TouchButtonAppearance(toggle = true)) }
        compose.onNodeWithText("Save over").performScrollTo().performClick()
        compose.runOnIdle { assertTrue(presets.single().controls.buttonAppearances["RT"]!!.toggle) }
        compose.onNodeWithText("Delete").performScrollTo().performClick()
        compose.onNode(hasText("Delete") and hasAnyAncestor(isDialog())).performClick()
        compose.runOnIdle { assertTrue(presets.isEmpty()) }
    }

    @Test fun controllerPasteKeepsActiveControls() = checkPresetPaste(keyboard = false)

    @Test fun keyboardPasteActivatesOnlyAfterConfirmation() = checkPresetPaste(keyboard = true)

    private fun checkPresetPaste(keyboard: Boolean) {
        val offsetKey = if (keyboard) "keyboard_stick_landscape" else "face_landscape"
        val saved = newTouchPreset("Pocket Arcade", AndroidTouchSettings(keyboardModeEnabled = keyboard)
            .withOffset(offsetKey, -90f, -44f))
        var presets by mutableStateOf(listOf(saved))
        var touch by mutableStateOf(AndroidTouchSettings())
        compose.setContent { MaterialTheme {
            OnScreenControlsSettings(touch, StreamSettings(), {}, presets, false, { touch = it }, { presets = it }, {},
                onPresetImport = { preset ->
                    val updated = AppSettings(androidTouch = touch, touchControlPresets = presets).importingTouchPreset(preset)
                    presets = updated.touchControlPresets
                    touch = updated.androidTouch
                })
        } }
        fun open(label: String) {
            compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(label))
            compose.onNodeWithText(label).performScrollTo().performClick()
        }
        open("Presets and themes")
        open("Examples and themes")
        compose.onNode(isDialog()).assertDoesNotExist()
        compose.onNodeWithContentDescription("Back").performClick()
        open("Copy code")
        open("Paste code")
        compose.waitUntil(5000) { compose.onAllNodesWithTag("preset-preview").fetchSemanticsNodes().isNotEmpty() }
        compose.runOnIdle { assertEquals(listOf(saved), presets) }
        compose.onNode(hasText("Import") and hasClickAction()).performClick()
        compose.runOnIdle { assertEquals(AndroidTouchSettings(), touch) }
        compose.onNodeWithText("Import anyway").performClick()
        compose.waitUntil(5000) { presets.size == 2 }
        compose.runOnIdle {
            assertNotEquals(presets.first().id, presets.last().id)
            val imported = presets.last().controls
            assertEquals(-90f, imported.getOffset(offsetKey).x, 0f)
            assertEquals(keyboard, touch.keyboardModeEnabled)
            assertEquals(if (keyboard) imported else AndroidTouchSettings(), touch)
        }
    }

    @Test fun importedControlsRemainReachableEvenWithLegacyOffsets() {
        compose.setContent {
            Box(Modifier.fillMaxSize()) {
                Box(Modifier.fillMaxSize().displayCutoutPadding().testTag("viewport"))
                TouchControlGroup("imported", false, 2000.dp, -2000.dp, { _, _ -> }) {
                    Box(Modifier.size(54.dp).testTag("button"))
                }
            }
        }
        val viewport = compose.onNodeWithTag("viewport").fetchSemanticsNode().boundsInRoot
        val button = compose.onNodeWithTag("button").assertIsDisplayed().fetchSemanticsNode()
        assertEquals(viewport.right, button.boundsInRoot.right, 1f)
        assertEquals(viewport.top, button.boundsInRoot.top, 1f)
        assertEquals(button.size.width.toFloat(), button.boundsInRoot.width, 1f)
    }

    @Test fun controllerLinksOnlyAcceptTheExpectedRequests() {
        val token = "a".repeat(64)
        val id = java.util.UUID.randomUUID().toString()
        fun link(url: String) = controllerLinkFrom(android.net.Uri.parse(url))
        assertEquals(ControllerLink.Share(token), link("opennow://controller/share?token=$token"))
        assertEquals(ControllerLink.Import(id), link("opennow://controller/import?id=$id"))
        assertNull(link("opennow://launch?id=$id"))
        assertNull(link("opennow://controller/import?id=invalid"))
        assertNull(link("opennow://controller/import?id=$id&id=$id"))
        assertNull(link("opennow://controller/import?id=$id#fragment"))
        assertNull(link("opennow://other@controller/import?id=$id"))
        assertNull(link("opennow://controller/share?token=$token&url=https://example.com"))
        assertNull(link("opennow://controller/share?token=bad"))
    }

    @Test fun toggleInputReleasesWhenDisabledReconfiguredOrRemoved() {
        val owner = Any()
        var enabled by mutableStateOf(true)
        var visible by mutableStateOf(true)
        var controlKey by mutableStateOf("A")
        var pressed = false
        compose.setContent {
            if (visible) {
                val onPressed = rememberUpdatedState<(Boolean) -> Unit> { pressed = it }
                Box(Modifier.size(80.dp).testTag("button").virtualPressInput(owner, controlKey, onPressed, true, enabled))
            }
        }
        compose.onNodeWithTag("button").performTouchInput { click() }
        compose.runOnIdle { assertTrue(pressed) }
        compose.onNodeWithTag("button").performTouchInput { click() }
        compose.runOnIdle { assertFalse(pressed) }
        compose.onNodeWithTag("button").performTouchInput { click() }
        compose.runOnIdle { enabled = false }
        compose.runOnIdle { assertFalse(pressed); enabled = true }
        compose.onNodeWithTag("button").performTouchInput { click() }
        compose.runOnIdle { assertTrue(pressed); controlKey = "B" }
        compose.runOnIdle { assertFalse(pressed) }
        compose.onNodeWithTag("button").performTouchInput { click() }
        compose.runOnIdle { assertTrue(pressed); visible = false }
        compose.runOnIdle { assertFalse(pressed) }
    }
}
