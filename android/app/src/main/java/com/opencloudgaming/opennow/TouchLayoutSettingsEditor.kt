package com.opencloudgaming.opennow

import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.rounded.KeyboardArrowLeft
import androidx.compose.material.icons.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material3.Text
import androidx.compose.ui.Alignment
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Undo
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import com.opencloudgaming.opennow.ui.controls.ControlSliderRow

/** Settings has no live input client. Opening this preview never starts or targets a session. */
internal object PreviewInput : TouchOverlayInput {
    override fun setVirtualButton(buttonMask: Int, pressed: Boolean) = Unit
    override fun setVirtualTrigger(left: Boolean, pressed: Boolean) = Unit
    override fun setVirtualLeftStick(x: Float, y: Float) = Unit
    override fun setVirtualRightStick(x: Float, y: Float) = Unit
    override fun setVirtualButtonFromSource(buttonMask: Int, sourceId: String, pressed: Boolean) = Unit
    override fun setVirtualTriggerFromSource(left: Boolean, sourceId: String, pressed: Boolean) = Unit
    override fun setVirtualLeftStickFromSource(sourceId: String, x: Float, y: Float) = Unit
    override fun setVirtualKeyboardKeyFromSource(keyCode: Int, sourceId: String, pressed: Boolean) = Unit
    override fun setVirtualMouseButtonFromSource(button: Int, sourceId: String, pressed: Boolean) = false
}

@Composable
internal fun TouchLayoutSettingsEditor(
    initial: AndroidTouchSettings,
    keyboard: Boolean,
    onSave: (AndroidTouchSettings) -> Unit,
    onDismiss: () -> Unit,
) {
    var draft by remember { mutableStateOf(initial) }
    var preview by remember { mutableStateOf<AndroidTouchSettings?>(null) }
    var adjusting by remember { mutableStateOf(false) }
    val history = remember { mutableStateListOf<AndroidTouchSettings>() }
    fun commit(next: AndroidTouchSettings) {
        preview = null
        if (next == draft) return
        if (history.size == 20) history.removeAt(0)
        history.add(draft)
        draft = next
    }

    var selected by remember(LocalWindowInfo.current.containerSize) { mutableStateOf<String?>(null) }
    OfflineCanvas(onDismiss) { screenshot ->
        ConfigurableTouchOverlay(
            client = PreviewInput,
            mouseOutput = null,
            // Previewing a different input mode must not activate it on save.
            touch = (preview ?: draft).copy(enabled = true, keyboardModeEnabled = keyboard),
            onButtonTone = {},
            layoutEditing = true,
            inputEnabled = false,
            draftEditor = true,
        ) { change ->
            val next = change(draft)
            if (next.offsets !== draft.offsets) {
                selected = next.offsets.keys.firstOrNull { next.offsets[it] != draft.offsets[it] }
            }
            commit(next)
        }

        TouchLayoutEditorPanel(
            onDone = { onSave(draft) },
            modifier = Modifier.fillMaxSize(),
            tools = {
                CanvasCancel(onDismiss)
                screenshot()
                IconButton(enabled = history.isNotEmpty(), onClick = {
                    preview = null
                    draft = history.removeAt(history.lastIndex)
                }) {
                    Icon(Icons.AutoMirrored.Rounded.Undo, stringResource(R.string.controls_undo))
                }
                IconToggleButton(checked = adjusting, onCheckedChange = { adjusting = it; preview = null }) {
                    Icon(Icons.Rounded.Tune, stringResource(R.string.controls_sizing))
                }
            },
            adjustments = if (!adjusting && selected == null) null else {{
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    val key = selected
                    val offset = key?.let(draft.offsets::get)
                    if (offset != null) {
                        NudgeButtons { dx, dy ->
                            commit(draft.copy(offsets = draft.offsets + (key to offset.copy(x = offset.x + dx, y = offset.y + dy))))
                        }
                    } else {
                        Text(stringResource(R.string.controls_nudge), style = MaterialTheme.typography.bodySmall)
                    }
                    if (adjusting) {
                        ControlSliderRow(
                            stringResource(R.string.stream_panel_layout_scale), draft.scale, 0.6f, 1.4f, 0.05f,
                            onChangePreview = { preview = draft.copy(scale = it) },
                            onChange = { commit(draft.copy(scale = it)) },
                        )
                        ControlSliderRow(
                            stringResource(R.string.stream_panel_opacity), draft.opacity, 0f, 1f, 0.05f,
                            onChangePreview = { preview = draft.copy(opacity = it) },
                            onChange = { commit(draft.copy(opacity = it)) },
                        )
                    }
                }
            }},
        )
    }
}

@Composable
private fun NudgeButtons(move: (Float, Float) -> Unit) {
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly,
            verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = { move(-1f, 0f) }) {
                Icon(Icons.Rounded.KeyboardArrowLeft, stringResource(R.string.controls_left))
            }
            IconButton(onClick = { move(0f, -1f) }) {
                Icon(Icons.Rounded.KeyboardArrowUp, stringResource(R.string.controls_up))
            }
            IconButton(onClick = { move(0f, 1f) }) {
                Icon(Icons.Rounded.KeyboardArrowDown, stringResource(R.string.controls_down))
            }
            IconButton(onClick = { move(1f, 0f) }) {
                Icon(Icons.Rounded.KeyboardArrowRight, stringResource(R.string.controls_right))
            }
        }
    }
}
