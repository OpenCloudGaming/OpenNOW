package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.*
import com.opencloudgaming.opennow.xbox.api.*
import kotlinx.coroutines.*
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class XboxStoreTest {
    private val product = "9ND8N4RW5GHX"
    private val offer = """{"kind":"Buy","data":{"productId":"$product","skuId":"0010",
        "availabilityId":"B3JTNGNGDS01","isPreferredSku":true},"display":{"price":"Free",
        "listPrice":"Free","title":"Get","afterPriceText":""},"predicates":["AgeVerified"]}"""
    private fun actions(buy: String) = """{"productActions":[{"kind":"PlayGroup"},$buy]}"""

    @Test fun onlyMatchingFreePreferredEditionIsAnOffer() {
        fun accepted(json: String) = hasFreeXboxOffer(JSONObject(actions(json)), product)
        assertTrue(accepted(offer))
        assertFalse(accepted(offer.replace("Free", "CAD $23.99")))
        assertFalse(accepted(offer.replace("Get", "Buy")))
        assertFalse(accepted(offer.replace(product, "BX3M8L83BBRW")))
        assertFalse(accepted(offer.replace("true", "false")))
        assertFalse(accepted(offer.replace("0010", "")))
        assertFalse(accepted(offer.replace("B3JTNGNGDS01", "")))
        assertFalse(accepted(offer.replace("Free", "Free trial")))
        assertFalse(accepted(offer.replace("listPrice", "unknown")))
        assertFalse(accepted("$offer,$offer"))
        assertFalse(accepted("{}"))
    }

    @Test fun onlyPublicStoreActionsAreRequested(): Unit = runBlocking {
        var calls = 0
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            calls++
            val req = chain.request()
            assertEquals("storepages.xboxservices.com", req.url.host)
            assertEquals("/api/details/$product/actions", req.url.encodedPath)
            assertEquals("CA", req.url.queryParameter("market"))
            assertEquals("en-US", req.url.queryParameter("language"))
            assertNull(req.header("Authorization"))
            assertNull(req.header("Cookie"))
            assertNotNull(req.header("MS-CV"))
            Response.Builder().request(req).protocol(Protocol.HTTP_1_1).code(200).message("OK")
                .body(actions(offer).toResponseBody()).build()
        }.build()
        assertTrue(fetchFreeXboxOffer(product, "CA", http))
        assertFalse(fetchFreeXboxOffer("../order", "CA", http))
        assertEquals(1, calls)
        assertEquals("https://www.xbox.com/games/store/p/$product", xboxStoreUrl(product))
        assertThrows(IllegalArgumentException::class.java) { xboxStoreUrl("../order") }
    }

    @Test fun onlyXboxChangesTheDetailsActionAndAnOfferDoesNotPersist() {
        val game = CloudTitle("title", product, "Game").asGame().copy(xboxFreeOffer = true)
        assertEquals(R.string.xbox_get_free_game, game.detailsPlayLabel())
        assertEquals(R.string.action_play, game.copy(id = "other").detailsPlayLabel())
        val saved = OpenNowJson.encodeToString(GameInfo.serializer(), game)
        assertFalse(OpenNowJson.decodeFromString(GameInfo.serializer(), saved).xboxFreeOffer)
    }

    @Test fun ownershipCheckWaitsForTheSpecificGameAndStopsOnError() = runBlocking {
        var calls = 0
        assertEquals(true, checkXboxClaim(product) {
            if (++calls == 1) setOf("BX3M8L83BBRW") else setOf(product)
        })
        assertEquals(2, calls)
        assertNull(checkXboxClaim(product) { null })
        assertEquals(false, checkXboxClaim(product) { emptySet() })
    }

    @Test fun quickPlayOnlyChecksOffersForLaunchRejections() {
        assertTrue(shouldCheckXboxOffer("start_session", XboxHttpFailure(403)))
        assertTrue(shouldCheckXboxOffer("start_session", XboxHttpFailure(400)))
        assertFalse(shouldCheckXboxOffer("start_session", XboxHttpFailure(403, """{"code":"InvalidCountry"}""")))
        assertFalse(shouldCheckXboxOffer("start_session", XboxHttpFailure(500)))
        assertFalse(shouldCheckXboxOffer("provision", XboxHttpFailure(403)))
        assertFalse(shouldCheckXboxOffer("start_session", java.io.IOException()))
    }

    @Test fun canceledCheckNeverAcceptsALateResult() = runBlocking {
        var started = false
        val job = launch {
            checkXboxClaim(product) {
                currentCoroutineContext().cancel()
                setOf(product)
            }
            started = true
        }
        job.join()
        assertTrue(job.isCancelled)
        assertFalse(started)
    }
}
