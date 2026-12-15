package com.opencloudgaming.opennow

import android.Manifest
import android.content.pm.PackageManager
import android.text.format.DateFormat
import androidx.activity.ComponentActivity
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import java.util.Date

class StreamStatusDeviceInfoInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private fun show(metrics: StreamStatsMetrics) {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                StreamStatsPill(
                    streamStats = StreamRuntimeStats(),
                    streamSettings = StreamSettings(),
                    style = StreamStatsStyle.Compact,
                    metrics = metrics,
                    sessionStartBatteryPercent = null,
                    sessionStartedAtMs = 0L,
                    sessionNowMs = 0L,
                    backgroundAlpha = 0.6f,
                    serverLocation = null,
                    keyboardButtonEnabled = false,
                    onKeyboardOpen = {},
                )
            }
        }
    }

    @Test
    fun optInTouchControlsShortcutCanHideAndRestoreWithNoOtherStatusItems() {
        val context = compose.activity
        val hide = context.getString(R.string.stream_statusbar_hide_touch_controls)
        val show = context.getString(R.string.stream_statusbar_show_touch_controls)
        var settings by mutableStateOf(AppSettings())
        var hidden by mutableStateOf(false)
        var style by mutableStateOf(StreamStatsStyle.Compact)
        val noMetrics = StreamStatsMetrics(fps = false, ping = false, battery = false, connection = false)
        compose.setContent {
            OpenNowTheme(settings, physicalControllerConnected = false) {
                StreamStatsPill(
                    streamStats = StreamRuntimeStats(),
                    streamSettings = StreamSettings(),
                    style = style,
                    metrics = noMetrics,
                    sessionStartBatteryPercent = null,
                    sessionStartedAtMs = 0L,
                    sessionNowMs = 0L,
                    backgroundAlpha = 0.6f,
                    serverLocation = null,
                    keyboardButtonEnabled = false,
                    onKeyboardOpen = {},
                    touchControlsHidden = hidden,
                    onTouchControlsToggle = if (StreamStatusItem.TouchControls.enabledIn(settings)) {
                        { hidden = !hidden }
                    } else null,
                )
            }
        }

        compose.onNodeWithContentDescription(hide).assertDoesNotExist()
        compose.runOnIdle { settings = StreamStatusItem.TouchControls.setEnabled(settings, true) }
        StreamStatsStyle.entries.forEach { selected ->
            compose.runOnIdle { style = selected }
            compose.onNodeWithContentDescription(hide).performTouchInput { click() }
            compose.runOnIdle { assertTrue(hidden) }
            compose.onNodeWithContentDescription(show).performTouchInput { click() }
            compose.runOnIdle { assertFalse(hidden) }
        }
    }

    @Test
    fun dlssReportsWrapOnPhonesAndUpdateIndependentlyInBothStyles() {
        var metrics by mutableStateOf(StreamStatsMetrics(
            dlssFrameGeneration = true, dlssSuperResolution = true, dlssRayReconstruction = true,
        ))
        var style by mutableStateOf(StreamStatsStyle.Compact)
        var stats by mutableStateOf(StreamRuntimeStats())
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Box(Modifier.width(300.dp)) {
                    StreamStatsPill(
                        streamStats = stats,
                        streamSettings = StreamSettings(),
                        style = style,
                        metrics = metrics,
                        sessionStartBatteryPercent = null,
                        sessionStartedAtMs = 0L,
                        sessionNowMs = 0L,
                        backgroundAlpha = 0.6f,
                        serverLocation = null,
                        keyboardButtonEnabled = true,
                        onKeyboardOpen = {},
                    )
                }
            }
        }
        fun visible(text: String) {
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(text).assertIsDisplayed()
                .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            val layout = layouts.single()
            assertFalse("Ellipsized metric: $text", layout.isLineEllipsized(0))
            assertFalse("Clipped metric: $text", layout.didOverflowHeight)
            assertEquals(text.length, layout.getLineEnd(0, visibleEnd = true))
        }

        visible("DLSS FG --")
        val keyboard = compose.onNodeWithContentDescription(compose.activity.getString(R.string.stream_panel_cd_keyboard))
        val topRowBottom = keyboard.fetchSemanticsNode().boundsInRoot.bottom
        assertTrue(compose.onNodeWithText("DLSS FG --").fetchSemanticsNode().boundsInRoot.top >= topRowBottom)
        val report = DlssRuntimeStats(
            frameGenerationActive = true, superResolutionActive = true, rayReconstructionActive = false,
            currentMultiplier = 2, fgModel = 2, fgMode = 1, srModel = 12, srMode = 2, srScale = 58, rrModel = 7,
        )
        compose.runOnIdle { stats = StreamRuntimeStats(dlss = report) }
        visible("DLSS FG A · Dynamic 2×")
        visible("DLSS SR K · Balanced 58%")
        visible("DLSS RR Inactive")
        keyboard.assertIsDisplayed()
        val fg = compose.onNodeWithText("DLSS FG A · Dynamic 2×").fetchSemanticsNode()
        val rr = compose.onNodeWithText("DLSS RR Inactive").fetchSemanticsNode()
        assertTrue(rr.boundsInRoot.top >= fg.boundsInRoot.bottom)

        compose.runOnIdle {
            style = StreamStatsStyle.Detailed
            stats = stats.copy(dlss = report.copy(currentMultiplier = 3))
        }
        visible("DLSS FG Preset A · Dynamic 3×")
        visible("DLSS SR Preset K · Balanced 58%")
        visible("DLSS RR Inactive")
        compose.runOnIdle {
            metrics = metrics.copy(dlssSuperResolution = false)
            stats = stats.copy(dlss = report.copy(frameGenerationActive = false, rayReconstructionActive = true))
        }
        compose.onNodeWithText("DLSS SR", substring = true).assertDoesNotExist()
        visible("DLSS FG Inactive")
        visible("DLSS RR Preset F")
        compose.runOnIdle { stats = StreamRuntimeStats() }
        visible("DLSS RR --")
    }

    @Test
    fun clockRendersWithoutPlaytimeOrSessionTimer() {
        val context = compose.activity
        show(StreamStatsMetrics(fps = false, ping = false, battery = false, connection = false, clock = true))
        // Allow a minute rollover between rendering and the assertion.
        val now = System.currentTimeMillis()
        val descriptions = listOf(now, now - 60_000L).map {
            context.getString(R.string.stream_stats_clock_cd, DateFormat.getTimeFormat(context).format(Date(it)))
        }
        compose.waitUntil(5_000) {
            descriptions.any { compose.onAllNodesWithContentDescription(it).fetchSemanticsNodes().isNotEmpty() }
        }
    }

    @Test
    fun networkNoticeKeepsItsLatencyNumberFirstInRtl() {
        val warning = checkNotNull(streamNetworkWarning(StreamRuntimeStats(pingMs = 135)))
        compose.setContent {
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Rtl) {
                OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                    StreamNetworkQualityNotice(warning)
                }
            }
        }

        val results = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(warning.message).performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(results) }
        val text = results.single()
        assertTrue(text.getBoundingBox(0).left < text.getBoundingBox(warning.message.indexOf("ms")).left)
    }

    @Test
    fun statusBarFollowsPhysicalDragsInRtlAndKeepsItsPositionInLtr() {
        var position by mutableStateOf(Offset(100f, 100f))
        var direction by mutableStateOf(LayoutDirection.Rtl)
        compose.setContent {
            CompositionLocalProvider(LocalLayoutDirection provides direction) {
                Box(Modifier.fillMaxSize()) {
                    Box(
                        streamStatusBarPlacement(position.x, position.y)
                            .size(48.dp)
                            .testTag("stream-status-bar")
                            .pointerInput(Unit) {
                                detectDragGestures { change, amount ->
                                    change.consume()
                                    position += amount
                                }
                            },
                    )
                }
            }
        }

        val bar = compose.onNodeWithTag("stream-status-bar")
        val before = bar.fetchSemanticsNode().positionInRoot
        bar.performTouchInput { swipe(center, center + Offset(80f, 40f), 500) }
        val movedRight = bar.fetchSemanticsNode().positionInRoot
        assertTrue("Rightward drag moved the bar from $before to $movedRight", movedRight.x > before.x)
        assertTrue(movedRight.y > before.y)

        bar.performTouchInput { swipe(center, center - Offset(60f, 0f), 500) }
        val movedLeft = bar.fetchSemanticsNode().positionInRoot
        assertTrue(movedLeft.x < movedRight.x)
        compose.runOnIdle { direction = LayoutDirection.Ltr }
        assertEquals(movedLeft, bar.fetchSemanticsNode().positionInRoot)
    }

    @Test
    fun deniedSsidReadIsSafeAndDefaultsStayOff() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED)
        assertFalse(AppSettings().streamStatsMetrics.clock)
        assertFalse(AppSettings().streamStatsMetrics.wifiSsid)
        assertNull(readStreamWifiName(context))
    }

    @Test
    fun connectedWifiNameAppearsWithPrecisePermission() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        assumeTrue(context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED)
        val ssid = readStreamWifiName(context)
        assertTrue("Connected emulator Wi-Fi should have a readable SSID", !ssid.isNullOrBlank())
        show(StreamStatsMetrics(fps = false, ping = false, battery = false, connection = false, wifiSsid = true))
        val description = context.getString(R.string.stream_stats_wifi_ssid_cd, ssid)
        compose.waitUntil(10_000) {
            compose.onAllNodesWithContentDescription(description).fetchSemanticsNodes().isNotEmpty()
        }
    }
}
