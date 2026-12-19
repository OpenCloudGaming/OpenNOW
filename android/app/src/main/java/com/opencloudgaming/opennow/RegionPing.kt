package com.opencloudgaming.opennow

import java.io.IOException
import java.net.InetSocketAddress
import java.net.Socket
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/** Called on IO. TCP connect time estimates regional latency, not the RTT of an assigned game rig. */
internal suspend fun regionPingSamples(url: String, count: Int, warmUp: Boolean = false): List<Long> {
    val endpoint = url.toHttpUrlOrNull() ?: return emptyList()
    // Resolve once, outside the timer. A cold DNS lookup can dwarf the handshake.
    currentCoroutineContext().ensureActive()
    val address = try {
        InetSocketAddress(endpoint.host, endpoint.port)
    } catch (_: SecurityException) {
        return emptyList()
    }
    if (address.isUnresolved) return emptyList()
    if (warmUp) tcpPing(address)
    return buildList {
        repeat(count) { index ->
            if (index > 0) delay(50)
            tcpPing(address)?.let(::add)
        }
    }
}

private suspend fun tcpPing(address: InetSocketAddress): Long? {
    currentCoroutineContext().ensureActive()
    return try {
        Socket().use { socket ->
            val start = System.nanoTime()
            socket.connect(address, 750)
            TimeUnit.NANOSECONDS.toMillis(System.nanoTime() - start).coerceAtLeast(1)
        }
    } catch (_: IOException) {
        null
    } catch (_: SecurityException) {
        null
    }
}
