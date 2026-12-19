package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.runtime.*
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import com.opencloudgaming.opennow.ui.theme.LocalReduceForegroundMotion
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test

class BitrateReadoutInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private fun reading() = compose.onNode(hasTextExactly("Bitrate Mbps").not() and
        SemanticsMatcher.keyIsDefined(SemanticsProperties.Text)).fetchSemanticsNode()
        .config[SemanticsProperties.Text].single().text.toInt()

    @Test fun largeChangesCountThroughIntermediateValuesAndSettle() {
        var mbps by mutableStateOf(14f)
        var reduced by mutableStateOf(false)
        compose.setContent {
            CompositionLocalProvider(LocalReduceForegroundMotion provides reduced) {
                NumberSlider("Bitrate Mbps", mbps, 1f, 150f, 1f) {}
            }
        }
        assertEquals(14, reading())
        compose.mainClock.autoAdvance = false
        compose.runOnIdle { mbps = 144f }
        compose.mainClock.advanceTimeBy(80)
        val increasing = reading()
        assertTrue("Expected a count between 14 and 144, got $increasing", increasing in 15..143)
        compose.mainClock.advanceTimeBy(350)
        assertEquals(144, reading())
        compose.runOnIdle { mbps = 14f }
        compose.mainClock.advanceTimeBy(80)
        assertTrue(reading() in 15..143)
        compose.mainClock.advanceTimeBy(350)
        assertEquals(14, reading())
        compose.runOnIdle { reduced = true; mbps = 144f }
        compose.mainClock.advanceTimeByFrame()
        assertEquals(144, reading())
    }

    @Test fun draggingPreviewsMultipleValuesAndOnlyCommitsOnRelease() {
        val commits = mutableListOf<Float>()
        compose.setContent { NumberSlider("Bitrate Mbps", 14f, 1f, 150f, 1f) { commits.add(it) } }
        val slider = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsActions.SetProgress))
        slider.performTouchInput { down(Offset(width * .09f, center.y)) }
        for (percent in listOf(25, 50, 75, 95, 50, 25)) {
            slider.performTouchInput { moveTo(Offset(width * percent / 100f, center.y), delayMillis = 40) }
            compose.waitForIdle()
            val current = reading()
            assertTrue("Expected $percent% of the range, got $current", kotlin.math.abs(current - percent * 1.5f) < 6)
            assertTrue(commits.isEmpty())
        }
        slider.performTouchInput { up() }
        compose.runOnIdle { assertEquals(1, commits.size) }
        assertEquals(reading(), commits.single().toInt())
    }
}
