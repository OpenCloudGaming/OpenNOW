package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LoginProviderTest {
    @Test
    fun xboxRequiresAGeForceAccountAndPartnersAreApkOnly() {
        val partnerOnly = OpenNowUiState(
            savedAccounts = listOf(SavedAccount("partner", "Partner", providerCode = BOOSTEROID_PROVIDER_CODE)),
        )
        assertFalse(xboxLoginProvider in partnerOnly.addAccountProviderOptions())
        val linked = partnerOnly.copy(savedAccounts = partnerOnly.savedAccounts + SavedAccount("gfn", "GFN"))
        val options = linked.addAccountProviderOptions()
        assertTrue(defaultProvider() in options)
        assertEquals(BOOSTEROID_AVAILABLE, xboxLoginProvider in options)
        assertEquals(BOOSTEROID_AVAILABLE, boosteroidLoginProvider in options)
    }

    @Test
    fun deviceCodeLoginIsAvailableForNvidiaOnly() {
        val nvidia = LoginProvider(
            idpId = "idp-nvidia",
            code = "NVIDIA",
            displayName = "NVIDIA",
            streamingServiceUrl = "https://prod.cloudmatchbeta.nvidiagrid.net/",
        )
        val alliance = LoginProvider(
            idpId = "idp-alliance",
            code = "YES",
            displayName = "YES Malaysia",
            streamingServiceUrl = "https://yes.geforcenow.nvidiagrid.net/",
        )

        assertTrue(nvidia.supportsDeviceCodeLogin)
        assertFalse(alliance.supportsDeviceCodeLogin)
    }
}
