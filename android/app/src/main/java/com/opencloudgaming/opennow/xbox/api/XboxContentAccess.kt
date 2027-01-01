@file:OptIn(kotlinx.serialization.ExperimentalSerializationApi::class)

package com.opencloudgaming.opennow.xbox.api

import com.opencloudgaming.opennow.CloudPlaytime
import com.opencloudgaming.opennow.xbox.XboxHttp
import com.opencloudgaming.opennow.xbox.XboxHttpFailure
import com.opencloudgaming.opennow.xbox.xboxCorrelationVector
import com.opencloudgaming.opennow.xbox.auth.XCloudSessionAuth
import com.opencloudgaming.opennow.xbox.auth.XboxService
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.decodeFromByteArray
import kotlinx.serialization.protobuf.ProtoBuf
import kotlinx.serialization.protobuf.ProtoNumber
import okhttp3.Request

// Content Access /all/v1, as used by XStreaming's cloudPlaytime.ts. Ignore pass and product
// records. The account timers are independent of the current stream's Countdown messages.
@Serializable
private data class ContentAccess(
    @ProtoNumber(3) val accounts: Map<String, StreamingTime> = emptyMap(),
)

@Serializable
private data class StreamingTime(
    @ProtoNumber(2) val periodic: TimeBalance? = null,
    @ProtoNumber(3) val purchased: TimeBalance? = null,
    @ProtoNumber(4) val adSupported: TimeBalance? = null,
)

@Serializable
private data class TimeBalance(
    @ProtoNumber(2) val remaining: Int = 0,
    @ProtoNumber(4) val limit: Int = 0,
)

internal fun decodeXboxPlaytime(bytes: ByteArray, sessionOffering: String): CloudPlaytime? {
    val account = ProtoBuf.decodeFromByteArray<ContentAccess>(bytes).accounts.values.firstOrNull {
        it.periodic != null || it.purchased != null || it.adSupported != null
    } ?: return null
    val paid = listOfNotNull(account.periodic, account.purchased)
    if (paid.any { it.remaining < -1 || it.limit < -1 }) return null
    if (paid.any { it.remaining == -1 || it.limit == -1 }) {
        return CloudPlaytime.Unlimited.takeUnless { sessionOffering == "xgpuwebf2p" }
    }
    val balances = if (paid.any { it.limit > 0 || it.remaining > 0 }) paid else {
        val ads = account.adSupported ?: return null
        // This account has no metered pool. The session countdown is delivered separately.
        if (ads.remaining == -1 && ads.limit == -1) return CloudPlaytime.AdSupported
        listOf(ads)
    }
    val total = balances.sumOf { it.limit.toLong() }
    val remaining = balances.sumOf { it.remaining.toLong() }
    if (total <= 0 || remaining < 0) return null
    return CloudPlaytime.Metered(remaining / 3600.0, total / 3600.0)
}

internal suspend fun fetchXboxPlaytime(session: XCloudSessionAuth): CloudPlaytime? = withContext(Dispatchers.IO) {
    val auth = session.authorization(XboxService.ContentAccess)
    fun request(offering: String): CloudPlaytime? {
        val request = Request.Builder()
            .url("https://contentaccess.exp.xboxservices.com/all/v1?market=US&offering=$offering")
            .header("Authorization", auth)
            .header("Calling-App-Name", "Play Xbox")
            .header("Calling-App-Version", "main-1.0.2611.1623")
            .header("MS-CV", xboxCorrelationVector())
            .header("Accept", "application/x-protobuf, */*")
            .header("Cache-Control", "no-cache")
            .build()
        return XboxHttp.newCall(request).apply { timeout().timeout(8, TimeUnit.SECONDS) }.execute().use {
            if (!it.isSuccessful) throw XboxHttpFailure(it.code)
            decodeXboxPlaytime(it.body.bytes(), session.offering)
        }
    }
    try {
        request(session.offering)
    } catch (error: XboxHttpFailure) {
        if (error.status != 400 || session.offering == "xgpuweb") throw error
        request("xgpuweb")
    }
}
