package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.CloudPlaytime
import com.opencloudgaming.opennow.CatalogCacheStore
import com.opencloudgaming.opennow.XboxRegion
import com.opencloudgaming.opennow.XboxRouting
import com.opencloudgaming.opennow.xbox.api.*
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import okio.Buffer
import okio.ByteString.Companion.decodeBase64
import okio.ByteString.Companion.decodeHex
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class XboxAccountTest {
    // Wire fixtures include unrelated pass data, program IDs and reset frequencies.
    private fun time(hex: String, offering: String = "xgpuweb") =
        decodeXboxPlaytime(("0a0769676e6f726564" + hex).decodeHex().toByteArray(), offering)

    @Test fun sumsPaidTimeSeparatelyFromAdSupportedTime() {
        assertEquals(CloudPlaytime.Metered(1.0, 100.0), time("1a130a026964120d120b080110901c20c0fc152804"))
        assertEquals(CloudPlaytime.Metered(1.5, 60.0), time(
            "1a2c0a0269641226120b080110880e20a0fe0a28041a0b080110901c20a099022804220a080110880e20880e2804",
        ))
        assertEquals(CloudPlaytime.Metered(0.0, 100.0), time("1a1c0a02696412161208080120c0fc152804220a080110880e20880e2804"))
        assertEquals(CloudPlaytime.Metered(0.25, 0.5), time("1a120a026964120c220a080110840720880e2804"))
        val unlimited = "1a220a026964121c121a080110ffffffffffffffffff0120ffffffffffffffffff012804"
        assertEquals(CloudPlaytime.Unlimited, time(unlimited))
        assertNull(time(unlimited, "xgpuwebf2p"))
        assertNull(time("1a1b0a02696412151213080110feffffffffffffffff0120c0fc152804"))
        assertEquals(CloudPlaytime.AdSupported, time(
            "1a2e0a02696412281204180128011a0418012801221a10ffffffffffffffffff01180120ffffffffffffffffff012801",
        ))
        assertNull(time(""))
    }

    @Test fun collectionsRequireActiveNonTrialGamesAndKeepLocalRemovals() {
        val ids = ownedXboxGameIds(JSONObject("""{"items":[
            {"productId":"bt5p2x999vh2","status":"Active","productKind":"Game"},
            {"productId":"BT5P2X999VH2","status":"Active","productKind":"Game"},
            {"productId":"9N2Z748SPMTM","status":"Expired","productKind":"Game"},
            {"productId":"9N2Z748SPMTM","status":"Active","trialData":{"isTrial":true}},
            {"productId":"9N2Z748SPMTM","status":"Active","productKind":"Pass"},
            {"productId":"9N2Z748SPMTM","status":"Revoked"}
        ]}"""))
        assertEquals(setOf("BT5P2X999VH2"), ids)
        val current = CloudTitle("launch", ids.single(), "Game", premium = true)
        val title = applyXboxOwnership(listOf(current), ids, emptyList()).single()
        assertTrue(title.asGame().isInLibrary)
        assertFalse(title.premium)
        assertFalse(title.asGame(removed = setOf("xbox:BT5P2X999VH2")).isInLibrary)
    }

    @Test fun cachedTitlesKeepHeroAndOwnershipScopedToLoginAndRouting() {
        val dir = kotlin.io.path.createTempDirectory().toFile()
        try {
            val route = XboxRouting()
            val title = CloudTitle("game", "ID", "Game", owned = true, newlyAddedRank = 2, banner = "https://example.org/hero")
            val snapshot = XboxCatalogSnapshot(listOf(title), route.region.code, route.country.code)
            val codec = XboxCatalogSnapshot.serializer()
            CatalogCacheStore(dir).savePartnerCatalog("one", snapshot, codec)
            val reopened = CatalogCacheStore(dir)
            assertNull(reopened.loadPartnerCatalog("two", codec))
            val saved = checkNotNull(reopened.loadPartnerCatalog("one", codec))
            assertEquals(snapshot, saved)
            assertTrue(saved.matches(route))
            assertFalse(saved.matches(XboxRouting(XboxRegion.EastUS)))
            assertFalse(saved.titles.single().asGame(removed = setOf("xbox:ID")).isInLibrary)
            reopened.removePartnerCatalog("one")
            assertNull(reopened.loadPartnerCatalog("one", codec))
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test fun missingAccountCatalogStillResolvesCloudEnabledPinsAndOwnedGames() = runBlocking {
        var offlineRegion = false
        val http = OkHttpClient.Builder().addInterceptor { chain ->
            val req = chain.request()
            val data = when (req.url.host) {
                "catalog.gamepass.com" -> {
                    assertNull(req.header("Authorization"))
                    when (req.url.encodedPath) {
                        "/sigls/v2" -> """[{"siglId":"recent"},{"id":"9N2Z748SPMTM"},{"id":"BT5P2X999VH2"}]"""
                        "/sigls/v3" -> """[{"id":"9N2Z748SPMTM"}]"""
                        "/v3/products" -> {
                            val buffer = Buffer()
                            checkNotNull(req.body).writeTo(buffer)
                            val ids = JSONObject(buffer.readUtf8()).getJSONArray("Products")
                            val products = JSONObject()
                            for (i in 0 until ids.length()) {
                                val id = ids.getString(i)
                                products.put(id, JSONObject().put("ProductTitle", id).apply {
                                    if (req.url.queryParameter("hydration") == "RemoteHighSapphire0") {
                                        put("Image_Hero", JSONObject().put("URL", "//example.org/hero"))
                                    }
                                    if (id != "DESKTOP") put("XCloudTitleId", "launch-$id")
                                })
                            }
                            JSONObject().put("Products", products).toString()
                        }
                        else -> error("Unexpected public request")
                    }
                }
                else -> {
                    assertTrue(req.url.host.endsWith(".xboxlive.com"))
                    assertEquals("Bearer streaming", req.header("Authorization"))
                    if (offlineRegion) throw java.net.UnknownHostException()
                    """{"results":[]}"""
                }
            }
            Response.Builder().request(req).protocol(Protocol.HTTP_1_1).code(200).message("OK")
                .body(data.toResponseBody()).build()
        }.build()
        val api = XCloudApiClient(http)
        val catalog = api.fetchTitles("eus.core.gssv-play-prod.xboxlive.com", "streaming", setOf("PIN"))
        val titles = api.withOwnedGames(catalog.titles, setOf("OWNED", "DESKTOP", "9N2Z748SPMTM"))
        assertEquals(4, titles.size)
        val featured = titles.filter { it.newlyAddedRank != null }.sortedBy { it.newlyAddedRank }
        assertEquals(listOf("9N2Z748SPMTM", "BT5P2X999VH2"), featured.map { it.productId })
        assertEquals("https://example.org/hero?w=1920&q=90", featured.first().asGame().tvBannerUrl)
        assertFalse(featured.last().owned)
        assertEquals(setOf("9N2Z748SPMTM", "OWNED"), titles.filter { it.owned }.map { it.productId }.toSet())
        val pinned = titles.single { it.productId == "PIN" }.asGame(setOf("xbox:PIN"))
        assertTrue(pinned.isInLibrary)
        assertEquals("launch-PIN", pinned.launchAppId)

        offlineRegion = true
        val fallback = api.fetchTitles(catalog.host, "streaming", allowPublicFallback = true)
        assertEquals(2, fallback.titles.size)
        assertFalse(fallback.titles.any { it.owned })
        assertTrue(runCatching { api.fetchTitles(catalog.host, "streaming") }.exceptionOrNull() is java.net.UnknownHostException)
    }

    @Test fun collectionSignatureCoversAuthorizationPathAndPostedBytes() {
        val keys = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()
        val wire = Buffer().write(checkNotNull(collectionsSignature("auth", "{}", keys.private).decodeBase64()))
        assertEquals(1, wire.readInt())
        val message = Buffer().writeInt(1).writeByte(0).writeLong(wire.readLong()).writeByte(0)
            .writeUtf8("POST\u0000/v8.0/collections/b2bLicensePreview\u0000auth\u0000{}\u0000")
        val verifier = Signature.getInstance("SHA256withECDSAinP1363Format")
        verifier.initVerify(keys.public)
        verifier.update(message.readByteArray())
        assertTrue(verifier.verify(wire.readByteArray()))
    }
}
