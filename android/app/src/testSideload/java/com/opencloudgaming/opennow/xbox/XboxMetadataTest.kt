package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.xbox.api.xboxPoster
import com.opencloudgaming.opennow.xbox.auth.xboxProfile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class XboxMetadataTest {
    @Test fun portraitPosterBeatsSquareTileAndPreservesAspect() {
        assertEquals("https://cdn/poster?w=640&q=90", xboxPoster("//cdn/poster", "//cdn/tile"))
        assertEquals("https://cdn/tile?lang=en&w=640&q=90", xboxPoster("", "https://cdn/tile?lang=en"))
        assertNull(xboxPoster(null, ""))
    }

    @Test fun profilePrefersGamertagAndFallsBackToClaims() {
        val profile = xboxProfile(mapOf("Gamertag" to " Player ", "GameDisplayName" to "Other",
            "GameDisplayPicRaw" to "https://cdn/avatar"), "Claim")
        assertEquals("Player", profile.tag)
        assertEquals("https://cdn/avatar", profile.picture)
        assertEquals("Claim", xboxProfile(mapOf("Gamertag" to "  "), "Claim").tag)
        assertEquals("Other", xboxProfile(mapOf("GameDisplayName" to "Other"), null).tag)
        assertNull(xboxProfile(mapOf("GameDisplayPicRaw" to "file:///local"), null).picture)
    }
}
