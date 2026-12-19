package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Rule
import org.junit.Test

class SupportSettingsInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun showsInstalledVersionAtBottomOfSettings() {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    SettingsNavigation(OpenNowUiState(), settingsCategories(false), {}, {})
                }
            }
        }
        compose.onNodeWithText("${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})").performScrollTo().assertIsDisplayed()
    }

    @Test fun showsRequestInstructionsAndProviderLimits() {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) { RequestGamePanel() }
        }
        compose.onNodeWithText(compose.activity.getString(R.string.settings_request_game_tip)).assertIsDisplayed()
        compose.onNodeWithText(compose.activity.getString(R.string.settings_request_game_body)).assertIsDisplayed()
    }

    @Test fun retestReplacesFailureWithRankedRegions() {
        var attempts = 0
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    NetworkTestPanel(StreamSettings(), {}) { speed, step ->
                        check(!speed)
                        step(NetworkTestStep.Regions)
                        val wifi = AndroidRuntimeDiagnosticsSnapshot(networkKind = AndroidNetworkKind.Wifi)
                        if (++attempts == 1) NetworkTestResult(wifi)
                        else NetworkTestResult(wifi, listOf(
                            RegionMeasurement(StreamRegion("Oregon", "https://example.com/"), listOf(25, 28, 26, 27, 24)),
                            RegionMeasurement(StreamRegion("London", "https://example.org/"), emptyList()),
                        ))
                    }
                }
            }
        }
        val failure = compose.activity.getString(R.string.network_test_empty)
        val basic = compose.activity.getString(R.string.network_test_basic)
        compose.onNodeWithText(basic).performScrollTo().performClick()
        compose.onNodeWithText(failure).assertIsDisplayed()
        compose.onNodeWithText(compose.activity.getString(R.string.network_test_again)).performClick()
        compose.onNodeWithText(basic).performScrollTo().performClick()
        compose.onNodeWithText(failure).assertDoesNotExist()
        compose.onNodeWithText(compose.activity.getString(R.string.network_test_best)).assertIsDisplayed()
        compose.onNodeWithText(compose.activity.getString(R.string.network_test_unreachable)).performScrollTo().assertIsDisplayed()
    }

    @Test fun fullTestShowsProgressAndCancels() {
        var stopped = false
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    NetworkTestPanel(StreamSettings(), {}) { speed, step ->
                        check(speed)
                        step(NetworkTestStep.Download)
                        try {
                            kotlinx.coroutines.awaitCancellation()
                        } finally {
                            stopped = true
                        }
                    }
                }
            }
        }
        val start = compose.onNodeWithText(compose.activity.getString(R.string.network_test_full))
        start.performScrollTo().performClick()
        compose.onNodeWithText(compose.activity.getString(R.string.network_test_progress, 4, 5)).assertIsDisplayed()
        compose.onNodeWithText(compose.activity.getString(R.string.action_cancel)).performClick()
        start.assertIsDisplayed()
        compose.runOnIdle { check(stopped) }
    }
}
