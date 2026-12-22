package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test

class GameDetailsActionsInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val game = GameInfo(
        id = "game",
        title = "Example Game",
        variants = listOf(GameVariant("steam", "STEAM"), GameVariant("xbox", "XBOX")),
    )
    private var favorite by mutableStateOf(false)
    private var removeEnabled by mutableStateOf(true)
    private var removals = 0

    private fun showDetails(allowHomeShortcut: Boolean = false, title: GameInfo = game) {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                GameDetailsSheet(
                    game = title,
                    favorite = favorite,
                    defaultVariantId = null,
                    fullScreen = false,
                    safeAreaPadding = 0.dp,
                    onPlay = { error("Unexpected launch") },
                    onChooseStore = { error("Unexpected launch picker") },
                    onFavorite = { favorite = !favorite },
                    connectedTvName = null,
                    onPlayOnTv = {},
                    removeLabel = "Remove Example Game",
                    removeConfirmationText = "Remove from library?",
                    removeEnabled = removeEnabled,
                    onRemove = { removals++ },
                    allowHomeShortcut = allowHomeShortcut,
                    onDismiss = { error("Unexpected dismissal") },
                )
            }
        }
    }

    private fun text(id: Int) = compose.onNodeWithText(compose.activity.getString(id))

    private fun openMenu() {
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.game_more_actions))
            .assertIsDisplayed().performClick()
    }

    @Test fun arabicPremiumTierShowsMembershipWarningAndUpgradeButton() {
        showDetails(title = game.copy(
            membershipTierLabel = "مميز",
            playabilityState = "UNPLAYABLE_DUE_TO_UPGRADE",
        ))
        text(R.string.catalog_membership_upgrade_required).assertIsDisplayed()
        text(R.string.catalog_upgrade_to_play).assertIsDisplayed()
        text(R.string.action_play).assertDoesNotExist()
    }

    @Test fun bookmarkTogglesAndDeleteRequiresConfirmation() {
        showDetails()
        text(R.string.game_bookmark).assertDoesNotExist()
        text(R.string.game_delete).assertDoesNotExist()
        openMenu()
        text(R.string.game_shortcut_add_to_home_screen).assertDoesNotExist()
        text(R.string.game_bookmark).performClick()
        text(R.string.game_delete).assertDoesNotExist()
        openMenu()
        text(R.string.game_remove_bookmark).performClick()
        openMenu()
        text(R.string.game_bookmark).assertIsDisplayed()
        text(R.string.game_delete).performClick()
        compose.onNodeWithText("Remove from library?").assertIsDisplayed()
        text(R.string.action_cancel).performClick()
        compose.runOnIdle { assertEquals(0, removals) }
        openMenu()
        text(R.string.game_delete).performClick()
        text(R.string.library_remove_local_app_confirm).performClick()
        compose.runOnIdle {
            assertEquals(1, removals)
            removeEnabled = false
        }
        openMenu()
        text(R.string.game_delete).assertIsNotEnabled()
    }

    @Test fun shortcutPickerStaysOpenAfterMenuCloses() {
        assumeTrue(supportsGameHomeShortcutPinning(compose.activity))
        showDetails(allowHomeShortcut = true)
        text(R.string.game_shortcut_add_to_home_screen).assertDoesNotExist()
        openMenu()
        text(R.string.game_shortcut_add_to_home_screen).performClick()
        text(R.string.game_bookmark).assertDoesNotExist()
        text(R.string.store_selector_choose_launcher).assertIsDisplayed()
        text(R.string.action_cancel).performClick()
        openMenu()
        text(R.string.game_shortcut_add_to_home_screen).assertIsDisplayed()
    }
}
