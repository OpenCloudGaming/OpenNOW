package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.material3.Surface
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import com.opencloudgaming.opennow.ui.theme.LocalReduceMotion
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Rule
import org.junit.Test

class CloudCatalogInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private fun capture(name: String) {
        if (InstrumentationRegistry.getArguments().getString("capture") != "true") return
        val bitmap = compose.onRoot().captureToImage().asAndroidBitmap()
        java.io.File(compose.activity.getExternalFilesDir(null), "$name.png").outputStream().use {
            bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    @Test fun playtimeAndStoreLoadingAcrossProviders() {
        val model = compose.runOnIdle {
            androidx.lifecycle.ViewModelProvider(compose.activity)[OpenNowViewModel::class.java]
        }
        val free = OpenNowUiState(
            authSession = AuthSession(defaultProvider(), AuthTokens("test", expiresAt = 0), AuthUser("id", "Player")),
            settings = AppSettings(nerdMode = false, experimentalSpaceUi = false, landscapeNewGamesHero = true),
            loadingGames = true, adPolicy = null,
        )
        val state = mutableStateOf(free)
        // Exercise both policies independently of the emulator's low-RAM profile.
        val reduceMotion = mutableStateOf(true)
        compose.setContent {
            OpenNowTheme(state.value.settings, false) {
                CompositionLocalProvider(LocalReduceMotion provides reduceMotion.value) {
                    Surface(color = Background) {
                        MainShell(state.value, model, TopBarMusicControl(true, false, false, {}), {})
                    }
                }
            }
        }
        fun playtime(value: String) = compose.onNodeWithContentDescription(
            compose.activity.getString(R.string.cloud_playtime_description, value),
        )
        fun balance(value: String) = playtime(value).assertIsDisplayed()
        playtime(compose.activity.getString(R.string.cloud_playtime_unlimited)).assertDoesNotExist()
        capture("free-store")
        val advanced = free.copy(
            subscriptionInfo = SubscriptionInfo(membershipTier = "ULTIMATE", remainingHours = 1.0, totalHours = 100.0),
            settings = free.settings.copy(nerdMode = true, landscapeNewGamesHeroCollapsed = true),
        )
        compose.runOnIdle { state.value = advanced }
        val time = balance("1h/100h")
        val stats = compose.onNodeWithContentDescription("Open Stream settings", substring = true).assertIsDisplayed()
        check(time.fetchSemanticsNode().boundsInRoot.left >= stats.fetchSemanticsNode().boundsInRoot.right)
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.catalog_sort_filter)).assertIsDisplayed()
        capture("advanced-store")
        compose.runOnIdle {
            state.value = advanced.withPartnerPresentation(PartnerPresentation(
                account = SavedAccount("xbox", "Player", providerCode = XBOX_PROVIDER_CODE),
                active = true, loading = true, cloudPlaytime = CloudPlaytime.Metered(0.5, 30.0),
            ))
        }
        balance("0.5h/30h")
        // Compose cancels infinite transitions under automatic test-clock advancement.
        compose.mainClock.autoAdvance = false
        compose.runOnIdle { reduceMotion.value = false }
        compose.mainClock.advanceTimeBy(64)
        capture("xbox-store")
        val card = compose.onAllNodesWithTag("catalog-loading-card").onFirst()
        val first = card.fetchSemanticsNode().boundsInRoot
        fun sameFrame(): Boolean {
            val before = card.captureToImage().asAndroidBitmap()
            android.os.SystemClock.sleep(210)
            compose.mainClock.advanceTimeBy(210)
            return before.sameAs(card.captureToImage().asAndroidBitmap())
        }
        check(!sameFrame()) { "Store skeleton did not shimmer" }
        compose.mainClock.autoAdvance = true
        compose.runOnIdle { reduceMotion.value = true }
        check(sameFrame()) { "Store skeleton animated under reduced motion" }
        val hero = GameInfo(id = "xbox:featured", title = "New release",
            tvBannerUrl = "android.resource://${compose.activity.packageName}/${R.drawable.catalog_colorful_abstract_background}")
        val games = List(12) { GameInfo(id = "xbox:$it", title = "Game $it") }
        compose.runOnIdle {
            state.value = advanced.withPartnerPresentation(state.value.partner.copy(
                loading = false, store = games + hero, newlyAddedGames = listOf(hero),
                cloudPlaytime = CloudPlaytime.AdSupported,
            ))
        }
        playtime(compose.activity.getString(R.string.cloud_playtime_ads)).assertDoesNotExist()
        compose.onNodeWithText(compose.activity.getString(R.string.xbox_recently_added_subtitle)).assertIsDisplayed()
        if (compose.activity.resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_PORTRAIT) {
            compose.onNodeWithText("New release").assertIsDisplayed()
        }
        capture("xbox-hero")
        compose.onAllNodesWithTag("catalog-loading-card").assertCountEquals(0)
        val loaded = compose.onNodeWithContentDescription("Game 0").assertIsDisplayed().fetchSemanticsNode().boundsInRoot
        check(first == loaded) { "First Store card moved from $first to $loaded" }
    }
}
