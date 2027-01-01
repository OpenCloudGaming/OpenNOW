package com.opencloudgaming.opennow.xbox.api

import android.util.Log
import com.opencloudgaming.opennow.xbox.XboxHttp
import com.opencloudgaming.opennow.xbox.XboxHttpFailure
import com.opencloudgaming.opennow.xbox.retryXboxRequest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException

@kotlinx.serialization.Serializable
data class CloudTitle(
    val titleId: String,
    val productId: String,
    val name: String,
    val imageUrl: String = "",
    val isRecent: Boolean = false,
    val publisher: String = "",
    val owned: Boolean = false,
    val premium: Boolean = false,
    val genres: List<String> = emptyList(),
    val banner: String? = null,
    val inputTypes: Set<String> = emptySet(),
    val newlyAddedRank: Int? = null,
)

data class CloudCatalog(val host: String, val titles: List<CloudTitle>)

data class PlaySessionInfo(
    val sessionPath: String,
    val state: String,
)

data class RemoteIceCandidate(
    val candidate: String,
    val sdpMid: String,
    val sdpMLineIndex: Int,
)

class XCloudApiClient(private val http: OkHttpClient = XboxHttp) {
    companion object {
        private const val TAG = "XCloudApi"
        private val JSON_MEDIA = "application/json; charset=utf-8".toMediaType()
    }

    private val metadataSlots = Semaphore(4)

    /** Cloud hosts worth trying when the region host does not answer the title list. */
    internal fun libraryHostCandidates(host: String): List<String> {
        val region = host.substringBefore('.')
        val candidates = linkedSetOf(host)
        candidates.add("xgpuwebf2p.gssv-play-prod.xboxlive.com")
        candidates.add("xgpuweb.gssv-play-prod.xboxlive.com")
        candidates.add("$region.core.gssv-play-prod.xboxlive.com")
        candidates.add("$region.core.gssv-play-prodxhome.xboxlive.com")
        return candidates.filter { it.isNotBlank() }
    }

    suspend fun fetchTitles(
        host: String,
        gsToken: String,
        pinned: Set<String> = emptySet(),
        allowPublicFallback: Boolean = false,
    ): CloudCatalog = withContext(Dispatchers.IO) {
        val shelf = async {
            fetchCloudShelf("v3?id=29a81209-df6f-41fd-a528-2ae6b91f719c&subscriptionContext=none&platformContext=PC")
        }
        val recentlyAdded = async { fetchCloudShelf("v2?id=06323672-b8c8-43cc-b0de-32d5a9834749") }
        // Only high hydration carries wide hero artwork. Cover a few extra IDs for non-cloud
        // editions or games already featured on a personal rail.
        val heroMetadata = async {
            val ids = recentlyAdded.await().take(10)
            if (ids.isEmpty()) emptyMap() else metadataSlots.withPermit {
                resolveProductMetaBatch(ids, "US", "en-US", "RemoteHighSapphire0")
            }
        }
        var firstFailure: Exception? = null
        var hadAccountResponse = false
        var account = emptyMap<String, XboxTitleEntry>()
        var selectedHost = host
        for (candidate in libraryHostCandidates(host)) {
            ensureActive()
            try {
                account = fetchAccountTitles(candidate, gsToken)
                hadAccountResponse = true
                if (account.isNotEmpty()) {
                    selectedHost = candidate
                    break
                }
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                if (firstFailure == null) firstFailure = e
            }
        }
        // Some offerings return no account titles. A public catalog can still resolve pinned
        // games by product ID, but never establishes ownership.
        val recent = recentlyAdded.await()
        val publicIds = shelf.await() + recent
        if (!hadAccountResponse && firstFailure != null) {
            // A region DNS failure should not blank the first launch if the Game Pass feed works.
            // Keep a warm catalog intact and propagate access errors to the account UI.
            val transient = firstFailure is java.net.UnknownHostException ||
                firstFailure is java.net.SocketTimeoutException
            if (!allowPublicFallback || !transient || publicIds.isEmpty()) throw firstFailure
        }
        val metadata = resolveProductMetaFast((account.keys + pinned + publicIds).toList())
        val titles = mergeXboxTitles(
            account, publicIds, metadata + heroMetadata.await(), pinned = pinned, newlyAdded = recent,
        )
        if (titles.isEmpty()) throw firstFailure ?: IOException("The Xbox title list was empty.")
        CloudCatalog(selectedHost, titles)
    }

