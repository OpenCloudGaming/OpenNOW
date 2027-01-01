package com.opencloudgaming.opennow

import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.annotation.StringRes
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.SportsEsports
import androidx.compose.material.icons.outlined.Keyboard
import androidx.compose.material.icons.outlined.Palette
import androidx.compose.material.icons.outlined.Dashboard
import androidx.compose.material.icons.outlined.OpenWith
import androidx.compose.material.icons.outlined.ControlCamera
import com.opencloudgaming.opennow.ui.theme.LocalReduceMotion
import com.opencloudgaming.opennow.ui.theme.OpenNowMotion
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import kotlinx.coroutines.delay
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.*

private val LocalTouchSettingsLivePreview = staticCompositionLocalOf { false }

private enum class TouchSettingsPage(@StringRes val title: Int) {
    Home(R.string.controls_title),
    Gamepad(R.string.controls_gamepad),
    Keyboard(R.string.controls_keyboard),
    Visibility(R.string.settings_touch_visible_controls),
    ExtraButtons(R.string.settings_touch_extra_buttons),
    Appearance(R.string.controls_appearance),
    Sizing(R.string.controls_sizing),
    Sticks(R.string.controls_sticks),
    Presets(R.string.touch_presets_themes),
    SavePreset(R.string.touch_preset_save_current),
    Examples(R.string.touch_preset_examples),
    Community(R.string.touch_community),
}

/** One owner for the settings and live-stream customization flows. The host owns persistence
 * and live input-mode transitions; this screen never creates a stream client or sends input. */
