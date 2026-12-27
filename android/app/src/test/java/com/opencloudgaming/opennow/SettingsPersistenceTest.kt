package com.opencloudgaming.opennow

import kotlinx.serialization.encodeToString
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Settings persistence moved off the caller's thread. The encode is the expensive half, so this
 * pins that the payload really is large enough to be worth keeping off the main thread, and that
 * the round trip is lossless now that the write is conflated.
 */
class SettingsPersistenceTest {
    @Test
    fun hidingStreamWarningsIsOptInAndIndependentOfStatsVisibility() {
        val old = OpenNowJson.decodeFromString<AppSettings>("{}")
        assertFalse(old.hideStreamWarnings)
        val saved = old.copy(hideStreamWarnings = true, showStatsOnLaunch = true)
        val restored = OpenNowJson.decodeFromString<AppSettings>(OpenNowJson.encodeToString(saved))
            .normalizedForAndroid()
        assertTrue(restored.hideStreamWarnings)
        assertTrue(restored.showStatsOnLaunch)
    }

    @Test
    fun clockAndWifiNameStayOffForExistingSettingsAndPersistIndependently() {
        val old = OpenNowJson.decodeFromString<AppSettings>(
            """{"streamStatsMetrics":{"fps":false,"playtime":true,"connection":false}}""",
        )
        assertFalse(old.streamStatsMetrics.clock)
        assertFalse(old.streamStatsMetrics.wifiSsid)
        assertFalse(old.streamStatsMetrics.fps)
        assertTrue(old.streamStatsMetrics.playtime)

        for (item in listOf(StreamStatusItem.Clock, StreamStatusItem.WifiSsid)) {
            val enabled = item.setEnabled(old, true)
            val restored = OpenNowJson.decodeFromString<AppSettings>(OpenNowJson.encodeToString(enabled))
                .normalizedForAndroid()
            assertTrue(item.enabledIn(restored))
            assertEquals(old.streamStatsMetrics.enabledCount() + 1, restored.streamStatsMetrics.enabledCount())
            assertEquals(old.streamStatsMetrics, item.setEnabled(restored, false).streamStatsMetrics)
        }
    }

    @Test
    fun backAsEscapeDefaultsOffAndSurvivesSettingsReload() {
        assertFalse(OpenNowJson.decodeFromString<AppSettings>("{}").androidBackAsEscape)
        val saved = AppSettings(androidBackAsEscape = true)
        val restored = OpenNowJson.decodeFromString<AppSettings>(OpenNowJson.encodeToString(saved))
        assertTrue(restored.normalizedForAndroid().androidBackAsEscape)
    }

    @Test
    fun touchControlsShortcutAndButtonBackgroundOpacityKeepExistingDefaultsAndPersist() {
        val old = OpenNowJson.decodeFromString<AppSettings>("{}")
        assertFalse(StreamStatusItem.TouchControls.enabledIn(old))
        assertEquals(1f, old.androidTouch.buttonBackgroundOpacity, 0f)

        val saved = StreamStatusItem.TouchControls.setEnabled(old, true).copy(
            androidTouch = old.androidTouch.copy(buttonBackgroundOpacity = 0.25f),
        )
        val restored = OpenNowJson.decodeFromString<AppSettings>(OpenNowJson.encodeToString(saved))
            .normalizedForAndroid()
        assertTrue(StreamStatusItem.TouchControls.enabledIn(restored))
        assertEquals(0.25f, restored.androidTouch.buttonBackgroundOpacity, 0f)
    }

    @Test
    fun `system wallpaper normalization disables OpenNOW backgrounds`() {
        val normalized = AppSettings(
            nerdCatalogBackground = true,
            ambientBackgroundEnabled = true,
            systemWallpaperBackground = true,
        ).normalizedForAndroid()

        assertTrue(normalized.systemWallpaperBackground)
        assertFalse(normalized.nerdCatalogBackground)
        assertFalse(normalized.ambientBackgroundEnabled)
    }

    @Test
    fun aRealisticSettingsObjectIsNotACheapEncode() {
        val settings = AppSettings(
            favoriteGameIds = (1..200).map { "game-$it" },
            localAppPackageNames = (1..40).map { "com.example.app$it" },
            defaultGameVariantIds = (1..200).associate { "game-$it" to "variant-$it" },
        )
        val encoded = OpenNowJson.encodeToString(settings)
        // Every favourite tap used to serialize all of this on the main thread.
        assertTrue("encoded ${encoded.length} chars", encoded.length > 10_000)
    }

