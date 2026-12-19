package com.opencloudgaming.opennow

import android.content.ComponentName
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.drawable.BitmapDrawable
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import coil3.imageLoader
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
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
    fun shortcutUsesCachedCatalogPosterAtDifferentLauncherSize() = runBlocking {
        val poster = "https://img.nvidiagrid.net/apps/test/ZZ/GAME_BOX_ART_shortcut.jpg"
        val cachedUrl = optimizedNvidiaImageUrl(poster, catalogCardImageRequestWidth(300, tvProfile = false))
        val cache = checkNotNull(context.imageLoader.diskCache)
        val editor = checkNotNull(cache.openEditor(cachedUrl))
        val bitmap = Bitmap.createBitmap(384, 576, Bitmap.Config.ARGB_8888).apply { eraseColor(Color.CYAN) }
        editor.data.toFile().outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
        editor.commit()
        try {
            val icon = checkNotNull(loadGameHomeShortcutIcon(context, game.copy(imageUrl = poster), 96))
            val result = (icon.loadDrawable(context) as BitmapDrawable).bitmap
            assertEquals(96, result.width)
            assertEquals(96, result.height)
            assertEquals(Color.CYAN, result.getPixel(48, 48))
        } finally {
            cache.remove(cachedUrl)
        }
    }

    @Test
    fun shortcutCanUseDetailArtworkWithoutAMobilePoster() = runBlocking {
        val banner = "android.resource://${context.packageName}/${R.drawable.opennow_banner}"
        val icon = checkNotNull(loadGameHomeShortcutIcon(context, game.copy(tvBannerUrl = banner), 96))
        val result = (icon.loadDrawable(context) as BitmapDrawable).bitmap
        assertEquals(96, result.width)
        assertEquals(96, result.height)
        assertNull(loadGameHomeShortcutIcon(context, game, 96))
    }

    @Test
    fun legacyShortcutPermissionStopsAtAndroid81() {
        @Suppress("DEPRECATION")
        val info = context.packageManager.getPackageInfo(context.packageName, PackageManager.GET_PERMISSIONS)
        assertEquals(
            Build.VERSION.SDK_INT <= Build.VERSION_CODES.O_MR1,
            "com.android.launcher.permission.INSTALL_SHORTCUT" in info.requestedPermissions.orEmpty(),
        )
    }

    @Test
    fun desktopPermissionHintIsLimitedToVivoOreo() {
        assertTrue(needsDesktopShortcutHint(27, "vivo", "vivo"))
        assertTrue(needsDesktopShortcutHint(26, "other", "VIVO"))
        assertFalse(needsDesktopShortcutHint(27, "Google", "google"))
        assertFalse(needsDesktopShortcutHint(28, "vivo", "vivo"))
    }

    @Test
    fun privatePinCallbackConfirmsOnlyItsOwnRequest() {
        @Suppress("DEPRECATION")
        val receiver = context.packageManager.getReceiverInfo(ComponentName(context, GameShortcutPinnedReceiver::class.java), 0)
        assertFalse(receiver.exported)
        val requestId = SystemClock.elapsedRealtime()
        val callback = GameShortcutPinnedReceiver.callback(context, requestId)
        GameShortcutPinnedReceiver.callback(context, requestId + 1)
        val expected = "game shortcut confirmed request=$requestId"
        fun confirmed() = NativeInputDiagnostics.capture().retained.any { it.second.message == expected }
        assertFalse(confirmed())
        callback.sendIntent(context, 0, null, null, null)
        val deadline = SystemClock.elapsedRealtime() + 3_000L
        while (!confirmed() && SystemClock.elapsedRealtime() < deadline) SystemClock.sleep(20)
        assertTrue(confirmed())
    }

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
