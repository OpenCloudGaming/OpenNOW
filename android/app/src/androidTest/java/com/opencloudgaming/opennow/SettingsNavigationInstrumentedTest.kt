package com.opencloudgaming.opennow

import androidx.activity.ComponentActivity
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.platform.testTag
import com.opencloudgaming.opennow.ui.controls.SliderReadout
import com.opencloudgaming.opennow.ui.theme.LocalReduceForegroundMotion
import com.opencloudgaming.opennow.ui.theme.LocalReduceMotion
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.ControlNavigationRow
import com.opencloudgaming.opennow.ui.controls.ControlSection
import com.opencloudgaming.opennow.ui.controls.LocalControlSectionStyle
import com.opencloudgaming.opennow.ui.controls.controlSectionStyle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class SettingsNavigationInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun backPressStaysInsideTheRoundButton() {
        var clicks = 0
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                SettingsDetailHeader(title = "Audio", onBack = { clicks++ })
            }
        }
        val back = compose.onNodeWithContentDescription(compose.activity.getString(R.string.action_back))
        val before = back.captureToImage().toPixelMap()
        back.performTouchInput { down(center) }
        compose.mainClock.advanceTimeBy(400)
        // The Android ripple runs on RenderThread, outside Compose's test clock.
        android.os.SystemClock.sleep(350)
        val pressed = back.captureToImage().toPixelMap()
        back.performTouchInput { up() }
        val inset = before.width / 12
        for (x in listOf(inset, before.width - inset - 1)) {
            for (y in listOf(inset, before.height - inset - 1)) {
                assertEquals(before[x, y], pressed[x, y])
            }
        }
        compose.runOnIdle { assertEquals(1, clicks) }
    }

    @Test fun groupedListShowsEveryAvailableDestinationExactlyOnce() {
        var unlocked by mutableStateOf(false)
        var selection: SettingsCategory? = null
        val state = OpenNowUiState()
        compose.setContent {
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                Box(Modifier.verticalScroll(rememberScrollState())) {
                    SettingsNavigation(state, settingsCategories(unlocked), { selection = it }, {})
                }
            }
        }

        val context = compose.activity
        for (category in settingsCategories(false)) {
            compose.onNode(hasText(context.getString(category.titleRes)) and hasClickAction())
                .performScrollTo().performClick()
            compose.runOnIdle { assertEquals(category, selection) }
        }
        compose.onNodeWithText(context.getString(R.string.tv_pair_settings_title)).assertDoesNotExist()
        compose.onNodeWithText(context.getString(R.string.settings_category_updates)).assertDoesNotExist()
        assertEquals(SettingsCategory.General, settingsCategoryParent(SettingsCategory.Updates))
        assertEquals(2, settingsRouteDepth(SettingsCategory.Updates))
        val developer = compose.onNodeWithText(context.getString(R.string.settings_category_developer))
        developer.assertDoesNotExist()
        compose.runOnIdle { unlocked = true }
        developer.performScrollTo().assertIsDisplayed()
    }

    @Test fun signedInAccountHasItsOwnCardBeforeTheBannerAndGroups() {
        val state = OpenNowUiState(savedAccounts = listOf(SavedAccount("demo", "Test Player")))
        var selection: SettingsCategory? = null
        compose.setContent {
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                Box(Modifier.verticalScroll(rememberScrollState())) {
                    SettingsNavigation(state, settingsCategories(false), { selection = it }, {})
                }
            }
        }
        val context = compose.activity
        val account = compose.onNode(hasText("Test Player") and hasClickAction())
        val banner = compose.onNodeWithText(context.getString(R.string.settings_donation_banner))
        assertTrue(account.fetchSemanticsNode().boundsInRoot.bottom <= banner.fetchSemanticsNode().boundsInRoot.top)
        compose.onNodeWithText(context.getString(R.string.settings_category_account)).assertDoesNotExist()
        account.performClick()
        compose.runOnIdle { assertEquals(SettingsCategory.Account, selection) }
    }

    @Test fun groupedChoiceOpensFromValueAndCommitsOnce() {
        val selections = mutableListOf<String>()
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                CompositionLocalProvider(LocalControlSectionStyle provides controlSectionStyle().copy(grouped = true)) {
                    ControlSection("Quality") {
                        ChoiceRow("Preset", listOf("Low", "High"), "Low", description = "Video quality") {
                            selections.add(it)
                        }
                    }
                }
            }
        }
        compose.onNodeWithText("Low", useUnmergedTree = true).performTouchInput { click() }
        compose.onNodeWithText("High").performClick()
        compose.runOnIdle { assertEquals(listOf("High"), selections) }
    }

    @Test fun groupedHintKeepsClearanceInRegularAndCompactCards() {
        val spacing = mutableStateOf(8.dp)
        compose.setContent {
            OpenNowTheme(AppSettings().withInterfaceStyle(InterfaceStyle.LiquidGlass), false) {
                val style = controlSectionStyle().copy(grouped = true, itemSpacing = spacing.value)
                ControlSection("", modifier = Modifier.testTag("card"), style = style) {
                    SettingsSectionText("DLSS availability")
                }
            }
        }
        for (gap in listOf(8.dp, 4.dp)) {
            compose.runOnIdle { spacing.value = gap }
            val card = compose.onNodeWithTag("card").fetchSemanticsNode().boundsInRoot
            val text = compose.onNodeWithText("DLSS availability").fetchSemanticsNode().boundsInRoot
            val clearance = with(compose.density) { 12.dp.toPx() }
            assertEquals(clearance, text.top - card.top, 1f)
            assertEquals(clearance, card.bottom - text.bottom, 1f)
        }
    }

    @Test fun groupedRowsMeetAtDividersAndReachCardEdges() {
        val clicks = mutableListOf<String>()
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                val style = controlSectionStyle().copy(grouped = true, itemSpacing = 8.dp)
                ControlSection("", modifier = Modifier.testTag("group"), style = style) {
                    ControlNavigationRow("First", { clicks.add("first") })
                    ControlNavigationRow("Middle", { clicks.add("middle") }, indentLevel = 1)
                    ControlNavigationRow("Last", { clicks.add("last") }, value = "Subtitle")
                }
            }
        }
        val group = compose.onNodeWithTag("group")
        val card = group.fetchSemanticsNode().boundsInRoot
        var top = card.top
        for (label in listOf("First", "Middle", "Last")) {
            val row = compose.onNodeWithText(label).fetchSemanticsNode().boundsInRoot
            assertEquals(card.left, row.left, 0f)
            assertEquals(card.right, row.right, 0f)
            assertEquals(top, row.top, 0f)
            top = row.bottom
        }
        assertEquals(card.bottom, top, 0f)
        group.performTouchInput {
            click(Offset(center.x, 2f))
            click(Offset(2f, center.y))
            click(Offset(center.x, height - 2f))
        }
        compose.runOnIdle { assertEquals(listOf("first", "middle", "last"), clicks) }
    }

    @Test fun groupedDropdownUsesTheWholeRowAndMenuWidth() {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                CompositionLocalProvider(LocalControlSectionStyle provides controlSectionStyle().copy(grouped = true)) {
                    ControlSection("Quality") {
                        ChoiceRow("Resolution", listOf("Auto", "1920 × 1080 (16:9)"), "Auto") {}
                    }
                }
            }
        }
        val row = compose.onNodeWithText("Resolution").fetchSemanticsNode().boundsInRoot
        val bounds = compose.onRoot().fetchSemanticsNode().boundsInRoot
        assertEquals(bounds.width, row.width, 1f)
        compose.onRoot().performTouchInput { click(Offset(5f, row.center.y)) }
        fun option(label: String) = compose.onNode(hasText(label) and hasAnyAncestor(isPopup()))
        assertEquals(option("Auto").fetchSemanticsNode().size.width,
            option("1920 × 1080 (16:9)").fetchSemanticsNode().size.width)
    }

    @Test fun controllerOpensAtSelectedOptionSkipsDisabledAndCanCancelOrConfirm() {
        val choices = mutableListOf<String>()
        compose.setContent {
            val input = LocalInputModeManager.current
            SideEffect { input.requestInputMode(InputMode.Keyboard) }
            OpenNowTheme(AppSettings(), physicalControllerConnected = true) {
                CompositionLocalProvider(
                    LocalSettingsControllerNavigationEnabled provides true,
                    LocalControlSectionStyle provides controlSectionStyle().copy(grouped = true),
                ) {
                    ControlSection("Quality") {
                        ChoiceMenuRow("Preset", listOf(
                            ChoiceMenuOption("1", "Low"),
                            ChoiceMenuOption("2", "Medium"),
                            ChoiceMenuOption("3", "High", enabled = false),
                            ChoiceMenuOption("4", "Ultra"),
                        ), "Medium") { choices.add(it) }
                    }
                }
            }
        }
        val row = compose.onNodeWithText("Preset")
        row.performSemanticsAction(SemanticsActions.RequestFocus) { it() }
        fun option(label: String) = compose.onNode(hasText(label) and hasAnyAncestor(isPopup()))
        fun open() {
            row.assertIsFocused().performKeyInput { pressKey(Key.DirectionCenter) }
            option("Medium").assertIsFocused().performKeyInput { pressKey(Key.DirectionDown) }
            option("Ultra").assertIsFocused()
        }
        open()
        option("Ultra").performKeyInput { pressKey(Key.ButtonB) }
        compose.onNode(isPopup()).assertDoesNotExist()
        compose.runOnIdle { assertTrue(choices.isEmpty()) }
        open()
        option("Ultra").performKeyInput { pressKey(Key.ButtonA) }
        row.assertIsFocused()
        compose.runOnIdle { assertEquals(listOf("4"), choices) }
    }

    @Test fun controllerSliderAdjustsByOneStepAndReleasesVerticalFocus() {
        val values = mutableListOf<Float>()
        compose.setContent {
            val input = LocalInputModeManager.current
            SideEffect { input.requestInputMode(InputMode.Keyboard) }
            OpenNowTheme(AppSettings(), physicalControllerConnected = true) {
                CompositionLocalProvider(
                    LocalSettingsControllerNavigationEnabled provides true,
                    LocalControlSectionStyle provides controlSectionStyle().copy(grouped = true),
                ) {
                    ControlSection("Quality") {
                        NumberSlider("Frame rate", 60f, 30f, 120f, 5f, "FPS") { values.add(it) }
                        SettingSwitch("Next", false) {}
                    }
                }
            }
        }
        val slider = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsActions.SetProgress))
        slider.performSemanticsAction(SemanticsActions.RequestFocus) { it() }
        slider.performKeyInput { pressKey(Key.DirectionRight) }
        compose.onNodeWithText("65 FPS").assertIsDisplayed()
        slider.performKeyInput { pressKey(Key.DirectionLeft) }
        compose.onNodeWithText("60 FPS").assertIsDisplayed()
        slider.performKeyInput { pressKey(Key.DirectionDown) }
        slider.assertIsNotFocused()
        compose.runOnIdle { assertEquals(listOf(65f, 60f), values) }
    }

    @Test fun touchNavigationLeavesTimeForTheRippleAndHonorsReducedMotion() {
        var reduced by mutableStateOf(false)
        var keyboard = false
        var opens = 0
        // Compose's synthetic pointer events bypass the window's input-mode switch.
        // Make this independent of whether a controller test ran just before it.
        val touchMode = object : InputModeManager {
            override val inputMode get() = if (keyboard) InputMode.Keyboard else InputMode.Touch
            override fun requestInputMode(inputMode: InputMode) = inputMode == InputMode.Touch
        }
        compose.setContent {
            CompositionLocalProvider(LocalReduceMotion provides reduced, LocalInputModeManager provides touchMode) {
                val open = rememberSettingsSelection<Unit>(Unit) { opens++ }
                Box(Modifier.size(80.dp).testTag("route").clickable { open(Unit) })
            }
        }
        compose.mainClock.autoAdvance = false
        val route = compose.onNodeWithTag("route")
        route.performTouchInput { click() }
        compose.mainClock.advanceTimeBy(208)
        compose.runOnIdle { assertEquals(0, opens) }
        compose.mainClock.advanceTimeBy(64)
        compose.runOnIdle {
            assertEquals(1, opens)
            keyboard = true
        }
        route.performClick()
        compose.runOnIdle {
            assertEquals(2, opens)
            keyboard = false
            reduced = true
        }
        compose.mainClock.advanceTimeByFrame()
        route.performTouchInput { click() }
        compose.runOnIdle { assertEquals(3, opens) }
    }

    @Test fun increasingAndDecreasingSliderValuesEnterFromOppositeDirections() {
        var value by mutableStateOf(60)
        var reduced by mutableStateOf(false)
        compose.setContent {
            CompositionLocalProvider(LocalReduceForegroundMotion provides reduced) {
                SliderReadout(value.toFloat(), "$value FPS")
            }
        }
        fun top(text: String = (value % 10).toString()) =
            compose.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().positionInRoot.y
        val resting = top()
        compose.mainClock.autoAdvance = false
        compose.runOnIdle { value = 65 }
        compose.mainClock.advanceTimeBy(48)
        assertTrue(top() > resting)
        assertEquals(resting, top("6"), 1f)
        compose.mainClock.advanceTimeBy(180)
        assertEquals(resting, top(), 1f)
        compose.runOnIdle { value = 60 }
        compose.mainClock.advanceTimeBy(48)
        assertTrue(top() < resting)
        assertEquals(resting, top("6"), 1f)
        compose.mainClock.advanceTimeBy(180)
        compose.runOnIdle { reduced = true; value = 75 }
        compose.mainClock.advanceTimeBy(48)
        assertEquals(resting, top("75 FPS"), 1f)
    }

    @Test fun shortRailRevealsCurrentCategoryAndMovesSelection() {
        val state = OpenNowUiState()
        compose.setContent {
            var current by remember { mutableStateOf(SettingsCategory.About) }
            OpenNowTheme(state.settings, physicalControllerConnected = false) {
                Box(Modifier.size(180.dp, 230.dp)) {
                    SettingsNavigation(state, settingsCategories(false), { current = it }, {},
                        rail = true, active = current)
                }
            }
        }
        val context = compose.activity
        val about = compose.onNodeWithText(context.getString(R.string.settings_category_about))
        about.assertIsSelected().assertIsDisplayed()
        val stream = compose.onNodeWithText(context.getString(R.string.settings_category_stream))
        stream.performScrollTo().performClick().assertIsSelected()
        about.assertIsNotSelected()
    }
}
