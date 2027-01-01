package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FrontendGameFilesTest {
    private fun game(id: String, title: String, vararg variants: GameVariant) =
        GameInfo(id = id, title = title, variants = variants.toList())

    private fun idsByName(library: List<GameInfo>, defaultVariantIds: Map<String, String> = emptyMap(), currentNames: Map<String, String> = emptyMap()) =
        FrontendGameFiles.filesFor(library, defaultVariantIds, currentNames).mapValues { FrontendGameFiles.idIn(it.value) }

    @Test
    fun eachGameHoldsTheStoreVersionOfTheLibrary() {
        val steam = GameVariant(id = "300", store = "STEAM", libraryStatus = "NOT_OWNED")
        val epic = GameVariant(id = "301", store = "EPIC_GAMES_STORE", libraryStatus = "MANUAL", librarySelected = true)
        val library = listOf(game("a", "Thief", steam, epic))

        assertEquals(mapOf("Thief.gfn" to "301"), idsByName(library))
        assertEquals(mapOf("Thief.gfn" to "300"), idsByName(library, mapOf("a" to "300")))
    }

    @Test
    fun filesNameTheStoreAndTheSteamAppOnlyForSteam() {
        val steam = GameVariant(id = "300", store = "STEAM", storeId = "239160")
        val epic = GameVariant(id = "301", store = "EPIC", storeId = "epic-thief")
        val noId = GameVariant(id = "302", store = "STEAM")
        val library = listOf(game("a", "Thief", steam, epic), game("b", "No store ID", noId))

        assertEquals(
            mapOf(
                "Thief.gfn" to "# OpenNOW game entry\n[gfn_id] 300\n[store] STEAM\n[steamappid] 239160\n",
                "No store ID.gfn" to "# OpenNOW game entry\n[gfn_id] 302\n[store] STEAM\n",
            ),
            FrontendGameFiles.filesFor(library, mapOf("a" to "300")),
        )
        assertEquals(
            "# OpenNOW game entry\n[gfn_id] 301\n[store] EPIC\n",
            FrontendGameFiles.filesFor(library, mapOf("a" to "301"))["Thief.gfn"],
        )
    }

    @Test
    fun theLaunchIdIsReadFromEntriesAndFromFilesWithJustTheId() {
        assertEquals("300", FrontendGameFiles.idIn("# Mine\r\n[steamappid] 239160\r\n[other] x\r\n[gfn_id] 300\r\n"))
        assertEquals("300", FrontendGameFiles.idIn("300\n"))
        assertNull(FrontendGameFiles.idIn("[steamappid] 239160\n"))
        assertNull(FrontendGameFiles.idIn("# [gfn_id] 300\n"))
        assertNull(FrontendGameFiles.idIn("[gfn_id] 300a\n"))
        assertNull(FrontendGameFiles.idIn(""))
    }

    @Test
    fun namesAreValidAndNeverCollide() {
        val library = listOf(
            game("a", "Assassin's Creed®: Unity", GameVariant(id = "1", store = "STEAM")),
            game("b", "Rage", GameVariant(id = "2", store = "STEAM")),
            game("c", "RAGE", GameVariant(id = "3", store = "STEAM")),
            game("d", "No launch ID", GameVariant(id = "not-a-number", store = "STEAM")),
            game("e", "Rage (2)", GameVariant(id = "4", store = "STEAM")),
            game("f", "Obduction (2016)", GameVariant(id = "5", store = "STEAM")),
        )

        assertEquals(
            mapOf(
                "Assassin's Creed_ Unity.gfn" to "1",
                "Rage.gfn" to "2",
                "RAGE (3).gfn" to "3",
                "Rage (2).gfn" to "4",
                "Obduction (2016).gfn" to "5",
            ),
            idsByName(library),
        )
    }

    @Test
    fun aGameKeepsItsFileNameWhenItsTitleChanges() {
        fun steam(id: String) = GameVariant(id = id, store = "STEAM")
        val spanish = listOf(game("a", "Pase de amigo", steam("1")), game("b", "Mafia", steam("2")))
        val english = listOf(game("a", "Friend's Pass", steam("1")), game("b", "Mafia", steam("2")), game("c", "Pase de amigo", steam("3")))
        val currentNames = idsByName(spanish).entries.associate { (name, id) -> id.orEmpty() to name } + ("9" to "No longer owned.gfn")

        assertEquals(
            mapOf("Pase de amigo.gfn" to "1", "Mafia.gfn" to "2", "Pase de amigo (3).gfn" to "3"),
            idsByName(english, currentNames = currentNames),
        )
    }

    @Test
    fun aGameKeepsItsFileNameWhenItsDefaultStoreChanges() {
        val steam = GameVariant(id = "3", store = "STEAM")
        val epic = GameVariant(id = "4", store = "EPIC")
        val library = listOf(game("a", "Rage", GameVariant(id = "2", store = "STEAM")), game("b", "RAGE", steam, epic))
        val currentNames = mapOf("2" to "Rage.gfn", "3" to "RAGE (3).gfn")

        assertEquals(mapOf("Rage.gfn" to "2", "RAGE (3).gfn" to "4"), idsByName(library, mapOf("b" to "4"), currentNames))
    }

    @Test
    fun aNewGameNeverTakesTheNameAnotherOneKeeps() {
        val library = listOf(
            game("a", "Rage", GameVariant(id = "2", store = "STEAM")),
            game("b", "RAGE", GameVariant(id = "3", store = "STEAM")),
            game("c", "Renamed", GameVariant(id = "4", store = "STEAM")),
        )

        assertEquals(
            mapOf("RAGE (3).gfn" to "3", "rage.gfn" to "4", "Rage (2).gfn" to "2"),
            idsByName(library, currentNames = mapOf("4" to "rage.gfn")),
        )
    }
}
