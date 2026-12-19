package com.opencloudgaming.opennow

import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.Call
import okhttp3.Callback
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Protocol
import okhttp3.RequestBody
import okhttp3.Response
import okio.BufferedSink

private const val DOWNLOAD_BYTES = 8_000_000
private const val UPLOAD_BYTES = 1_000_000
private const val WARMUP_BYTES = 256_000

internal data class TransferMeasurement(val kbps: Int, val loadedPingMs: Long? = null)

/** A separate, credential-free client. No redirects, retries, saved payloads or result reporting. */
internal class NetworkSpeedTest(
    client: OkHttpClient,
) {
    private val endpoint = "https://speed.cloudflare.com"
    private val http = client.newBuilder()
        .protocols(listOf(Protocol.HTTP_1_1))
        .followRedirects(false)
        .retryOnConnectionFailure(false)
        .callTimeout(10, TimeUnit.SECONDS).build()

    suspend fun measure(upload: Boolean, region: StreamRegion?): TransferMeasurement? = coroutineScope {
        val started = CompletableDeferred<Unit>()
        val pings = mutableListOf<Long>()
        // Sample the same regional endpoint as the idle test, only while data is moving.
        val sampler = region?.let {
            launch {
                started.await()
                while (pings.size < 24) {
                    val sample = regionPingSamples(it.url, count = 1)
                    currentCoroutineContext().ensureActive()
                    pings.addAll(sample)
                    delay(20)
                }
            }
        }
        val kbps = try {
            transfer(upload) { started.complete(Unit) }
        } finally {
            sampler?.cancel()
            sampler?.join()
        }
        val loaded = pings.sorted().takeIf { it.size >= 3 }?.let { it[it.size / 2] }
        kbps?.let { TransferMeasurement(it, loaded) }
    }

    private suspend fun transfer(upload: Boolean, onStart: () -> Unit): Int? = suspendCancellableCoroutine { continuation ->
        var start = 0L
        val request = Request.Builder().header("Accept-Encoding", "identity").header("Cache-Control", "no-store")
        if (upload) {
            request.url("$endpoint/__up").post(object : RequestBody() {
                override fun contentType() = "application/octet-stream".toMediaType()
                override fun contentLength() = UPLOAD_BYTES.toLong()
                override fun writeTo(sink: BufferedSink) {
                    val block = ByteArray(10_000)
                    start = System.nanoTime()
                    onStart()
                    repeat(UPLOAD_BYTES / block.size) { sink.write(block) }
                }
            })
        } else {
            request.url("$endpoint/__down?bytes=$DOWNLOAD_BYTES")
        }
        val call = http.newCall(request.build())
        continuation.invokeOnCancellation { call.cancel() }
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) = continuation.resume(null)
            override fun onResponse(call: Call, response: Response) {
                val rate = try {
                    response.use {
                        if (!it.isSuccessful) return@use null
                        val bytes = if (upload) UPLOAD_BYTES else {
                            val source = it.body.source()
                            source.skip(WARMUP_BYTES.toLong())
                            start = System.nanoTime()
                            onStart()
                            // A slow link can still yield a useful rate before the HTTP deadline.
                            val block = ByteArray(32_768)
                            var received = 0
                            while (received < DOWNLOAD_BYTES - WARMUP_BYTES) {
                                val count = source.read(block)
                                if (count < 0) return@use null
                                received += count
                                if (System.nanoTime() - start >= 4_000_000_000L) break
                            }
                            received
                        }
                        val elapsed = System.nanoTime() - start
                        if (start == 0L || elapsed <= 0) null else (bytes * 8_000_000L / elapsed).toInt()
                    }
                } catch (_: IOException) {
                    null
                }
                continuation.resume(rate)
            }
        })
    }
}
