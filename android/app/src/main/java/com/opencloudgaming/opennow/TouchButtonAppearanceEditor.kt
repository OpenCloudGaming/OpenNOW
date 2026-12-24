package com.opencloudgaming.opennow

import android.content.ActivityNotFoundException
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.annotation.StringRes
import com.opencloudgaming.opennow.ui.controls.ControlNavigationRow
import com.opencloudgaming.opennow.ui.controls.SliderReadout
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.roundToInt

internal enum class TouchButtonIcon(val vector: ImageVector, @StringRes val labelRes: Int) {
    // Steering arrows represent physical directions in both the picker and the game.
    @Suppress("DEPRECATION")
    SteerLeft(Icons.Filled.ArrowBack, R.string.touch_icon_steer_left),
    @Suppress("DEPRECATION")
    SteerRight(Icons.Filled.ArrowForward, R.string.touch_icon_steer_right),
    Wheel(TouchActionIcons.Wheel, R.string.keyboard_wheel),
    Aim(TouchActionIcons.Aim, R.string.touch_icon_aim),
    Shoot(Icons.Default.GpsFixed, R.string.touch_icon_shoot),
    Jump(TouchActionIcons.Jump, R.string.touch_icon_jump),
    Run(Icons.Default.DirectionsRun, R.string.touch_icon_run),
    Crouch(TouchActionIcons.Crouch, R.string.touch_icon_crouch),
    Reload(TouchActionIcons.Reload, R.string.touch_icon_reload),
    Interact(Icons.Default.TouchApp, R.string.touch_icon_interact),
    Shield(Icons.Default.Shield, R.string.touch_icon_shield),
    Heal(Icons.Default.Favorite, R.string.touch_icon_heal),
    Inventory(Icons.Default.Backpack, R.string.touch_icon_inventory),
    Map(Icons.Default.Map, R.string.touch_icon_map),
    Menu(Icons.Default.Menu, R.string.touch_icon_menu),
    Flashlight(Icons.Default.FlashlightOn, R.string.touch_icon_flashlight),
    Communicator(Icons.Default.HeadsetMic, R.string.touch_icon_communicator),
    Microphone(Icons.Default.Mic, R.string.touch_icon_microphone),
    Grenade(Icons.Default.LocalFireDepartment, R.string.touch_icon_grenade),
    Melee(Icons.Default.SportsMartialArts, R.string.touch_icon_melee),
    Vehicle(Icons.Default.DirectionsCar, R.string.touch_icon_vehicle),
    Build(Icons.Default.Build, R.string.touch_icon_build),
    Photo(Icons.Default.PhotoCamera, R.string.touch_icon_photo),
    Flag(Icons.Default.Flag, R.string.touch_icon_flag),
    Star(Icons.Default.Star, R.string.touch_icon_star),
    Accelerate(TouchActionIcons.Accelerate, R.string.touch_icon_accelerate),
    Brake(TouchActionIcons.Brake, R.string.touch_icon_brake),
    Handbrake(TouchActionIcons.Handbrake, R.string.touch_icon_handbrake),
    ShiftUp(TouchActionIcons.ShiftUp, R.string.touch_icon_shift_up),
    ShiftDown(TouchActionIcons.ShiftDown, R.string.touch_icon_shift_down),
    Horn(TouchActionIcons.Horn, R.string.touch_icon_horn),
    Dodge(TouchActionIcons.Dodge, R.string.touch_icon_dodge),
    Knife(TouchActionIcons.Knife, R.string.touch_icon_knife),
    Door(TouchActionIcons.Door, R.string.touch_icon_door),
    Key(Icons.Default.Key, R.string.touch_icon_key),
    Puzzle(Icons.Default.Extension, R.string.touch_icon_puzzle),
    Sprint(Icons.Default.Bolt, R.string.touch_icon_sprint),
}

internal val LocalTouchButtonAppearances = staticCompositionLocalOf<Map<String, TouchButtonAppearance>> { emptyMap() }