    @Test
    fun conflatedWritesStillRoundTripTheLatestValue() {
        // Only the newest value reaches disk; it must decode back to exactly what was set.
        val latest = AppSettings(
            favoriteGameIds = listOf("a", "b"),
            localAppsCollapsed = true,
            landscapeNewGamesHeroCollapsed = true,
            batteryOptimizationPromptDismissed = true,
            hapticsOutput = HapticsOutputPreference.Device,
            androidTouch = AndroidTouchSettings(
                touchControllerStyle = TouchControllerStyle.Neon,
                touchButtonLabels = false,
                faceButtonScale = 1.25f,
                rightStickScale = 0.85f,
                stickKnobScale = 0.58f,
                visibleControlGroups = TouchControlGroup.entries.toSet() - TouchControlGroup.Dpad,
                extraButtonActions = listOf(
                    TouchExtraButtonAction.Guide,
                    TouchExtraButtonAction.RightTrigger,
                    TouchExtraButtonAction.A,
                    TouchExtraButtonAction.None,
                ),
                extraButtonScale = 1.3f,
                gyroscopeEnabled = true,
                gyroscopeSensitivity = 1.4f,
                gyroscopeInvertVertical = true,
            ).withExtraButtonCombo(
                1,
                listOf(TouchExtraButtonAction.RightTrigger, TouchExtraButtonAction.KeyboardD),
            ),
        )
        val decoded = OpenNowJson.decodeFromString<AppSettings>(OpenNowJson.encodeToString(latest))
        assertEquals(latest, decoded)
    }

    @Test
    fun standardMediaAudioChoiceSurvivesSettingsReload() {
        val saved = AppSettings(lowLatencyGameAudio = false)
        val restored = OpenNowJson.decodeFromString<AppSettings>(OpenNowJson.encodeToString(saved))

        assertFalse(restored.normalizedForAndroid().lowLatencyGameAudio)
        assertTrue(OpenNowJson.decodeFromString<AppSettings>("{}").lowLatencyGameAudio)
    }

    @Test
    fun normalizationIsStableSoRepeatedWritesDoNotOscillate() {
        // update() normalizes before storing; a normalize that changed its own output would emit
        // forever under a conflated collector.
        val once = AppSettings().normalizedForAndroid()
        assertEquals(once, once.normalizedForAndroid())
    }

    @Test
    fun programmableButtonsNormalizeToEightSafeSlots() {
        val normalized = AppSettings(
            androidTouch = AndroidTouchSettings(
                extraButtonActions = listOf(TouchExtraButtonAction.A),
                extraButtonScale = Float.POSITIVE_INFINITY,
                extraButtonCombos = mapOf(
                    "1" to TouchExtraButtonCombo(
                        List(MAX_TOUCH_EXTRA_BUTTON_COMBO_ACTIONS + 3) { TouchExtraButtonAction.entries[it + 1] },
                    ),
                    "99" to TouchExtraButtonCombo(listOf(TouchExtraButtonAction.B)),
                ),
                offsets = mapOf("extra1_landscape" to TouchOffset(9f, 11f)),
            ),
        ).normalizedForAndroid().androidTouch

        assertEquals(TOUCH_EXTRA_BUTTON_COUNT, normalized.extraButtonActions.size)
        assertEquals(TouchExtraButtonAction.A, normalized.extraButtonAction(0))
        assertEquals(TouchExtraButtonAction.None, normalized.extraButtonAction(7))
        assertEquals(MAX_TOUCH_EXTRA_BUTTON_COMBO_ACTIONS, normalized.extraButtonCombo(0).size)
        assertFalse("99" in normalized.extraButtonCombos)
        assertEquals(AndroidTouchSettings().extraButtonScale, normalized.extraButtonScale, 0.0001f)
        assertEquals(TouchOffset(9f, 11f), normalized.getOffset("extra1_landscape"))
        assertEquals(AndroidTouchSettings().getOffset("extra8_landscape"), normalized.getOffset("extra8_landscape"))
    }
}
