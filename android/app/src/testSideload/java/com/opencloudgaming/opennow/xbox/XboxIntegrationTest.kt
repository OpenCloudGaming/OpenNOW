package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.*
import com.opencloudgaming.opennow.xbox.api.CloudTitle
import com.opencloudgaming.opennow.xbox.input.GamepadFrame
import org.junit.Assert.*
import org.junit.Test

class XboxIntegrationTest {
    private val xbox = SavedAccount("same", "Player", providerCode = XBOX_PROVIDER_CODE)
    private val other = SavedAccount("same", "Other", providerCode = BOOSTEROID_PROVIDER_CODE)
    private val title = CloudTitle("launch", "product", "Example", publisher = "Publisher")

    @Test fun titleIdsAndLayoutsAreProviderScoped() {
        val game = title.asGame(true)
        assertEquals("xbox:product", gameTrackingKey(game))
        assertEquals("xbox:product", game.touchLayoutKey())
        assertEquals("launch", game.launchAppId)
        assertTrue(game.isPartnerGame)
        assertFalse(game.isBoosteroidGame)
        assertTrue(isOwnedGameVariant(game.variants.single()))
        assertFalse(isGameInLibrary(title.asGame(false)))
    }

    @Test fun sharedShellKeepsOtherAccountsButOnlyShowsXboxGames() {
        val game = title.asGame(true)
        val base = OpenNowUiState(savedAccounts = listOf(SavedAccount("same", "GFN")))
        val screen = base.withPartners(arrayOf(
            PartnerPresentation(account = other),
            PartnerPresentation(active = true, account = xbox, store = listOf(game), streamStatus = "queue"),
        ))
        assertEquals(3, screen.savedAccounts.size)
        assertEquals(xbox, screen.activeCloudAccount)
        assertTrue(screen.xboxActive)
        assertEquals(listOf(game), screen.games)
        assertEquals(AppPage.Stream, screen.page)
        assertNull(screen.authSession)
        assertNull(screen.streamSession)
    }

    @Test fun inactiveLoginDoesNotReplaceCatalog() {
        val prompt = DeviceLoginPrompt("code", "https://example.org", expiresAt = 1)
        val base = OpenNowUiState(games = listOf(GameInfo(id = "one", title = "One")))
        val screen = base.withPartners(arrayOf(
            PartnerPresentation(account = other),
            PartnerPresentation(signingIn = true, loginPrompt = prompt),
        ))
        assertEquals(base.games, screen.games)
        assertEquals(prompt, screen.partner.loginPrompt)
        assertTrue(screen.partner.signingIn)
        assertFalse(screen.xboxActive)
    }

    @Test fun overlappingTouchSourcesAndRelease() {
        val input = XboxInput {}
        input.setVirtualButton(GamepadButtonMapping.A, true)
        input.setVirtualButtonFromSource(GamepadButtonMapping.A, "second", true)
        input.setVirtualButton(GamepadButtonMapping.A, false)
        input.setVirtualTrigger(false, true)
        input.setVirtualLeftStick(0.5f, -0.7f)
        input.setVirtualLeftStickFromSource("second", 1f, 0f)
        input.setVirtualLeftStickFromSource("second", 0f, 0f)
        assertEquals(GamepadFrame(a = true, rightTrigger = 1f, leftThumbX = 0.5f, leftThumbY = -0.7f), input.pad.snapshot())
        input.reset()
        assertEquals(GamepadFrame(), input.pad.snapshot())
    }

    @Test fun streamConfigDoesNotInheritUnsupportedProviderOptions() {
        val config = xboxSettings(StreamSettings(resolution = "3840x2160", fps = 120, hdrEnabled = true, maxBitrateMbps = 30))
        assertEquals("1920x1080", config.resolution)
        assertEquals(60, config.fps)
        assertEquals(30, config.maxBitrateMbps)
        assertFalse(config.hdrEnabled)
    }
}
