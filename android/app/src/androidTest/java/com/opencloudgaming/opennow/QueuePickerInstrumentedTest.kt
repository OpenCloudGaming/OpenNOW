package com.opencloudgaming.opennow

import android.os.SystemClock
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class QueuePickerInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun onlyUltimateShowsRtx5080OnTheRecommendationAndServerRow() {
        val now = System.currentTimeMillis()
        val region = StreamRegion("US Southwest", "https://us-southwest.cloudmatchbeta.nvidiagrid.net/")
        val zoneId = "NP-LAX-03"
        var state by mutableStateOf(OpenNowUiState(
            printedWasteQueue = PrintedWasteQueueSnapshot(
                mapOf(zoneId to PrintedWasteZone(5, LastUpdated = now / 1000, Region = "US")),
                now, SystemClock.elapsedRealtime(),
            ),
            printedWasteMapping = mapOf(zoneId to PrintedWasteServerMappingEntry(region.name, is5080Server = true)),
            regions = listOf(region),
        ))
        compose.setContent {
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                PrintedWasteSelectorContent(state, GameInfo(id = "test", title = "Test game"), {}, {}, {}, {})
            }
        }
        val labels = compose.onAllNodesWithText("RTX 5080", substring = true)
        compose.onNode(hasText(region.name) and isSelected()).assertIsDisplayed()
        labels.assertCountEquals(0)
        compose.runOnIdle { state = state.copy(subscriptionInfo = SubscriptionInfo("ULTIMATE")) }
        labels.assertCountEquals(2)
        for (tier in listOf("PERFORMANCE", "FREE")) {
            compose.runOnIdle { state = state.copy(subscriptionInfo = SubscriptionInfo(tier)) }
            labels.assertCountEquals(0)
            compose.onNode(hasText(region.name) and isSelected()).assertIsDisplayed()
        }
    }

    @Test fun controllerCanChooseAnotherRegionImmediatelyAfterLoading() {
        val now = System.currentTimeMillis()
        val first = StreamRegion("EU Central", "https://eu-central.cloudmatchbeta.nvidiagrid.net/")
        val second = StreamRegion("US Southwest", "https://us-southwest.cloudmatchbeta.nvidiagrid.net/")
        val zones = mapOf("NP-FRK-07" to first, "NP-LAX-03" to second)
        val ready = OpenNowUiState(
            printedWasteQueue = PrintedWasteQueueSnapshot(
                zones.mapValues { PrintedWasteZone(5, LastUpdated = now / 1000, Region = it.value.name) },
                now, SystemClock.elapsedRealtime(),
            ),
            printedWasteMapping = zones.mapValues { PrintedWasteServerMappingEntry(title = it.value.name) },
            printedWastePings = mapOf(first.url to 18L, second.url to 19L),
            regions = zones.values.toList(),
            settings = AppSettings(higherPingWarningDismissed = true),
        )
        var state by mutableStateOf(OpenNowUiState(printedWasteLoading = true))
        val launches = mutableListOf<String?>()
        compose.setContent {
            OpenNowTheme(state.settings, physicalControllerConnected = true) {
                PrintedWasteSelectorOverlay(onDismissRequest = {}) {
                    PrintedWasteSelectorContent(state, GameInfo(id = "test", title = "Test game"),
                        {}, {}, { launches.add(it) }, {})
                }
            }
        }
        compose.runOnIdle { state = ready }
        compose.mainClock.advanceTimeBy(800)
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        fun press(key: Int) {
            instrumentation.sendKeyDownUpSync(key)
            compose.waitForIdle()
        }
        compose.onNode(hasText(first.name) and isSelected()).assertIsDisplayed()
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        compose.onNode(hasText(second.name) and isSelected()).assertIsDisplayed()
        for (y in listOf(-1f, 0f)) {
            val nowMs = SystemClock.uptimeMillis()
            val event = MotionEvent.obtain(nowMs, nowMs, MotionEvent.ACTION_MOVE, 0f, y, 0)
            event.source = InputDevice.SOURCE_JOYSTICK
            check(instrumentation.uiAutomation.injectInputEvent(event, true))
            event.recycle()
        }
        compose.waitForIdle()
        compose.onNode(hasText(first.name) and isSelected()).assertIsDisplayed()
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        press(KeyEvent.KEYCODE_DPAD_DOWN)
        compose.onNodeWithText(compose.activity.getString(R.string.action_launch)).assertIsFocused()
        press(KeyEvent.KEYCODE_DPAD_CENTER)
        compose.runOnIdle { assertEquals(listOf(second.url), launches) }
    }

    @Test fun pickerSharesActivityWindowAndDimsTheWholeShellDuringEntry() {
        var open by mutableStateOf(true)
        var backgroundClicks = 0
        val dismiss = { open = false }
        val game = GameInfo(id = "test", title = "Test game")
        compose.mainClock.autoAdvance = false
        compose.setContent {
            MaterialTheme {
                Box(Modifier.fillMaxSize()) {
                    Box(Modifier.fillMaxSize().background(Color.White).clickable { backgroundClicks++ })
                    if (open) PrintedWasteSelectorOverlay(onDismissRequest = dismiss) {
                        PrintedWasteSelectorContent(
                            state = OpenNowUiState(printedWasteLoading = true),
                            game = game,
                            onDismiss = dismiss,
                            onRetry = {},
                            onLaunch = {},
                            onSettingsChange = {},
                        )
                    }
                }
            }
        }
        for (elapsed in listOf(32L, 120L, 800L)) {
            compose.mainClock.advanceTimeBy(elapsed)
            compose.onNode(isDialog()).assertDoesNotExist()
            val pixels = compose.onRoot().captureToImage().toPixelMap()
            for (y in listOf(2, pixels.height / 2, pixels.height - 3)) {
                assertEquals(0.28f, pixels[2, y].red, 0.02f)
            }
        }
        compose.mainClock.autoAdvance = true
        compose.onRoot().performTouchInput { click(bottomCenter - androidx.compose.ui.geometry.Offset(0f, 4f)) }
        compose.onNodeWithText(game.title).assertIsDisplayed()
        compose.runOnIdle { assertEquals(0, backgroundClicks) }
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.onNodeWithText(game.title).assertDoesNotExist()
    }
}