@Composable
internal fun OnScreenControlsSettings(
    touch: AndroidTouchSettings,
    stream: StreamSettings,
    onTouchMouseSensitivityChange: (Float) -> Unit,
    presets: List<TouchControlPreset>,
    gyroscopeAvailable: Boolean,
    onChange: (AndroidTouchSettings) -> Unit,
    onPresetsChange: (List<TouchControlPreset>) -> Unit,
    onBack: () -> Unit,
    onPresetImport: (TouchControlPreset) -> Unit,
    modifier: Modifier = Modifier,
    livePreview: Boolean = false,
    controlsVisible: Boolean = touch.enabled,
    gamepadLayoutActive: Boolean = !touch.keyboardModeEnabled,
    gamepadOnly: Boolean = false,
    onVisibilityChange: (Boolean) -> Unit = { onChange(touch.copy(enabled = it)) },
    onModeChange: (Boolean) -> Unit = { onChange(touch.copy(keyboardModeEnabled = it)) },
    onEditLayout: (() -> Unit)? = null,
    gameLayouts: (@Composable () -> Unit)? = null,
    headerActions: @Composable RowScope.() -> Unit = {},
    additionalSettings: @Composable () -> Unit = {},
    notice: @Composable () -> Unit = {},
) {
    val rowStyle = controlRowStyle()
    val reduceMotion = LocalReduceMotion.current
    var page by rememberSaveable { mutableStateOf(TouchSettingsPage.Home) }
    val openPage = rememberSettingsSelection<TouchSettingsPage>(page) { page = it }
    var editorOpen by remember { mutableStateOf(false) }
    val previewKeyboard = when (page) {
        TouchSettingsPage.Keyboard -> true
        TouchSettingsPage.Gamepad -> false
        else -> touch.keyboardModeEnabled
    }
    val editLayout: @Composable () -> Unit = {
        // The in-stream overlay always edits the active mode. Let the other
        // mode open a draft without switching what the player is using.
        val liveEditor = onEditLayout?.takeIf { previewKeyboard == touch.keyboardModeEnabled }
        val canEdit = liveEditor == null || controlsVisible
        ControlNavigationRow(
            label = stringResource(R.string.controls_edit_layout),
            leadingIcon = Icons.Outlined.OpenWith,
            value = if (canEdit) null else stringResource(R.string.controls_show_to_move),
            enabled = canEdit,
            onClick = liveEditor ?: { editorOpen = true },
        )
    }
    if (editorOpen) {
        if (!livePreview) {
            val activity = LocalActivity.current as? MainActivity
            DisposableEffect(activity) {
                activity?.setTouchEditorOpen(true)
                onDispose { activity?.setTouchEditorOpen(false) }
            }
        }
        TouchLayoutSettingsEditor(
            initial = touch,
            keyboard = previewKeyboard,
            onSave = { updated -> onChange(updated); editorOpen = false },
            onDismiss = { editorOpen = false },
        )
    }
    var pickerOpen by rememberSaveable { mutableStateOf(false) }
    var editingButtonId by rememberSaveable { mutableStateOf<String?>(null) }
    val focusManager = LocalFocusManager.current
    val backFocusRequester = remember { FocusRequester() }
    val controllerNavigation = LocalControlRowStyle.current?.focusable ?: LocalSettingsControllerNavigationEnabled.current
    LaunchedEffect(page, controllerNavigation) {
        if (controllerNavigation) {
            delay(80)
            runCatching { backFocusRequester.requestFocus() }
        }
    }
    val goBack = { if (page == TouchSettingsPage.Home) onBack() else page = when (page) {
        TouchSettingsPage.Visibility, TouchSettingsPage.ExtraButtons -> TouchSettingsPage.Gamepad
        TouchSettingsPage.SavePreset, TouchSettingsPage.Examples, TouchSettingsPage.Community -> TouchSettingsPage.Presets
        else -> TouchSettingsPage.Home
    } }
    BackHandler { goBack() }
    CompositionLocalProvider(
        LocalTouchSettingsLivePreview provides livePreview,
        LocalContentColor provides rowStyle.labelColor,
    ) {
        Column(modifier.fillMaxSize()) {
            if (livePreview) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(onClick = goBack, modifier = Modifier.focusRequester(backFocusRequester)) {
                        Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.action_back))
                    }
                    Text(stringResource(page.title), Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                    headerActions()
                }
            } else {
                SettingsDetailHeader(
                    title = stringResource(page.title),
                    summary = if (page == TouchSettingsPage.Home) stringResource(R.string.controls_summary) else null,
                    onBack = goBack,
                    backFocusRequester = backFocusRequester,
                    actions = headerActions,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 14.dp),
                )
            }
            SettingsRouteContent(
                targetState = page,
                reduceMotion = reduceMotion,
                depth = { destination -> when (destination) {
                    TouchSettingsPage.Home -> 0
                    TouchSettingsPage.Visibility, TouchSettingsPage.ExtraButtons, TouchSettingsPage.SavePreset,
                    TouchSettingsPage.Examples, TouchSettingsPage.Community -> 2
                    else -> 1
                } },
                modifier = Modifier.weight(1f),
                animateInitial = !livePreview,
            ) { destination ->
                // A destination starts at its first row without retaining another settings tree.
                key(destination) {
                    if (destination == TouchSettingsPage.Community) {
                        CommunityTouchPresets(presets, onPresetImport, Modifier.fillMaxSize()
                            .onPreviewKeyEvent { handleVerticalDpadFocusMove(it, focusManager) })
                    } else LazyColumn(
                        Modifier.fillMaxSize()
                            .onPreviewKeyEvent { handleVerticalDpadFocusMove(it, focusManager) },
                        state = rememberLazyListState(),
                        contentPadding = PaddingValues(
                            start = if (livePreview) 12.dp else 14.dp,
                            end = if (livePreview) 12.dp else 14.dp,
                            bottom = if (livePreview) 12.dp else AppScrollEndSpacing,
                        ),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        when (destination) {
                            TouchSettingsPage.Home -> {
                                item {
                                    BoxWithConstraints(Modifier.fillMaxWidth()) {
                                        val visibility = @Composable {
                                            ControlSwitchRow(stringResource(R.string.controls_show), controlsVisible, onVisibilityChange)
                                        }
                                        if (maxWidth >= 520.dp) {
                                            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                                Box(Modifier.weight(1f)) { visibility() }
                                                Box(Modifier.weight(1f)) { editLayout() }
                                            }
                                        } else {
                                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                                visibility()
                                                editLayout()
                                            }
                                        }
                                    }
                                }
                                if (gameLayouts != null) item { gameLayouts() }
                                item {
                                    ControlSection(stringResource(R.string.controls_section_input)) {
                                        ControlNavigationRow(
                                            stringResource(R.string.controls_gamepad),
                                            value = stringResource(if (gamepadLayoutActive) R.string.controls_selected else R.string.controls_gamepad_hint),
                                            leadingIcon = Icons.Outlined.SportsEsports,
                                            onClick = { openPage(TouchSettingsPage.Gamepad) },
                                        )
                                        if (!gamepadOnly) ControlNavigationRow(
                                            stringResource(R.string.controls_keyboard),
                                            value = stringResource(if (touch.keyboardModeEnabled) R.string.controls_selected else R.string.controls_keyboard_hint),
                                            leadingIcon = Icons.Outlined.Keyboard,
                                            onClick = { openPage(TouchSettingsPage.Keyboard) },
                                        )
                                    }
                                }
                                item {
                                    ControlSection(stringResource(R.string.controls_section_customize)) {
                                        ControlNavigationRow(stringResource(R.string.touch_presets_themes),
                                            leadingIcon = Icons.Outlined.Dashboard, onClick = { openPage(TouchSettingsPage.Presets) })
                                        ControlNavigationRow(stringResource(R.string.controls_appearance),
                                            leadingIcon = Icons.Outlined.Palette, onClick = { openPage(TouchSettingsPage.Appearance) })
                                        ControlNavigationRow(stringResource(R.string.controls_sizing),
                                            leadingIcon = Icons.Outlined.OpenWith, onClick = { openPage(TouchSettingsPage.Sizing) })
                                        ControlNavigationRow(stringResource(R.string.controls_sticks),
                                            leadingIcon = Icons.Outlined.ControlCamera, onClick = { openPage(TouchSettingsPage.Sticks) })
                                    }
                                }
                                item { additionalSettings() }
                            }
                            TouchSettingsPage.Keyboard -> {
                                item { TouchLayoutSelection(touch.keyboardModeEnabled) { onModeChange(true) } }
                                item {
                                    ControlActionRow(
                                        stringResource(R.string.keyboard_overlay_add_button), stringResource(R.string.controls_add),
                                        onClick = { pickerOpen = true }, enabled = touch.keyboardButtons.size < MAX_KEYBOARD_OVERLAY_BUTTONS,
                                    )
                                }
                                item { editLayout() }
                                item { Text(stringResource(R.string.controls_keyboard_help), color = rowStyle.supportingColor, style = MaterialTheme.typography.bodyMedium) }
                                item { TouchMouseSensitivitySlider(stream, onTouchMouseSensitivityChange) }
                                item {
                                    TouchMouseButtonDragSwitch(touch.mouseButtonDragEnabled) { enabled ->
                                        onChange(touch.copy(mouseButtonDragEnabled = enabled))
                                    }
                                }
                                item {
                                    ControlSwitchRow(
                                        stringResource(R.string.controls_wasd_stick), touch.isControlVisible(TouchControlGroup.LeftStick),
                                        { onChange(touch.withControlVisible(TouchControlGroup.LeftStick, it)) },
                                    )
                                }
                                item {
                                    ControlSwitchRow(stringResource(R.string.keyboard_sprint_lock), touch.keyboardSprintLock,
                                        { onChange(touch.copy(keyboardSprintLock = it)) },
                                        description = stringResource(R.string.keyboard_sprint_hint))
                                }
                                items(touch.keyboardButtons, key = { it.id }) { button ->
                                    ControlNavigationRow(
                                        label = keyboardButtonOption(button.actionId)?.label ?: button.actionId,
                                        value = stringResource(R.string.controls_edit_button_hint),
                                        onClick = { editingButtonId = button.id },
                                    )
                                }
                            }
                            TouchSettingsPage.Gamepad -> {
                                if (!gamepadOnly) item { TouchLayoutSelection(gamepadLayoutActive) { onModeChange(false) } }
                                item { notice() }
                                item { editLayout() }
                                item {
                                    ControlSection(stringResource(R.string.controls_section_customize)) {
                                        if (!gamepadOnly) {
                                            ControlSwitchRow(
                                                label = stringResource(R.string.controls_controller_lock),
                                                checked = !touch.mouseWithTouchController,
                                                onCheckedChange = { locked ->
                                                    onChange(touch.copy(mouseWithTouchController = !locked))
                                                },
                                                description = stringResource(R.string.controls_controller_lock_hint),
                                            )
                                        }
                                        TouchButtonAppearanceEditor(touch, onChange)
                                        ControlNavigationRow(stringResource(R.string.settings_touch_visible_controls), onClick = { openPage(TouchSettingsPage.Visibility) })
                                        ControlNavigationRow(stringResource(R.string.settings_touch_extra_buttons), onClick = { openPage(TouchSettingsPage.ExtraButtons) })
                                    }
                                }
                            }
                            TouchSettingsPage.Visibility -> item {
                                ControlSection(stringResource(R.string.settings_touch_visible_controls)) { GamepadVisibilitySettings(touch, onChange) }
                            }
                            TouchSettingsPage.ExtraButtons -> item {
                                ControlSection(stringResource(R.string.settings_touch_extra_buttons)) { GamepadExtraButtonsSettings(touch, onChange) }
                            }
                            TouchSettingsPage.Appearance -> item {
                                ControlSection(stringResource(R.string.controls_appearance)) {
                                    if (!touch.keyboardModeEnabled) AppearanceSettings(touch, onChange)
                                    TouchButtonAppearanceEditor(touch, onChange)
                                    TouchSettingsSlider(stringResource(R.string.stream_panel_opacity), touch.opacity, 0f, 1f, 0.05f) {
                                        onChange(touch.copy(opacity = it))
                                    }
                                    TouchSettingsSlider(
                                        stringResource(R.string.touch_button_background_opacity),
                                        touch.buttonBackgroundOpacity, 0f, 1f, 0.05f,
                                    ) { onChange(touch.copy(buttonBackgroundOpacity = it)) }
                                }
                            }
                            TouchSettingsPage.Sizing -> item {
                                ControlSection(stringResource(R.string.controls_sizing)) {
                                    editLayout()
                                    ControlActionRow(stringResource(R.string.stream_panel_reset_layout), stringResource(R.string.action_reset),
                                        onClick = { onChange(touch.withResetOffsets()) })
                                    SizingSettings(touch, onChange)
                                }
                            }
                            TouchSettingsPage.Presets -> {
                                item {
                                    TouchPresetLibrary(
                                        presets, onPresetImport,
                                        onSave = { openPage(TouchSettingsPage.SavePreset) },
                                        onExamples = { openPage(TouchSettingsPage.Examples) },
                                        onCommunity = { openPage(TouchSettingsPage.Community) },
                                    )
                                }
                                items(presets, key = { it.id }) { preset ->
                                    SavedTouchPreset(preset, touch, onChange,
                                        onReplace = { updated -> onPresetsChange(presets.map { if (it.id == preset.id) updated else it }) },
                                        onDelete = { onPresetsChange(presets.filterNot { it.id == preset.id }) })
                                }
                            }
                            TouchSettingsPage.SavePreset -> item {
                                SaveTouchPreset(touch) { preset ->
                                    if (presets.size < MAX_TOUCH_PRESETS) {
                                        onPresetsChange(presets + preset)
                                        goBack()
                                    }
                                }
                            }
                            TouchSettingsPage.Examples -> item { TouchExamples(touch, onChange) }
                            TouchSettingsPage.Community -> Unit
                            TouchSettingsPage.Sticks -> item {
                                ControlSection(stringResource(R.string.controls_sticks)) { SticksSettings(touch, onChange, gyroscopeAvailable) }
                            }
                        }
                    }
                }
            }
        }
    } // Live-preview policy
    if (pickerOpen) KeyboardButtonPickerDialog(
        onDismiss = { pickerOpen = false },
        onSelect = { actionId ->
            newKeyboardOverlayButton(actionId)?.let { onChange(touch.withKeyboardButtonAdded(it)) }
            pickerOpen = false
        },
    )
    val editingButton = touch.keyboardButtons.firstOrNull { it.id == editingButtonId }
    if (editingButton != null) TouchButtonAppearanceDialog(
        editingButton.appearanceKey(), touch, onChange,
        onDismiss = { editingButtonId = null },
        onRemove = { onChange(touch.withKeyboardButtonRemoved(editingButton.id)); editingButtonId = null },
    )
}

