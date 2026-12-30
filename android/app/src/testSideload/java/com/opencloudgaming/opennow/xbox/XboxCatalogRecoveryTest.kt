package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.CatalogCacheStore
import com.opencloudgaming.opennow.GameInfo
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.xbox.api.CloudTitle
import com.opencloudgaming.opennow.xbox.auth.XboxRegionUnavailable
import java.net.UnknownHostException
import kotlin.io.path.createTempDirectory
import org.junit.Assert.*
import org.junit.Test

class XboxCatalogRecoveryTest {
    private val snapshot = XboxCatalogSnapshot(listOf(CloudTitle("game", "ID", "Game", owned = true)), "auto", "US")
    private val codec = XboxCatalogSnapshot.serializer()

    @Test fun networkOutageOnlyShowsLoadFailureWhenThereAreNoGames() {
        for (error in listOf(UnknownHostException(), java.net.SocketTimeoutException(), XboxHttpFailure(503))) {
            assertNull(xboxCatalogError(error, hasGames = true))
            assertEquals(R.string.boosteroid_catalog_failed, xboxCatalogError(error, hasGames = false))
        }
    }

    @Test fun cachedGamesDoNotMaskAccessOrRoutingErrors() {
        val rejected = XboxHttpFailure(403, """{"code":"InvalidCountry"}""")
        assertEquals(R.string.xbox_invalid_country, xboxCatalogError(rejected, true))
        assertEquals(R.string.xbox_region_failed, xboxCatalogError(XboxRegionUnavailable(), true))
        assertEquals(R.string.xbox_access_denied, xboxCatalogError(XboxHttpFailure(403), true))
        assertNotNull(xboxCatalogError(XboxHttpFailure(401), true))
    }

    @Test fun xboxSurvivesGfnExpiryEvictionAndLibraryChangesButExpiresAfterAWeek() {
        val dir = createTempDirectory().toFile()
        try {
            val start = System.currentTimeMillis()
            val day = 86_400_000L
            val store = CatalogCacheStore(dir) { start }
            store.savePartnerCatalog("one", snapshot, codec)
            store.saveMainGames("account", "base", listOf(GameInfo(id = "1", title = "Game")))
            val nextDay = CatalogCacheStore(dir) { start + day }
            assertNull(nextDay.loadMainGames("account", "base"))
            repeat(40) { nextDay.saveLibraryGames("user-$it", "base", emptyList()) }
            nextDay.clear(includePartners = false)
            assertEquals(snapshot, nextDay.loadPartnerCatalog("one", codec))
            assertNull(nextDay.loadPartnerCatalog("two", codec))
            assertNull(CatalogCacheStore(dir) { start + 7 * day + 1 }.loadPartnerCatalog("one", codec))
            assertTrue(dir.listFiles().orEmpty().isEmpty())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test fun failedReplacementLeavesLastGoodSnapshotUntilExplicitClear() {
        val dir = createTempDirectory().toFile()
        try {
            val store = CatalogCacheStore(dir)
            store.savePartnerCatalog("one", snapshot, codec)
            val oversized = java.util.Base64.getEncoder().encodeToString(kotlin.random.Random(0).nextBytes(900_000))
            store.savePartnerCatalog("one", snapshot.copy(country = oversized), codec)
            assertEquals(snapshot, store.loadPartnerCatalog("one", codec))
            assertEquals(1, store.clear())
            assertNull(store.loadPartnerCatalog("one", codec))
        } finally {
            dir.deleteRecursively()
        }
    }
}
