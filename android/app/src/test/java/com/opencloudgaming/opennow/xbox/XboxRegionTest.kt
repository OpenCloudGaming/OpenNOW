package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.XboxRouting
import com.opencloudgaming.opennow.XboxSignInCountry
import com.opencloudgaming.opennow.xbox.auth.cloudLoginRequest
import com.opencloudgaming.opennow.XboxRegion
import com.opencloudgaming.opennow.xbox.auth.CloudRegion
import com.opencloudgaming.opennow.xbox.auth.streamingHost
import com.opencloudgaming.opennow.xbox.auth.loginHost
import com.opencloudgaming.opennow.xbox.auth.serverHost
import com.opencloudgaming.opennow.PartnerDiagnostics
import com.opencloudgaming.opennow.xbox.auth.XboxAuthAttempt
import com.opencloudgaming.opennow.xbox.auth.XboxRegionUnavailable
import kotlinx.coroutines.runBlocking
import java.net.UnknownHostException
import org.junit.Assert.*
import org.junit.Test

class XboxRegionTest {
    @Test fun countryOnlyChangesCloudLoginHeaderAndSessionKey() {
        val auto = XboxRouting()
        assertEquals(XboxSignInCountry.Off, XboxSignInCountry.from("1.2.3.4"))
        for (offering in listOf("xgpuweb", "xgpuwebf2p")) {
            val normal = auto.cloudLoginRequest(offering).build()
            assertNull(normal.header("X-Forwarded-For"))
            val japan = auto.copy(country = XboxSignInCountry.from("JP"))
            assertNotEquals(auto, japan)
            val request = japan.cloudLoginRequest(offering).build()
            assertEquals(normal.url, request.url)
            assertEquals(listOf("138.199.21.239"), request.headers("X-Forwarded-For"))
        }
    }

    @Test fun fallbackPreservesCountryDenialAndScopesNetworkErrors() {
        val diagnostics = PartnerDiagnostics("XBOX") { _, _, _ -> }
        fun failure(phase: String, first: XboxHttpFailure, last: Exception) = runCatching {
            runBlocking {
                XboxAuthAttempt(diagnostics, "login", XboxRouting(XboxRegion.EastUS)).run {
                    fallback(first)
                    step = phase
                    throw last
                }
            }
        }.exceptionOrNull()
        val country = XboxHttpFailure(403, """{"code":"InvalidCountry"}""")
        assertSame(country, failure("xgpuwebf2p", country, XboxHttpFailure(403)))
        assertTrue(failure("xgpuwebf2p", country, UnknownHostException()) is XboxRegionUnavailable)
        assertTrue(failure("xsts", country, UnknownHostException()) is UnknownHostException)
    }

    @Test fun autoPreservesBothOfferingsAndRejectsUntrustedHosts() {
        assertNull(XboxRegion.Auto.serverHost)
        for (code in listOf(null, "", "invalid", "weu.example.org")) {
            for (offering in listOf("xgpuweb", "xgpuwebf2p")) {
                assertEquals("$offering.gssv-play-prod.xboxlive.com", XboxRegion.from(code).loginHost(offering))
            }
        }
    }

    @Test fun expandedRegionsUseTheAdvertisedEndpointAndNeverSilentlySwitch() {
        val default = CloudRegion("EastUS", "eus.core.gssv-play-prod.xboxlive.com", true)
        val names = listOf(
            "AUSTRALIAEAST", "AUSTRALIASOUTHEAST", "BRAZILSOUTH", "CENTRALINDIA", "CHILECENTRAL",
            "EASTUS 2", "JAPANEAST", "KOREACENTRAL", "MEXICOCENTRAL", "NORTHCENTRALUS",
            "SOUTHINDIA", "SOUTHCENTRALUS", "SWEDENCENTRAL",
        )
        for (name in names) {
            val region = XboxRegion.from(name.replace(" ", "").lowercase())
            assertNotEquals(XboxRegion.Auto, region)
            val selected = CloudRegion(name, "selected.core.gssv-play-prod.xboxlive.com", false)
            val regions = listOf(default, selected)
            assertEquals(selected.baseUri, region.streamingHost(regions, "xgpuweb"))
            assertEquals(default.baseUri, XboxRegion.Auto.streamingHost(regions, "xgpuweb"))
            assertThrows(XboxRegionUnavailable::class.java) {
                region.streamingHost(listOf(default), "xgpuwebf2p")
            }
        }
    }

    @Test fun regionalLoginAndStreamingUseTheSameHost() {
        for (code in listOf("uks", "eus", "wus", "weu", "neu")) {
            val region = XboxRegion.from(code)
            assertEquals("$code.core.gssv-play-prod.xboxlive.com", region.serverHost)
            assertEquals(region.serverHost, region.loginHost("xgpuweb"))
            assertEquals(region.serverHost, region.loginHost("xgpuwebf2p"))
        }
    }

    @Test fun onlyStructuredCountryRejectionsTriggerThePicker() {
        val body = """{"code":"InvalidCountry","message":"private"}"""
        assertTrue(XboxHttpFailure(403, body).invalidCountry)
        assertFalse(XboxHttpFailure(403, body).summary.contains("private"))
        assertFalse(XboxHttpFailure(401, body).invalidCountry)
        assertFalse(XboxHttpFailure(403, """{"message":"InvalidCountry"}""").invalidCountry)
        assertFalse(XboxHttpFailure(403, """{"code":"NoEntitlement"}""").invalidCountry)
    }
}
