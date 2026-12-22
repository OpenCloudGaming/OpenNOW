package com.opencloudgaming.opennow

import java.util.concurrent.atomic.AtomicReference
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test

class DlssOverridesInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun customControlsRespectEntitlementsAndResetToGameDefaults() {
        val overrides = mutableStateOf(DlssOverrides().withSuperResolutionMode(DlssSuperResolutionMode.Custom))
        val subscription = SubscriptionInfo(
            membershipTier = "ULTIMATE",
            dlssOverrideEntitlements = DlssOverrideEntitlements(
                superResolution = true,
                frameGeneration = false,
                rayReconstruction = false,
                frameGenerationMultipliers = emptyList(),
            ),
        )
        compose.setContent {
            MaterialTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    DlssOverrideSettings(overrides.value, subscription, fallbackMembershipTier = "ULTIMATE") { change ->
                        overrides.value = change(overrides.value).normalized()
                    }
                }
            }
        }

        val resources = compose.activity.resources
        val inputResolution = compose.onNodeWithText(resources.getString(R.string.settings_dlss_input_resolution))
        inputResolution.assertIsDisplayed()
        compose.onNodeWithText(resources.getString(R.string.settings_dlss_frame_generation)).assertDoesNotExist()
        compose.onNodeWithText(resources.getString(R.string.settings_dlss_ray_reconstruction)).assertDoesNotExist()
        val reset = compose.onNodeWithText(resources.getString(R.string.settings_dlss_reset))
        reset.performScrollTo().performClick().assertIsNotEnabled()
        inputResolution.assertDoesNotExist()
        compose.runOnIdle { assertEquals(DlssOverrides(), overrides.value) }
    }

    @Test
    fun cloudMatchCreateSendsOverridesAndClaimOmitsThem() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val settings = StreamSettings()
        val entitlements = DlssOverrideEntitlements(true, true, true, listOf(3, 4))
        val overrides = DlssOverrides()
            .withSuperResolutionMode(DlssSuperResolutionMode.Quality)
            .withDynamicFrameGeneration(4)
            .copy(rrModel = 7)
        val dlssRequest = checkNotNull(overrides.sessionRequest(entitlements))
        val postedFeatures = AtomicReference<JsonObject>()
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            val request = chain.request()
            val body = Buffer()
            checkNotNull(request.body).writeTo(body)
            postedFeatures.set(OpenNowJson.parseToJsonElement(body.readUtf8()).jsonObject
                .getValue("sessionRequestData").jsonObject.getValue("requestedStreamingFeatures").jsonObject
            )
            Response.Builder().request(request).protocol(Protocol.HTTP_1_1).code(200).message("OK")
                .body("""{"requestStatus":{"statusCode":1},"session":{"sessionId":"fixture","status":1}}""".toResponseBody())
                .build()
        }.build()
        val repository = GfnSessionRepository(AuthStore(context), http)
        val session = repository.createSession(
            token = "fixture-token",
            streamingBaseUrl = "https://np-sjc6-04.cloudmatchbeta.nvidiagrid.net",
            appId = "123",
            internalTitle = "Fixture",
            zone = "prod",
            settings = settings,
            dlssOverrides = dlssRequest,
        )
        assertEquals("fixture", session.sessionId)
        val sentOverrides = postedFeatures.get().getValue("dlssOverrides").jsonObject
        assertEquals(dlssRequest, sentOverrides)
        assertEquals(JsonPrimitive(4), sentOverrides["fgMultiplier"])

        val claimFeatures = buildMinimalClaimRequestBody("123", "device", settings)
            .getValue("sessionRequestData").jsonObject.getValue("requestedStreamingFeatures").jsonObject
        assertFalse("dlssOverrides" in claimFeatures)
    }
}
