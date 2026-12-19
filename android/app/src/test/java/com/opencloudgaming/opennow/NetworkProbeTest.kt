package com.opencloudgaming.opennow

import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkProbeTest {
    @Test fun udpOnlyCountsMatchingBindingReplies() = runBlocking {
        DatagramSocket(0, InetAddress.getByName("127.0.0.1")).use { socket ->
            socket.soTimeout = 3000
            val responder = async(Dispatchers.IO) {
                repeat(12) { index ->
                    val packet = DatagramPacket(ByteArray(20), 20)
                    socket.receive(packet)
                    assertEquals(1, packet.data[1].toInt())
                    packet.data[0] = 1
                    if (index == 1) packet.data[8]++ // stale transaction
                    socket.send(packet)
                }
            }
            val check = checkUdp(listOf("127.0.0.1:${socket.localPort}"))
            responder.await()
            assertEquals(12, check.sent)
            assertEquals(1, check.missed)
        }
    }

    @Test fun blockedUdpDoesNotInventLatency() = runBlocking {
        DatagramSocket(0, InetAddress.getByName("127.0.0.1")).use { socket ->
            val check = checkUdp(listOf("127.0.0.1:${socket.localPort}"))
            assertEquals(1, check.missed)
            assertNull(check.jitterMs)
        }
    }

    @Test fun shortResponseIsUnavailableAndUploadContainsOnlySyntheticData() = runBlocking {
        val calls = mutableListOf<String>()
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            calls += request.url.encodedPath
            request.body?.let {
                val buffer = Buffer()
                it.writeTo(buffer)
                assertEquals(1_000_000L, buffer.size)
                assertTrue(buffer.readByteArray().all { byte -> byte == 0.toByte() })
            }
            Response.Builder().request(request).protocol(Protocol.HTTP_1_1).code(200).message("OK")
                .body(ByteArray(300_000).toResponseBody()).build()
        }.build()
        val test = NetworkSpeedTest(http)
        assertNull(test.measure(upload = false, region = null))
        val upload = test.measure(upload = true, region = null)
        assertTrue(upload != null && upload.kbps > 0)
        assertNull(upload?.loadedPingMs)
        assertEquals(listOf("/__down", "/__up"), calls)
    }
}