@Composable
internal fun TouchMouseButtonDragSwitch(dragEnabled: Boolean, onDragEnabledChange: (Boolean) -> Unit) {
    ControlSwitchRow(
        label = stringResource(R.string.stream_disable_mouse_button_drag_aiming),
        checked = !dragEnabled,
        onCheckedChange = { onDragEnabledChange(!it) },
    )
}

/** Browsing or customizing a layout must not change the saved input mode. */
@Composable
private fun TouchLayoutSelection(selected: Boolean, onSelect: () -> Unit) {
    // Reapplying a saved keyboard choice lets the stream host leave native-touch mode.
    ControlActionRow(
        label = stringResource(R.string.controls_use_layout),
        actionLabel = stringResource(R.string.controls_activate_layout),
        value = if (selected) stringResource(R.string.controls_layout_active) else null,
        onClick = onSelect,
    )
}

@Composable
private fun AppearanceSettings(touch: AndroidTouchSettings, onChange: (AndroidTouchSettings) -> Unit) {
    val touchStyleOptions = TouchControllerStyle.entries.map { style ->
        SettingsChoiceOption(style.name, touchControllerStyleLabel(style))
    }
    ChoiceOptionRow(
        stringResource(R.string.settings_touch_skin),
        touchStyleOptions,
        touch.touchControllerStyle.name,
        description = stringResource(R.string.settings_touch_skin_desc),
    ) { styleName ->
        val style = TouchControllerStyle.valueOf(styleName)
        onChange(touch.copy(touchControllerStyle = style))
    }
    // The skins differ by shape now, which a list of names cannot show.
    TouchControllerSkinPreview(
        style = touch.touchControllerStyle,
        tint = touch.touchSkinTint,
        opacity = touch.opacity,
        buttonBackgroundOpacity = touch.buttonBackgroundOpacity,
        showLabels = touch.touchButtonLabels,
        modifier = Modifier.padding(vertical = 8.dp),
    )
    val touchTintOptions = TOUCH_SKIN_TINTS.map { SettingsChoiceOption(it.id, it.label) }
    ChoiceOptionRow(
        stringResource(R.string.settings_touch_skin_tint),
        touchTintOptions,
        touchSkinTintId(touch.touchSkinTint),
        description = stringResource(R.string.settings_touch_skin_tint_desc),
    ) { tintId ->
        onChange(touch.copy(touchSkinTint = touchSkinTintForId(tintId)))
    }
    SettingSwitch(
        label = stringResource(R.string.settings_touch_button_labels),
        checked = touch.touchButtonLabels,
    ) { enabled ->
        onChange(touch.copy(touchButtonLabels = enabled))
    }

}

