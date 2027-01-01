package com.opencloudgaming.opennow

import android.content.pm.ActivityInfo
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.test.espresso.Espresso.closeSoftKeyboard
import org.junit.Assert.*
import org.junit.Before
import org.junit.Rule
import org.junit.Test

/** Exercises the shared app-settings/stream flow in a compact landscape window. */
class OnScreenControlsSettingsInstrumentedTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Before fun landscape() {
        compose.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        compose.waitUntil(10_000) {
            compose.activity.resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE
        }
    }

    @Test fun gameLayoutsCanBeCreatedSwitchedAndDeletedInStreamSettings() {
        var settings by mutableStateOf(AppSettings())
        val gameKey = "gfn:test"
        compose.setContent {
            val layouts = settings.gameTouchLayouts[gameKey] ?: GameTouchLayouts()
            val active = settings.touchSettingsFor(layouts.selected)
            OpenNowTheme(settings, physicalControllerConnected = false) {
                OnScreenControlsSettings(
                    touch = active,
                    stream = settings.stream,
                    onTouchMouseSensitivityChange = {},
                    presets = emptyList(),
                    gyroscopeAvailable = false,
                    onChange = {},
                    onPresetsChange = {}, onPresetImport = {},
                    onBack = {},
                    livePreview = true,
                    gameLayouts = {
                        GameTouchLayoutPicker(
                            gameTitle = "Test game",
                            layouts = layouts,
                            onSelect = { settings = settings.selectGameTouchLayout(gameKey, it) },
                            onCreate = { settings = settings.createGameTouchLayout(gameKey, it) },
                            onDelete = { settings = settings.deleteGameTouchLayout(gameKey, it) },
                        )
                    },
                )
            }
        }

        val inDialog = hasAnyAncestor(isDialog())
        fun openLayouts() = compose.onNode(hasText("Touch layouts") and !inDialog).performClick()
        fun option(label: String) = compose.onNode(hasText(label) and inDialog)
        fun create(name: String) {
            openLayouts()
            option("New layout").performClick()
            compose.onNode(hasSetTextAction() and inDialog).performTextInput(name)
            option("Save").performClick()
        }

        create("Racing")
        create("Menus")
        openLayouts()
        option("Menus").assertIsSelected()
        option("Racing").performClick()
        openLayouts()
        option("Racing").assertIsSelected()
        option("Default layout").performClick()
        openLayouts()
        option("Default layout").assertIsSelected()
        option("Menus").performClick()
        openLayouts()
        option("Delete selected layout").performClick()
        option("Delete").performClick()
        option("Default layout").assertIsSelected()
        option("Menus").assertDoesNotExist()
    }

    @Test fun gameLayoutPickerImportsSharedControlsIntoTheOpenGame() {
        val gameKey = "gfn:open-game"
        val code = GameTouchLayout("exported", "Shared HUD",
            AndroidTouchSettings(keyboardModeEnabled = true, opacity = 0.5f)).shareCode().text
        var settings by mutableStateOf(AppSettings())
        compose.setContent {
            OpenNowTheme(settings, physicalControllerConnected = false) {
                GameTouchLayoutPicker(
                    gameTitle = "Open game",
                    layouts = settings.gameTouchLayouts[gameKey] ?: GameTouchLayouts(),
                    onSelect = {},
                    onCreate = {},
                    onDelete = {},
                    onAdd = { name, controls -> settings = settings.addGameTouchLayout(gameKey, name, controls) },
                    hudBase = settings.androidTouch,
                )
            }
        }
        compose.onNodeWithText("Touch layouts").performClick()
        compose.onNodeWithText("Import layout").performClick()
        compose.onNode(hasSetTextAction() and hasAnyAncestor(isDialog())).performTextInput(code)
        compose.onNode(hasText("Preview") and hasClickAction()).performClick()
        compose.waitUntil(5000) { compose.onAllNodesWithTag("preset-preview").fetchSemanticsNodes().isNotEmpty() }
        compose.runOnIdle { assertTrue(settings.gameTouchLayouts.isEmpty()) }
        compose.onNode(hasText("Import") and hasClickAction()).performClick()
        compose.onNodeWithText("Import anyway").performClick()
        compose.runOnIdle {
            val selected = settings.gameTouchLayouts.getValue(gameKey).selected!!
            assertEquals("Shared HUD", selected.name)
            assertEquals(0.5f, selected.controls.opacity)
            assertTrue(settings.touchSettingsFor(selected).keyboardModeEnabled)
        }
    }

    @Test fun gameLayoutPickerOnlyOffersHudGenerationWhenSupported() {
        var supported = false
        var checks = 0
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                GameTouchLayoutPicker(
                    gameTitle = "Test game",
                    layouts = GameTouchLayouts(),
                    onSelect = {},
                    onCreate = {},
                    onDelete = {},
                    onAdd = { _, _ -> },
                    hudBase = AndroidTouchSettings(),
                    checkHudSupport = {
                        checks += 1
                        supported
                    },
                )
            }
        }

        val generate = compose.onNodeWithText("Generate HUD with AI")
        compose.onNodeWithText("Touch layouts").performClick()
        compose.runOnIdle { assertEquals(1, checks) }
        generate.assertDoesNotExist()
        compose.onNodeWithText("Import layout").assertIsDisplayed()
        compose.onNodeWithText("New layout").assertIsDisplayed()
        compose.onNodeWithText("Close").performClick()

        compose.runOnIdle { supported = true }
        compose.onNodeWithText("Touch layouts").performClick()
        generate.assertIsEnabled().performClick()
        compose.onNodeWithText("Choose screenshot").assertIsDisplayed()
    }

    private fun show(
        initial: AndroidTouchSettings = AndroidTouchSettings(),
        fontScale: Float = 1f,
        spaceTheme: Boolean = false,
        onChange: (AndroidTouchSettings) -> Unit = {},
        onModeChange: ((Boolean) -> Unit)? = null,
        visible: Boolean? = null,
        onVisibilityChange: ((Boolean) -> Unit)? = null,
        onEdit: (() -> Unit)? = null,
        layoutDirection: LayoutDirection? = null,
    ) {
        var stream by mutableStateOf(StreamSettings())
        var touch by mutableStateOf(initial)
        var effectiveVisible by mutableStateOf(visible)
        compose.setContent {
            val density = LocalDensity.current
            CompositionLocalProvider(
                LocalDensity provides Density(density.density, fontScale),
                LocalLayoutDirection provides (layoutDirection ?: LocalLayoutDirection.current),
            ) {
                OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                    SpaceUiTheme(enabled = spaceTheme) {
                        androidx.compose.material3.Surface(Modifier.fillMaxSize()) {
                            OnScreenControlsSettings(
                                touch = touch, stream = stream,
                                onTouchMouseSensitivityChange = { stream = stream.copy(touchMouseSensitivity = it) },
                                presets = emptyList(), gyroscopeAvailable = false,
                                onChange = { touch = it; onChange(it) }, onPresetsChange = {}, onPresetImport = {}, onBack = {},
                                controlsVisible = effectiveVisible ?: touch.enabled,
                                onVisibilityChange = { enabled ->
                                    if (visible != null) effectiveVisible = enabled
                                    if (onVisibilityChange != null) onVisibilityChange(enabled)
                                    else touch = touch.copy(enabled = enabled)
                                },
                                onModeChange = { enabled ->
                                    touch = touch.copy(keyboardModeEnabled = enabled)
                                    onModeChange?.invoke(enabled)
                                },
                                onEditLayout = onEdit,
                                modifier = Modifier.fillMaxSize(),
                            )
                        }
                    }
                }
            }
        }
    }

    private fun capture(name: String) {
        val bitmap = compose.onRoot().captureToImage().asAndroidBitmap()
        val folder = androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)!!
        java.io.FileOutputStream(java.io.File(folder, name)).use {
            bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
        }
    }

    @Test fun bothControlTypesAreDiscoverableWithoutOpeningAdvancedSettings() {
        show()
        compose.onNodeWithText("Gamepad buttons").assertIsDisplayed()
        compose.onNodeWithText("Keyboard & mouse buttons").assertIsDisplayed()
        capture("on-screen-controls.png")
        compose.onNodeWithText("Keyboard & mouse buttons").performClick()
        compose.onNodeWithText("Add button").assertIsDisplayed()
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("WASD movement stick"))
        compose.onNodeWithText("WASD movement stick").assertIsDisplayed()
    }

    @Test fun portraitEditorSeparatesSticksAndLetsYouResizeThemByTapping() {
        compose.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        compose.waitUntil(10_000) {
            compose.activity.resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_PORTRAIT
        }
        val saves = mutableListOf<AndroidTouchSettings>()
        show(onChange = saves::add)
        compose.onNodeWithText("Move buttons on screen").performClick()
        fun group(label: String) = compose.onNode(SemanticsMatcher(label) {
            it.config.getOrNull(androidx.compose.ui.semantics.SemanticsActions.OnClick)?.label == label
        })
        val left = group("Left stick size")
        val right = group("Right stick size")
        val dpad = group("D-pad size")
        val initialBounds = left.fetchSemanticsNode().boundsInRoot
        assertTrue(initialBounds.right < right.fetchSemanticsNode().boundsInRoot.left)
        assertTrue(dpad.fetchSemanticsNode().boundsInRoot.bottom < initialBounds.top)
        left.performClick()
        compose.onNodeWithText("Left stick size").assertIsDisplayed()
        compose.onNode(SemanticsMatcher.keyIsDefined(androidx.compose.ui.semantics.SemanticsActions.SetProgress))
            .performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.SetProgress) { it(0.8f) }
        compose.onAllNodesWithText("Save").onLast().performClick()
        assertTrue(left.fetchSemanticsNode().boundsInRoot.width < initialBounds.width)
        compose.runOnIdle { assertTrue(saves.isEmpty()) }
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle { assertEquals(0.8f, saves.single().leftStickScale, 0.01f) }
    }

    @Test fun controllerLockOnlyChangesBackgroundMouseRouting() {
        val initial = AndroidTouchSettings(mousePad = true, mouseDirectClick = true)
        var saved = initial
        show(initial = initial, onChange = { saved = it })
        compose.onNodeWithText("Gamepad buttons").performClick()
        val lock = compose.onNodeWithText("Controller lock")
        lock.performScrollTo().performClick()
        compose.runOnIdle { assertEquals(initial.copy(mouseWithTouchController = false), saved) }
        lock.performClick()
        compose.runOnIdle { assertEquals(initial, saved) }
    }

    @Test fun inactiveModePreviewsTheRightLayoutAndScaleCanBeUndone() {
        val saved = mutableListOf<AndroidTouchSettings>()
        var openedLive = false
        show(initial = AndroidTouchSettings(keyboardModeEnabled = true),
            onChange = saved::add, onEdit = { openedLive = true })
        compose.onNodeWithText("Gamepad buttons").performClick()
        compose.onNodeWithText("Move buttons on screen").performScrollTo().performClick()
        compose.onNodeWithText("A", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithContentDescription("Size & position").performClick()
        val slider = compose.onNode(SemanticsMatcher("Layout scale") {
            it.config.getOrNull(SemanticsProperties.ProgressBarRangeInfo)?.range == 0.6f..1.4f
        })
        slider.performTouchInput { swipe(center, Offset(width * 0.2f, center.y), 400) }
        compose.onNodeWithText("100%").assertDoesNotExist()
        compose.onNodeWithContentDescription("Undo").performClick()
        compose.onNodeWithText("100%").assertIsDisplayed()
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle {
            assertFalse(openedLive)
            assertTrue(saved.single().keyboardModeEnabled)
            assertEquals(1f, saved.single().scale, 0f)
        }
    }

    @Test fun visualEditorSupportsUndoCancelAndSavingWithoutActivatingThePreview() {
        val initial = AndroidTouchSettings(enabled = false)
        val saves = mutableListOf<AndroidTouchSettings>()
        show(initial = initial, onChange = saves::add)
        compose.onNodeWithText("Keyboard & mouse buttons").performClick()
        val edit = compose.onNodeWithText("Move buttons on screen")
        edit.performScrollTo().performClick()
        val button = compose.onNode(hasText("LMB") and hasAnyAncestor(isDialog()), useUnmergedTree = true)
        fun centerX() = button.fetchSemanticsNode().boundsInRoot.center.x
        fun move() = button.performTouchInput { swipe(center, center - Offset(120f, 40f), 400) }
        val x = centerX()
        move()
        assertTrue(centerX() < x - 40f)
        compose.onNodeWithContentDescription("Undo").performClick()
        assertEquals(x, centerX(), 1f)
        move()
        compose.onNodeWithContentDescription("Cancel").performClick()
        compose.runOnIdle { assertTrue(saves.isEmpty()) }
        edit.performClick()
        assertEquals(x, centerX(), 1f)
        move()
        compose.onNodeWithText("Save").performClick()
        compose.runOnIdle {
            val saved = saves.single()
            assertFalse(saved.enabled)
            assertFalse(saved.keyboardModeEnabled)
            assertNotEquals(initial.offsets, saved.offsets)
        }
    }

    @Test fun browsingAndCustomizingKeyboardControlsDoesNotSelectThem() {
        var saved = AndroidTouchSettings()
        val selections = mutableListOf<Boolean>()
        show(onChange = { saved = it }, onModeChange = selections::add)
        compose.onNodeWithText("Keyboard & mouse buttons").performClick()
        compose.runOnIdle { assertTrue(selections.isEmpty()) }
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("WASD movement stick"))
        compose.onNodeWithText("WASD movement stick").performClick()
        compose.runOnIdle {
            assertFalse(saved.keyboardModeEnabled)
            assertTrue(selections.isEmpty())
        }
        compose.onNodeWithContentDescription("Back").performClick()
        compose.onNodeWithText("Gamepad buttons").performScrollTo().performClick()
        compose.onNodeWithText("Use this layout").performScrollTo().assertIsEnabled()
        compose.runOnIdle { assertTrue(selections.isEmpty()) }
    }

    @Test fun aimZoneBehaviourCanBeChangedWithoutSwitchingInputMode() {
        var saved = AndroidTouchSettings(aimMode = TouchAimMode.LockZone)
        show(initial = saved, onChange = { saved = it })
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Sticks & motion aiming"))
        compose.onNodeWithText("Sticks & motion aiming").performClick()
        compose.onNodeWithText("Aim Zone behaviour").performScrollTo().performClick()
        compose.onNodeWithText("Swipe").performClick()
        compose.runOnIdle {
            assertEquals(AimZoneBehaviour.Swipe, saved.aimZoneBehaviour)
            assertEquals(TouchAimMode.LockZone, saved.aimMode)
            assertFalse(saved.keyboardModeEnabled)
        }
    }

    @Test fun browsingGamepadControlsPreservesAnExplicitKeyboardChoice() {
        val selections = mutableListOf<Boolean>()
        show(initial = AndroidTouchSettings(keyboardModeEnabled = true), onModeChange = selections::add)
        compose.onNodeWithText("Gamepad buttons").performClick()
        compose.runOnIdle { assertTrue(selections.isEmpty()) }
        compose.onNodeWithContentDescription("Back").performClick()
        compose.onNodeWithText("Keyboard & mouse buttons").performClick()
        compose.onNodeWithText("Use this layout").assertIsEnabled()
        compose.runOnIdle { assertTrue(selections.isEmpty()) }
        // Reapplying a saved choice must still reach the host if native touch is currently active.
        compose.onNodeWithText("Use this layout").performClick()
        compose.runOnIdle { assertEquals(listOf(true), selections) }
    }

    @Test fun keyboardMouseSensitivitySliderIsReachableAndAdjustable() {
        show()
        compose.onNodeWithText("Keyboard & mouse buttons").performClick()
        compose.onNodeWithText("Touch cursor sensitivity").performScrollTo().assertIsDisplayed()
        compose.onNode(SemanticsMatcher.keyIsDefined(androidx.compose.ui.semantics.SemanticsProperties.ProgressBarRangeInfo)).performScrollTo()
            .performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.SetProgress) { it(2.5f) }
        compose.onNodeWithText("2.50×").assertIsDisplayed()
    }

    @Test fun rtlHorizontalPositionSliderFollowsPhysicalScreenDirection() {
        var saved = AndroidTouchSettings()
        show(initial = saved, layoutDirection = LayoutDirection.Rtl, onChange = { saved = it })
        val sizing = compose.activity.getString(R.string.controls_sizing)
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(sizing))
        compose.onNodeWithText(sizing).performClick()
        val positions = compose.onAllNodes(SemanticsMatcher("horizontal position slider") { node ->
            node.config.getOrNull(SemanticsProperties.ProgressBarRangeInfo)?.range == -220f..220f
        })
        positions[0].performScrollTo().performTouchInput {
            swipe(center, Offset(width * 0.75f, center.y), 400)
        }
        compose.runOnIdle { assertTrue(saved.leftOffsetXDp > 0f) }
    }

    @Test fun keyboardMouseButtonDragIsDisabledByDefaultAndCanBeEnabled() {
        var saved = AndroidTouchSettings(keyboardModeEnabled = true)
        show(initial = saved, onChange = { saved = it })
        compose.onNodeWithText("Keyboard & mouse buttons").performClick()
        val label = "Disable aiming on mouse button drags"
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(label))
        val toggle = compose.onNode(isToggleable() and hasAnySibling(hasText(label)), useUnmergedTree = true)

        toggle.assertIsOn().performClick()
        toggle.assertIsOff()
        compose.runOnIdle {
            assertTrue(saved.mouseButtonDragEnabled)
            assertTrue(saved.keyboardModeEnabled)
        }
        toggle.performClick().assertIsOn()
        compose.runOnIdle { assertFalse(saved.mouseButtonDragEnabled) }
    }

    @Test fun keyboardButtonCanBeAddedResizedAndRemovedFromSettingsWithLargeText() {
        var saved = AndroidTouchSettings()
        show(fontScale = 1.5f, onChange = { saved = it })
        compose.onNodeWithText("Keyboard & mouse buttons").performScrollTo().performClick()
        compose.onNodeWithText("Use this layout").performClick()
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Add button"))
        compose.onNodeWithText("Add button").performClick()
        compose.onNode(hasSetTextAction()).performTextInput("space")
        closeSoftKeyboard()
        compose.onNodeWithText("Space", substring = false).performClick()
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Space", substring = false))
        compose.onNodeWithText("Space", substring = false).performClick()
        compose.onNodeWithContentDescription("Button size").performScrollTo()
            .performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.SetProgress) { it(1.5f) }
        compose.onNodeWithText("Save", substring = false).assertIsDisplayed().performClick()
        val added = saved.keyboardButtons.single { it.actionId == "space" }
        assertTrue(saved.keyboardModeEnabled)
        assertEquals(1.5f, saved.buttonAppearances.getValue(added.appearanceKey()).sizeScale, 0f)
        compose.onNodeWithText("Space", substring = false).performClick()
        compose.onNodeWithText("Remove button").performScrollTo().performClick()
        compose.runOnIdle {
            assertFalse(saved.keyboardButtons.any { it.id == added.id })
            assertFalse(saved.buttonAppearances.containsKey(added.appearanceKey()))
            assertEquals(AndroidTouchSettings().offsets, saved.offsets)
        }
    }

    @Test fun liveVisibilityAndModeUseHostCallbacksAndLayoutEditingRemainsReachable() {
        var visibility: Boolean? = null
        var mode: Boolean? = null
        var edited = false
        // Persisted enabled can differ from effective visibility after physical-controller suppression.
        show(visible = false, onVisibilityChange = { visibility = it }, onModeChange = { mode = it }, onEdit = { edited = true })
        compose.onNodeWithText("Show on-screen controls").performClick()
        compose.runOnIdle { assertEquals(true, visibility) }
        compose.onNodeWithText("Keyboard & mouse buttons").performClick()
        compose.runOnIdle { assertNull(mode) }
        compose.onNodeWithText("Use this layout").performClick()
        compose.runOnIdle { assertEquals(true, mode) }
        compose.onNodeWithText("Move buttons on screen").performScrollTo().performClick()
        compose.runOnIdle { assertTrue(edited) }
        compose.onNodeWithContentDescription("Back").performClick()
        compose.onNodeWithText("Gamepad buttons").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(true, mode) }
        compose.onNodeWithText("Use this layout").performClick()
        compose.runOnIdle { assertEquals(false, mode) }
        compose.onNodeWithText("Visible controls").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Programmable buttons").performScrollTo().assertIsDisplayed()
    }
    @Test fun compactStreamMenuKeepsControlsAudioAndStatusBarVisible() {
        var settings by mutableStateOf(AppSettings())
        var screenshotBusy by mutableStateOf(false)
        var controllerMouseEmulation by mutableStateOf(false)
        val layoutSelections = mutableListOf<Boolean>()
        compose.setContent {
            OpenNowTheme(AppSettings(), physicalControllerConnected = false) {
                androidx.compose.foundation.layout.Box(Modifier.fillMaxSize(), contentAlignment = androidx.compose.ui.Alignment.Center) {
                    StreamControlsPanel(
                        gameTitle = "Test game",
                        status = null,
                        settings = settings,
                        tvProfile = false,
                        touchControlsVisible = settings.androidTouch.enabled,
                        builtInGameTouchSupported = false,
                        nativeTouchActive = false,
                        keyboardOverlayActive = settings.androidTouch.keyboardModeEnabled,
                        gyroscopeAvailable = false,
                        controllerMouseAssistEnabled = false,
                        controllerMouseEmulationEnabled = controllerMouseEmulation,
                        showSessionTimer = true,
                        sessionTimerLimit = smartSessionLimitFor(null, "FREE", "NVIDIA"),
                        sessionStartedAtMs = 0L,
                        sessionNowMs = 0L,
                        audioMuted = false,
                        microphoneRequested = false,
                        microphonePermissionGranted = false,
                        microphoneEnabled = false,
                        statsVisible = false,
                        statusBarDragging = false,
                        receivedBitrateKbps = null,
                        capture = StreamCaptureActions(
                            recordingPhase = null, screenshotEnabled = !screenshotBusy, screenshotBusy = screenshotBusy,
                            onScreenshot = { screenshotBusy = true }, onRecordingToggle = {},
                        ),
                        touchLayoutEditing = false,
                        bugReportSubmission = BugReportSubmissionState(),
                        bugReportVersionCheck = AndroidBugReportVersionCheckState(),
                        update = AndroidUpdateState(),
                        bugReportPreflightProvider = { error("Not used by this test") },
                        onAudioToggle = { },
                        onMicrophoneToggle = { },
                        onStatsToggle = { },
                        onStatusBarDraggingToggle = { },
                        onStatsStyleCycle = { },
                        onStatsPositionCycle = { },
                        onStatusBarItemChange = { _, _ -> },
                        onStatsBackgroundEnabledChange = { _ -> },
                        onStatsBackgroundOpacityChange = { _ -> },
                        onVibrationToggle = { },
                        onTouchLayoutEditingToggle = { },
                        onKeyboardOpen = { },
                        onEsc = { },
                        onEnter = { },
                        onBackspace = { },
                        onSteamMenuOpen = { },
                        onControllerMouseAssistToggle = { },
                        onControllerMouseEmulationToggle = { },
                        onExit = { },
                        onKeyboardModeToggle = { enabled -> layoutSelections += enabled },
                        onTouchControlsToggle = { },
                        onMousePadToggle = { },
                        onMouseDirectClickToggle = { },
                        onSharpeningToggle = { },
                        onSharpeningAmountChange = { _ -> },
                        onMaxBitrateChange = { _ -> },
                        onStretchToFitToggle = { },
                        onMouseSensitivityChange = { _ -> },
                        onTouchMouseSensitivityChange = { value -> settings = settings.copy(stream = settings.stream.copy(touchMouseSensitivity = value)) },
                        onMouseScrollSensitivityChange = { _ -> },
                        onPhysicalStickDeadZoneChange = { _ -> },
                        onTouchSettingsChange = { settings = settings.copy(androidTouch = it) },
                        onTouchPresetsChange = { _ -> },
                        onPresetImport = {},
                        onBugReportSubmit = { _, _, _, _, _ -> },
                        onBugReportReset = { },
                        onBugReportVersionCheck = { },
                        onOpenUpdate = { },
                        onButtonTone = { },
                        onClose = {},
                    )
                }
            }
        }
        compose.onNodeWithText("Screenshot").assertIsDisplayed().performClick()
        compose.onNodeWithText("Saving screenshot…").assertIsNotEnabled()
        compose.runOnIdle { screenshotBusy = false }
        capture("stream-controls.png")
        compose.onNodeWithText("On-screen controls").assertIsDisplayed()
        compose.onNodeWithText("Audio").assertIsDisplayed()
        compose.onNodeWithText("Status bar").assertIsDisplayed()
        fun scrollToRow(label: String): SemanticsNodeInteraction {
            compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(label))
            return compose.onNodeWithText(label)
        }
        scrollToRow("Full gamepad mouse mode").assertIsDisplayed().performClick()
        compose.onNodeWithText("Enable Mouse Mode").assertIsDisplayed()
        compose.onNodeWithText("Back").performClick()
        scrollToRow("More controls").performClick()
        scrollToRow("Stretch to fit").assertIsDisplayed()
        scrollToRow("Fewer controls").performClick()
        compose.runOnIdle { controllerMouseEmulation = true }
        scrollToRow("On-screen controls").performClick()
        compose.onNodeWithText("Keyboard & mouse buttons").assertIsDisplayed().performClick()
        compose.onNodeWithText("Add button").assertIsDisplayed()
        scrollToRow("Disable aiming on mouse button drags").performClick()
        compose.runOnIdle { assertTrue(settings.androidTouch.mouseButtonDragEnabled) }
        compose.onNodeWithContentDescription("Back").performClick()
        compose.onNodeWithText("Gamepad buttons").performScrollTo().performClick()
        compose.onNodeWithText("Selected").assertDoesNotExist()
        compose.onNodeWithText("Use this layout").assertIsEnabled().performClick()
        compose.runOnIdle { assertEquals(listOf(false), layoutSelections) }
        compose.runOnIdle { controllerMouseEmulation = false }
        compose.onNodeWithText("Selected").assertIsDisplayed()
    }

    @Test fun streamRowTextKeepsReadableContrastUnderALightHostTheme() {
        compose.setContent {
            MaterialTheme {
                CompositionLocalProvider(
                    com.opencloudgaming.opennow.ui.controls.LocalControlRowStyle provides
                        com.opencloudgaming.opennow.ui.controls.ControlRowStyle.stream(),
                ) {
                    androidx.compose.material3.Surface(color = com.opencloudgaming.opennow.ui.theme.OpenNowPalette.PanelOverVideo) {
                        com.opencloudgaming.opennow.ui.controls.ControlNavigationRow("On-screen controls", {})
                    }
                }
            }
        }
        val pixels = compose.onNodeWithText("On-screen controls").captureToImage().toPixelMap()
        var lightest = 0f
        var darkest = 1f
        for (y in 0 until pixels.height) for (x in 0 until pixels.width) {
            val luminance = pixels[x, y].luminance()
            lightest = maxOf(lightest, luminance)
            darkest = minOf(darkest, luminance)
        }
        val contrast = (lightest + 0.05f) / (darkest + 0.05f)
        assertTrue("Stream label contrast was $contrast:1", contrast >= 4.5f)
    }

    private fun assertReadableText(text: String) {
        val pixels = compose.onNodeWithText(text, substring = false).captureToImage().toPixelMap()
        var lightest = 0f
        var darkest = 1f
        for (y in 0 until pixels.height) for (x in 0 until pixels.width) {
            val luminance = pixels[x, y].luminance()
            lightest = maxOf(lightest, luminance)
            darkest = minOf(darkest, luminance)
        }
        val contrast = (lightest + 0.05f) / (darkest + 0.05f)
        assertTrue("Text '$text' contrast was $contrast:1", contrast >= 4.5f)
    }

    @Test fun headerAndHelpRemainReadableWhenTheHostContentColorIsBlack() {
        var touch by mutableStateOf(AndroidTouchSettings())
        compose.setContent {
            OpenNowTheme(AppSettings(dynamicColor = false), physicalControllerConnected = false) {
                // MaterialTheme alone does not provide LocalContentColor. Reproduce the app's
                // background-only host, which used to leave header/help text black on dark.
                CompositionLocalProvider(LocalContentColor provides Color.Black) {
                    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
                        OnScreenControlsSettings(
                            touch = touch, stream = StreamSettings(),
                            onTouchMouseSensitivityChange = {}, presets = emptyList(),
                            gyroscopeAvailable = false, onChange = { touch = it },
                            onPresetsChange = {}, onPresetImport = {}, onBack = {},
                        )
                    }
                }
            }
        }
        assertReadableText("On-screen controls")
        assertReadableText("Gamepad, keyboard & mouse buttons, layouts and appearance")
        compose.onNodeWithText("Keyboard & mouse buttons").performScrollTo().performClick()
        assertReadableText("Keyboard & mouse buttons")
        assertReadableText("Add any keyboard key or mouse button. Tap a button below to change its size, style or remove it.")
        capture("on-screen-controls-keyboard.png")
    }

    @Test fun spaceThemeKeepsModeChoicesAndCustomizationReachable() {
        show(spaceTheme = true)
        compose.onNodeWithText("Keyboard & mouse buttons").performScrollTo().assertIsDisplayed()
        assertReadableText("Gamepad buttons")
        capture("on-screen-controls-space.png")
        // Search through the lazy list so prefetched, unplaced rows are scrolled into view.
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Appearance"))
        compose.onNodeWithText("Appearance").assertIsDisplayed().performClick()
        compose.onNodeWithText("Customize buttons").performScrollTo().assertIsDisplayed()
        compose.onNodeWithContentDescription("Back").performClick()
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Presets and themes"))
        compose.onNodeWithText("Presets and themes").assertIsDisplayed().performClick()
        compose.onNodeWithText("Save current controls").performScrollTo().assertIsDisplayed()
    }

    @Test fun settingsPagesAnimateInBothDirectionsAndHonorReducedMotion() {
        var destination by mutableStateOf(0)
        var reduceMotion by mutableStateOf(false)
        compose.mainClock.autoAdvance = false
        compose.setContent {
            MaterialTheme {
                Box(Modifier.fillMaxSize()) {
                    SettingsRouteContent(destination, reduceMotion, depth = { it }) {
                        Text("Page $it", Modifier.testTag("destination"))
                    }
                }
            }
        }
        compose.mainClock.advanceTimeByFrame()
        fun position() = compose.onNodeWithTag("destination").fetchSemanticsNode().positionInRoot.x
        val rest = position()
        compose.runOnIdle { destination = 1 }
        compose.mainClock.advanceTimeBy(32)
        assertTrue("Forward navigation should slide in from the right", position() > rest)
        compose.mainClock.advanceTimeBy(500)
        assertEquals(rest, position(), 0.5f)
        compose.runOnIdle { destination = 0 }
        compose.mainClock.advanceTimeBy(32)
        assertTrue("Back navigation should slide in from the left", position() < rest)
        compose.mainClock.advanceTimeBy(500)
        compose.runOnIdle { reduceMotion = true; destination = 2 }
        compose.mainClock.advanceTimeByFrame()
        assertEquals("Reduced motion should place the page immediately", rest, position(), 0.5f)
        compose.onNodeWithText("Page 2").assertIsDisplayed()
        compose.mainClock.autoAdvance = true
    }

    @Test fun portraitSettingsKeepLargeTextAndCustomizationReachable() {
        compose.activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        compose.waitUntil(10_000) {
            compose.activity.resources.configuration.orientation == android.content.res.Configuration.ORIENTATION_PORTRAIT
        }
        show(fontScale = 1.5f)
        compose.onNodeWithText("On-screen controls").assertIsDisplayed()
        compose.onNodeWithText("Keyboard & mouse buttons").performScrollTo().assertIsDisplayed()
        capture("on-screen-controls-portrait.png")
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Presets and themes"))
        compose.onNodeWithText("Presets and themes").assertIsDisplayed().performClick()
        compose.onNodeWithText("Save current controls").performScrollTo().assertIsDisplayed()
    }

}
