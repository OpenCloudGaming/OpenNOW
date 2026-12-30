package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.gameMembershipRequirement
import com.opencloudgaming.opennow.hasPremiumMembershipMarker
import com.opencloudgaming.opennow.isGameInLibrary
import com.opencloudgaming.opennow.xbox.api.XCloudApiClient
import com.opencloudgaming.opennow.xbox.api.XCloudApiClient.ProductMeta
import com.opencloudgaming.opennow.xbox.api.XboxTitleEntry
import com.opencloudgaming.opennow.xbox.api.mergeXboxTitles
import com.opencloudgaming.opennow.xbox.api.xboxAccountTitles
import java.io.IOException
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class XboxCatalogTest {
    private fun product(id: String, vararg programs: String) = ProductMeta(
        title = id, imageUrl = null, publisher = "", genres = emptyList(), banner = null,
        description = null, longDescription = null, screenshots = emptyList(), rating = null,
        cloudId = id, programs = programs.toSet(),
    )

    @Test fun myGamesUsesCurrentAccountFlagsAndKeepsRecentTrialsInTheStoreOnly() {
        val api = XCloudApiClient()
        val catalog = api.extractTitleEntries(JSONObject("""{"results":[
            {"titleId":"trial","details":{"productId":"T","hasEntitlement":false,"canAddToLibrary":true}},
            {"titleId":"owned","details":{"productId":"A","hasEntitlement":true}},
            {"titleId":"old","details":{"productId":"B"}},
            {"titleId":"library","details":{"productId":"B","hasEntitlement":false,"inLibrary":true}},
            {"titleId":"other","libraryStatus":"InLibrary","details":{"productId":"C"}},
            {"titleId":"absent","details":{"productId":"D","libraryStatus":"NotInLibrary"}}
        ]}"""))
        val history = api.extractTitleEntries(JSONObject("""{"results":[
            {"titleId":"expired","details":{"productId":"t","hasEntitlement":true}},
            {"titleId":"gone","inLibrary":true,"details":{"productId":"G"}},
            {"titleId":"stale","details":{"productId":"b","inLibrary":false}}
        ]}"""))
        val account = xboxAccountTitles(catalog, history)
        val titles = mergeXboxTitles(account, emptySet(), account.keys.associateWith { product(it, "BYOG") })
        assertEquals(listOf("trial", "gone", "library"), titles.filter { it.isRecent }.map { it.titleId })
        assertEquals(listOf("B", "A", "C"), titles.filter { isGameInLibrary(it.asGame()) }.map { it.productId })
        assertEquals(listOf("T", "G", "D"), titles.filter { it.premium }.map { it.productId })

        val customized = titles.map { it.asGame(added = setOf("xbox:T"), removed = setOf("xbox:B")) }
        assertEquals(listOf("xbox:T", "xbox:A", "xbox:C"), customized.filter(::isGameInLibrary).map { it.id })
    }

    @Test fun historyPinsGamesButCurrentAccountControlsLaunchAndAccess() {
        val current = XboxTitleEntry("new", "Z", false)
        val history = listOf(current.copy(titleId = "expired", entitled = true))
        assertTrue(xboxAccountTitles(emptyList(), history).isEmpty())
        val account = xboxAccountTitles(listOf(current, XboxTitleEntry("owned", "A", true)), history)
        val titles = mergeXboxTitles(account, setOf("A", "Z", "B", "missing", "blank"), mapOf(
            "Z" to product("Z"), "A" to product("A", "BYOG"), "B" to product("B"),
            "blank" to product("blank").copy(cloudId = null),
        ))
        assertEquals(listOf("new", "owned", "B"), titles.map { it.titleId })
        assertTrue(titles.first().isRecent)
        assertEquals(listOf(true, false, true), titles.map { it.premium })
        val game = titles.first().asGame(added = setOf("xbox:Z"))
        assertTrue(isGameInLibrary(game))
        assertTrue(game.hasPremiumMembershipMarker())
        assertNull(gameMembershipRequirement(game, null, null))
    }

    @Test fun freeAccessOverridesPaidProgramsAndMissingShelfPreservesAccountGames() {
        val account = xboxAccountTitles(listOf("free", "paid", "unknown", "buy").map {
            XboxTitleEntry(it, it, false)
        }, emptyList())
        val metadata = mapOf(
            "free" to product("free", "GPULTIMATE", "F2P"),
            "paid" to product("paid", "GPULTIMATE"), "buy" to product("buy", "BYOG"),
        )
        for (shelf in listOf(emptySet(), setOf("free", "unknown"))) {
            val titles = mergeXboxTitles(account, shelf, metadata)
            assertEquals(4, titles.size)
            assertEquals(listOf("buy", "paid"), titles.filter { it.premium }.map { it.titleId })
        }
    }

    @Test fun transientPollFailuresAreBoundedAndDenialsAreFinal() = runBlocking {
        var calls = 0
        val result = retryXboxRequest {
            if (++calls == 1) throw IOException()
            "ready"
        }
        assertEquals("ready", result)
        for ((status, expected) in mapOf(403 to 1, 503 to 3)) {
            calls = 0
            val failure = runCatching {
                retryXboxRequest<Unit> { calls++; throw XboxHttpFailure(status) }
            }.exceptionOrNull()
            assertEquals(status, (failure as XboxHttpFailure).status)
            assertEquals(expected, calls)
        }
    }
}
