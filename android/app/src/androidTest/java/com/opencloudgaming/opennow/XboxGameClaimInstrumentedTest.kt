package com.opencloudgaming.opennow

import android.app.Activity
import android.content.Intent
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.compose.runtime.*
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.unit.dp
import androidx.core.app.ActivityOptionsCompat
import com.opencloudgaming.opennow.xbox.XboxGameClaim
import com.opencloudgaming.opennow.xbox.XboxGameClaimDialog
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test

class XboxGameClaimInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()
    private val id = "9ND8N4RW5GHX"
    private val game = GameInfo(id = "xbox:$id", title = "Path of Exile 2", xboxFreeOffer = true)
    private val claim = XboxGameClaim(game, id, StreamSettings())
    private fun text(id: Int) = compose.onNodeWithText(compose.activity.getString(id))

    @Test fun normalAndSpaceDetailsRouteTheFreeOffer() {
        var space by mutableStateOf(false)
        var clicks = 0
        val play: (GameInfo) -> Unit = { assertEquals(game, it); clicks++ }
        compose.setContent {
            OpenNowTheme(AppSettings(), false) {
                if (space) SpaceGameHub(game, false, null, onPlay = play, onChooseStore = {}, onFavorite = {},
                    connectedTvName = null, onPlayOnTv = {}, removeLabel = null, removeConfirmationText = null,
                    removeEnabled = true, onRemove = null, onDismiss = {})
                else GameDetailsSheet(game, false, null, false, 0.dp, play, {}, {}, null, {},
                    onAddToLibrary = {}, onDismiss = {})
            }
        }
        text(R.string.xbox_get_free_game).assertIsDisplayed().performClick()
        compose.runOnIdle { space = true }
        text(R.string.xbox_get_free_game).assertIsDisplayed().performClick()
        compose.runOnIdle { assertEquals(2, clicks) }
    }

    @Test fun browserResultNeedsVerifiedOwnershipAndRetryDoesNotReopenCheckout() {
        var opened = 0
        val owner = object : ActivityResultRegistryOwner {
            override val activityResultRegistry = object : ActivityResultRegistry() {
                override fun <I, O> onLaunch(
                    requestCode: Int,
                    contract: ActivityResultContract<I, O>,
                    input: I,
                    options: ActivityOptionsCompat?,
                ) {
                    val intent = contract.createIntent(compose.activity, input)
                    assertEquals(Intent.ACTION_VIEW, intent.action)
                    assertEquals("https://www.xbox.com/games/store/p/$id", intent.dataString)
                    opened++
                    dispatchResult(requestCode, Activity.RESULT_OK, Intent())
                }
            }
        }
        var launches = 0
        var checks = 0
        compose.setContent {
            CompositionLocalProvider(LocalActivityResultRegistryOwner provides owner) {
                OpenNowTheme(AppSettings(), false) {
                    XboxGameClaimDialog(claim, library = { if (++checks == 1) null else setOf(id) },
                        onVerified = { launches++ }, onPlayAnyway = { error("Unexpected play") }, onDismiss = {})
                }
            }
        }
        text(R.string.xbox_open_store).performClick()
        text(R.string.xbox_ownership_unavailable).assertIsDisplayed()
        compose.runOnIdle { assertEquals(0, launches) }
        text(R.string.action_retry).performClick()
        compose.runOnIdle {
            assertEquals(1, opened)
            assertEquals(2, checks)
            assertEquals(1, launches)
        }
    }

    @Test fun cancelDoesNotCheckOrLaunch() {
        var dismissed = false
        compose.setContent {
            OpenNowTheme(AppSettings(), false) {
                XboxGameClaimDialog(claim, library = { error("Unexpected check") },
                    onVerified = { error("Unexpected launch") }, onPlayAnyway = { error("Unexpected play") },
                    onDismiss = { dismissed = true })
            }
        }
        text(R.string.action_cancel).performClick()
        compose.runOnIdle { assertTrue(dismissed) }
    }
}
