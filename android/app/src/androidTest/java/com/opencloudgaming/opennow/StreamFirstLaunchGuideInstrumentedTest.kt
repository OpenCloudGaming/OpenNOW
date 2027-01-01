package com.opencloudgaming.opennow

import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.view.InputDevice
import android.view.KeyEvent
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performSemanticsAction
import org.junit.Rule
import org.junit.Test

class StreamFirstLaunchGuideInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun stickClicksOpenControlsFromGameplayAndTheControllerGuideOnlyOnce() {
        var step by mutableStateOf(StreamGuideStep.OpenControls)
        var opens = 0
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = true) {
                StreamFirstLaunchGuide(
                    step = step,
                    controlsOpen = step == StreamGuideStep.PressDone,
                    touchControlsEnabled = false,
                    controllerConnected = true,
                    streamMenuShortcut = DEFAULT_ANDROID_STREAM_MENU_SHORTCUT,
                    onOpenControls = {},
                    onSkip = {},
                )
            }
        }
        compose.onNodeWithText("L3 + R3", substring = true).assertIsDisplayed()
        val router = NativeStreamInputRouter
        fun click(key: Int, action: Int = KeyEvent.ACTION_DOWN, time: Long = 100L) =
            router.dispatchKey(KeyEvent(100L, time, action, key, 0, 0, 123456, 0, 0, InputDevice.SOURCE_GAMEPAD))
        val left = KeyEvent.KEYCODE_BUTTON_THUMBL
        val right = KeyEvent.KEYCODE_BUTTON_THUMBR
        compose.runOnIdle {
            try {
                router.setSystemMenuHandler {
                    opens++
                    step = StreamGuideStep.PressDone
                }
                router.setStreamUiActive(true, menuGuide = true)
                check(click(left))
                check(click(right, time = 150))
                check(click(left, KeyEvent.ACTION_UP))
                check(click(right, KeyEvent.ACTION_UP))
                check(opens == 1)
                // Other overlays keep ownership of controller input.
                check(!click(left))
                check(!click(right))
                check(opens == 1)
                router.setStreamUiActive(false)
                check(!click(right))
                check(!click(left, time = 500))
                check(opens == 1)
                check(!click(left, KeyEvent.ACTION_UP))
                check(!click(right, KeyEvent.ACTION_UP))
                check(!click(right))
                check(click(left, time = 150))
                check(opens == 2)
                router.setStreamUiActive(false)
                router.setStreamMenuShortcuts(sticks = false)
                check(!click(left))
                check(!click(right))
                check(opens == 2)
            } finally {
                router.setStreamMenuShortcuts()
                router.setSystemMenuHandler(null)
                router.setStreamUiActive(false)
            }
        }
        compose.onNodeWithText(compose.activity.getString(R.string.stream_guide_press_done)).assertIsDisplayed()
    }

    @Test fun tutorialSurvivesAnimatedEntranceAndOpeningControlsOnCompactLandscape() {
        compose.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        compose.waitUntil(10_000) {
            compose.activity.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        }
        var step by mutableStateOf(StreamGuideStep.OpenControls)
        var controlsOpen by mutableStateOf(false)
        var skipped = false
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Box(Modifier.fillMaxSize()) {
                    AnimatedLaunchOverlay {
                        StreamFirstLaunchGuide(
                            step = step,
                            controlsOpen = controlsOpen,
                            touchControlsEnabled = true,
                            controllerConnected = false,
                            streamMenuShortcut = DEFAULT_ANDROID_STREAM_MENU_SHORTCUT,
                            onOpenControls = { controlsOpen = true; step = StreamGuideStep.PressDone },
                            onSkip = { skipped = true },
                        )
                    }
                }
            }
        }
        compose.onNodeWithText("Open the stream menu").assertIsDisplayed()
        // Exercise the tutorial's composition transition independently of scroll hit testing.
        compose.onNodeWithText("Open controls").performSemanticsAction(SemanticsActions.OnClick) { it() }
        compose.onNodeWithText(compose.activity.getString(R.string.stream_guide_press_done)).assertIsDisplayed()
        compose.onNodeWithText(compose.activity.getString(R.string.action_skip))
            .performSemanticsAction(SemanticsActions.OnClick) { it() }
        compose.runOnIdle { check(skipped) }
    }
}