@Composable
private fun GamepadVisibilitySettings(touch: AndroidTouchSettings, onChange: (AndroidTouchSettings) -> Unit) {
    Text(
        text = stringResource(R.string.settings_touch_visible_controls_desc),
        color = controlRowStyle().supportingColor,
        style = MaterialTheme.typography.bodySmall,
    )
    TouchControlGroup.entries.forEach { group ->
        SettingSwitch(
            label = stringResource(touchControlGroupLabelRes(group)),
            checked = touch.isControlVisible(group),
        ) { visible ->
            onChange(touch.withControlVisible(group, visible))
        }
    }
    Text(stringResource(R.string.controls_individual), style = MaterialTheme.typography.titleSmall)
    individualGamepadButtons.forEach { button ->
        SettingSwitch(button, button !in touch.hiddenButtons) { visible ->
            onChange(touch.copy(hiddenButtons = if (visible) touch.hiddenButtons - button else touch.hiddenButtons + button))
        }
    }
}

@Composable
private fun GamepadExtraButtonsSettings(touch: AndroidTouchSettings, onChange: (AndroidTouchSettings) -> Unit) {
    Text(
        text = stringResource(R.string.settings_touch_extra_buttons_desc),
        color = controlRowStyle().supportingColor,
        style = MaterialTheme.typography.bodySmall,
    )
    val extraButtonOptions = TouchExtraButtonAction.entries.map { action ->
        SettingsChoiceOption(action.name, touchExtraButtonActionLabel(action))
    }
    repeat(TOUCH_EXTRA_BUTTON_COUNT) { index ->
        val customCombo = extraButtonComboKey(index) in touch.extraButtonCombos
        val customValue = "custom-combo-$index"
        val options = if (customCombo) {
            listOf(
                SettingsChoiceOption(
                    customValue,
                    stringResource(
                        R.string.touch_extra_combo_custom_value,
                        touchExtraButtonComboLabel(touch.extraButtonCombo(index)),
                    ),
                ),
            ) + extraButtonOptions
        } else {
            extraButtonOptions
        }
        ChoiceOptionRow(
            label = stringResource(R.string.settings_touch_extra_button, index + 1),
            options = options,
            selectedValue = if (customCombo) customValue else touch.extraButtonAction(index).name,
        ) { actionName ->
            if (actionName == customValue) return@ChoiceOptionRow
            val action = TouchExtraButtonAction.valueOf(actionName)
            onChange(touch.withExtraButtonAction(index, action))
        }
    }
    TouchExtraButtonComboEditor(touch, onChange)
    TouchSettingsSlider(
        stringResource(R.string.settings_touch_extra_button_size),
        touch.extraButtonScale,
        0.6f,
        1.6f,
        0.05f,
    ) { value ->
        onChange(touch.copy(extraButtonScale = value))
    }

}

