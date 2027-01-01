package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Test

class FrontendGameFilesTest {
    private fun game(id: String, title: String, vararg variants: GameVariant) =
        GameInfo(id = id, title = title, variants = variants.toList())

    @Test
    fun eachGameHoldsTheStoreVersionOfTheLibrary() {
        val steam = GameVariant(id = "300", store = "STEAM", libraryStatus = "NOT_OWNED")
        val epic = GameVariant(id = "301", store = "EPIC_GAMES_STORE", libraryStatus = "MANUAL", librarySelected = true)
        val library = listOf(game("a", "Thief", steam, epic))

        assertEquals(mapOf("Thief.gfn" to "301"), FrontendGameFiles.filesFor(library, emptyMap()))
        assertEquals(mapOf("Thief.gfn" to "300"), FrontendGameFiles.filesFor(library, mapOf("a" to "300")))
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
                "Rage (2).gfn" to "2",
                "RAGE (3).gfn" to "3",
                "Rage (2) (4).gfn" to "4",
                "Obduction (2016).gfn" to "5",
            ),
            FrontendGameFiles.filesFor(library, emptyMap()),
        )
    }
}