    internal suspend fun withOwnedGames(titles: List<CloudTitle>, owned: Set<String>): List<CloudTitle> =
        withContext(Dispatchers.IO) {
            if (owned.isEmpty()) return@withContext titles
            val missing = owned - titles.mapTo(hashSetOf()) { it.productId }
            val metadata = resolveProductMetaFast(missing.toList())
            val extra = mergeXboxTitles(emptyMap(), emptySet(), metadata, ownedIds = missing)
            applyXboxOwnership(titles, owned, extra)
        }

    // Optional public Game Pass list. Never send the user's streaming token here.
    private fun fetchCloudShelf(query: String): Set<String> = try {
        val request = Request.Builder()
            .url("https://catalog.gamepass.com/sigls/$query&market=US&language=en-US")
            .build()
        http.newCall(request).apply { timeout().timeout(5, java.util.concurrent.TimeUnit.SECONDS) }
            .execute().use { response ->
                if (!response.isSuccessful) return@use emptySet()
                val rows = JSONArray(response.body.string())
                buildSet {
                    for (i in 0 until rows.length()) {
                        val id = rows.optJSONObject(i)?.optString("id").orEmpty()
                        if (id.length == 12 && id.all { it.isLetterOrDigit() }) add(id.uppercase())
                    }
                }
            }
    } catch (_: IOException) {
        emptySet()
    } catch (_: org.json.JSONException) {
        emptySet()
    }

    private suspend fun fetchAccountTitles(host: String, gsToken: String) = coroutineScope {
        val history = async {
            runCatching { extractTitleEntries(getJson("https://$host/v2/titles/mru?mr=25", gsToken, timeoutSeconds = 4)) }
                .getOrDefault(emptyList())
        }
        val catalog = extractTitleEntries(getJson("https://$host/v2/titles", gsToken, timeoutSeconds = 6))
        xboxAccountTitles(catalog, history.await())
    }

    internal data class ProductMeta(
        val title: String,
        val imageUrl: String?,
        val publisher: String,
        val genres: List<String>,
        val banner: String?,
        val description: String?,
        val longDescription: String?,
        val screenshots: List<String>,
        val cloudId: String? = null,
        val programs: Set<String> = emptySet(),
        val rating: String?,
        val inputTypes: Set<String> = emptySet(),
    )

    // Outside the hero, request high hydration only when the player opens a title.
    internal suspend fun details(productId: String): ProductMeta? =
        resolveProductMetaBatch(listOf(productId), "US", "en-US", "RemoteHighSapphire0")[productId]


    internal fun extractTitleEntries(raw: JSONObject): List<XboxTitleEntry> {
        val arr = raw.optJSONArray("results") ?: return emptyList()
        val out = mutableListOf<XboxTitleEntry>()
        for (i in 0 until arr.length()) {
            val item = arr.optJSONObject(i) ?: continue
            val titleId = (item.opt("titleId") as? String)?.trim() ?: continue
            val details = item.optJSONObject("details") ?: continue
            val productId = (details.opt("productId") as? String)?.trim() ?: continue
            if (titleId.isNotBlank() && productId.isNotBlank()) {
                val entitled = details.optBoolean("hasEntitlement", item.optBoolean("hasEntitlement"))
                val inLibrary = details.libraryMembership() ?: item.libraryMembership() ?: false
                out.add(XboxTitleEntry(titleId, productId.uppercase(), entitled,
                    inLibrary = inLibrary, inputTypes = xboxInputTypes(details)))
            }
        }
        return out
    }

    private fun JSONObject.libraryMembership(): Boolean? {
        for (key in keys()) {
            // A capability like canAddToLibrary isn't evidence of membership.
            if (!key.equals("inLibrary", true) && !key.equals("isInLibrary", true) &&
                !key.equals("libraryStatus", true) && !key.equals("library", true)
            ) continue
            when (optString(key).trim().lowercase()) {
                "true", "library", "inlibrary", "in_library" -> return true
                "false", "notinlibrary", "not_in_library" -> return false
            }
        }
        return null
    }