@Composable
private fun SticksSettings(touch: AndroidTouchSettings, onChange: (AndroidTouchSettings) -> Unit, gyroscopeAvailable: Boolean) {
    if (!touch.keyboardModeEnabled) {
        TouchSettingsSlider(stringResource(R.string.controls_camera_x), touch.cameraSensitivityX, .25f, 3f, .05f) {
            onChange(touch.copy(cameraSensitivityX = it))
        }
        TouchSettingsSlider(stringResource(R.string.controls_camera_y), touch.cameraSensitivityY, .25f, 3f, .05f) {
            onChange(touch.copy(cameraSensitivityY = it))
        }
        val touchAimOptions = listOf(
            SettingsChoiceOption(TouchAimMode.LockJoystick.name, stringResource(R.string.stream_joysticks_lock_joystick)),
            SettingsChoiceOption(TouchAimMode.LockZone.name, stringResource(R.string.stream_joysticks_lock_zone)),
        )
        ChoiceOptionRow(stringResource(R.string.stream_joysticks_aim_mode), touchAimOptions, touch.aimMode.name) { modeName ->
            val mode = TouchAimMode.valueOf(modeName)
            onChange(touch.copy(aimMode = mode))
        }
        TouchSettingsExpansion(touch.aimMode == TouchAimMode.LockZone) {
            ChoiceOptionRow(
                stringResource(R.string.controls_aim_zone_behaviour),
                listOf(
                    SettingsChoiceOption(AimZoneBehaviour.Continuous.name, stringResource(R.string.controls_aim_continuous)),
                    SettingsChoiceOption(AimZoneBehaviour.Swipe.name, stringResource(R.string.controls_aim_swipe)),
                ),
                touch.aimZoneBehaviour.name,
            ) { value ->
                onChange(touch.copy(aimZoneBehaviour = AimZoneBehaviour.valueOf(value)))
            }
            TouchSettingsSlider(
                stringResource(R.string.stream_joysticks_aim_zone_scale),
                touch.aimZoneScale,
                0.5f,
                1.5f,
                0.05f,
            ) { value ->
                onChange(touch.copy(aimZoneScale = value))
            }
            TouchSettingsSlider(
                stringResource(R.string.stream_joysticks_aim_zone_sensitivity),
                touch.aimZoneSensitivity,
                0.25f,
                3f,
                0.05f,
            ) { value ->
                onChange(touch.copy(aimZoneSensitivity = value))
            }
        }
    }
    val joystickModeOptions = listOf(
        SettingsChoiceOption(TouchJoystickMode.Fixed.name, stringResource(R.string.stream_panel_joystick_fixed)),
        SettingsChoiceOption(TouchJoystickMode.Dynamic.name, stringResource(R.string.stream_panel_joystick_dynamic)),
    )
    ChoiceOptionRow(stringResource(R.string.controls_joystick_placement), joystickModeOptions, touch.joystickMode.name) { modeName ->
        val mode = TouchJoystickMode.valueOf(modeName)
        onChange(touch.copy(joystickMode = mode))
    }
    TouchSettingsSlider(stringResource(R.string.stream_joysticks_dead_zone), touch.joystickDeadZone, 0f, 0.3f, 0.01f) { value ->
        onChange(touch.copy(joystickDeadZone = value))
    }
    if (!touch.keyboardModeEnabled) {
        SettingSwitch(
            label = stringResource(R.string.settings_touch_gyro),
            checked = touch.gyroscopeEnabled && gyroscopeAvailable,
            enabled = gyroscopeAvailable,
            description = stringResource(
                if (gyroscopeAvailable) R.string.settings_touch_gyro_desc
                else R.string.settings_touch_gyro_unavailable,
            ),
        ) { enabled ->
            onChange(touch.copy(gyroscopeEnabled = enabled))
        }
        TouchSettingsExpansion(touch.gyroscopeEnabled && gyroscopeAvailable) {
            TouchSettingsSlider(stringResource(R.string.settings_touch_gyro_sensitivity), touch.gyroscopeSensitivity, 0.25f, 3f, 0.05f) { value ->
                onChange(touch.copy(gyroscopeSensitivity = value))
            }
            TouchSettingsSlider(stringResource(R.string.settings_touch_gyro_dead_zone), touch.gyroscopeDeadZone, 0f, 0.2f, 0.005f) { value ->
                onChange(touch.copy(gyroscopeDeadZone = value))
            }
            TouchSettingsSlider(stringResource(R.string.settings_touch_gyro_smoothing), touch.gyroscopeSmoothing, 0f, 0.9f, 0.05f) { value ->
                onChange(touch.copy(gyroscopeSmoothing = value))
            }
            SettingSwitch(
                stringResource(R.string.settings_touch_gyro_invert_horizontal),
                touch.gyroscopeInvertHorizontal,
            ) { enabled ->
                onChange(touch.copy(gyroscopeInvertHorizontal = enabled))
            }
            SettingSwitch(
                stringResource(R.string.settings_touch_gyro_invert_vertical),
                touch.gyroscopeInvertVertical,
            ) { enabled ->
                onChange(touch.copy(gyroscopeInvertVertical = enabled))
            }
        }
    }

}

