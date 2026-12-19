package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertHasNoClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class SetupIntroInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val subscription = mutableStateOf<SubscriptionInfo?>(null)
    private val unlocked = mutableStateOf(true)
    private var completed: AppSettings? = null

    private fun text(id: Int) = compose.onNodeWithText(compose.activity.getString(id))
    private fun icon(id: Int) = compose.onNodeWithContentDescription(compose.activity.getString(id))

    private fun showIntro(settings: AppSettings = AppSettings(), tv: Boolean = false) {
        val choices = mutableStateOf(settings)
        compose.setContent {
            val state = OpenNowUiState(
                authSession = AuthSession(defaultProvider(), AuthTokens("test", expiresAt = 0L), AuthUser("1", "Test")),
                settings = choices.value.forAppearanceAccess(unlocked.value || tv),
                androidTvProfile = tv,
                subscriptionInfo = subscription.value,
                appearanceCustomizationUnlocked = unlocked.value,
            )
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                SpaceUiTheme(enabled = state.usesSpaceUiTheme) {
                    SetupFlowContent(
                        state = state,
                        onSettingsChange = {
                            choices.value = it
                            if (!shouldShowSetupFlow(it)) completed = it
                        },
                        onApplyPreset = { choices.value = choices.value.copy(streamPreset = it) },
                        onStreamChange = { choices.value = choices.value.copy(stream = it(choices.value.stream)) },
                        onUnlockAppearance = {},
                        onCheckAgain = {},
                    )
                }
            }
        }
    }

    private fun walkPreferences(space: Boolean = false) {
        for (title in listOf(
            R.string.setup_appearance_title,
            R.string.setup_streaming_title,
            R.string.setup_play_title,
            R.string.setup_summary_title,
        )) {
            text(title).assertIsDisplayed()
            // Space uses a labelled Back control. The regular layout uses an arrow icon.
            if (space) text(R.string.setup_action_back).assertIsDisplayed()
            else text(R.string.setup_action_back).assertDoesNotExist()
            text(R.string.setup_action_skip).assertDoesNotExist()
            text(R.string.setup_action_finish).assertDoesNotExist()
            text(R.string.setup_action_next).performClick()
        }
        text(R.string.setup_gfn_title).assertIsDisplayed()
        if (space) text(R.string.setup_action_back).assertIsDisplayed()
    }

    @Test
    fun mandatorySetupKeepsAllDisclosuresAndMembershipGate() {
        showIntro()
        text(R.string.appearance_unlock_watch).assertDoesNotExist()
        text(R.string.setup_action_start).performClick()
        icon(R.string.setup_action_back).performClick()
        text(R.string.setup_action_start).performClick()
        walkPreferences()
        icon(R.string.setup_action_back).performClick()
        text(R.string.setup_summary_title).assertIsDisplayed()
        text(R.string.setup_action_next).performClick()
        text(R.string.setup_gfn_client_point).assertExists()
        text(R.string.setup_gfn_servers_point).assertExists()
        text(R.string.setup_gfn_queues_point).assertExists()
        text(R.string.setup_action_finish).assertIsNotEnabled()
        subscription.value = SubscriptionInfo(membershipTier = "FREE", isGamePlayAllowed = false)
        text(R.string.setup_gfn_action_membership).assertExists()
        text(R.string.setup_action_finish).assertIsNotEnabled()
        subscription.value = SubscriptionInfo(membershipTier = "FREE")
        text(R.string.setup_action_finish_anyway).assertIsEnabled()
        subscription.value = SubscriptionInfo(membershipTier = "FREE", isGamePlayAllowed = true)
        text(R.string.setup_action_finish).assertIsEnabled().performClick()
        assertEquals(AppSettings().completingSetupFlow(), completed)
    }

    @Test
    fun stylesColoursAndBackgroundsShareTheRewardWhileLayoutStaysFree() {
        unlocked.value = false
        subscription.value = SubscriptionInfo(membershipTier = "FREE", isGamePlayAllowed = true)
        val initial = AppSettings(showCardTitles = false, vibrationEnabled = false, showStatsOnLaunch = true)
        showIntro(initial)
        text(R.string.setup_action_start).performClick()
        text(R.string.interface_liquid_glass).performScrollTo().assertIsNotEnabled()
        text(R.string.interface_material_3).assertIsNotEnabled()
        text(R.string.appearance_unlock_description).assertExists()
        text(R.string.setup_background_nothing).assertIsNotEnabled()
        icon(R.string.accent_pixel).assertIsNotEnabled()
        text(R.string.setup_appearance_layout).performScrollTo().performClick()
        text(R.string.setup_appearance_titles).performScrollTo().performClick()
        text(R.string.setup_appearance_feedback).performScrollTo().performClick()
        text(R.string.setup_appearance_haptics).performScrollTo().performClick()
        text(R.string.setup_action_next).performClick()
        text(R.string.setup_streaming_custom).performScrollTo().performClick()
        text(R.string.setup_stream_codec_h264).assertExists()
        text(R.string.appearance_unlock_watch).assertDoesNotExist()
        text(R.string.setup_action_next).performClick()
        text(R.string.setup_play_touch_direct).performScrollTo().performClick()
        text(R.string.stream_statusbar_items).performScrollTo().performClick()
        text(R.string.stream_statusbar_appearance).assertExists()
        text(R.string.appearance_unlock_watch).assertDoesNotExist()
        text(R.string.setup_action_next).performClick()
        text(R.string.setup_feedback_reporter_title).performScrollTo().performClick()
        text(R.string.setup_feedback_session_report).performScrollTo().performClick()
        text(R.string.appearance_unlock_watch).assertDoesNotExist()
        text(R.string.setup_action_next).performClick()
        text(R.string.setup_action_finish).performClick()
        val saved = requireNotNull(completed)
        assertEquals(InterfaceStyle.Default, saved.interfaceStyle)
        assertTrue(saved.showCardTitles)
        assertTrue(saved.vibrationEnabled)
        assertEquals(!initial.showSessionReportAfterStream, saved.showSessionReportAfterStream)
        assertEquals(StreamPreset.Custom, saved.streamPreset)
        assertEquals(SetupTouchMouseChoice.Direct, setupTouchMouseChoiceFor(saved))
        assertEquals(initial.uiAccent, saved.uiAccent)
        assertEquals(appBackgroundChoiceFor(initial), appBackgroundChoiceFor(saved))
    }

    @Test
    fun oneRewardEnablesStylesBackgroundsAndColours() {
        unlocked.value = false
        showIntro()
        text(R.string.setup_action_start).performClick()
        text(R.string.appearance_unlock_watch).assertExists()
        unlocked.value = true
        text(R.string.appearance_unlock_watch).assertDoesNotExist()
        text(R.string.interface_liquid_glass).performScrollTo().assertIsEnabled().performClick().assertIsSelected()
        text(R.string.interface_material_3).assertIsEnabled().performClick().assertIsSelected()
        text(R.string.setup_background_nothing).performScrollTo().assertIsEnabled().performClick()
        icon(R.string.accent_pixel).assertIsEnabled().performClick()
        text(R.string.accent_pixel).assertExists()
    }

    @Test
    fun previousAppearanceRewardAlreadyEnablesStyles() {
        showIntro(firstInstallSettings(false))
        text(R.string.setup_action_start).performClick()
        text(R.string.appearance_unlock_watch).assertDoesNotExist()
        text(R.string.interface_material_3).assertIsEnabled()
        text(R.string.interface_liquid_glass).performScrollTo().performClick().assertIsSelected()
    }

    @Test
    fun spaceCustomizationExplainsQualityAndLetsUsersChooseACodec() {
        unlocked.value = false
        showIntro(firstInstallSettings(playStoreRelease = false, gamingHandheld = true))
        text(R.string.setup_action_start).performClick()
        text(R.string.setup_action_next).performClick()
        text(R.string.setup_stream_connection).assertExists()
        text(R.string.setup_stream_codec_intro).assertExists()
        text(R.string.setup_streaming_custom).performScrollTo().performClick()
        text(R.string.setup_stream_codec_h264).performScrollTo().assertIsDisplayed()
        compose.onNodeWithText(VideoCodec.H264.name).performClick()
        compose.onNodeWithText(VideoCodec.H265.name).performClick()
        text(R.string.setup_stream_codec_h265).assertIsDisplayed()
        text(R.string.settings_bitrate).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun odinPortalStaysInSpaceUiAfterUnlockingAppearanceAndFinishingSetup() {
        unlocked.value = false
        val handheld = isGamingHandheldDevice("AYN", null, "Odin 3 Portal", null, null)
        showIntro(loadAndroidSettings(null, playStoreRelease = false, gamingHandheld = handheld))
        text(R.string.setup_space_handheld_hint).assertExists()
        text(R.string.setup_action_start).performClick()
        text(R.string.appearance_unlock_watch).assertExists()
        text(R.string.setup_action_back).assertIsDisplayed()
        unlocked.value = true
        text(R.string.appearance_unlock_watch).assertDoesNotExist()
        walkPreferences(space = true)
        subscription.value = SubscriptionInfo(membershipTier = "FREE", isGamePlayAllowed = true)
        text(R.string.setup_action_finish).performClick()
        assertTrue(completed?.experimentalSpaceUi == true)
    }

    @Test
    fun spaceTv() {
        unlocked.value = false
        showIntro(firstInstallSettings(playStoreRelease = true, androidTvProfile = true), tv = true)
        text(R.string.setup_space_tv_hint).assertExists()
        text(R.string.setup_action_start).performClick()
        text(R.string.appearance_unlock_watch).assertDoesNotExist()
        walkPreferences(space = true)
        text(R.string.setup_gfn_queues_point).assertExists()
        text(R.string.setup_action_finish).assertIsNotEnabled()
    }

    @Test
    fun upgradeOnlyShowsNotice() {
        showIntro(AppSettings(setupFlowCompletedVersion = SETUP_FLOW_VERSION - 1))
        text(R.string.setup_gfn_title).assertIsDisplayed()
        text(R.string.setup_gfn_queues_point).assertExists()
        icon(R.string.setup_action_back).assertDoesNotExist()
        text(R.string.setup_gfn_action_acknowledge).performClick()
        assertEquals(SETUP_FLOW_VERSION, completed?.setupFlowCompletedVersion)
    }

    @Test
    fun shortcutRequiresThreeTapsAndAnExplicitSwitch() {
        var switches = 0
        val active = mutableStateOf(false)
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                ActiveAccountBadge(boosteroidActive = active.value, enabled = true) { switches++ }
            }
        }
        if (BOOSTEROID_AVAILABLE) {
            repeat(2) { text(R.string.common_active).performClick() }
            icon(R.string.boosteroid_name).assertDoesNotExist()
            text(R.string.common_active).performClick()
            assertEquals(0, switches)
            icon(R.string.boosteroid_name).assertIsDisplayed().performClick()
            assertEquals(1, switches)
            active.value = true
        }
        icon(R.string.boosteroid_name).assertDoesNotExist()
        text(R.string.common_active).assertHasNoClickAction()
    }
}
