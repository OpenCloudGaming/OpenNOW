package com.opencloudgaming.opennow.xbox

import java.io.IOException
import java.util.UUID
import okio.Buffer
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import okhttp3.OkHttpClient
import java.util.concurrent.TimeUnit

internal val XboxHttp = OkHttpClient.Builder()
    .callTimeout(25, TimeUnit.SECONDS)
    .build()

internal fun xboxCorrelationVector(): String {
    val id = UUID.randomUUID()
    return Buffer().writeLong(id.mostSignificantBits).writeLong(id.leastSignificantBits)
        .readByteString().base64().trimEnd('=') + ".1"
}

internal fun isTransientXboxFailure(error: IOException) =
    error !is XboxHttpFailure || error.status == 408 || error.status in 500..599

internal suspend fun <T> retryXboxRequest(
    shouldRetry: (IOException) -> Boolean = ::isTransientXboxFailure,
    onRetry: () -> Unit = {},
    request: suspend () -> T,
): T {
    var retries = 0
    while (true) {
        currentCoroutineContext().ensureActive()
        try {
            return request()
        } catch (error: IOException) {
            if (retries >= 2 || !shouldRetry(error)) throw error
            onRetry()
            delay(500L * ++retries)
        }
    }
}
