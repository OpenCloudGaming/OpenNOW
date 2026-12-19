package com.opencloudgaming.opennow.xbox.auth

import android.content.Context
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.Dispatchers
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

data class XCloudSessionAuth(
    val gsToken: String,
    val host: String,
    val regions: List<CloudRegion>,
    val expiresAtMs: Long,
)

class AuthRepository(context: Context) {
    companion object {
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
    fun gamertag() = prefs.getString("tag", null)
    private fun refreshToken(): String? {
        val saved = prefs.getString("refresh", null) ?: return null
        return try {
            cipher.decrypt(saved)
        } catch (_: java.security.GeneralSecurityException) {
            prefs.edit().clear().apply()
            null
        }
    }
    private fun saveToken(token: String) {
        prefs.edit().putString("refresh", cipher.encrypt(token)).apply()
    }

    suspend fun clearAuth() = lock.withLock {
        session = null
        prefs.edit().clear().apply()
    }

    suspend fun credentials() = lock.withLock {
        session?.takeIf { it.expiresAtMs > System.currentTimeMillis() + 60_000 }
            ?: refreshAndLogin().also { session = it }
    }

    suspend fun login(code: DeviceCodeResponse) = lock.withLock {
        pollDeviceCodeAndLogin(code).also { session = it }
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
            if (!resp.isSuccessful) throw IOException("MSAL transfer token failed (${resp.code})")
            JSONObject(txt).getString("access_token")
        }
    }

    suspend fun startDeviceCodeAuth(): DeviceCodeResponse = withContext(Dispatchers.IO) {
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
            if (!resp.isSuccessful) throw IOException("Device code failed (${resp.code})")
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

    private suspend fun pollDeviceCodeAndLogin(deviceCode: DeviceCodeResponse): XCloudSessionAuth = withContext(Dispatchers.IO) {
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
                    val result = retrying { exchangeAccessTokenForXCloud(accessToken) }
                    coroutineContext.ensureActive()
                    saveToken(refreshToken)
                    return@withContext result
                }
                val err = runCatching { JSONObject(txt).optString("error") }.getOrDefault("")
                when (err) {
                    "authorization_pending" -> Unit
                    "slow_down" -> intervalMs += 2000L
                    else -> throw IOException("OAuth polling failed ($err)")
                }
            }
        }
        throw IOException("Device code expired before sign-in completed.")
    }

    /** Retries transient network failures; DNS blips are common on mobile. */
    private suspend fun <T> retrying(times: Int = 3, block: () -> T): T {
        var attempt = 0
        while (true) {
            try {
                return block()
            } catch (e: IOException) {
                attempt++
                if (attempt >= times) throw e
                delay(500L * attempt)
            }
        }
    }

    private suspend fun refreshAndLogin(): XCloudSessionAuth = withContext(Dispatchers.IO) {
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
                if (resp.code == 400 && JSONObject(txt).optString("error") == "invalid_grant") {
                    prefs.edit().clear().apply()
                }
                throw IOException("Token refresh failed (${resp.code})")
            }
            val json = JSONObject(txt)
            val newRefresh = json.optString("refresh_token", "")
            if (newRefresh.isNotBlank()) {
                saveToken(newRefresh)
            }
            retrying { exchangeAccessTokenForXCloud(json.getString("access_token")) }
        }
    }

    /** Xbox Live user authenticate: the token and its user hash (uhs). */
    private fun xblUserToken(msaAccessToken: String): Pair<String, String> {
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
            if (!resp.isSuccessful) throw IOException("XBL auth failed (${resp.code})")
            val json = JSONObject(txt)
            val token = json.getString("Token")
            val hash = json.optJSONObject("DisplayClaims")
                ?.optJSONArray("xui")
                ?.optJSONObject(0)
                ?.optString("uhs", "")
                .orEmpty()
            token to hash
        }
    }

    private fun exchangeAccessTokenForXCloud(msaAccessToken: String): XCloudSessionAuth {
        val (userToken, userHash) = xblUserToken(msaAccessToken)
        if (userHash.isNotBlank()) fetchGamertag(userToken, userHash)?.let {
            prefs.edit().putString("tag", it).apply()
        }

        // 2. XSTS Authorize for GSSV
        val xstsPayload = JSONObject().apply {
            put("Properties", JSONObject().apply {
                put("SandboxId", "RETAIL")
                put("UserTokens", JSONArray().put(userToken))
            })
            put("RelyingParty", "http://gssv.xboxlive.com/")
            put("TokenType", "JWT")
        }
        val xstsReq = Request.Builder()
            .url("https://xsts.auth.xboxlive.com/xsts/authorize")
            .header("x-xbl-contract-version", "1")
            .header("Origin", "https://www.xbox.com")
            .header("Referer", "https://www.xbox.com/")
            .post(xstsPayload.toString().toRequestBody(JSON_MEDIA))
            .build()
        val gssvXstsToken = http.newCall(xstsReq).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw IOException("XSTS GSSV auth failed (${resp.code})")
            JSONObject(txt).getString("Token")
        }

        // 3. Exchange for xCloud GSSV token (try xgpuweb first, fallback to xgpuwebf2p)
        return try {
            requestGsToken(gssvXstsToken, "xgpuweb")
        } catch (e: IOException) {
            requestGsToken(gssvXstsToken, "xgpuwebf2p")
        }
    }

    /**
     * The gamertag is the one account fact the GSSV token does not carry, and the profile endpoint
     * accepts the same Xbox Live user token we just minted.
     */
    private fun fetchGamertag(userToken: String, userHash: String): String? {
        val req = Request.Builder()
            .url("https://profile.xboxlive.com/users/me/profile/settings?settings=Gamertag")
            .header("Authorization", "XBL3.0 x=$userHash;$userToken")
            .header("x-xbl-contract-version", "2")
            .header("Accept", "application/json")
            .get()
            .build()
        return runCatching {
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) return null
                val settings = JSONObject(resp.body.string())
                    .optJSONArray("profileUsers")
                    ?.optJSONObject(0)
                    ?.optJSONArray("settings")
                if (settings == null) return null
                for (i in 0 until settings.length()) {
                    val entry = settings.optJSONObject(i)
                    if (entry != null && entry.optString("id") == "Gamertag") {
                        return entry.optString("value")
                    }
                }
                return null
            }
        }.getOrNull()
    }

    private fun requestGsToken(xstsToken: String, offering: String): XCloudSessionAuth {
        val payload = JSONObject().apply {
            put("token", xstsToken)
            put("offeringId", offering)
        }
        val req = Request.Builder()
            .url("https://$offering.gssv-play-prod.xboxlive.com/v2/login/user")
            .header("x-gssv-client", "XboxComBrowser")
            .header("Cache-Control", "no-store, must-revalidate, no-cache")
            .post(payload.toString().toRequestBody(JSON_MEDIA))
            .build()
        http.newCall(req).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw IOException("GSSV $offering login failed (${resp.code})")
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
            val chosenHost = regions.firstOrNull { it.isDefault }?.baseUri
                ?: regions.firstOrNull()?.baseUri
                ?: "$offering.gssv-play-prod.xboxlive.com"

            return XCloudSessionAuth(
                gsToken = gsToken,
                host = chosenHost,
                regions = regions,
                expiresAtMs = System.currentTimeMillis() + durationSec * 1000L,
            )
        }
    }
}
