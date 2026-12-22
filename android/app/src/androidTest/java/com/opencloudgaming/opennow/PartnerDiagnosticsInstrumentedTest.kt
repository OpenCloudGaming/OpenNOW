package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/** Only run on an isolated offline emulator with no saved Xbox credentials. */
class PartnerDiagnosticsInstrumentedTest {
    @Test fun offlineLoginFailureIsPresentAfterDismissal() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("offlineXbox") == "true")
        ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
            lateinit var model: OpenNowViewModel
            scenario.onActivity {
                model = ViewModelProvider(it)[OpenNowViewModel::class.java]
                model.addCloudAccount(xboxLoginProvider)
            }
            runBlocking { withTimeout(35_000) { model.screenState.first { it.partner.error != null } } }
            scenario.onActivity { model.dismissPartnerError() }
            runBlocking {
                val log = model.readableDebugLogText()
                val timeline = log.substringAfter("[Timeline").substringBefore("[API")
                assertTrue(timeline.contains("[XBOX] failed step=device_code operation=login reason="))
                assertTrue(model.sanitizedDebugLogText().contains("lastPartnerFailure"))
            }
        }
    }

    @Test fun retainedFailureSurvivesProcessRestart() {
        assumeTrue(InstrumentationRegistry.getArguments().getString("afterOfflineXbox") == "true")
        ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
            lateinit var model: OpenNowViewModel
            scenario.onActivity { model = ViewModelProvider(it)[OpenNowViewModel::class.java] }
            runBlocking {
                val overview = model.readableDebugLogText().substringBefore("[Device]")
                assertTrue(overview.contains("[XBOX] failed step=device_code operation=login reason="))
            }
        }
    }
}
