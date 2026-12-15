package com.opencloudgaming.opennow

import android.content.Context
import android.content.ContextWrapper
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class GfnRecoveryInstrumentedTest {
    @Test fun readyWebRtcProbeRetainsIdentityAndRejectsUnsuccessfulHttpResponses() {
        val context = object : ContextWrapper(InstrumentationRegistry.getInstrumentation().targetContext) {
            override fun getApplicationContext(): Context = this
            override fun getSharedPreferences(name: String, mode: Int) =
                super.getSharedPreferences("peer-recovery-test-$name", mode)
        }
        context.getSharedPreferences("opennow_auth_secure", Context.MODE_PRIVATE).edit()
            .putString("auth", "{}").putString("gfn_device_id", "fixture-device").commit()
        val settings = StreamSettings(resolution = "1376x640", aspectRatio = "19.5:9", fps = 60)
        val body = """{
            "requestStatus":{"statusCode":1},
            "session":{"sessionId":"running","status":2,
                "monitorSettings":[{"widthInPixels":1376,"heightInPixels":640,"framesPerSecond":60}],
                "connectionInfo":[{"usage":14,"ip":"stream.example.test","resourcePath":"/nvst/"}]}
        }"""
        fun probe(code: Int): SessionInfo {
            val http = OkHttpClient.Builder().addInterceptor { chain ->
                val request = chain.request()
                assertEquals("GET", request.method)
                assertEquals("/v2/session/running", request.url.encodedPath)
                Response.Builder().request(request).protocol(Protocol.HTTP_1_1)
                    .code(code).message("Fixture").body(body.toResponseBody()).build()
            }.build()
            return runBlocking {
                GfnSessionRepository(AuthStore(context), http).pollSession(
                    token = "fixture", streamingBaseUrl = "https://stream.example.test",
                    serverIp = null, zone = "test", sessionId = "running", clientId = "client",
                    deviceId = "fixture-device", settings = settings, diagnosticOperation = "session.recovery.probe",
                )
            }
        }
        val ready = probe(200)
        assertEquals("client", ready.clientId)
        assertEquals("fixture-device", ready.deviceId)
        assertEquals("wss://stream.example.test/nvst/", ready.signalingUrl)
        assertTrue(canReuseWebRtcPeerProbe(StreamSessionRecoveryMode.RefreshWebRtcPeer, 1, "running", ready, settings))
        assertThrows(IllegalStateException::class.java) { probe(503) }
    }
}
