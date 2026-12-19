// Adapted from OpenStroid Android. See android/app/src/sideload/assets/licenses/OpenStroid-NOTICE.txt.
package com.opencloudgaming.opennow.boosteroid

import com.opencloudgaming.opennow.AuthUser
import com.opencloudgaming.opennow.ColorQuality
import com.opencloudgaming.opennow.StreamSettings
import com.opencloudgaming.opennow.OpenNowJson

import android.content.Context
import com.opencloudgaming.opennow.ProviderAuthCipher
import kotlinx.serialization.Serializable

private const val AUTH_CIPHER_PREFIX = "opennow-boosteroid-v1:"
private const val AUTH_KEY_ALIAS = "opennow-boosteroid-auth"

@Serializable
internal data class BoosteroidTokens(
    val accessToken: String,
    val refreshToken: String?,
    val authDataToken: String? = null,
)

@Serializable
internal data class BoosteroidAccount(
    val tokens: BoosteroidTokens,
    val user: AuthUser,
)

internal class BoosteroidAccountStore(context: Context) {
    private val cipher = ProviderAuthCipher(AUTH_CIPHER_PREFIX, AUTH_KEY_ALIAS)
    private val prefs = context.getSharedPreferences("opennow_boosteroid", Context.MODE_PRIVATE)
    @Volatile var account: BoosteroidAccount? = prefs.getString("account", null)?.let { encoded ->
        runCatching { OpenNowJson.decodeFromString<BoosteroidAccount>(cipher.decrypt(encoded)) }.getOrNull()
    }
        private set

    @Synchronized
    fun save(next: BoosteroidAccount?) {
        val editor = prefs.edit()
        if (next == null) editor.remove("account")
        else editor.putString("account", cipher.encrypt(OpenNowJson.encodeToString(next)))
        editor.apply()
        account = next
    }

    @Synchronized
    fun replaceIfCurrent(expected: BoosteroidAccount, next: BoosteroidAccount?): Boolean {
        if (account != expected) return false
        save(next)
        return true
    }

    var isActive: Boolean
        get() = prefs.getBoolean("active_service", false)
        set(value) { prefs.edit().putBoolean("active_service", value).apply() }

    fun loadStreamSettings(): StreamSettings =
        prefs.getString("stream_settings", null)?.let { json ->
            runCatching { OpenNowJson.decodeFromString<StreamSettings>(json) }.getOrNull()
        } ?: StreamSettings(colorQuality = ColorQuality.EightBit420)

    fun saveStreamSettings(settings: StreamSettings) {
        prefs.edit().putString("stream_settings", OpenNowJson.encodeToString(settings)).apply()
    }
}