@Composable
private fun GroupSizeSlider(group: TouchGroupSize, touch: AndroidTouchSettings, onChange: (AndroidTouchSettings) -> Unit) {
    TouchSettingsSlider(stringResource(group.title), group.value(touch), 0.6f, 1.5f, 0.05f) {
        onChange(group.resize(touch, it))
    }
}

@Composable
private fun SizingSettings(touch: AndroidTouchSettings, onChange: (AndroidTouchSettings) -> Unit) {
    TouchSettingsSlider(stringResource(R.string.stream_panel_layout_scale), touch.scale, 0.6f, 1.4f, 0.05f) { value -> onChange(touch.copy(scale = value)) }
    TouchSettingsSlider(stringResource(R.string.stream_panel_button_size), touch.buttonScale, 0.65f, 1.5f, 0.05f) { value -> onChange(touch.copy(buttonScale = value)) }
    TouchSettingsSlider(stringResource(R.string.stream_joysticks_stick_size), touch.stickScale, 0.65f, 1.5f, 0.05f) { value -> onChange(touch.copy(stickScale = value)) }
    if (!touch.keyboardModeEnabled) TouchSettingsSlider(stringResource(R.string.settings_touch_face_size), touch.faceButtonScale, 0.6f, 1.5f, 0.05f) { value -> onChange(touch.copy(faceButtonScale = value)) }
    if (!touch.keyboardModeEnabled) GroupSizeSlider(TouchGroupSize.Dpad, touch, onChange)
    if (!touch.keyboardModeEnabled) TouchSettingsSlider(stringResource(R.string.settings_touch_shoulders_size), touch.shoulderButtonScale, 0.6f, 1.5f, 0.05f) { value -> onChange(touch.copy(shoulderButtonScale = value)) }
    if (!touch.keyboardModeEnabled) TouchSettingsSlider(stringResource(R.string.settings_touch_center_size), touch.centerButtonScale, 0.6f, 1.5f, 0.05f) { value -> onChange(touch.copy(centerButtonScale = value)) }
    GroupSizeSlider(TouchGroupSize.LeftStick, touch, onChange)
    if (!touch.keyboardModeEnabled) GroupSizeSlider(TouchGroupSize.RightStick, touch, onChange)
    if (!touch.keyboardModeEnabled) TouchSettingsSlider(stringResource(R.string.settings_touch_stick_knob_size), touch.stickKnobScale, 0.28f, 0.72f, 0.02f) { value -> onChange(touch.copy(stickKnobScale = value)) }
    TouchSettingsSlider(stringResource(R.string.stream_panel_edge_padding), touch.edgePaddingDp, 0f, 72f, 1f, unit = "dp") { value -> onChange(touch.copy(edgePaddingDp = value)) }
    TouchSettingsSlider(stringResource(R.string.stream_panel_bottom_padding), touch.bottomPaddingDp, 0f, 120f, 1f, unit = "dp") { value -> onChange(touch.copy(bottomPaddingDp = value)) }
    if (!touch.keyboardModeEnabled) TouchSettingsSlider(
        stringResource(R.string.controls_left_horizontal), touch.leftOffsetXDp, -220f, 220f, 2f,
        unit = "dp", sliderLayoutDirection = LayoutDirection.Ltr,
    ) { value -> onChange(touch.copy(leftOffsetXDp = value)) }
    if (!touch.keyboardModeEnabled) TouchSettingsSlider(stringResource(R.string.stream_panel_left_position), touch.leftOffsetYDp, -160f, 160f, 2f, unit = "dp") { value -> onChange(touch.copy(leftOffsetYDp = value)) }
    if (!touch.keyboardModeEnabled) TouchSettingsSlider(
        stringResource(R.string.controls_right_horizontal), touch.rightOffsetXDp, -220f, 220f, 2f,
        unit = "dp", sliderLayoutDirection = LayoutDirection.Ltr,
    ) { value -> onChange(touch.copy(rightOffsetXDp = value)) }
    if (!touch.keyboardModeEnabled) TouchSettingsSlider(stringResource(R.string.stream_panel_right_position), touch.rightOffsetYDp, -160f, 160f, 2f, unit = "dp") { value -> onChange(touch.copy(rightOffsetYDp = value)) }

}

/** Settings commit on release; the stream also previews changes against the game while dragging. */
@Composable
private fun TouchSettingsSlider(
    label: String,
    value: Float,
    min: Float,
    max: Float,
    step: Float,
    unit: String? = null,
    sliderLayoutDirection: LayoutDirection = LocalLayoutDirection.current,
    onChange: (Float) -> Unit,
) {
    val preview = LocalTouchSettingsLivePreview.current
    ControlSliderRow(
        label = label, value = value, min = min, max = max, step = step,
        unit = unit, onChange = onChange,
        onChangePreview = onChange.takeIf { preview },
        sliderLayoutDirection = sliderLayoutDirection,
    )
}

/** Respect the same motion policy as navigation; settings stay immediately interactive. */
@Composable
private fun TouchSettingsExpansion(visible: Boolean, content: @Composable ColumnScope.() -> Unit) {
    val duration = if (LocalReduceMotion.current) 0 else OpenNowMotion.DurationStandard
    AnimatedVisibility(
        visible = visible,
        enter = expandVertically(tween(duration, easing = OpenNowMotion.EasingEmphasizedDecel)),
        exit = shrinkVertically(tween(duration, easing = OpenNowMotion.EasingStandard)),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp), content = content)
    }
}
