package com.opencloudgaming.opennow.xbox.auth

import android.content.Context
import com.opencloudgaming.opennow.XboxRegion
import com.opencloudgaming.opennow.XboxRouting
import com.opencloudgaming.opennow.PartnerDiagnostics
import com.opencloudgaming.opennow.xbox.XboxHttpFailure
import com.opencloudgaming.opennow.xbox.retryXboxRequest
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import okhttp3.FormBody
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException

data class DeviceCodeResponse(
    val userCode: String,
    val deviceCode: String,
    val verificationUri: String,
    val expiresIn: Int,
    val interval: Int,
    val message: String,
)

data class CloudRegion(
    val name: String,
    val baseUri: String,
    val isDefault: Boolean,
)

internal val XboxRegion.serverHost: String?
    get() = if (directLogin) "$code.core.gssv-play-prod.xboxlive.com" else null

internal fun XboxRegion.loginHost(offering: String) = serverHost ?: "$offering.gssv-play-prod.xboxlive.com"

// Preserve existing direct routes. For other regions use the validated endpoint from Xbox,
// since the display name is not necessarily the hostname prefix.
internal fun XboxRegion.streamingHost(regions: List<CloudRegion>, offering: String): String {
    serverHost?.let { return it }
    if (this == XboxRegion.Auto) {
        return regions.firstOrNull { it.isDefault }?.baseUri ?: regions.firstOrNull()?.baseUri ?: loginHost(offering)
    }
    return regions.firstOrNull { it.name.filter(Char::isLetterOrDigit).equals(code, ignoreCase = true) }
        ?.baseUri ?: throw XboxRegionUnavailable()
}

// Only the cloud token exchange uses the sign-in country, including the free-to-play fallback.
internal fun XboxRouting.cloudLoginRequest(offering: String) = Request.Builder()
    .url("https://${region.loginHost(offering)}/v2/login/user")
    .header("x-gssv-client", "XboxComBrowser")
    .apply { country.address?.let { header("X-Forwarded-For", it) } }

internal enum class XboxService(val audience: String) {
    ContentAccess("http://mp.microsoft.com/"),
    Collections("http://licensing.xboxlive.com"),
}

internal class XCloudSessionAuth(
    val routing: XboxRouting,
    val gsToken: String,
    val host: String,
    val regions: List<CloudRegion>,
    val expiresAtMs: Long,
    val offering: String,
    val authorization: (XboxService) -> String,
)

internal class AuthRepository(context: Context, private val diagnostics: PartnerDiagnostics) {
    companion object {
        private const val XBOX_LIVE = "http://xboxlive.com"
        private const val STREAMING = "http://gssv.xboxlive.com/"
        private const val CLIENT_ID = "1f907974-e22b-4810-a9de-d9647380c97e"
        private const val SCOPE = "xboxlive.signin openid profile offline_access"
        private val JSON_MEDIA = "application/json; charset=utf-8".toMediaType()
    }

    private val http get() = com.opencloudgaming.opennow.xbox.XboxHttp
    private val prefs = context.getSharedPreferences("opennow_xbox", Context.MODE_PRIVATE)
    private val cipher = com.opencloudgaming.opennow.ProviderAuthCipher("xbox-v1:", "opennow-xbox-auth")
    private val lock = kotlinx.coroutines.sync.Mutex()
    @Volatile private var session: XCloudSessionAuth? = null
    var active: Boolean
        get() = prefs.getBoolean("active", false)
        set(value) { prefs.edit().putBoolean("active", value).apply() }

    fun hasSavedRefreshToken() = prefs.contains("refresh")

    // The UI's "xbox:me" ID is shared by every login. Scope cached ownership to the saved
    // credentials without storing a token or an Xbox identifier in the catalog.
    fun catalogScope(): String? {
        if (!hasSavedRefreshToken()) return null
        return prefs.getString("catalogScope", null) ?: "xbox:${java.util.UUID.randomUUID()}".also {
            prefs.edit().putString("catalogScope", it).apply()
        }
    }

    fun gamertag() = prefs.getString("tag", null)?.takeIf { it.isNotBlank() }
    fun gamerpic() = prefs.getString("gamerpic", null)
    private fun refreshToken(): String? {
        val saved = prefs.getString("refresh", null) ?: return null
        return try {
            cipher.decrypt(saved)
        } catch (error: java.security.GeneralSecurityException) {
            prefs.edit().clear().apply()
            throw error
        }
    }
    private fun saveToken(token: String) {
        prefs.edit().putString("refresh", cipher.encrypt(token)).apply()
    }

