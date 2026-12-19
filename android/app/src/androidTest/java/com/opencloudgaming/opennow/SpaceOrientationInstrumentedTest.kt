package com.opencloudgaming.opennow

import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.os.SystemClock
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import org.junit.Assert.*
import org.junit.Test

class SpaceOrientationInstrumentedTest {
    @Test fun savedLandscapeLockAppliesAtLaunchWithoutSpaceUi() = withActivity(forceLandscape = true) {
        awaitLandscape()
        onActivity {
            val settings = ViewModelProvider(it)[OpenNowViewModel::class.java].state.value.settings
            assertTrue(settings.forceLandscape)
            assertFalse(settings.experimentalSpaceUi)
        }
    }

    @Test fun realActivityLocksLandscapeAndRestoresItsOriginalOrientation() = withActivity(forceLandscape = false) {
        var original = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        onActivity { original = it.requestedOrientation }
        fun setModes(space: Boolean, force: Boolean) {
            onActivity {
                val model = ViewModelProvider(it)[OpenNowViewModel::class.java]
                model.updateSettings(model.state.value.settings.copy(experimentalSpaceUi = space, forceLandscape = force))
            }
        }
        setModes(space = false, force = true)
        awaitLandscape()
        setModes(space = false, force = false)
        awaitCondition { it.requestedOrientation == original }
        setModes(space = true, force = false)
        awaitLandscape()
        setModes(space = false, force = false)
        awaitCondition { it.requestedOrientation == original }
    }

    private fun withActivity(forceLandscape: Boolean, check: ActivityScenario<MainActivity>.() -> Unit) {
        val store = SettingsStore(InstrumentationRegistry.getInstrumentation().targetContext)
        val saved = store.settings.value
        runBlocking { assertTrue(store.restore(saved.copy(experimentalSpaceUi = false, forceLandscape = forceLandscape))) }
        try {
            ActivityScenario.launch(MainActivity::class.java).use { it.check() }
        } finally {
            runBlocking { assertTrue(store.restore(saved)) }
        }
    }

    private fun ActivityScenario<MainActivity>.awaitLandscape() = awaitCondition {
        it.requestedOrientation == ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE &&
            it.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
    }

    private fun ActivityScenario<MainActivity>.awaitCondition(check: (MainActivity) -> Boolean) {
        val deadline = SystemClock.uptimeMillis() + 10_000
        while (SystemClock.uptimeMillis() < deadline) {
            var ready = false
            onActivity { ready = check(it) }
            if (ready) return
            SystemClock.sleep(50)
        }
        fail("Activity orientation did not reach the requested state")
    }
}
