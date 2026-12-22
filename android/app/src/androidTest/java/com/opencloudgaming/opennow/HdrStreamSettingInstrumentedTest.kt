package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class HdrStreamSettingInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun requiresAdvancedOptionsEligibleProfileAndConfirmationOnEveryEnable() {
        var settings by mutableStateOf(AppSettings())
        var paid by mutableStateOf(false)
        val changes = mutableListOf<Boolean>()
        val label = compose.activity.getString(R.string.settings_hdr)
        val warning = "Enabling HDR may cause stutters. Don't bother complaining cause it will be ignored."
        compose.setContent {
            OpenNowTheme(settings, physicalControllerConnected = false) {
                Column {
                    HdrStreamSetting(settings, paid, null, deviceSupportsHdr = { stream, _ ->
                        stream.codec == VideoCodec.H265 && stream.colorQuality == ColorQuality.TenBit420
                    }) { enabled ->
                        changes.add(enabled)
                        settings = settings.selectingHdr(enabled)
                    }
                }
            }
        }
        compose.onNodeWithText(label).assertDoesNotExist()
        compose.runOnIdle { settings = settings.copy(nerdMode = true) }
        compose.onNode(isToggleable()).assertIsNotEnabled()
        compose.runOnIdle { paid = true }
        compose.waitUntil(5000) { compose.onAllNodes(isToggleable() and isEnabled()).fetchSemanticsNodes().isNotEmpty() }
        compose.onNode(isToggleable()).performClick()
        compose.onNodeWithText(warning).assertIsDisplayed()
        compose.onNodeWithText(compose.activity.getString(R.string.action_cancel)).performClick()
        compose.onNode(isToggleable()).assertIsOff()
        compose.runOnIdle { assertEquals(emptyList<Boolean>(), changes) }
        compose.onNodeWithText(label).performClick()
        compose.onNodeWithText(warning).assertIsDisplayed()
        compose.onNode(hasText(compose.activity.getString(R.string.settings_hdr_confirm)) and hasClickAction()).performClick()
        compose.onNode(isToggleable()).assertIsOn().performClick()
        compose.onNodeWithText(warning).assertDoesNotExist()
        compose.onNode(isToggleable()).assertIsOff().performClick()
        compose.onNodeWithText(warning).assertIsDisplayed()
        compose.runOnIdle { assertEquals(listOf(true, false), changes) }
    }
}
