package com.opencloudgaming.opennow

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
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class QueuePickerInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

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
