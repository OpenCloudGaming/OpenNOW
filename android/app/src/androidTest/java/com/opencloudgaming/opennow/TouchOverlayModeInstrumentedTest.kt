package com.opencloudgaming.opennow

import android.app.Dialog
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.view.KeyEvent
import android.view.ViewConfiguration
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.swipe
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.io.File
import java.util.Locale

class TouchOverlayModeInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun freshInstallRendersGamepadAndKeyboardRequiresExplicitSelection() {
        compose.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        compose.waitUntil(10_000) {
            compose.activity.resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE
        }
        var touch by mutableStateOf(loadAndroidSettings(null, playStoreRelease = false).androidTouch)
        var direction by mutableStateOf(LayoutDirection.Ltr)
        compose.setContent {
            val client = remember {
                WebRtcRuntime.ensureInitialized(compose.activity)
                NativeStreamClient(compose.activity, lowLatencyGameAudio = false, onState = {}, onError = {})
            }
            DisposableEffect(client) { onDispose { client.release() } }
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                CompositionLocalProvider(LocalLayoutDirection provides direction) {
                    Box(Modifier.fillMaxSize().background(Color.Black)) {
                        TouchOverlay(
                            client = client,
                            mouseOutput = remember(client) { NativeTouchMouseOutput(client) },
                            touch = touch,
                            onButtonTone = {},
                            layoutEditing = false,
                            onSaveAllOffsets = {},
                            onButtonEdit = { },
                        )
                    }
                }
            }
        }

        fun assertGamepad() {
            listOf("A", "B", "X", "Y", "LS", "RS").forEach {
                compose.onNodeWithText(it, substring = false).assertIsDisplayed()
            }
            compose.onNodeWithText("WASD").assertDoesNotExist()
            compose.onNodeWithText("LMB").assertDoesNotExist()
        }
        assertGamepad()
        val xPosition = buttonCenter("X")
        val bPosition = buttonCenter("B")
        assertTrue(xPosition.x < bPosition.x)
        compose.runOnIdle { direction = LayoutDirection.Rtl }
        assertGamepad()
        assertEquals(xPosition, buttonCenter("X"))
        assertEquals(bPosition, buttonCenter("B"))
        val screenshot = compose.onRoot().captureToImage().asAndroidBitmap()
        val output = File(compose.activity.getExternalFilesDir(null), "default-gamepad-overlay.png")
        output.outputStream().use { screenshot.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }

        compose.runOnIdle { touch = touch.copy(keyboardModeEnabled = true) }
        compose.onNodeWithText("WASD").assertIsDisplayed()
        compose.onNodeWithText("LMB").assertIsDisplayed()
        compose.onNodeWithText("A", substring = false).assertDoesNotExist()

        compose.runOnIdle { touch = touch.copy(keyboardModeEnabled = false) }
        assertGamepad()
    }

    @Test fun hidingTheControllerOnlyHidesItsDrawingAndPreservesHeldAndNewPresses() {
        val input = RecordingInput()
        var hidden by mutableStateOf(false)
        var editing by mutableStateOf(false)
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                Box(Modifier.fillMaxSize().background(Color.Magenta)) {
                    TouchOverlay(
                        client = input,
                        mouseOutput = input,
                        touch = AndroidTouchSettings(),
                        onButtonTone = {},
                        layoutEditing = editing,
                        onSaveAllOffsets = {},
                        onButtonEdit = { },
                        controlsHidden = hidden,
                    )
                }
            }
        }

        val button = compose.onNodeWithText("A")
        val position = button.fetchSemanticsNode().boundsInRoot.center
        fun buttonHasVisiblePixels(): Boolean {
            val screenshot = compose.onRoot().captureToImage().asAndroidBitmap()
            return screenshot.getPixel(position.x.toInt(), position.y.toInt()) != android.graphics.Color.MAGENTA
        }
        assertTrue(buttonHasVisiblePixels())
        button.performTouchInput { down(center) }
        compose.runOnIdle {
            assertEquals(listOf("gamepad4096:true"), input.calls)
            hidden = true
        }
        assertFalse(buttonHasVisiblePixels())
        compose.runOnIdle { assertEquals(listOf("gamepad4096:true"), input.calls) }
        button.performTouchInput { up() }
        button.performTouchInput { click() }
        compose.runOnIdle {
            assertEquals(
                listOf("gamepad4096:true", "gamepad4096:false", "gamepad4096:true", "gamepad4096:false"),
                input.calls,
            )
            editing = true
        }
        assertTrue(buttonHasVisiblePixels())
        compose.runOnIdle { editing = false }
        assertFalse(buttonHasVisiblePixels())
        compose.runOnIdle { hidden = false }
        assertTrue(buttonHasVisiblePixels())
    }

    @Test fun mouseButtonDragsWhileWasdIsHeldByAnotherFinger() {
        val input = RecordingInput()
        showKeyboardOverlay(input, AndroidTouchSettings(mouseButtonDragEnabled = true))
        val button = buttonCenter("LMB")
        val wasdLabel = compose.onNodeWithText("WASD").fetchSemanticsNode().boundsInRoot
        val slop = ViewConfiguration.get(compose.activity).scaledTouchSlop

        compose.onRoot().performTouchInput {
            val stickCenter = Offset(wasdLabel.center.x, wasdLabel.bottom + 64.dp.toPx())
            down(0, stickCenter)
            moveTo(0, stickCenter - Offset(0f, 35.dp.toPx()))
            down(1, button)
            val drag = button - Offset(slop + 80f, 0f)
            moveTo(1, drag)
            moveTo(1, drag - Offset(3f, 2f), delayMillis = 1)
            up(1)
            up(0)
        }

        compose.runOnIdle {
            assertEquals(
                listOf("W:true", "mouse1:true", "move:-160,0", "move:-6,-4", "mouse1:false", "W:false"),
                input.calls,
            )
        }
    }

    @Test fun individualButtonsCanEnableOrDisableDragAiming() {
        val input = RecordingInput()
        val touch = AndroidTouchSettings(mouseButtonDragEnabled = true)
            .withButtonAppearance("keyboard_f", TouchButtonAppearance(aimOnDrag = true))
            .withButtonAppearance("keyboard_lmb", TouchButtonAppearance(aimOnDrag = false))
        showKeyboardOverlay(input, touch)
        val key = buttonCenter("F")
        val mouse = buttonCenter("LMB")
        val slop = ViewConfiguration.get(compose.activity).scaledTouchSlop

        compose.onRoot().performTouchInput {
            down(key)
            moveTo(key - Offset(slop + 20f, 0f))
            up()
            down(mouse)
            moveTo(mouse - Offset(slop + 20f, 0f))
            up()
        }

        compose.runOnIdle {
            assertEquals(listOf("F:true", "move:-40,0", "F:false", "mouse1:true", "mouse1:false"), input.calls)
        }
    }

    @Test fun gamepadButtonCanSendMouseAimWhileHeld() {
        val input = RecordingInput()
        val touch = AndroidTouchSettings().withButtonAppearance("A", TouchButtonAppearance(aimOnDrag = true))
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                TouchOverlay(input, input, touch, {}, false, {}, {})
            }
        }
        val button = buttonCenter("A")
        val slop = ViewConfiguration.get(compose.activity).scaledTouchSlop
        compose.onRoot().performTouchInput {
            down(button)
            moveTo(button - Offset(slop + 20f, 0f))
            up()
        }

        compose.runOnIdle {
            assertEquals(listOf("gamepad4096:true", "move:-40,0", "gamepad4096:false"), input.calls)
        }
    }

    @Test fun cancellingAMouseButtonDragReleasesItAndAllowsAnotherPress() {
        val input = RecordingInput()
        showKeyboardOverlay(input, AndroidTouchSettings(mouseButtonDragEnabled = true))
        val button = buttonCenter("RMB")
        val slop = ViewConfiguration.get(compose.activity).scaledTouchSlop

        compose.onRoot().performTouchInput {
            down(button)
            moveTo(button - Offset(slop + 10f, 0f))
            moveTo(button - Offset(slop + 12f, 2f), delayMillis = 1)
            cancel()
            click(button)
        }

        compose.runOnIdle {
            assertEquals(
                listOf("mouse3:true", "move:-20,0", "mouse3:false", "mouse3:true", "mouse3:false"),
                input.calls,
            )
        }
    }

    @Test fun focusLossReleasesLatchedMouseInputAndNewTouchesWorkWhenFocusReturns() {
        val input = RecordingInput()
        val touch = AndroidTouchSettings().withButtonAppearance("keyboard_lmb", TouchButtonAppearance(toggle = true))
        showKeyboardOverlay(input, touch)
        val button = compose.onNodeWithText("LMB")
        button.performTouchInput { click() }
        compose.runOnIdle { assertEquals(listOf("mouse1:true"), input.calls) }

        val dialog = compose.runOnIdle {
            Dialog(compose.activity).apply { show() }
        }
        try {
            compose.waitUntil(5_000) { !compose.activity.hasWindowFocus() }
            compose.runOnIdle {
                assertEquals(Lifecycle.State.RESUMED, compose.activity.lifecycle.currentState)
                assertEquals(listOf("mouse1:true", "mouse1:false"), input.calls)
            }
        } finally {
            compose.runOnIdle { dialog.dismiss() }
        }

        compose.waitUntil(5_000) { compose.activity.hasWindowFocus() }
        button.performTouchInput { click() }
        button.performTouchInput { click() }
        compose.runOnIdle {
            assertEquals(listOf("mouse1:true", "mouse1:false", "mouse1:true", "mouse1:false"), input.calls)
        }
    }

    @Test fun middleButtonSeparatesClicksFromWheelSwipes() {
        val input = RecordingInput()
        showKeyboardOverlay(input)
        val middle = buttonCenter("MMB")
        val step = input.settings.mouseScrollSensitivity.toFloat()
        compose.onRoot().performTouchInput {
            down(middle)
            up()
            down(middle)
            moveTo(middle - Offset(0f, step * 2))
            moveTo(middle)
            up()
            down(middle)
            cancel()
        }
        compose.runOnIdle {
            assertEquals(listOf("mouse2:true", "mouse2:false", "wheel:240", "wheel:-240"), input.calls)
        }
    }

    @Test fun middleButtonHoldReleasesOnCancellation() {
        val input = RecordingInput()
        showKeyboardOverlay(input)
        val middle = buttonCenter("MMB")
        compose.onRoot().performTouchInput { down(middle) }
        compose.mainClock.advanceTimeBy(250)
        compose.runOnIdle { assertEquals(listOf("mouse2:true"), input.calls) }
        compose.onRoot().performTouchInput { cancel() }
        compose.runOnIdle { assertEquals(listOf("mouse2:true", "mouse2:false"), input.calls) }
    }

    @Test fun tildeReleasesGraveBeforeShift() {
        val input = RecordingInput()
        showKeyboardOverlay(input, AndroidTouchSettings(keyboardButtons = listOf(newKeyboardOverlayButton("symbol_tilde")!!)))
        val key = buttonCenter("~")
        compose.onRoot().performTouchInput {
            down(key)
            up()
        }
        compose.runOnIdle {
            assertEquals(listOf("SHIFT_LEFT:true", "GRAVE:true", "GRAVE:false", "SHIFT_LEFT:false"), input.calls)
        }
    }

    @Test fun mouseButtonsPressAndReleaseWithoutDragAimingByDefault() {
        val input = RecordingInput()
        showKeyboardOverlay(input)
        val left = buttonCenter("LMB")
        val right = buttonCenter("RMB")

        compose.onRoot().performTouchInput {
            down(left)
            moveTo(left - Offset(80f, 10f))
            up()
            down(right)
            moveTo(right - Offset(80f, 10f))
            up()
        }

        compose.runOnIdle {
            assertEquals(listOf("mouse1:true", "mouse1:false", "mouse3:true", "mouse3:false"), input.calls)
        }
    }

    @Test fun tapsAndHoldsIgnoreFingerJitterEvenWhenMouseButtonDragAimingIsEnabled() {
        val input = RecordingInput()
        showKeyboardOverlay(input, AndroidTouchSettings(mouseButtonDragEnabled = true))
        val left = buttonCenter("LMB")
        val right = buttonCenter("RMB")
        val jitter = ViewConfiguration.get(compose.activity).scaledTouchSlop * 0.4f

        compose.onRoot().performTouchInput {
            down(left)
            moveTo(left + Offset(jitter, 0f))
            up()
            down(right)
            moveTo(right + Offset(-jitter, jitter), delayMillis = 500L)
            moveTo(right + Offset(jitter, -jitter))
            up()
        }

        compose.runOnIdle {
            assertEquals(listOf("mouse1:true", "mouse1:false", "mouse3:true", "mouse3:false"), input.calls)
        }
    }

    @Test fun switchingKeyboardPresetsRestoresRenderedButtonPositions() {
        compose.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        compose.waitUntil(10_000) {
            compose.activity.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        }
        val input = RecordingInput()
        val f1 = KeyboardOverlayButton("endfield_f1", "function_f1", layoutIndex = 7)
        val f2 = KeyboardOverlayButton("endfield_f2", "function_f2", layoutIndex = 8)
        val otherF1 = KeyboardOverlayButton("wuthering_f1", "function_f1", layoutIndex = 7)
        val endfield = newTouchPreset("Endfield", AndroidTouchSettings(keyboardButtons = listOf(f1, f2))
            .withOffset("${f1.positionKey()}_landscape", -190f, -100f)
            .withOffset("${f2.positionKey()}_landscape", -120f, -100f))
        val wuthering = newTouchPreset("Wuthering Waves", AndroidTouchSettings(keyboardButtons = listOf(otherF1))
            .withOffset("${otherF1.positionKey()}_landscape", -50f, -100f))
        var touch by mutableStateOf(endfield.controls.copy(keyboardModeEnabled = true))
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                TouchOverlay(
                    client = input,
                    mouseOutput = input,
                    touch = touch,
                    layoutEditing = false,
                    onButtonTone = {},
                    onSaveAllOffsets = {},
                    onButtonEdit = { },
                )
            }
        }

        val f1Center = buttonCenter("F1")
        val f2Center = buttonCenter("F2")
        assertTrue(f1Center.x < f2Center.x)

        compose.runOnIdle { touch = touch.applyingTouchPreset(wuthering) }
        compose.onNodeWithText("F2").assertDoesNotExist()
        assertTrue(buttonCenter("F1").x > f2Center.x)

        compose.runOnIdle { touch = touch.applyingTouchPreset(endfield) }
        assertEquals(f1Center, buttonCenter("F1"))
        assertEquals(f2Center, buttonCenter("F2"))
    }

    @Test fun editingASavedLayoutKeepsPendingDragsWhenOtherControlsChange() {
        val input = RecordingInput()
        val gameKey = "gfn:test"
        var settings by mutableStateOf(AppSettings(androidTouch = AndroidTouchSettings(keyboardModeEnabled = true))
            .createGameTouchLayout(gameKey, "Custom"))
        val layoutId = settings.gameTouchLayouts.getValue(gameKey).selected!!.id
        var editing by mutableStateOf(true)
        compose.setContent {
            val layout = settings.gameTouchLayouts.getValue(gameKey).selected
            OpenNowTheme(settings, physicalControllerConnected = false) {
                TouchOverlay(
                    client = input,
                    mouseOutput = input,
                    touch = settings.touchSettingsFor(layout),
                    layoutEditing = editing,
                    onButtonTone = {},
                    onSaveAllOffsets = { offsets ->
                        settings = settings.updateTouchLayout(gameKey, layoutId) { it.copy(offsets = it.offsets + offsets) }
                    },
                    onButtonEdit = { },
                )
            }
        }

        val before = buttonCenter("LMB")
        compose.onRoot().performTouchInput { swipe(before, before - Offset(100f, 40f), 500) }
        val moved = buttonCenter("LMB")
        assertTrue(moved.x < before.x - 40f)
        compose.runOnIdle {
            settings = settings.updateTouchLayout(gameKey, layoutId) { it.withOffset("face_landscape", 4f, 5f) }
            editing = false
        }
        assertEquals(moved.x, buttonCenter("LMB").x, 1f)
        compose.runOnIdle { settings = settings.selectGameTouchLayout(gameKey, null) }
        assertEquals(before.x, buttonCenter("LMB").x, 1f)
        compose.runOnIdle { settings = settings.selectGameTouchLayout(gameKey, layoutId) }
        assertEquals(moved.x, buttonCenter("LMB").x, 1f)
    }

    @Test fun rtlKeyboardEditorKeepsNewButtonsOnScreenAndDragsInPhysicalScreenDirections() {
        compose.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        compose.waitUntil(10_000) {
            compose.activity.resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE
        }
        val input = RecordingInput()
        var touch by mutableStateOf(AndroidTouchSettings(keyboardModeEnabled = true)
            .withKeyboardButtonRemoved(DEFAULT_KEYBOARD_MMB_ID))
        var direction by mutableStateOf(LayoutDirection.Rtl)
        var editing by mutableStateOf(true)
        val arabic = compose.activity.createConfigurationContext(Configuration(compose.activity.resources.configuration).apply {
            setLocale(Locale.forLanguageTag("ar"))
        }).resources
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                CompositionLocalProvider(
                    LocalLayoutDirection provides direction,
                    LocalResources provides if (direction == LayoutDirection.Rtl) arabic else compose.activity.resources,
                ) {
                    TouchOverlay(
                        client = input,
                        mouseOutput = input,
                        touch = touch,
                        layoutEditing = editing,
                        onButtonTone = {},
                        onSaveAllOffsets = { touch = touch.copy(offsets = touch.offsets + it) },
                        onButtonEdit = { },
                        onKeyboardButtonAdd = { action ->
                            touch = touch.withKeyboardButtonAdded(checkNotNull(newKeyboardOverlayButton(action)))
                        },
                    )
                }
            }
        }

        compose.onNodeWithText(arabic.getString(R.string.keyboard_overlay_add_button)).performClick()
        val search = compose.onNodeWithText(arabic.getString(R.string.keyboard_overlay_search)).assertIsDisplayed()
        val pickerOption = compose.onNodeWithText("Mouse middle button").assertIsDisplayed()
        assertTrue(search.fetchSemanticsNode().boundsInRoot.center.x > pickerOption.fetchSemanticsNode().boundsInRoot.center.x)
        pickerOption.performClick()
        val newButton = compose.onNodeWithText("MMB")
        val root = compose.onRoot().fetchSemanticsNode().boundsInRoot
        fun assertButtonInsideViewport() {
            val button = newButton.assertIsDisplayed().fetchSemanticsNode()
            val bounds = Rect(button.positionInRoot, Size(button.size.width.toFloat(), button.size.height.toFloat()))
            assertTrue("Button is outside $root: $bounds", root.contains(bounds.topLeft) &&
                bounds.right <= root.right && bounds.bottom <= root.bottom)
        }
        assertButtonInsideViewport()
        assertTrue(buttonCenter("WASD").x < root.center.x)

        fun dragButtonTo(destination: Offset) {
            val start = buttonCenter("MMB") - root.topLeft
            compose.onRoot().performTouchInput { swipe(start, destination, 600) }
            assertButtonInsideViewport()
        }
        val initialX = buttonCenter("MMB").x
        dragButtonTo(Offset(1f, 1f))
        val leftX = buttonCenter("MMB").x
        assertTrue(leftX < initialX - root.width * 0.1f)
        dragButtonTo(Offset(root.width - 1f, root.height - 1f))
        val savedX = buttonCenter("MMB").x
        assertTrue(savedX > initialX)

        compose.runOnIdle { editing = false }
        assertEquals(savedX, buttonCenter("MMB").x, 1f)
        compose.runOnIdle { input.calls.clear() }
        newButton.performTouchInput { click() }
        compose.mainClock.advanceTimeBy(100) // Include the 60 ms synthesized middle click.
        compose.runOnIdle { assertEquals(listOf("mouse2:true", "mouse2:false"), input.calls) }
        compose.runOnIdle { direction = LayoutDirection.Ltr }
        assertEquals(savedX, buttonCenter("MMB").x, 1f)
    }

    @Test fun shiftScrollSendsOneNotchBetweenModifierEvents() {
        val input = RecordingInput()
        val button = KeyboardOverlayButton("combo", "chord:mouse_wheel_up,shift_left")
        showKeyboardOverlay(input, AndroidTouchSettings(keyboardButtons = listOf(button)))
        compose.onNodeWithText("↑+⇧").performTouchInput { click() }
        compose.runOnIdle { assertEquals(listOf("SHIFT_LEFT:true", "wheel:120", "SHIFT_LEFT:false"), input.calls) }
    }

    @Test fun sprintHoldsAfterLiftAndReleasesOnSidewaysMovement() {
        val input = RecordingInput()
        showKeyboardOverlay(input, AndroidTouchSettings(keyboardSprintLock = true))
        val stick = compose.onNodeWithTag("gamepad-stick-WASD")
        stick.performTouchInput {
            down(center)
            moveTo(Offset(center.x, height * 0.05f))
            up()
        }
        compose.runOnIdle { assertEquals(listOf("SHIFT_LEFT:true", "W:true"), input.calls) }
        stick.performTouchInput {
            down(center)
            moveTo(Offset(width * 0.95f, center.y))
            up()
        }
        compose.runOnIdle {
            assertEquals(listOf("SHIFT_LEFT:false", "W:false", "D:true", "D:false"), input.calls.drop(2))
        }
    }

    @Test fun disablingInputReleasesLatchedSprint() {
        val input = RecordingInput()
        var enabled by mutableStateOf(true)
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                TouchOverlay(input, input, AndroidTouchSettings(keyboardModeEnabled = true, keyboardSprintLock = true),
                    {}, false, {}, {}, inputEnabled = enabled)
            }
        }
        compose.onNodeWithTag("gamepad-stick-WASD").performTouchInput {
            down(center)
            moveTo(Offset(center.x, height * 0.05f))
            up()
        }
        compose.runOnIdle { enabled = false }
        compose.runOnIdle {
            assertEquals(listOf("SHIFT_LEFT:true", "W:true", "SHIFT_LEFT:false", "W:false"), input.calls)
        }
    }

    @Test fun compactWheelSelectsTwelfthKey() {
        val input = RecordingInput()
        val id = keyboardProgramId(true, ('a'..'l').map { "letter_$it" })
        val button = KeyboardOverlayButton("compact", id)
        showKeyboardOverlay(input, AndroidTouchSettings(keyboardButtons = listOf(button))
            .withButtonAppearance(button.appearanceKey(), TouchButtonAppearance(icon = "Shoot", sizeScale = 0.1f)))
        compose.onNodeWithContentDescription(keyboardProgram(id)!!.label).performTouchInput {
            down(center)
            moveTo(center + Offset(-30f, -52f))
            up()
        }
        compose.waitUntil(2000) { input.calls.size >= 2 }
        compose.runOnIdle { assertEquals(listOf("L:true", "L:false"), input.calls) }
    }

    @Test fun wheelCommitsOnlyFinalDirectionAndCancelsAtCenter() {
        val input = RecordingInput()
        val button = KeyboardOverlayButton("radial", "wheel:letter_x,letter_y,letter_z,ctrl_left")
        showKeyboardOverlay(input, AndroidTouchSettings(keyboardButtons = listOf(button)))
        val wheel = compose.onNodeWithContentDescription("✥ X · Y · Z · CTRL")
        wheel.performTouchInput {
            down(center)
            moveTo(Offset(center.x, height * 0.1f))
            moveTo(center)
            up()
        }
        compose.runOnIdle { assertTrue(input.calls.isEmpty()) }
        wheel.performTouchInput {
            down(center)
            moveTo(Offset(center.x, height * 0.1f))
            moveTo(Offset(width * 0.9f, center.y))
            up()
        }
        compose.waitUntil(2000) { input.calls.size >= 2 }
        compose.runOnIdle { assertEquals(listOf("Y:true", "Y:false"), input.calls) }
    }

    private fun buttonCenter(label: String): Offset =
        compose.onNodeWithText(label).fetchSemanticsNode().boundsInRoot.center

    private fun showKeyboardOverlay(input: RecordingInput, touch: AndroidTouchSettings = AndroidTouchSettings()) {
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                TouchOverlay(
                    client = input,
                    mouseOutput = input,
                    touch = touch.copy(keyboardModeEnabled = true),
                    onButtonTone = {},
                    layoutEditing = false,
                    onSaveAllOffsets = {},
                    onButtonEdit = { },
                )
            }
        }
    }

    @Test fun defaultGamepadSupportsBothSticksAndRepeatedButtonPressesTogether() {
        compose.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        compose.waitUntil(10_000) {
            compose.activity.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        }
        val input = RecordingInput()
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                TouchOverlay(input, input, AndroidTouchSettings(enabled = true), {}, false, {}, {})
            }
        }
        val left = compose.onNodeWithTag("gamepad-stick-L").fetchSemanticsNode().boundsInRoot
        val right = compose.onNodeWithTag("gamepad-stick-R").fetchSemanticsNode().boundsInRoot
        val button = buttonCenter("A")
        compose.onRoot().performTouchInput {
            down(0, left.center)
            moveTo(0, left.center - Offset(0f, left.height / 4))
            down(1, right.center)
            moveTo(1, right.center + Offset(right.width / 4, 0f))
            down(2, button)
        }
        compose.runOnIdle {
            assertTrue(input.movement.y < 0f)
            assertTrue(input.camera.first > 0f)
            assertEquals(listOf("gamepad4096:true"), input.calls)
        }
        compose.onRoot().performTouchInput {
            up(2)
            up(1)
            down(1, button)
            moveTo(0, left.center + Offset(left.width / 4, 0f))
            up(1)
        }
        compose.runOnIdle {
            assertTrue(input.movement.x > 0f)
            assertEquals(0f to 0f, input.camera)
            assertEquals(List(2) { listOf("gamepad4096:true", "gamepad4096:false") }.flatten(), input.calls)
        }
        compose.onRoot().performTouchInput { up(0) }
        compose.runOnIdle { assertEquals(Offset.Zero, input.movement) }
    }

    @Test fun continuousAimZoneKeepsTurningUntilRelease() {
        val input = RecordingInput()
        compose.setContent {
            LockZoneAimSurface("test-zone", input, 1f, 0.05f, 1f, AimZoneBehaviour.Continuous, Modifier.fillMaxSize())
        }
        compose.onRoot().performTouchInput {
            down(center)
            moveTo(center + Offset(50f, 0f))
        }
        compose.mainClock.advanceTimeBy(200)
        compose.runOnIdle { assertTrue(input.camera.first > 0f) }
        compose.onRoot().performTouchInput {
            moveTo(center + Offset(30f, 0f))
        }
        compose.runOnIdle { assertTrue(input.camera.first > 0f) }
        compose.onRoot().performTouchInput { up() }
        compose.runOnIdle { assertEquals(0f to 0f, input.camera) }
    }

    @Test fun aimZoneStopsWhileHeldAndResumesInReverse() {
        val input = RecordingInput()
        compose.setContent {
            LockZoneAimSurface("test-zone", input, 1f, 0.05f, 1f, AimZoneBehaviour.Swipe, Modifier.fillMaxSize())
        }
        compose.onRoot().performTouchInput {
            down(center)
            moveTo(center + Offset(24f, 0f), 16L)
        }
        compose.waitUntil(2000) { input.cameraSamples.lastOrNull() == (0f to 0f) }
        compose.runOnIdle { assertTrue(input.cameraSamples.any { it.first > 0f }) }
        compose.onRoot().performTouchInput {
            moveTo(center + Offset(8f, 0f), 16L)
            up()
        }
        compose.runOnIdle {
            assertTrue(input.cameraSamples.any { it.first < 0f })
            assertEquals(0f to 0f, input.camera)
        }
    }

    @Test fun cameraCalibrationScalesAxesSeparatelyAndReleasesToNeutral() {
        val output = RecordingInput()
        val input = CalibratedTouchInput(output, horizontal = 2f, vertical = .5f)
        input.setVirtualRightStick(-.8f, .8f)
        assertEquals(-1f to .4f, output.camera)
        input.setVirtualRightStick(0f, 0f)
        assertEquals(0f to 0f, output.camera)
    }

    private class RecordingInput : TouchOverlayInput, TouchMouseOutput {
        val cameraSamples = java.util.concurrent.CopyOnWriteArrayList<Pair<Float, Float>>()
        var camera = 0f to 0f
        override val settings = StreamSettings(touchMouseSensitivity = 2f)
        val calls = mutableListOf<String>()
        private val mouseButtons = MouseButtonPressSources()

        override fun setVirtualKeyboardKeyFromSource(keyCode: Int, sourceId: String, pressed: Boolean) {
            calls += "${KeyEvent.keyCodeToString(keyCode).removePrefix("KEYCODE_")}:$pressed"
        }

        override fun setVirtualMouseButtonFromSource(button: Int, sourceId: String, pressed: Boolean): Boolean =
            mouseButtons.update(button, sourceId, pressed) { down ->
                calls += "mouse$button:$down"
                true
            }

        override fun sendRawMouseMove(dx: Int, dy: Int): Boolean {
            calls += "move:$dx,$dy"
            return true
        }

        override fun setVirtualButton(buttonMask: Int, pressed: Boolean) {
            if (buttonMask == 0x1000) calls += "gamepad$buttonMask:$pressed"
        }
        override fun setVirtualTrigger(left: Boolean, pressed: Boolean) = Unit
        var movement = Offset.Zero
        override fun setVirtualLeftStick(x: Float, y: Float) { movement = Offset(x, y) }
        override fun setVirtualRightStick(x: Float, y: Float) { camera = x to y; cameraSamples.add(camera) }
        override fun setVirtualButtonFromSource(buttonMask: Int, sourceId: String, pressed: Boolean) = Unit
        override fun setVirtualTriggerFromSource(left: Boolean, sourceId: String, pressed: Boolean) = Unit
        override fun setVirtualLeftStickFromSource(sourceId: String, x: Float, y: Float) = Unit
        override fun setTouchMouseButton(pressed: Boolean): Boolean = error("Unexpected touchpad click")
        override fun setDirectClickMouseButton(pressed: Boolean): Boolean = error("Unexpected direct click")
        override fun sendDirectClickMousePosition(position: AbsoluteMousePosition): Boolean = error("Unexpected absolute motion")
        override fun sendDirectClickMouseClick(position: AbsoluteMousePosition) = error("Unexpected direct click")
        override fun sendTouchMouseClick() = error("Unexpected touchpad click")
        override fun sendTouchMouseRightClick() = error("Unexpected touchpad right click")
        override fun sendTouchMouseWheel(delta: Int) { calls += "wheel:$delta" }
    }
}