@Composable
private fun touchButtonName(key: String, touch: AndroidTouchSettings): String = when {
    key.startsWith("keyboard_custom_") -> {
        touch.keyboardButtons.firstOrNull { it.appearanceKey() == key }
            ?.let { button -> keyboardButtonOption(button.actionId)?.label } ?: key
    }
    key == "keyboard_lmb" -> "Mouse left button"
    key == "keyboard_mmb" -> "Mouse middle button"
    key == "keyboard_rmb" -> "Mouse right button"
    key == "keyboard_shift" -> "Shift key"
    key == "keyboard_ctrl" -> "Ctrl key"
    key == "keyboard_f" -> "F key"
    key == "keyboard_q" -> "Q key"
    key.startsWith("extra") -> stringResource(R.string.settings_touch_extra_button, key.removePrefix("extra").toInt())
    key == "◀" -> "Select"
    key == "▶" -> "Start"
    else -> key
}

/** One editor shared by Settings and the stream panel; drafts apply only when saved. */
@Composable
internal fun TouchButtonAppearanceEditor(touch: AndroidTouchSettings, onChange: (AndroidTouchSettings) -> Unit) {
    var open by rememberSaveable { mutableStateOf(false) }
    var selected by rememberSaveable { mutableStateOf<String?>(null) }
    ControlNavigationRow(stringResource(R.string.touch_customize_buttons), onClick = { selected = null; open = true })
    if (!open) return
    val button = selected
    if (button == null) {
        AlertDialog(
            onDismissRequest = { open = false },
            title = { Text(stringResource(R.string.touch_customize_buttons)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Text(stringResource(R.string.touch_customize_description))
                    touch.touchButtonAppearanceKeys().forEach { key ->
                        TextButton(onClick = { selected = key }, modifier = Modifier.fillMaxWidth()) {
                            val label = touch.buttonAppearances[key]?.label.orEmpty()
                            Text(touchButtonName(key, touch) + if (label.isNotBlank()) " · $label" else "")
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { open = false }) { Text(stringResource(R.string.touch_editor_close)) } },
        )
    } else {
        TouchButtonAppearanceDialog(button, touch, onChange, onDismiss = { selected = null },
            onRemove = touch.keyboardButtons.firstOrNull { it.appearanceKey() == button }?.let { keyboardButton ->
                { onChange(touch.withKeyboardButtonRemoved(keyboardButton.id)); selected = null }
            })
    }
}

/** Also opened by tapping a button while editing the streaming layout. */
@Composable
internal fun TouchButtonAppearanceDialog(
    button: String,
    touch: AndroidTouchSettings,
    onChange: (AndroidTouchSettings) -> Unit,
    onDismiss: () -> Unit,
    wideLayout: Boolean = false,
    onRemove: (() -> Unit)? = null,
) {
    val saved = (touch.buttonAppearances[button] ?: TouchButtonAppearance()).normalized(touch.keyboardButtons.isWheelKey(button))
    var label by rememberSaveable(button) { mutableStateOf(saved.label) }
    var icon by rememberSaveable(button) { mutableStateOf(saved.icon) }
    var customIcon by rememberSaveable(button) { mutableStateOf(saved.customIcon) }
    var shape by rememberSaveable(button) { mutableStateOf(saved.shape) }
    var sizeScale by rememberSaveable(button) { mutableStateOf(saved.sizeScale) }
    var opacity by rememberSaveable(button) { mutableStateOf(saved.opacity) }
    var outlineOpacity by rememberSaveable(button) { mutableStateOf(saved.outlineOpacity) }
    var fullSizeIcon by rememberSaveable(button) { mutableStateOf(saved.fullSizeIcon) }
    var toggle by rememberSaveable(button) { mutableStateOf(saved.toggle) }
    var aimOnDrag by rememberSaveable(button) { mutableStateOf(saved.aimOnDrag) }
    val keyboardOption = touch.keyboardButtons.firstOrNull { it.appearanceKey() == button }
        ?.let { keyboardButtonOption(it.actionId) }
    var binding by rememberSaveable(button) { mutableStateOf(keyboardOption?.id) }
    var editingBinding by rememberSaveable(button) { mutableStateOf(false) }
    val program = binding?.let(::keyboardButtonOption)?.takeIf { it.parts.isNotEmpty() }
    if (program != null && editingBinding) {
        KeyboardProgramEditor(program.wheel, program.parts, { editingBinding = false }) {
            binding = it
            editingBinding = false
        }
        return
    }
    val wheel = program?.wheel == true
    val minScale = if (wheel) WHEEL_MIN_SIZE_SCALE else TOUCH_BUTTON_MIN_SIZE_SCALE
    val defaultAimOnDrag = keyboardOption?.mouseButton != null && touch.mouseButtonDragEnabled
    val resolver = LocalContext.current.contentResolver
    val scope = rememberCoroutineScope()
    var importingIcon by remember(button) { mutableStateOf(false) }
    // Retain the full preview only until the editor closes, for lossless crop adjustments.
    var appliedCrop by remember(button) { mutableStateOf<IconCropDraft?>(null) }
    var pendingCrop by remember(button) { mutableStateOf<IconCropDraft?>(null) }
    var iconImportFailed by rememberSaveable(button) { mutableStateOf(false) }
    fun selectBuiltInIcon(choice: TouchButtonIcon?) {
        icon = choice?.name
        customIcon = null
        fullSizeIcon = false
        appliedCrop = null
        iconImportFailed = false
    }
    val iconPicker = rememberLauncherForActivityResult(TouchButtonImagePicker) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        importingIcon = true
        iconImportFailed = false
        scope.launch {
            val image = withContext(Dispatchers.IO) { loadTouchButtonImage(resolver, uri) }
            if (image != null) {
                pendingCrop = IconCropDraft(image)
            } else {
                iconImportFailed = true
            }
            importingIcon = false
        }
    }
    pendingCrop?.let { pending ->
        TouchButtonIconCropDialog(
            draft = pending,
            form = touchSkinForm(touch.touchControllerStyle),
            shape = if (fullSizeIcon) shape else TouchButtonShape.Square,
            onDismiss = { pendingCrop = null },
            onApply = { selection, image ->
                appliedCrop = selection
                customIcon = image
                icon = null
                pendingCrop = null
            },
        )
    }
    val draft = TouchButtonAppearance(
        label = label,
        icon = icon,
        shape = shape,
        toggle = toggle,
        sizeScale = sizeScale,
        opacity = opacity,
        outlineOpacity = outlineOpacity,
        fullSizeIcon = fullSizeIcon,
        aimOnDrag = aimOnDrag,
        customIcon = customIcon,
    )
    val appearanceOptions: @Composable () -> Unit = {
        CompositionLocalProvider(
            LocalTouchSkin provides touchSkinColors(touch.touchControllerStyle, 1f, touchSkinAccent(touch), touch.buttonBackgroundOpacity),
            LocalTouchSkinForm provides touchSkinForm(touch.touchControllerStyle),
            LocalTouchButtonLabels provides true,
            LocalTouchButtonAppearances provides mapOf(button to draft),
        ) {
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                TouchCapFace(if (wheel) "✥" else touchButtonName(button, touch), false, 72.dp, appearanceKey = button,
                    sizeScale = sizeScale)
            }
        }
        if (program != null) TextButton(onClick = { editingBinding = true }) {
            Text(stringResource(R.string.keyboard_reassign) + " · " + program.label)
        }
        OutlinedTextField(
            value = label,
            onValueChange = { label = it.take(TOUCH_BUTTON_LABEL_LIMIT) },
            label = { Text(stringResource(R.string.touch_custom_label)) },
            placeholder = { Text(touchButtonName(button, touch)) },
            singleLine = true,
            modifier = Modifier.fillMaxWidth(),
        )
        val sizeLabel = stringResource(R.string.touch_button_size)
        SliderReadout(sizeScale, stringResource(R.string.touch_button_size_value, (sizeScale * 100).roundToInt()),
            style = MaterialTheme.typography.titleSmall)
        Slider(
            value = sizeScale,
            onValueChange = { sizeScale = (it * 20).roundToInt() / 20f },
            valueRange = minScale..TOUCH_BUTTON_MAX_SIZE_SCALE,
            steps = if (wheel) 37 else 29,
            modifier = Modifier.semantics { contentDescription = sizeLabel },
        )
        Text(stringResource(R.string.touch_button_size_hint), style = MaterialTheme.typography.bodySmall)
        val opacityLabel = stringResource(R.string.touch_button_opacity, (opacity * 100).roundToInt())
        SliderReadout(opacity, opacityLabel, style = MaterialTheme.typography.titleSmall)
        Slider(value = opacity, onValueChange = { opacity = it },
            modifier = Modifier.semantics { contentDescription = opacityLabel })
        if (!fullSizeIcon || customIcon == null) {
            val outlineLabel = stringResource(R.string.touch_outline_opacity, (outlineOpacity * 100).roundToInt())
            SliderReadout(outlineOpacity, outlineLabel, style = MaterialTheme.typography.titleSmall)
            Slider(value = outlineOpacity, onValueChange = { outlineOpacity = it },
                modifier = Modifier.semantics { contentDescription = outlineLabel })
        }
        onRemove?.let { remove ->
            TextButton(onClick = remove) { Text(stringResource(R.string.keyboard_overlay_remove_button)) }
        }
        Text(stringResource(R.string.touch_button_shape), style = MaterialTheme.typography.titleSmall)
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            maxItemsInEachRow = 3,
        ) {
            TouchButtonShape.entries.forEach { choice ->
                FilterChip(selected = shape == choice, onClick = { shape = choice },
                    label = { Text(touchButtonShapeLabel(choice)) })
            }
        }
        if (!wheel) {
            val toggleLabel = stringResource(R.string.touch_button_toggle)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(toggleLabel, modifier = Modifier.weight(1f))
                Switch(
                    checked = toggle,
                    onCheckedChange = { toggle = it },
                    modifier = Modifier.semantics { contentDescription = toggleLabel },
                )
            }
            Text(stringResource(R.string.touch_button_toggle_hint), style = MaterialTheme.typography.bodySmall)
            val aimLabel = stringResource(R.string.touch_button_aim_on_drag)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(aimLabel, modifier = Modifier.weight(1f))
                Switch(
                    checked = draft.aimsOnDrag(defaultAimOnDrag),
                    onCheckedChange = { aimOnDrag = if (keyboardOption?.mouseButton != null || it) it else null },
                    modifier = Modifier.semantics { contentDescription = aimLabel },
                )
            }
            Text(stringResource(R.string.touch_button_aim_on_drag_hint), style = MaterialTheme.typography.bodySmall)
            if (aimOnDrag != null && keyboardOption?.mouseButton != null) {
                TextButton(onClick = { aimOnDrag = null }) {
                    Text(stringResource(R.string.touch_button_aim_on_drag_default))
                }
            }
        }
    }
    val iconOptions: @Composable (Int) -> Unit = { iconColumns ->
        Text(stringResource(R.string.touch_custom_icon), style = MaterialTheme.typography.titleSmall)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            FilterChip(
                selected = icon == null && customIcon == null,
                enabled = !importingIcon,
                onClick = { selectBuiltInIcon(null) },
                label = { Text(stringResource(R.string.touch_icon_text)) },
            )
            OutlinedButton(
                enabled = !importingIcon,
                onClick = {
                    try {
                        iconPicker.launch(arrayOf("image/*"))
                    } catch (_: ActivityNotFoundException) {
                        iconImportFailed = true
                    }
                },
            ) {
                Text(stringResource(
                    if (importingIcon) R.string.touch_icon_importing
                    else if (customIcon != null) R.string.touch_icon_replace
                    else R.string.touch_icon_import,
                ))
            }
            customIcon?.let { image ->
                OutlinedButton(enabled = !importingIcon, onClick = {
                    pendingCrop = appliedCrop ?: decodeTouchButtonImage(image)?.let { IconCropDraft(it) }
                    iconImportFailed = pendingCrop == null
                }) { Text(stringResource(R.string.touch_icon_crop)) }
            }
        }
        if (customIcon != null) {
            val fullSizeLabel = stringResource(R.string.touch_icon_full_size)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(fullSizeLabel, modifier = Modifier.weight(1f))
                Switch(checked = fullSizeIcon, onCheckedChange = { fullSizeIcon = it },
                    modifier = Modifier.semantics { contentDescription = fullSizeLabel })
            }
        }
        if (iconImportFailed) {
            Text(stringResource(R.string.touch_icon_import_error), color = MaterialTheme.colorScheme.error)
        }
        TouchButtonIcon.entries.chunked(iconColumns).forEach { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically) {
                row.forEach { choice ->
                    val name = stringResource(choice.labelRes)
                    OutlinedButton(
                        enabled = !importingIcon,
                        onClick = { selectBuiltInIcon(choice) },
                        modifier = Modifier.weight(1f),
                        contentPadding = PaddingValues(4.dp),
                        colors = ButtonDefaults.outlinedButtonColors(
                            containerColor = if (icon == choice.name) MaterialTheme.colorScheme.secondaryContainer
                                else androidx.compose.ui.graphics.Color.Transparent,
                        ),
                    ) {
                        Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            Icon(choice.vector, contentDescription = name, modifier = Modifier.size(24.dp))
                            Text(name, style = MaterialTheme.typography.labelSmall, textAlign = TextAlign.Center)
                        }
                    }
                }
            }
        }
        if (!touch.touchButtonLabels) Text(stringResource(R.string.touch_labels_enable_hint))
        TextButton(enabled = !importingIcon, onClick = {
            label = ""
            selectBuiltInIcon(null)
            shape = TouchButtonShape.Theme
            toggle = false
            sizeScale = 1f
            opacity = 1f
            outlineOpacity = 1f
            aimOnDrag = null
        }) {
            Text(stringResource(R.string.touch_editor_reset))
        }
    }
    TouchEditorDialog(
        title = touchButtonName(button, touch),
        onDismiss = onDismiss,
        wideLayout = wideLayout,
        actions = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.touch_editor_cancel)) }
            TextButton(enabled = !importingIcon, onClick = {
                onChange(touch.withKeyboardProgram(button, program?.id).withButtonAppearance(button, draft))
                onDismiss()
            }) { Text(stringResource(R.string.touch_editor_save)) }
        },
    ) {
        val wideColumns = wideLayout && maxWidth >= 440.dp
        val paneWidth = if (wideColumns) (maxWidth - 16.dp) / 2 else maxWidth
        val iconColumns = (paneWidth / 88.dp).toInt().coerceIn(2, 4)
        val contentHeight = maxHeight.coerceAtMost(480.dp)
        if (wideColumns) {
            Row(
                Modifier.fillMaxWidth().height(contentHeight),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Column(
                    Modifier.weight(1f).fillMaxHeight().verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) { appearanceOptions() }
                Column(
                    Modifier.weight(1f).fillMaxHeight().verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) { iconOptions(iconColumns) }
            }
        } else {
            Column(
                Modifier.fillMaxWidth().heightIn(max = contentHeight).verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                appearanceOptions()
                iconOptions(iconColumns)
            }
        }
    }
}

@Composable
private fun touchButtonShapeLabel(shape: TouchButtonShape): String = stringResource(when (shape) {
    TouchButtonShape.Theme -> R.string.touch_shape_theme
    TouchButtonShape.Circle -> R.string.touch_shape_circle
    TouchButtonShape.Square -> R.string.touch_shape_square
    TouchButtonShape.Rounded -> R.string.touch_shape_rounded
    TouchButtonShape.Hexagon -> R.string.touch_shape_hexagon
    TouchButtonShape.Diamond -> R.string.touch_shape_diamond
    TouchButtonShape.Octagon -> R.string.touch_shape_octagon
    TouchButtonShape.Trigger -> R.string.touch_shape_trigger
})


private fun AndroidTouchSettings.withKeyboardProgram(button: String, action: String?): AndroidTouchSettings =
    if (action == null) this else copy(keyboardButtons = keyboardButtons.map {
        if (it.appearanceKey() == button) it.copy(actionId = action) else it
    })
