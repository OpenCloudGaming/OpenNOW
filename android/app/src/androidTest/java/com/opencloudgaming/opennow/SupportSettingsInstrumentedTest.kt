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

    @Test fun fullTestShowsBothSpeedsWithoutWifiSignalData() {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    NetworkTestPanel(StreamSettings(), {}) { speed, step ->
                        check(speed)
                        step(NetworkTestStep.Upload)
                        NetworkTestResult(
                            AndroidRuntimeDiagnosticsSnapshot(networkKind = AndroidNetworkKind.Wifi),
                            speedRequested = true,
                            download = TransferMeasurement(42_000),
                            upload = TransferMeasurement(12_500),
                        )
                    }
                }
            }
        }
        compose.onNodeWithText(compose.activity.getString(R.string.network_test_full)).performScrollTo().performClick()
        for (speed in listOf(42.0, 12.5)) {
            compose.onNodeWithText(compose.activity.getString(R.string.network_test_mbps, speed))
                .performScrollTo().assertIsDisplayed()
        }
    }

    @Test fun aboutVersionStillUnlocksDeveloperOptions() {
        var settings = AppSettings()
        compose.setContent {
            OpenNowTheme(settings, physicalControllerConnected = false) {
                ExpressiveSection { AppVersionPanel(settings) { settings = it } }
            }
        }
        val build = compose.onNodeWithText("Build ${BuildConfig.VERSION_CODE}")
        repeat(DEVELOPER_OPTIONS_TAP_COUNT) { build.performClick() }
        compose.runOnIdle { check(settings.developerOptionsUnlocked) }
    }

    @Test fun accountActionsAndUsageRemainReachable() {
        val state = OpenNowUiState(savedAccounts = listOf(SavedAccount("sample", "Test Player")))
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        compose.setContent {
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                ExpressiveSection {
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        AccountSettingsPanel(state, model, {})
                    }
                }
            }
        }
        compose.onNodeWithText("Test Player").assertIsDisplayed()
        for (label in listOf(R.string.account_switch, R.string.account_add, R.string.account_sign_out,
            R.string.account_play_time_stats, R.string.account_cloud_storage, R.string.settings_store_connections)) {
            compose.onNodeWithText(compose.activity.getString(label)).performScrollTo().assertIsDisplayed()
        }
    }
}
