package com.opencloudgaming.opennow

import android.content.Intent
import android.content.pm.ActivityInfo
import android.os.Bundle
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class GameHomeShortcutInstrumentedTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val steam = GameVariant(id = "steam-variant", store = "STEAM")
    private val xbox = GameVariant(id = "xbox-variant", store = "XBOX")
    private val game = GameInfo(
        id = "game-id",
        uuid = "game-uuid",
        launchAppId = "12345",
        title = "Example Game",
        variants = listOf(steam, xbox),
    )

    @Test
    fun shortcutTargetsPrivateMainActivityAlias() {
        val shortcut = GameHomeShortcut(game, xbox)
        val intent = shortcut.toIntent(context.packageName)
        @Suppress("DEPRECATION")
        val entry = context.packageManager.getActivityInfo(checkNotNull(intent.component), 0)
        assertFalse(entry.exported)
        assertEquals(MainActivity::class.java.name, entry.targetActivity)
        assertEquals(ActivityInfo.LAUNCH_SINGLE_TASK, entry.launchMode)
        assertEquals(shortcut, GameHomeShortcut.fromIntent(intent, context.packageName))
        assertNull(GameHomeShortcut.fromIntent(intent.setClass(context, MainActivity::class.java), context.packageName))
    }

    @Test
    fun pinnedStoreSurvivesColdStartAndCatalogReordering() {
        val shortcut = GameHomeShortcut(game, xbox)
        val coldGame = shortcut.launchGame(emptySequence())
        assertEquals(game.uuid, coldGame.uuid)
        assertEquals(game.launchAppId, coldGame.launchAppId)
        assertEquals(xbox, coldGame.variants[coldGame.selectedVariantIndex])

        val refreshedXbox = xbox.copy(libraryStatus = "PLATFORM_SYNC")
        val refreshed = game.copy(id = "updated-id", variants = listOf(refreshedXbox, steam), selectedVariantIndex = 1)
        val warmGame = shortcut.launchGame(sequenceOf(refreshed))
        assertEquals(refreshedXbox, warmGame.variants[warmGame.selectedVariantIndex])
        assertEquals(shortcut.id, GameHomeShortcut(refreshed, refreshedXbox).id)
        assertNotEquals(shortcut.id, GameHomeShortcut(game, steam).id)
    }

    @Test
    fun shortcutIntentReachesExistingMainActivity() {
        val activity = instrumentation.startActivitySync(
            Intent(context, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK),
        ) as MainActivity
        val intent = GameHomeShortcut(game, xbox).toIntent(context.packageName)
            .replaceExtras(Bundle())
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        try {
            instrumentation.runOnMainSync { activity.startActivity(intent) }
            instrumentation.waitForIdleSync()
            instrumentation.runOnMainSync {
                assertEquals(intent.component, activity.intent.component)
            }
        } finally {
            instrumentation.runOnMainSync { activity.finish() }
        }
    }
}