    suspend fun clearAuth() = lock.withLock {
        session = null
        prefs.edit().clear().apply()
    }

    suspend fun credentials(routing: XboxRouting) = lock.withLock {
        session?.takeIf { it.routing == routing && it.expiresAtMs > System.currentTimeMillis() + 60_000 }
            ?: XboxAuthAttempt(diagnostics, "refresh", routing).run { refreshAndLogin().also { session = it } }
    }

    suspend fun login(attempt: XboxAuthAttempt, onApproved: () -> Unit, onPrompt: (DeviceCodeResponse) -> Unit) = with(attempt) {
        step = "device_code"
        val code = startDeviceCodeAuth()
        onPrompt(code)
        step = "oauth_poll"
        diagnostics.event("login waiting_for_approval")
        lock.withLock { pollDeviceCodeAndLogin(code, onApproved).also { session = it } }
    }

    /**
     * Exchanges the saved MSA refresh token for the short-lived MSAL console/cloud transfer token (LPT)
     * required by xCloud's `/v5/sessions/cloud/{id}/connect` when a session enters `ReadyToConnect`.
     */
    suspend fun getMsalTransferToken(): String = withContext(Dispatchers.IO) {
        val refreshToken = refreshToken()
            ?: throw IOException("No saved refresh token for MSAL transfer.")
        val body = FormBody.Builder()
            .add("client_id", CLIENT_ID)
            .add("scope", "service::http://Passport.NET/purpose::PURPOSE_XBOX_CLOUD_CONSOLE_TRANSFER_TOKEN")
            .add("grant_type", "refresh_token")
            .add("refresh_token", refreshToken)
            .build()
        val req = Request.Builder()
            .url("https://login.live.com/oauth20_token.srf")
            .post(body)
            .build()
        http.newCall(req).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, txt)
            JSONObject(txt).getString("access_token")
        }
    }

    private suspend fun startDeviceCodeAuth(): DeviceCodeResponse = withContext(Dispatchers.IO) {
        val body = FormBody.Builder()
            .add("client_id", CLIENT_ID)
            .add("scope", SCOPE)
            .build()
        val req = Request.Builder()
            .url("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode")
            .post(body)
            .build()
        http.newCall(req).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, txt)
            val json = JSONObject(txt)
            DeviceCodeResponse(
                userCode = json.getString("user_code"),
                deviceCode = json.getString("device_code"),
                verificationUri = json.optString("verification_uri", "https://microsoft.com/devicelogin"),
                expiresIn = json.optInt("expires_in", 900),
                interval = json.optInt("interval", 5),
                message = json.optString("message", ""),
            )
        }
    }

    private suspend fun XboxAuthAttempt.pollDeviceCodeAndLogin(deviceCode: DeviceCodeResponse, onApproved: () -> Unit): XCloudSessionAuth = withContext(Dispatchers.IO) {
        val deadline = System.currentTimeMillis() + deviceCode.expiresIn * 1000L
        var intervalMs = (deviceCode.interval.coerceAtLeast(1)) * 1000L
        while (System.currentTimeMillis() < deadline) {
            delay(intervalMs)
            val body = FormBody.Builder()
                .add("grant_type", "urn:ietf:params:oauth:grant-type:device_code")
                .add("client_id", CLIENT_ID)
                .add("device_code", deviceCode.deviceCode)
                .build()
            val req = Request.Builder()
                .url("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
                .post(body)
                .build()
            val resp = try {
                http.newCall(req).execute()
            } catch (e: IOException) {
                // A DNS blip or a Wi-Fi/mobile handover must not end the sign-in.
                pollFailed(e)
                continue
            }
            resp.use { answer ->
                val txt = answer.body.string()
                val successful = answer.isSuccessful
                if (successful) {
                    val json = JSONObject(txt)
                    val accessToken = json.getString("access_token")
                    val refreshToken = json.optString("refresh_token", "")
                    require(refreshToken.isNotBlank())
                    withContext(Dispatchers.Main.immediate) { onApproved() }
                    val result = retrying { exchangeAccessTokenForXCloud(accessToken) }
                    coroutineContext.ensureActive()
                    step = "save_credentials"
                    saveToken(refreshToken)
                    return@withContext result
                }
                val err = runCatching { JSONObject(txt).optString("error") }.getOrDefault("")
                when (err) {
                    "authorization_pending" -> Unit
                    "slow_down" -> intervalMs += 2000L
                    else -> throw XboxHttpFailure(answer.code, txt)
                }
            }
        }
        step = "device_code_expired"
        throw java.net.SocketTimeoutException("Device code expired before sign-in completed.")
    }

    private suspend fun <T> XboxAuthAttempt.retrying(block: suspend () -> T): T =
        retryXboxRequest(::shouldRetry, { retries++ }, block)

    private suspend fun XboxAuthAttempt.refreshAndLogin(): XCloudSessionAuth = withContext(Dispatchers.IO) {
        val refreshToken = refreshToken()
            ?: throw IOException("No saved refresh token.")
        val body = FormBody.Builder()
            .add("client_id", CLIENT_ID)
            .add("grant_type", "refresh_token")
            .add("refresh_token", refreshToken)
            .add("scope", SCOPE)
            .build()
        val req = Request.Builder()
            .url("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
            .header("Cache-Control", "no-store, must-revalidate, no-cache")
            .post(body)
            .build()
        http.newCall(req).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) {
                if (resp.code == 400 && runCatching { JSONObject(txt).optString("error") }.getOrNull() == "invalid_grant") {
                    prefs.edit().clear().apply()
                }
                throw XboxHttpFailure(resp.code, txt)
            }
            val json = JSONObject(txt)
            val newRefresh = json.optString("refresh_token", "")
            if (newRefresh.isNotBlank()) {
                step = "save_credentials"
                saveToken(newRefresh)
            }
            step = "refresh"
            retrying { exchangeAccessTokenForXCloud(json.getString("access_token")) }
        }
    }

    /** Xbox Live user authenticate: the token and its user hash (uhs). */
    private fun xblUserToken(msaAccessToken: String): String {
        val payload = JSONObject().apply {
            put("Properties", JSONObject().apply {
                put("AuthMethod", "RPS")
                put("RpsTicket", "d=$msaAccessToken")
                put("SiteName", "user.auth.xboxlive.com")
            })
            put("RelyingParty", "http://auth.xboxlive.com")
            put("TokenType", "JWT")
        }
        val req = Request.Builder()
            .url("https://user.auth.xboxlive.com/user/authenticate")
            .header("x-xbl-contract-version", "1")
            .header("Origin", "https://www.xbox.com")
            .header("Referer", "https://www.xbox.com/")
            .post(payload.toString().toRequestBody(JSON_MEDIA))
            .build()
        return http.newCall(req).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, txt)
            JSONObject(txt).getString("Token")
        }
    }

    // Profile and game streaming use different XSTS audiences. An unavailable profile must
    // never prevent a player from connecting to the streaming service.
    private suspend fun XboxAuthAttempt.exchangeAccessTokenForXCloud(msaAccessToken: String): XCloudSessionAuth = coroutineScope {
        step = "xbox_live"
        val userToken = xblUserToken(msaAccessToken)
        val profile = async {
            runCatching { fetchProfile(userToken) }.getOrNull()
        }
        step = "xsts"
        val streamingToken = authorize(userToken, STREAMING)
        val token = streamingToken.getString("Token")
        val result = try {
            step = "xgpuweb"
            requestGsToken(token, "xgpuweb", routing, userToken)
        } catch (error: IOException) {
            fallback(error)
            step = "xgpuwebf2p"
            requestGsToken(token, "xgpuwebf2p", routing, userToken)
        }
        val identity = profile.await()
        coroutineContext.ensureActive()
        val tag = identity?.tag ?: streamingToken.userClaims()?.gamertag()
        prefs.edit().apply {
            if (tag != null) putString("tag", tag)
            identity?.picture?.let { putString("gamerpic", it) }
        }.apply()
        result
    }

    private fun authorize(userToken: String, audience: String): JSONObject {
        val xstsPayload = JSONObject().apply {
            put("Properties", JSONObject().apply {
                put("SandboxId", "RETAIL")
                put("UserTokens", JSONArray().put(userToken))
            })
            put("RelyingParty", audience)
            put("TokenType", "JWT")
        }
        val xstsReq = Request.Builder()
            .url("https://xsts.auth.xboxlive.com/xsts/authorize")
            .header("x-xbl-contract-version", "1")
            .header("Origin", "https://www.xbox.com")
            .header("Referer", "https://www.xbox.com/")
            .post(xstsPayload.toString().toRequestBody(JSON_MEDIA))
            .build()
        return http.newCall(xstsReq).apply {
            if (audience != STREAMING) timeout().timeout(5, java.util.concurrent.TimeUnit.SECONDS)
        }.execute().use { resp ->
            if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, resp.peekBody(16_384L).string())
            JSONObject(resp.body.string())
        }
    }

    private fun fetchProfile(userToken: String): XboxProfile {
        val web = authorize(userToken, XBOX_LIVE)
        val claims = web.userClaims()
        val fallback = XboxProfile(claims?.gamertag(), null)
        val header = web.xblHeader() ?: return fallback
        val req = Request.Builder()
            .url("https://profile.xboxlive.com/users/me/profile/settings?settings=Gamertag,GameDisplayName,GameDisplayPicRaw")
            .header("Authorization", header)
            .header("x-xbl-contract-version", "3")
            .header("Accept", "application/json")
            .build()
        return runCatching {
            http.newCall(req).apply { timeout().timeout(5, java.util.concurrent.TimeUnit.SECONDS) }.execute().use { resp ->
                if (!resp.isSuccessful) return fallback
                val settings = JSONObject(resp.body.string()).optJSONArray("profileUsers")
                    ?.optJSONObject(0)?.optJSONArray("settings") ?: return fallback
                val fields = buildMap {
                    for (i in 0 until settings.length()) {
                        val entry = settings.optJSONObject(i) ?: continue
                        put(entry.optString("id"), entry.optString("value"))
                    }
                }
                xboxProfile(fields, fallback.tag)
            }
        }.getOrDefault(fallback)
    }

    private fun requestGsToken(xstsToken: String, offering: String, routing: XboxRouting, userToken: String): XCloudSessionAuth {
        val payload = JSONObject().apply {
            put("token", xstsToken)
            put("offeringId", offering)
        }
        val req = routing.cloudLoginRequest(offering)
            .header("Cache-Control", "no-store, must-revalidate, no-cache")
            .post(payload.toString().toRequestBody(JSON_MEDIA))
            .build()
        http.newCall(req).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, txt)
            val json = JSONObject(txt)
            val gsToken = json.getString("gsToken")
            val durationSec = json.optLong("durationInSeconds", 3600L)
            val regions = mutableListOf<CloudRegion>()
            val regionsArr = json.optJSONObject("offeringSettings")?.optJSONArray("regions")
            if (regionsArr != null) {
                for (i in 0 until regionsArr.length()) {
                    val r = regionsArr.getJSONObject(i)
                    val baseUri = r.optString("baseUri", "").removePrefix("https://").trimEnd('/')
                    if (baseUri.endsWith(".xboxlive.com", ignoreCase = true) && baseUri.none { it in "/?#@" }) {
                        regions.add(
                            CloudRegion(
                                name = r.optString("name", baseUri),
                                baseUri = baseUri,
                                isDefault = r.optBoolean("isDefault", false),
                            )
                        )
                    }
                }
            }
            val chosenHost = routing.region.streamingHost(regions, offering)

            return XCloudSessionAuth(
                routing = routing,
                gsToken = gsToken,
                offering = offering,
                // Keep service-specific tokens out of storage and off the sign-in critical path.
                authorization = { service ->
                    authorize(userToken, service.audience).xblHeader()
                        ?: throw IOException("Missing Xbox service authorization")
                },
                host = chosenHost,
                regions = regions,
                expiresAtMs = System.currentTimeMillis() + durationSec * 1000L,
            )
        }
    }
}

private fun JSONObject.xblHeader(): String? {
    val hash = userClaims()?.optString("uhs")?.takeIf { it.isNotBlank() } ?: return null
    return "XBL3.0 x=$hash;${getString("Token")}"
}

private fun JSONObject.userClaims() = optJSONObject("DisplayClaims")?.optJSONArray("xui")?.optJSONObject(0)
private fun JSONObject.gamertag() = optString("gtg").takeIf { it.isNotBlank() && it != "null" }

internal data class XboxProfile(val tag: String?, val picture: String?)

internal fun xboxProfile(fields: Map<String, String>, claim: String?): XboxProfile {
    fun field(key: String) = fields[key]?.trim()?.takeIf { it.isNotEmpty() && it != "null" }
    return XboxProfile(
        tag = field("Gamertag") ?: claim ?: field("GameDisplayName"),
        picture = field("GameDisplayPicRaw")?.takeIf { it.startsWith("https://") },
    )
}
