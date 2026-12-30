package com.opencloudgaming.opennow

import kotlinx.serialization.decodeFromString
import org.junit.Assert.assertEquals
import org.junit.Test

class InterfaceStyleTest {
    @Test fun lowMemoryTvsUseStaticFocusAndFasterTvsKeepNavigationAnimations() {
        val gib = 1024L * 1024 * 1024
        assertEquals(true, needsLightweightUi(false, 2 * gib, false, androidTv = true))
        assertEquals(true, needsLightweightUi(true, 4 * gib, true, androidTv = true))
        assertEquals(false, needsLightweightUi(false, 4 * gib, false, androidTv = true))
        assertEquals(false, needsLightweightUi(false, 6 * gib, true, androidTv = true))
    }

    @Test fun lowMemoryAnd32BitRuntimesAvoidExpensiveEffects() {
        val gib = 1024L * 1024 * 1024
        assertEquals(true, needsLightweightUi(false, 4 * gib, true))
        assertEquals(true, needsLightweightUi(false, 6 * gib, false))
        assertEquals(true, needsLightweightUi(true, 0, true))
        assertEquals(false, needsLightweightUi(false, 0, true))
        assertEquals(false, needsLightweightUi(false, 6 * gib, true))
    }

    @Test fun prioritizeVideoFromConnectionUntilSessionEnds() {
        for (status in listOf("connecting", "streaming", "stopping")) {
            assertEquals(true, prioritizeStreamRendering(status))
        }
        assertEquals(false, prioritizeStreamRendering("queue"))
        assertEquals(false, prioritizeStreamRendering("idle"))
    }

    @Test fun existingPreferencesKeepCardStyle() {
        assertEquals(InterfaceStyle.Material3, OpenNowJson.decodeFromString<AppSettings>("{}").interfaceStyle)
        assertEquals(InterfaceStyle.Default,
            OpenNowJson.decodeFromString<AppSettings>("""{"expressiveUi":false}""").interfaceStyle)
    }

    @Test fun stylesSurviveBackupAndRestoreWithoutChangingWallpaper() {
        var settings = AppSettings(nerdCatalogBackground = true)
        for (style in listOf(InterfaceStyle.LiquidGlass, InterfaceStyle.Default, InterfaceStyle.Material3)) {
            settings = decodeSettingsBackup(encodeSettingsBackup(settings.withInterfaceStyle(style)).inputStream())
            assertEquals(style, settings.interfaceStyle)
            assertEquals(true, settings.nerdCatalogBackground)
        }
    }
}
