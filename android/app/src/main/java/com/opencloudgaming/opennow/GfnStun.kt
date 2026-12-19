package com.opencloudgaming.opennow

import java.io.IOException
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetSocketAddress
import java.nio.ByteBuffer
import java.security.SecureRandom
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlin.math.abs
import kotlin.math.roundToInt

// Shared with the WebRTC fallback configuration. Never store the mapped client address.
internal val GFN_STUN_SERVERS = listOf(
    "s1.stun.gamestream.nvidia.com:19308",
    "stun.l.google.com:19302",
    "stun1.l.google.com:19302",
)

internal data class UdpCheck(val repliesMs: List<Long>, val sent: Int) {
    val missed = sent - repliesMs.size
    // Mean absolute change in successive probe RTTs, not RTP interarrival jitter.
    val jitterMs = repliesMs.zipWithNext { a, b -> abs(a - b) }.takeIf { it.size >= 2 }?.average()?.roundToInt()
    val unstable = missed >= 2 || (jitterMs ?: 0) > 20
}

private const val COOKIE = 0x2112A442
private val transactionRandom = SecureRandom()

/** RFC 8489 Binding request. A late response must not count towards the next probe. */
private fun DatagramSocket.bindingPing(): Long? {
    val id = ByteArray(12).also(transactionRandom::nextBytes)
    val request = ByteBuffer.allocate(20).putShort(1).putShort(0).putInt(COOKIE).put(id).array()
    val response = DatagramPacket(ByteArray(1024), 1024)
    val start = System.nanoTime()
    return try {
        send(DatagramPacket(request, request.size))
        while (true) {
            val remaining = 500 - (System.nanoTime() - start) / 1_000_000
            if (remaining <= 0) return null
            soTimeout = remaining.toInt()
            response.length = response.data.size
            receive(response)
            if (response.length < 20) continue
            val header = ByteBuffer.wrap(response.data)
            if (header.short.toInt() == 0x0101 && header.short.toInt() == response.length - 20 &&
                header.int == COOKIE && id.all { it == header.get() }) break
        }
        ((System.nanoTime() - start) / 1_000_000).coerceAtLeast(1)
    } catch (_: IOException) {
        null
    }
}

internal suspend fun checkUdp(servers: List<String> = GFN_STUN_SERVERS): UdpCheck {
    var attempts = 0
    for (server in servers) {
        currentCoroutineContext().ensureActive()
        try {
            val address = InetSocketAddress(server.substringBefore(':'), server.substringAfter(':').toInt())
            if (address.isUnresolved) continue
            DatagramSocket().use { socket ->
                socket.connect(address)
                attempts++
                val first = socket.bindingPing() ?: return@use
                val replies = mutableListOf(first)
                // Keep a single endpoint throughout the series, even if a later reply is missed.
                repeat(11) {
                    delay(80)
                    socket.bindingPing()?.let(replies::add)
                }
                return UdpCheck(replies, 12)
            }
        } catch (_: IOException) {
            continue
        } catch (_: SecurityException) {
            break
        }
    }
    return UdpCheck(emptyList(), attempts)
}
