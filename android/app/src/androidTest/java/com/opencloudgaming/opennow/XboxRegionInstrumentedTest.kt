package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performClick
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test

class XboxRegionInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun countryErrorRequiresExplicitRetry() {
        var selected: XboxRouting? = null
        compose.setContent {
            OpenNowTheme(AppSettings(), false) {
                XboxRegionDialog(R.string.xbox_invalid_country, XboxRouting(), { selected = it }, {})
            }
        }
        fun click(id: Int) = compose.onNodeWithText(compose.activity.getString(id)).performClick()
        click(R.string.xbox_bypass_off)
        val locale = compose.activity.resources.configuration.locales[0]
        compose.onNodeWithText(java.util.Locale.JAPAN.getDisplayCountry(locale)).performClick()
        click(R.string.option_auto)
        compose.onNodeWithText(compose.activity.getString(R.string.xbox_region_swedencentral)).performScrollTo().performClick()
        compose.runOnIdle { assertNull(selected) }
        click(R.string.action_retry)
        compose.runOnIdle { assertEquals(XboxRouting(XboxRegion.SwedenCentral, XboxSignInCountry.Japan), selected) }
    }
}
