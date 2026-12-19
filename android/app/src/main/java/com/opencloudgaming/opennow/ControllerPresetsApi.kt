package com.opencloudgaming.opennow

import android.content.Context
import android.net.Uri
import android.widget.Toast
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.*
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.CookieJar
import okio.ByteString.Companion.toByteString
import java.io.IOException
import java.security.SecureRandom
import java.util.concurrent.TimeUnit

private const val CONTROLLER_SITE = "https://printedwaste.com/opennow/controller"
private const val CONTROLLER_API = "https://api.printedwaste.com/opennow/controller"

internal fun openPresetSite(context: Context, query: String): Boolean {
    val opened = openExternalUrl(context, CONTROLLER_SITE + query)
    if (!opened) Toast.makeText(context, R.string.touch_preset_failed, Toast.LENGTH_SHORT).show()
    return opened
}

internal sealed interface ControllerLink {
    data class Share(val token: String) : ControllerLink
    data class Import(val id: String) : ControllerLink
}

private val presetId = Regex("[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}")
private val shareToken = Regex("[a-f0-9]{64}")

// Private to controller voting. Never derive it from provider accounts, diagnostics or hardware.
@Synchronized
internal fun presetVoterKey(context: Context): String {
    val prefs = context.getSharedPreferences("controller_votes", Context.MODE_PRIVATE)
    prefs.getString("key", null)?.takeIf(shareToken::matches)?.let { return it }
    val key = ByteArray(32).also(SecureRandom()::nextBytes).toByteString().hex()
    if (!prefs.edit().putString("key", key).commit()) throw IOException("Could not save vote identity")
    return key
}

internal fun controllerLinkFrom(uri: Uri): ControllerLink? {
    if (uri.scheme != "opennow" || uri.encodedAuthority != "controller" || uri.fragment != null) return null
    val query = uri.encodedQuery ?: return null
    return when (uri.encodedPath) {
        "/share" -> query.removePrefix("token=").takeIf { query.startsWith("token=") && shareToken.matches(it) }?.let(ControllerLink::Share)
        "/import" -> query.removePrefix("id=").takeIf { query.startsWith("id=") && presetId.matches(it) }?.let(ControllerLink::Import)
        else -> null
    }
}

@Serializable
internal data class CommunityPreset(val id: String, val name: String, val description: String, val genre: String, val votes: Int = 0, val author: String? = null, val voted: Boolean = false)

@Serializable
internal data class PresetVote(val votes: Int, val voted: Boolean)

@Serializable
internal data class ControllerShareStatus(
    val code: String,
    val selected: Boolean,
    val expiresAt: Long,
    val author: String? = null,
    val reviewId: String? = null,
)

@Serializable
private data class ControllerResponse<T>(val status: Boolean, val data: T)

@Serializable
private data class ControllerError(val errors: List<String> = emptyList())

@Serializable
private data class ControllerDownload(val id: String, val yaml: String)

private val controllerJson = Json { ignoreUnknownKeys = true }

internal class ControllerRequestError(val status: Int, val detail: String?) : IOException()

internal class ControllerPresetsApi(
    http: OkHttpClient,
    voterKey: () -> String,
) {
    private val voter by lazy { voterKey().also { require(shareToken.matches(it)) } }
    private val client = http.newBuilder().cookieJar(CookieJar.NO_COOKIES).followRedirects(false).callTimeout(12, TimeUnit.SECONDS).build()

    private suspend inline fun <reified T> request(path: String, body: JsonObject? = null, voting: Boolean = false): T = withContext(Dispatchers.IO) {
        val builder = Request.Builder().url(CONTROLLER_API + path).header("Accept", "application/json")
        if (voting) builder.header("X-OpenNOW-Preset-Voter", voter)
        if (body != null) {
            val json = body.toString().toRequestBody("application/json".toMediaType())
            if (voting) builder.put(json) else builder.post(json)
        }
        client.newCall(builder.build()).execute().use { response ->
            val source = response.body.source()
            if (source.request(512 * 1024L + 1)) throw IOException("Oversize controller response")
            val text = source.readUtf8()
            if (!response.isSuccessful) {
                val detail = if (response.code == 400 && path == "/pick") runCatching {
                    controllerJson.decodeFromString<ControllerError>(text).errors.firstOrNull()?.takeIf { it.isSafePresetText(160) }
                }.getOrNull() else null
                throw ControllerRequestError(response.code, detail)
            }
            val responseBody = controllerJson.decodeFromString<ControllerResponse<T>>(text)
            if (!responseBody.status) throw ControllerRequestError(response.code, null)
            responseBody.data
        }
    }

    suspend fun list(): List<CommunityPreset> = withContext(Dispatchers.Default) {
        request<List<CommunityPreset>>("?summary=1", voting = true)
            .filter { presetId.matches(it.id) && it.votes >= 0 && it.name.isSafePresetText(64) &&
                it.description.isSafePresetText(240) && it.genre.isSafePresetText(32) && it.author?.isSafePresetText(64) != false }
            .distinctBy { it.id }
    }

    suspend fun vote(id: String, voted: Boolean): PresetVote {
        require(presetId.matches(id))
        val body = buildJsonObject { put("voted", voted) }
        return request<PresetVote>("/$id/vote", body, voting = true)
            .also { require(it.votes >= 0 && it.voted == voted) }
    }

    suspend fun download(id: String): TouchControlPreset = withContext(Dispatchers.Default) {
        require(presetId.matches(id))
        val data = request<ControllerDownload>("?id=$id")
        require(data.id == id)
        importCommunityPreset(data.yaml) ?: throw InvalidControllerPreset()
    }

    suspend fun pick(token: String, preset: TouchControlPreset? = null): ControllerShareStatus = withContext(Dispatchers.Default) {
        require(shareToken.matches(token))
        val body = buildJsonObject {
            put("token", token)
            if (preset != null) put("preset", publicTouchPresetJson(preset))
        }
        request<ControllerShareStatus>("/pick", body).also {
            require(it.code.matches(Regex("[0-9a-f]{6}")) && it.author?.isSafePresetText(64) != false)
            require(it.reviewId == null || presetId.matches(it.reviewId))
        }
    }
}

// The public gallery accepts built-in icons only. Local files retain custom artwork.
internal fun publicTouchPresetJson(preset: TouchControlPreset): String {
    val controls = preset.controls
    return exportTouchPresetJson(preset.copy(controls = controls.copy(
        buttonAppearances = controls.buttonAppearances.mapValues { it.value.copy(customIcon = null) },
    )))
}

internal class InvalidControllerPreset : IOException("Invalid controller preset")
