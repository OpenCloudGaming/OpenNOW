package com.opencloudgaming.opennow

import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Test

class GfnGameSettingsInstrumentedTest {
    @Test fun performanceTouchCreateAndResumeBothRequestGraphicsPersistence() = checkGraphicsPersistence("PERFORMANCE")

    @Test fun freeTouchCreateAndResumeBothRequestGraphicsPersistence() = checkGraphicsPersistence("FREE")

    private fun checkGraphicsPersistence(tier: String) = runBlocking {
        val base = "https://np-sjc6-04.cloudmatchbeta.nvidiagrid.net"
        val settings = StreamSettings(
            resolution = "1680x720", aspectRatio = "21:9", fps = 60,
            codec = VideoCodec.H265, colorQuality = ColorQuality.TenBit420, maxBitrateMbps = 35,
        ).eligibleForAndroidLaunch(SubscriptionInfo(membershipTier = tier), null, false)
        val writes = mutableListOf<Pair<String, JsonObject>>()
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            request.body?.let { body ->
                val buffer = Buffer()
                body.writeTo(buffer)
                val data = OpenNowJson.parseToJsonElement(buffer.readUtf8()).jsonObject
                writes.add(request.method to data.getValue("sessionRequestData").jsonObject)
            }
            val response = """{
                "requestStatus":{"statusCode":1},
                "session":{"sessionId":"fixture","status":2,
                    "connectionInfo":[{"usage":14,"ip":"stream.example.test","resourcePath":"/nvst/"}]}
            }"""
            Response.Builder().request(request).protocol(Protocol.HTTP_1_1)
                .code(200).message("OK").body(response.toResponseBody()).build()
        }.build()
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val repository = GfnSessionRepository(AuthStore(context), http)
        val mode = GfnAppLaunchMode.TOUCH_FRIENDLY
        val session = repository.createSession("token", base, "123", "Fixture", "prod", settings, appLaunchMode = mode)
        val active = ActiveSessionInfo(session.sessionId, 123, status = 2, streamingBaseUrl = base, serverIp = "192.0.2.1")
        repository.claimSession("token", active, settings, appLaunchMode = mode)

        assertEquals(listOf("POST", "PUT"), writes.map { it.first })
        for ((method, data) in writes) {
            assertEquals(method, JsonPrimitive(true), data["enablePersistingInGameSettings"])
            assertEquals(method, JsonPrimitive(mode), data["appLaunchMode"])
            assertEquals(method, JsonPrimitive("browser"), data["clientPlatformName"])
            val monitor = data.getValue("clientRequestMonitorSettings").jsonArray.single().jsonObject
            assertEquals(method, JsonPrimitive(1680), monitor["widthInPixels"])
            assertEquals(method, JsonPrimitive(720), monitor["heightInPixels"])
        }
    }
}
