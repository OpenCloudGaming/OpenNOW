package com.opencloudgaming.opennow

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.Bitmap
import android.graphics.drawable.Icon
import android.os.Build
import android.os.SystemClock
import android.util.Base64
import androidx.annotation.RequiresApi
import coil3.imageLoader
import coil3.request.CachePolicy
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.allowHardware
import coil3.size.Scale
import coil3.toBitmap
import java.security.MessageDigest
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString

private const val SHORTCUT_ACTION = "com.opencloudgaming.opennow.action.LAUNCH_GAME_SHORTCUT"
private const val SHORTCUT_ENTRY = "com.opencloudgaming.opennow.GameHomeShortcutEntry"
private const val SHORTCUT_GAME = "game"
private const val PIN_REQUEST_ID = "pinRequestId"

/** Enough public catalog data to start a launch before the catalog has loaded. */
@Serializable
internal data class GameHomeShortcut(
    val gameId: String,
    val title: String,
    val variantId: String,
    val store: String,
    val uuid: String? = null,
    val launchAppId: String? = null,
    val playType: String? = null,
    val membershipTierLabel: String? = null,
) {
    constructor(game: GameInfo, variant: GameVariant) : this(
        game.id, game.title, variant.id, variant.store, game.uuid, game.launchAppId, game.playType,
        game.membershipTierLabel,
    )

    val gameKey: String get() = uuid?.takeIf { it.isNotBlank() } ?: launchAppId?.takeIf { it.isNotBlank() } ?: gameId

    // Keep the shortcut ID stable across catalog refreshes while allowing a separate icon per store.
    val id: String get() {
        val digest = MessageDigest.getInstance("SHA-256").digest("$gameKey\u0000$variantId".toByteArray())
        return "gfn-" + Base64.encodeToString(digest, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
    }

    fun launchGame(catalog: Sequence<GameInfo>): GameInfo {
        for (game in catalog) {
            if (game.id != gameId && gameTrackingKey(game) != gameKey) continue
            val index = game.variants.indexOfFirst { it.id == variantId }
            if (index >= 0) return game.copy(selectedVariantIndex = index)
        }
        return GameInfo(
            id = gameId,
            uuid = uuid,
            launchAppId = launchAppId,
            title = title,
            playType = playType,
            membershipTierLabel = membershipTierLabel,
            variants = listOf(GameVariant(id = variantId, store = store)),
        )
    }

    fun toIntent(packageName: String): Intent = Intent(SHORTCUT_ACTION)
        .setComponent(ComponentName(packageName, SHORTCUT_ENTRY))
        .putExtra(SHORTCUT_GAME, OpenNowJson.encodeToString(this))

    companion object {
        fun isLaunchIntent(intent: Intent): Boolean = intent.action == SHORTCUT_ACTION

        fun fromIntent(intent: Intent, packageName: String): GameHomeShortcut? {
            // Require the private alias even when another app sends this action to MainActivity.
            if (!isLaunchIntent(intent) || intent.component != ComponentName(packageName, SHORTCUT_ENTRY)) return null
            val payload = intent.getStringExtra(SHORTCUT_GAME) ?: return null
            return runCatching { OpenNowJson.decodeFromString<GameHomeShortcut>(payload) }.getOrNull()
                ?.takeIf { it.gameId.isNotBlank() && it.title.isNotBlank() && it.variantId.isNotBlank() }
        }
    }
}

// The launcher only sends this callback on success. Silence can also mean the user cancelled.
class GameShortcutPinnedReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val requestId = intent.getLongExtra(PIN_REQUEST_ID, -1L)
        if (requestId < 0) return
        NativeInputDiagnostics.addRetained("game.shortcut.confirmed", "game shortcut confirmed request=$requestId")
    }

    companion object {
        internal fun callback(context: Context, requestId: Long) = PendingIntent.getBroadcast(
            context,
            requestId.toInt(),
            Intent(context, GameShortcutPinnedReceiver::class.java).putExtra(PIN_REQUEST_ID, requestId),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_ONE_SHOT,
        ).intentSender
    }
}