    /**
     * Uses Xbox Game Pass's lightweight `RemoteLowJade0` hydration endpoint (~20 KB per 50 titles)
     * returning `ProductTitle`, `Image_Tile`/`Image_Poster` CDN URLs, and subscription `Programs`.
     */
    private suspend fun resolveProductMetaFast(
        productIds: List<String>,
        market: String = "US",
        language: String = "en-US",
    ): Map<String, ProductMeta> {
        // Limit concurrent hydration requests even for accounts with large libraries.
        val batches = coroutineScope {
            productIds.chunked(50)
                .filter { it.isNotEmpty() }
                .map { chunk -> async { metadataSlots.withPermit { resolveProductMetaBatch(chunk, market, language) } } }
                .map { it.await() }
        }
        val meta = LinkedHashMap<String, ProductMeta>(productIds.size)
        batches.forEach { meta.putAll(it) }
        return meta
    }

    private suspend fun resolveProductMetaBatch(
        chunk: List<String>,
        market: String,
        language: String,
        hydration: String = "RemoteLowJade0",
    ): Map<String, ProductMeta> = withContext(Dispatchers.IO) {
        val meta = mutableMapOf<String, ProductMeta>()
        val payload = JSONObject().put("Products", JSONArray(chunk))
        val req = Request.Builder()
            .url("https://catalog.gamepass.com/v3/products?market=$market&language=$language&hydration=$hydration")
            .header("Accept", "application/json")
            .header("MS-CV", "0")
            .header("Calling-App-Name", "Xbox Cloud Gaming Web")
            .header("Calling-App-Version", "24.17.63")
            .post(payload.toString().toRequestBody(JSON_MEDIA))
            .build()
        runCatching {
            http.newCall(req).apply { timeout().timeout(8, java.util.concurrent.TimeUnit.SECONDS) }.execute().use { resp ->
                if (resp.isSuccessful) {
                    val json = JSONObject(resp.body.string())
                    val products = json.optJSONObject("Products") ?: return@use
                    val keys = products.keys()
                    while (keys.hasNext()) {
                        val pid = keys.next()
                        val p = products.optJSONObject(pid) ?: continue
                        fun artwork(key: String) = p.optJSONObject(key)?.optString("URL")
                        val screenshots = p.optJSONArray("Screenshots")
                        val genres = p.optJSONArray("LocalizedCategories")
                        meta[pid.uppercase()] = ProductMeta(
                            cloudId = p.optString("XCloudTitleId", "").trim().takeUnless { it.isEmpty() || it == "null" },
                            programs = xboxPrograms(p.optJSONObject("XCloudOfferings")),
                            inputTypes = xboxWebInputTypes(p.optJSONObject("XCloudOfferings")),
                            title = p.optString("ProductTitle", "").ifBlank { pid },
                            imageUrl = xboxPoster(artwork("Image_Poster"), artwork("Image_Tile")),
                            publisher = p.optString("PublisherName", ""),
                            genres = List(genres?.length() ?: 0) { genres?.optString(it).orEmpty() }.filter { it.isNotBlank() },
                            banner = xboxArtwork(artwork("Image_Hero"), 1920)
                                ?: xboxArtwork(artwork("Image_TitledHero"), 1920),
                            description = p.optString("ProductDescriptionShort", "").trim().ifBlank { null },
                            longDescription = p.optString("ProductDescription", "").trim().ifBlank { null },
                            screenshots = List(minOf(10, screenshots?.length() ?: 0)) {
                                xboxArtwork(screenshots?.optJSONObject(it)?.optString("URL"), 1920)
                            }.filterNotNull(),
                            rating = p.optJSONObject("ContentRating")?.optString("LongName")?.takeIf { it.isNotBlank() },
                        )
                    }
                }
            }
        }.onFailure { Log.w(TAG, "GamePass catalog batch failed") }
        meta
    }

