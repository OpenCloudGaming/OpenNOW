package com.opencloudgaming.opennow.xbox.api

import com.opencloudgaming.opennow.xbox.XboxHttp
import com.opencloudgaming.opennow.xbox.XboxHttpFailure
import com.opencloudgaming.opennow.xbox.auth.XCloudSessionAuth
import com.opencloudgaming.opennow.xbox.auth.XboxService
import java.io.IOException
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okio.Buffer
import org.json.JSONArray
import org.json.JSONObject

private const val COLLECTIONS_PATH = "/v8.0/collections/b2bLicensePreview"

// XStreaming's ownedLibrary request. Ask only for games, then intersect with launchable titles.
internal suspend fun fetchOwnedXboxGames(
    session: XCloudSessionAuth,
    untilProductId: String? = null,
): Set<String> = withContext(Dispatchers.IO) {
    val auth = session.authorization(XboxService.Collections)
    val payload = JSONObject()
        .put("maxPageSize", 100)
        .put("excludeDuplicates", true)
        .put("expandSatisfyingItems", true)
        .put("market", "neutral")
        .put("entitlementFilters", JSONArray().put("*:Game"))
    val key = KeyPairGenerator.getInstance("EC").apply {
        initialize(ECGenParameterSpec("secp256r1"))
    }.generateKeyPair().private
    val seen = mutableSetOf<String>()
    val owned = mutableSetOf<String>()
    do {
        ensureActive()
        val body = payload.toString()
        val request = Request.Builder()
            .url("https://collections.mp.microsoft.com$COLLECTIONS_PATH")
            .header("Authorization", auth)
            .header("Signature", collectionsSignature(auth, body, key))
            .post(body.toRequestBody("application/json; charset=utf-8".toMediaType()))
            .build()
        val page = XboxHttp.newCall(request).apply { timeout().timeout(6, TimeUnit.SECONDS) }.execute().use {
            if (!it.isSuccessful) throw XboxHttpFailure(it.code)
            JSONObject(it.body.string())
        }
        owned += ownedXboxGameIds(page)
        if (untilProductId != null && untilProductId in owned) break
        val next = (page.opt("continuationToken") as? String)?.takeIf { it.isNotBlank() } ?: break
        if (!seen.add(next) || seen.size >= 100) throw IOException("Invalid Xbox collection pagination")
        payload.put("continuationToken", next)
    } while (true)
    owned
}

internal fun ownedXboxGameIds(page: JSONObject): Set<String> = buildSet {
    val items = page.getJSONArray("items")
    for (index in 0 until items.length()) {
        val item = items.optJSONObject(index) ?: continue
        if (!item.optString("status").equals("Active", true) ||
            !item.optString("productKind", "Game").equals("Game", true) ||
            item.optJSONObject("trialData")?.optBoolean("isTrial") == true
        ) continue
        val id = item.optString("productId").trim()
        if (id.length == 12 && id.all { it.isLetterOrDigit() }) add(id.uppercase())
    }
}

// Xbox policy version 1 signs the path, authorization and exact UTF-8 request body.
// The wire signature is two fixed-width P-256 integers, while Android returns ASN.1 DER.
internal fun collectionsSignature(auth: String, body: String, key: java.security.PrivateKey): String {
    val ticks = (System.currentTimeMillis() / 1000 + 11644473600L) * 10000000L
    val message = Buffer().writeInt(1).writeByte(0).writeLong(ticks).writeByte(0)
        .writeUtf8("POST\u0000$COLLECTIONS_PATH\u0000$auth\u0000$body\u0000")
    val signature = Signature.getInstance("SHA256withECDSA").run {
        initSign(key)
        update(message.readByteArray())
        Buffer().write(sign())
    }
    val header = Buffer().writeInt(1).writeLong(ticks)
    require(signature.readByte().toInt() == 0x30 && signature.readByte().toLong() == signature.size)
    repeat(2) {
        require(signature.readByte().toInt() == 2)
        val size = signature.readByte().toInt()
        require(size in 1..33)
        if (size == 33) require(signature.readByte().toInt() == 0)
        if (size < 32) header.write(ByteArray(32 - size))
        header.write(signature, minOf(32, size).toLong())
    }
    return header.readByteString().base64()
}
