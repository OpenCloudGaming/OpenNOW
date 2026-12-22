package com.opencloudgaming.opennow

import java.io.ByteArrayInputStream
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class GfnDlssOverridesTest {
    @Test
    fun freeTierBlocksSavedOverridesEvenWithAllFeaturesAdvertised() {
        val features = DlssOverrideEntitlements(true, true, true, listOf(3, 4))
        val subscription = SubscriptionInfo(membershipTier = " free ", dlssOverrideEntitlements = features)
        val saved = DlssOverrides(srModel = 1, rrModel = 1, fgModel = 1)
        val missingTier = subscription.copy(membershipTier = "")

        assertNull(subscription.availableDlssOverrides("ULTIMATE"))
        assertNull(saved.sessionRequest(subscription.availableDlssOverrides("FREE")))
        assertNull(missingTier.availableDlssOverrides("FREE"))
        assertEquals(features, missingTier.availableDlssOverrides("PERFORMANCE"))
        assertEquals(features, subscription.copy(membershipTier = "ULTIMATE").availableDlssOverrides("FREE"))
    }

    @Test
    fun persistedOverridesSurviveBackupAndOlderSettingsUseGameDefaults() {
        val overrides = DlssOverrides()
            .withSuperResolutionMode(DlssSuperResolutionMode.Custom)
            .withDynamicFrameGeneration(4)
            .copy(srScale = 72, rrModel = 7)
        val settings = AppSettings(dlssOverrides = overrides).normalizedForAndroid()

        assertEquals(overrides, decodeSettingsBackup(ByteArrayInputStream(encodeSettingsBackup(settings))).dlssOverrides)
        assertEquals(DlssOverrides(), OpenNowJson.decodeFromString<AppSettings>("{}").dlssOverrides)
    }

    @Test
    fun sessionRequestFiltersUnsupportedFeaturesAndUsesEntitledMultiplier() {
        val subscription = GfnSubscriptionRepository().parseSubscriptionResponse(
            """{"features":{"features":[
                {"key":"SUPPORTED_DLSS_OVERRIDE_SR","textValue":"true"},
                {"key":"SUPPORTED_DLSS_OVERRIDE_RR","textValue":"false"},
                {"key":"SUPPORTED_DLSS_OVERRIDE_FG","textValue":"[\"DYNAMIC\"]"},
                {"key":"SUPPORTED_DLSS_FG_MULTIPLIERS","textValue":"[{\"value\":\"3X\",\"isEntitled\":true},{\"value\":\"4X\",\"isEntitled\":false}]"}
            ]}}""",
        )
        val entitlements = subscription.dlssOverrideEntitlements
        val overrides = DlssOverrides(srMode = 3, srModel = 13, srScale = 99, rrModel = 7, fgMode = 1, fgModel = 1, fgMultiplier = 4)

        assertNull(overrides.sessionRequest(null))
        assertNull(DlssOverrides().sessionRequest(entitlements))
        val request = checkNotNull(overrides.sessionRequest(entitlements))
        assertEquals(JsonPrimitive(67), request["srScale"])
        assertEquals(JsonPrimitive(13), request["srModel"])
        assertEquals(JsonPrimitive(0), request["rrModel"])
        assertEquals(JsonPrimitive(3), request["fgMultiplier"])
        assertEquals(4, overrides.fgMultiplier)
        assertFalse(checkNotNull(overrides.withDynamicFrameGeneration(null).sessionRequest(entitlements)).containsKey("fgMultiplier"))
    }

    @Test
    fun subscriptionReadsMultiplierSetsAndRejectsMalformedEntitlementText() {
        val entitlements = checkNotNull(GfnSubscriptionRepository().parseSubscriptionResponse(
            """{"features":{"features":[
                {"key":"SUPPORTED_DLSS_OVERRIDE_SR","textValue":"invalid"},
                {"key":"SUPPORTED_DLSS_OVERRIDE_RR","textValue":"null"},
                {"key":"SUPPORTED_DLSS_OVERRIDE_FG","textValue":"true"},
                {"key":"SUPPORTED_DLSS_FG_MULTIPLIERS","setValue":["4X","2X","3X"]}
            ]}}""",
        ).dlssOverrideEntitlements)

        assertFalse(entitlements.superResolution)
        assertFalse(entitlements.rayReconstruction)
        assertEquals(listOf(3, 4), entitlements.dynamicMultipliers)
    }
}