    suspend fun startCloudSession(
        host: String,
        gsToken: String,
        titleId: String,
        width: Int,
        height: Int,
        locale: String = "en-US",
    ): PlaySessionInfo = withContext(Dispatchers.IO) {
        val deviceInfo = JSONObject().apply {
            put("appInfo", JSONObject().apply {
                put("env", JSONObject().apply {
                    put("clientAppId", "Microsoft.GamingApp")
                    put("clientAppType", "native")
                    put("clientAppVersion", "2203.1001.4.0")
                    put("clientSdkVersion", "8.5.2")
                    put("httpEnvironment", "prod")
                    put("sdkInstallId", "")
                })
            })
            put("dev", JSONObject().apply {
                put("hw", JSONObject().apply {
                    put("make", "Microsoft")
                    put("model", "Surface Pro")
                    put("sdktype", "native")
                })
                put("os", JSONObject().apply {
                    put("name", "Windows 11")
                    put("ver", "22631.2715")
                    put("platform", "desktop")
                })
                put("displayInfo", JSONObject().apply {
                    put("dimensions", JSONObject().apply {
                        put("widthInPixels", width)
                        put("heightInPixels", height)
                    })
                    put("pixelDensity", JSONObject().apply {
                        put("dpiX", 1)
                        put("dpiY", 1)
                    })
                })
            })
        }.toString()

        val payload = JSONObject().apply {
            put("titleId", titleId)
            put("systemUpdateGroup", "")
            put("clientSessionId", "")
            put("settings", JSONObject().apply {
                put("nanoVersion", "V3;WebrtcTransport.dll")
                put("enableTextToSpeech", false)
                put("highContrast", 0)
                put("locale", locale)
                put("useIceConnection", false)
                put("timezoneOffsetMinutes", java.util.TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 60000)
                put("sdkType", "web")
                put("osName", "windows")
            })
            put("serverId", "")
            put("fallbackRegionNames", JSONArray())
        }

        val req = Request.Builder()
            .url("https://$host/v5/sessions/cloud/play")
            .header("Authorization", "Bearer $gsToken")
            .header("X-MS-Device-Info", deviceInfo)
            .post(payload.toString().toRequestBody(JSON_MEDIA))
            .build()

        http.newCall(req).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, txt)
            val json = JSONObject(txt)
            PlaySessionInfo(
                sessionPath = json.getString("sessionPath").trimStart('/'),
                state = json.optString("state", "Provisioning"),
            )
        }
    }

    internal suspend fun waitForProvisioned(
        host: String,
        gsToken: String,
        sessionPath: String,
        fetchMsalTransferToken: suspend () -> String,
        onQueue: (XboxQueue?) -> Unit,
    ) = withContext(Dispatchers.IO) {
        var previousState: String? = null
        var previousQueue: XboxQueue? = null
        var msalSent = false
        while (true) {
            val json = retryXboxRequest { getJson("https://$host/$sessionPath/state", gsToken) }
            val state = json.optString("state", "")
            val queue = if (state == "WaitingForResources") {
                val details = json.optJSONObject("waitingDetails")
                xboxQueue({ json.optInt(it, 0) }, { details?.optInt(it, 0) })
            } else null
            if (previousState != state) Log.d(TAG, "Session state: $state")
            if (previousState != state || previousQueue != queue) {
                if (state == "ReadyToConnect" || state == "Provisioning" || queue != null) onQueue(queue)
                previousState = state
                previousQueue = queue
            }
            when (state) {
                "Provisioned" -> return@withContext
                "ReadyToConnect" -> {
                    if (!msalSent) {
                        msalSent = true
                        val lpt = fetchMsalTransferToken()
                        postJson(
                            "https://$host/$sessionPath/connect",
                            gsToken,
                            JSONObject().put("userToken", lpt),
                        )
                    }
                }
                "Failed" -> {
                    val err = json.optJSONObject("errorDetails")?.optString("message", txtOrEmpty(json))
                    throw IOException("Cloud session failed: $err")
                }
                "Ended", "Terminated", "Cancelled" -> throw IOException("Session ended")
            }
            delay(700L)
        }
    }

    suspend fun exchangeSdp(
        host: String,
        gsToken: String,
        sessionPath: String,
        offerSdp: String,
    ): String = withContext(Dispatchers.IO) {
        val payload = JSONObject().apply {
            put("messageType", "offer")
            put("sdp", offerSdp)
            put("configuration", JSONObject().apply {
                put("chatConfiguration", JSONObject().apply {
                    put("bytesPerSample", 2)
                    put("expectedClipDurationMs", 20)
                    put("format", JSONObject().apply {
                        put("codec", "opus")
                        put("container", "webm")
                    })
                    put("numChannels", 1)
                    put("sampleFrequencyHz", 24000)
                })
                put("chat", JSONObject().put("minVersion", 1).put("maxVersion", 1))
                put("control", JSONObject().put("minVersion", 1).put("maxVersion", 3))
                put("input", JSONObject().put("minVersion", 1).put("maxVersion", 8))
                put("message", JSONObject().put("minVersion", 1).put("maxVersion", 1))
            })
        }
        postJson("https://$host/$sessionPath/sdp", gsToken, payload)

        // Poll GET /sdp until 200 (204 means server still preparing answer)
        val result = pollUntil200("https://$host/$sessionPath/sdp", gsToken)
        val exchangeResp = JSONObject(result.getString("exchangeResponse"))
        val sdpAnswer = exchangeResp.optString("sdp", "")
        if (sdpAnswer.isBlank()) throw IOException("Empty SDP answer")
        sdpAnswer
    }

    suspend fun exchangeIce(
        host: String,
        gsToken: String,
        sessionPath: String,
        candidate: String,
        sdpMid: String,
        sdpMLineIndex: Int,
    ): List<RemoteIceCandidate> = withContext(Dispatchers.IO) {
        val candObj = JSONObject().apply {
            put("candidate", candidate)
            put("sdpMid", sdpMid)
            put("sdpMLineIndex", sdpMLineIndex)
        }
        val payload = JSONObject().apply {
            put("messageType", "iceCandidate")
            put("candidate", candObj.toString())
        }
        postJson("https://$host/$sessionPath/ice", gsToken, payload)

        val result = pollUntil200("https://$host/$sessionPath/ice", gsToken, maxAttempts = 30)
        val exchangeRaw = result.optString("exchangeResponse", "[]")
        val list = mutableListOf<RemoteIceCandidate>()
        val arr = JSONArray(exchangeRaw)
        for (i in 0 until arr.length()) {
            val item = arr.getJSONObject(i)
            val cStr = item.optString("candidate", "")
            if (cStr.isNotBlank() && cStr != "a=end-of-candidates") {
                list.add(
                    RemoteIceCandidate(
                        candidate = cStr,
                        sdpMid = item.optString("sdpMid", "0"),
                        sdpMLineIndex = item.optInt("sdpMLineIndex", 0),
                    )
                )
            }
        }
        list
    }

    suspend fun sendKeepalive(host: String, gsToken: String, sessionPath: String) = withContext(Dispatchers.IO) {
        runCatching {
            postJson("https://$host/$sessionPath/keepalive", gsToken, JSONObject())
        }.onFailure { Log.w(TAG, "Xbox keepalive failed") }
    }

    suspend fun stopSession(host: String, gsToken: String, sessionPath: String) = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("https://$host/$sessionPath")
                .header("Authorization", "Bearer $gsToken")
                .delete()
                .build()
            http.newCall(req).execute().use { it.isSuccessful || it.code == 404 }
        }.getOrDefault(false)
    }

    private fun getJson(url: String, gsToken: String, timeoutSeconds: Long? = null): JSONObject {
        val req = Request.Builder()
            .url(url)
            .header("Authorization", "Bearer $gsToken")
            .header("x-gssv-client", "XboxComBrowser")
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .get()
            .build()
        http.newCall(req).apply {
            if (timeoutSeconds != null) timeout().timeout(timeoutSeconds, java.util.concurrent.TimeUnit.SECONDS)
        }.execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, txt)
            return if (txt.isBlank()) JSONObject() else JSONObject(txt)
        }
    }

    private fun postJson(url: String, gsToken: String, payload: JSONObject) {
        val req = Request.Builder()
            .url(url)
            .header("Authorization", "Bearer $gsToken")
            .post(payload.toString().toRequestBody(JSON_MEDIA))
            .build()
        http.newCall(req).execute().use { resp ->
            val txt = resp.body.string()
            if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, txt)
        }
    }

    private suspend fun pollUntil200(url: String, gsToken: String, maxAttempts: Int = 60): JSONObject {
        val req = Request.Builder()
            .url(url)
            .header("Authorization", "Bearer $gsToken")
            .get()
            .build()
        repeat(maxAttempts) {
            val answer = retryXboxRequest {
                http.newCall(req).execute().use { resp ->
                    val txt = resp.body.string()
                    if (!resp.isSuccessful) throw XboxHttpFailure(resp.code, txt)
                    if (txt.isBlank()) null else JSONObject(txt)
                }
            }
            if (answer != null) return answer
            delay(500L)
        }
        throw java.net.SocketTimeoutException("Xbox polling timed out")
    }

    private fun txtOrEmpty(json: JSONObject): String = json.toString()
}

// Let Microsoft's CDN preserve the source aspect ratio. The card and hero have separate artwork.
internal fun xboxPoster(poster: String?, tile: String?) = xboxArtwork(poster, 640) ?: xboxArtwork(tile, 640)

private fun xboxArtwork(raw: String?, width: Int): String? {
    val url = raw?.trim()?.removePrefix("https:")?.removePrefix("http:") ?: return null
    if (!url.startsWith("//")) return null
    val separator = if ('?' in url) '&' else '?'
    return "https:$url${separator}w=$width&q=90"
}
