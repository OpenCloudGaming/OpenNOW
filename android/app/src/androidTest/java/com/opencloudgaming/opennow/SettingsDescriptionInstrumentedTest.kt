package com.opencloudgaming.opennow

import android.widget.ScrollView
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.espresso.Espresso.onView
import androidx.test.espresso.Espresso.pressBack
import androidx.test.espresso.action.ViewActions.click as clickView
import androidx.test.espresso.action.ViewActions.swipeUp
import androidx.test.espresso.assertion.ViewAssertions.matches
import androidx.test.espresso.matcher.RootMatchers.isDialog as isNativeDialog
import androidx.test.espresso.matcher.ViewMatchers.hasDescendant
import androidx.test.espresso.matcher.ViewMatchers.isAssignableFrom
import androidx.test.espresso.matcher.ViewMatchers.isDisplayed
import androidx.test.espresso.matcher.ViewMatchers.withId
import androidx.test.espresso.matcher.ViewMatchers.withText
import org.hamcrest.Matchers.allOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class SettingsDescriptionInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()
    private var changes = 0
    private val longHelp = (1..60).joinToString("\n") { "Slider help line $it" }

    private fun show(
        space: Boolean = false,
        choiceLabel: Int = R.string.settings_video_output,
        choiceDescription: Int = R.string.settings_video_output_desc,
    ) {
        compose.setContent {
            val inputMode = LocalInputModeManager.current
            SideEffect { inputMode.requestInputMode(InputMode.Keyboard) }
            OpenNowTheme(AppSettings(), physicalControllerConnected = true) {
                SpaceUiTheme(enabled = space) {
                    CompositionLocalProvider(LocalSettingsControllerNavigationEnabled provides true) {
                        Column {
                            SettingSwitch("Test setting", checked = false, description = "Switch help") { changes++ }
                            ChoiceRow(
                                stringResource(choiceLabel), listOf("One", "Two"), "One",
                                description = stringResource(choiceDescription),
                            ) {}
                            NumberSlider(
                                "Test slider", value = 5f, min = 0f, max = 10f, step = 1f, description = longHelp,
                            ) { changes++ }
                        }
                    }
                }
            }
        }
    }

    private fun holdRowThenClick() {
        val row = compose.onNode(hasText("Test setting") and hasClickAction())
        row.performSemanticsAction(SemanticsActions.RequestFocus) { it() }
        row.assertIsFocused()
        row.performKeyInput { keyDown(Key.DirectionCenter) }
        compose.mainClock.advanceTimeBy(1_000)
        assertDialog(title = "Test setting", message = "Switch help")
        row.performKeyInput { keyUp(Key.DirectionCenter) }
        pressBack()
        val activity = compose.activity
        compose.waitUntil(5_000) { compose.runOnUiThread { activity.hasWindowFocus() } }
        row.assertIsFocused()
        compose.runOnIdle { assertEquals(0, changes) }
        row.performKeyInput { pressKey(Key.DirectionCenter) }
        compose.runOnIdle { assertEquals(1, changes) }
    }

    @Test fun defaultLauncherHoldShowsHelpWithoutToggling() {
        show()
        holdRowThenClick()
    }

    @Test fun spaceLauncherHoldShowsHelpWithoutToggling() {
        show(space = true)
        holdRowThenClick()
    }

    @Test fun focusedHelpIconReceivesControllerActivation() {
        show()
        val help = compose.onAllNodesWithContentDescription("Show description")[0]
        help.performSemanticsAction(SemanticsActions.RequestFocus) { it() }
        help.assertIsFocused()
        help.performKeyInput { pressKey(Key.DirectionCenter) }
        assertDialog(title = "Test setting", message = "Switch help")
        compose.runOnIdle { assertEquals(0, changes) }
    }

    @Test fun focusedChoiceHelpDoesNotOpenSelector() {
        show()
        val help = compose.onAllNodesWithContentDescription("Show description")[1]
        help.performSemanticsAction(SemanticsActions.RequestFocus) { it() }
        help.assertIsFocused()
        help.performKeyInput { pressKey(Key.DirectionCenter) }
        assertDialog(
            title = compose.activity.getString(R.string.settings_video_output),
            message = compose.activity.getString(R.string.settings_video_output_desc),
        )
        pressBack()
        help.assertIsFocused()
        compose.onNodeWithText("Two").assertDoesNotExist()
    }

    @Test fun longDescriptionScrollsInNativeDialog() {
        show()
        compose.onAllNodesWithContentDescription("Show description")[2].performTouchInput { click() }
        assertDialog(title = "Test slider", message = longHelp)

        val scroll = onView(allOf(isAssignableFrom(ScrollView::class.java), hasDescendant(withText(longHelp))))
            .inRoot(isNativeDialog())
        scroll.check { view, error ->
            if (error != null) throw error
            assertTrue(view.canScrollVertically(1))
        }
        scroll.perform(swipeUp()).check { view, error ->
            if (error != null) throw error
            assertTrue(view.scrollY > 0)
        }
        onView(withId(android.R.id.button1)).inRoot(isNativeDialog()).check(matches(isDisplayed()))
        compose.runOnIdle { assertEquals(0, changes) }
    }

    @Test fun codecHelpShowsEntireDescription() {
        show(choiceLabel = R.string.settings_codec, choiceDescription = R.string.settings_stream_codec_help)
        compose.onAllNodesWithContentDescription("Show description")[1].performTouchInput { click() }
        assertDialog(
            title = compose.activity.getString(R.string.settings_codec),
            message = compose.activity.getString(R.string.settings_stream_codec_help),
        )
        onView(withId(android.R.id.button1)).inRoot(isNativeDialog()).perform(clickView())
        compose.onNodeWithText(compose.activity.getString(R.string.settings_codec)).assertIsDisplayed()
    }

    private fun assertDialog(title: String, message: String) {
        onView(withText(title)).inRoot(isNativeDialog()).check(matches(isDisplayed()))
        onView(allOf(withId(android.R.id.message), withText(message)))
            .inRoot(isNativeDialog()).check(matches(isDisplayed()))
    }
}
