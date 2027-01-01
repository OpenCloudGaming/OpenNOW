package com.opencloudgaming.opennow.boosteroid

import com.opencloudgaming.opennow.partnerFailureSummary
import org.junit.Assert.assertEquals
import org.junit.Test

class BoosteroidDiagnosticsTest {
    @Test
    fun onlyStatusAndErrorCodeReachTheLog() {
        assertEquals("http=403 code=12", partnerFailureSummary(BoosteroidApiException(403, 12, "SECRET")))
        assertEquals("http=403", partnerFailureSummary(BoosteroidApiException(403, null, "SECRET")))
    }
}