internal fun supportsGameHomeShortcutPinning(context: Context): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && runCatching {
        context.getSystemService(ShortcutManager::class.java)?.isRequestPinShortcutSupported == true
    }.getOrDefault(false)

/** True means the request was submitted. Only the launcher's callback confirms a pin. */
internal suspend fun requestGameHomeShortcut(context: Context, game: GameInfo, variant: GameVariant): Boolean =
    withContext(Dispatchers.IO) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return@withContext false
        val requestId = SystemClock.elapsedRealtime()
        fun record(result: String) {
            NativeInputDiagnostics.addRetained("game.shortcut.request", "game shortcut request=$requestId result=$result")
        }
        try {
            val manager = context.getSystemService(ShortcutManager::class.java)
            if (manager?.isRequestPinShortcutSupported != true) {
                record("unsupported")
                return@withContext false
            }
            val shortcut = GameHomeShortcut(game, variant)
            val icon = loadGameHomeShortcutIcon(context, game, minOf(manager.iconMaxWidth, manager.iconMaxHeight))
            val info = ShortcutInfo.Builder(context, shortcut.id)
                .setShortLabel(game.title)
                .setIcon(icon ?: Icon.createWithResource(context, R.drawable.opennow_icon))
                .setIntent(shortcut.toIntent(context.packageName))
                .build()
            // Android reuses the stored shortcut for an existing ID, ignoring the new pin artwork.
            if (icon != null && manager.pinnedShortcuts.any { it.id == shortcut.id }) {
                if (!manager.updateShortcuts(listOf(info))) {
                    record("update_rejected")
                    return@withContext false
                }
            }
            val submitted = manager.requestPinShortcut(info, GameShortcutPinnedReceiver.callback(context, requestId))
            record(if (submitted) "submitted" else "rejected")
            submitted
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            record(error.javaClass.simpleName)
            false
        }
    }

@RequiresApi(Build.VERSION_CODES.O)
internal suspend fun loadGameHomeShortcutIcon(context: Context, game: GameInfo, size: Int): Icon? {
    if (size <= 0) return null
    // Coil keys the CDN response by URL, including width. Try the actual catalog and detail
    // requests before going online, even when the launcher asks for a smaller bitmap.
    val cards = catalogCardImageWidths.mapNotNull { width ->
        catalogCardImageUrl(game, tvProfile = true, requestWidth = width)
    }.distinct()
    val hero = gameHeroImageUrl(context, game)
    for (url in cards + listOfNotNull(hero)) {
        shortcutArtwork(context, url, size, CachePolicy.DISABLED)?.let { return it }
    }

    // Bound cold loads separately so a slow poster cannot exhaust the detail art fallback.
    for (url in listOfNotNull(cards.firstOrNull(), hero).distinct()) {
        withTimeoutOrNull(3_000L) {
            shortcutArtwork(context, url, size, CachePolicy.ENABLED)
        }?.let { return it }
    }
    return null
}

@RequiresApi(Build.VERSION_CODES.O)
private suspend fun shortcutArtwork(context: Context, url: String, size: Int, network: CachePolicy): Icon? {
    val request = ImageRequest.Builder(context)
        .data(imageDataForSource(url) ?: return null)
        .networkCachePolicy(network)
        .size(size)
        .scale(Scale.FILL)
        .allowHardware(false)
        .build()
    val result = context.imageLoader.execute(request) as? SuccessResult ?: return null
    val bitmap = result.image.toBitmap()
    val side = minOf(bitmap.width, bitmap.height)
    val square = Bitmap.createBitmap(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side)
    return Icon.createWithBitmap(if (side > size) Bitmap.createScaledBitmap(square, size, size, true) else square)
}
