package com.opencloudgaming.opennow

import com.google.android.gms.ads.AdRequest
import com.google.android.gms.ads.MobileAds
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Test

class AdDeliveryDiagnosticsTest {
    @Test
    fun noInventoryIsSeparateFromConnectivityOrRequestErrors() {
        val domain = MobileAds.ERROR_DOMAIN
        assertEquals(AdEvent.NoFill, adFailureEvent(domain, AdRequest.ERROR_CODE_NO_FILL))
        assertEquals(AdEvent.NoFill, adFailureEvent(domain, AdRequest.ERROR_CODE_MEDIATION_NO_FILL))
        assertEquals(AdEvent.NetworkError, adFailureEvent(domain, AdRequest.ERROR_CODE_NETWORK_ERROR))
        assertEquals(AdEvent.InternalError, adFailureEvent(domain, AdRequest.ERROR_CODE_INTERNAL_ERROR))
        assertEquals(AdEvent.InvalidRequest, adFailureEvent(domain, AdRequest.ERROR_CODE_INVALID_REQUEST))
        assertEquals(AdEvent.OtherLoadError, adFailureEvent("other", AdRequest.ERROR_CODE_NO_FILL))
        assertEquals(AdEvent.OtherLoadError, adFailureEvent(domain, -1))
    }

    @Test
    fun diagnosticsStayBoundedAndSeparateLoadsFromImpressions() {
        val stats = AdDeliveryCounters()
        repeat(10_000) { stats.record(AdEvent.Request) }
        stats.record(AdEvent.Loaded)
        stats.record(AdEvent.Loaded)
        stats.record(AdEvent.Impression)
        stats.record(AdEvent.Timeout)
        assertEquals(buildJsonObject {
            put("Request", 10_000)
            put("Loaded", 2)
            put("Impression", 1)
            put("Timeout", 1)
        }, stats.snapshot())
    }

    @Test
    fun onlyAnAutomaticInitialFormDownloadGetsOneRetry() {
        assertEquals(RequiredFormAttempt.Waiting, RequiredFormAttempt.Initial.afterLoadFailure(automatic = true))
        assertEquals(RequiredFormAttempt.Finished, RequiredFormAttempt.Retry.afterLoadFailure(automatic = true))
        assertEquals(RequiredFormAttempt.Finished, RequiredFormAttempt.Initial.afterLoadFailure(automatic = false))
    }
}
