package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.remember
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test

class CloudAccountPickerInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun longPressSelectsTheExactSavedProfileAndDismisses() {
        val xbox = SavedAccount("1", "Player", providerCode = XBOX_PROVIDER_CODE)
        val boost = SavedAccount("2", "Boost", providerCode = BOOSTEROID_PROVIDER_CODE)
        val first = SavedAccount("1", "First")
        val second = SavedAccount("3", "Second")
        val switched = mutableListOf<SavedAccount>()
        compose.setContent {
            MaterialTheme {
                TopBarProfileMenu(
                    state = OpenNowUiState(
                        savedAccounts = listOf(xbox, boost, first, second),
                        partner = PartnerPresentation(active = true, account = xbox),
                    ),
                    focusRequester = remember { FocusRequester() }, nextFocusRequester = null,
                    onOpenSettings = {}, onOpenLocalApps = {}, onSpaceUiChange = {},
                    spacePresentation = true, onSwitchAccount = { switched.add(it) },
                )
            }
        }
        val icon = compose.onNodeWithContentDescription(compose.activity.getString(R.string.profile_menu_description))
        icon.performTouchInput { longClick() }
        compose.onNodeWithText("Player").assertIsSelected()
        compose.onNodeWithText("Boost").assertExists()
        compose.onNodeWithText("First").assertIsNotSelected()
        compose.onNodeWithText("Second").performScrollTo().performClick()
        compose.onNodeWithText("Second").assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf(second), switched) }
        icon.performTouchInput { click() }
        compose.onNodeWithText("Second").assertDoesNotExist()
        compose.onNodeWithText("Player").assertIsDisplayed()
    }
}
