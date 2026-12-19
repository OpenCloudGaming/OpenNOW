package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test

class OfflineEditorInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun dragPreviewCommitsOnSaveAndPositionLockDisablesEditing() {
        var settings by mutableStateOf(AppSettings())
        compose.setContent {
            OpenNowTheme(settings, false) {
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
                    OverlaySettings(settings, "") { settings = it }
                }
            }
        }
        val edit = compose.onNodeWithText("Position on screen")
        edit.performScrollTo().performClick()
        compose.onNodeWithContentDescription("Choose a game screenshot").assertIsDisplayed()
        compose.onNodeWithTag("monitor-position").performTouchInput {
            swipe(center, center + Offset(0f, 260f), 400)
        }
        compose.runOnIdle { assertNull(settings.streamStatsCustomY) }
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle { assertTrue((settings.streamStatsCustomY ?: 0f) > 0f) }
        compose.onNodeWithText("Lock position").performScrollTo().performClick()
        compose.runOnIdle { assertTrue(settings.overlay.locked) }
        edit.assertIsNotEnabled()
        val old = settings.streamStatsMetrics.fps
        compose.onNode(hasText("FPS") and hasClickAction()).performScrollTo().performClick()
        compose.runOnIdle { assertEquals(!old, settings.streamStatsMetrics.fps) }
    }

    @Test fun launchPickerSavesOnceAndReselectsTheExistingSnapshot() {
        val preset = newTouchPreset("My gamepad", clawControls(3))
        var settings by mutableStateOf(AppSettings(touchControlPresets = listOf(preset)))
        var dismissed = 0
        compose.setContent {
            OpenNowTheme(settings, false) {
                LaunchTouchProfileDialog(settings, settings.gameTouchLayouts["game"] ?: GameTouchLayouts(),
                    onSelect = { settings = settings.selectGameTouchLayout("game", it) },
                    onAdd = { settings = settings.addGameTouchLayout("game", it.name, it.controls) },
                    onDismiss = { dismissed++ })
            }
        }
        compose.onNodeWithText("My gamepad").performClick()
        compose.onNodeWithText("Default layout").performClick()
        compose.runOnIdle { assertNull(settings.gameTouchLayouts.getValue("game").selected) }
        compose.onAllNodesWithText("My gamepad").onLast().performClick()
        compose.runOnIdle {
            val layouts = settings.gameTouchLayouts.getValue("game")
            assertEquals(layouts.layouts.single(), layouts.selected)
            assertEquals(3, dismissed)
        }
    }

    @Test fun oneButtonMovesWithoutMovingItsNeighbors() {
        var saved: AndroidTouchSettings? = null
        compose.setContent {
            OpenNowTheme(AppSettings(), false) {
                TouchLayoutSettingsEditor(AndroidTouchSettings(), false, { saved = it }, {})
            }
        }
        val a = compose.onNodeWithText("A", useUnmergedTree = true)
        val b = compose.onNodeWithText("B", useUnmergedTree = true)
        val before = b.fetchSemanticsNode().boundsInRoot
        a.performTouchInput { swipe(center, center - Offset(110f, 50f), 400) }
        val moved = a.fetchSemanticsNode().boundsInRoot.left
        compose.onNodeWithContentDescription("Move right").performClick()
        assertTrue(a.fetchSemanticsNode().boundsInRoot.left > moved)
        assertEquals(before, b.fetchSemanticsNode().boundsInRoot)
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle { assertTrue(requireNotNull(saved).offsets.keys.any { it.startsWith("faceA_") }) }
    }
}
