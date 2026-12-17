package com.opencloudgaming.opennow

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Undo
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.opencloudgaming.opennow.ui.controls.ControlSliderRow

/** Settings has no live input client. Opening this preview never starts or targets a session. */
private object PreviewInput : TouchOverlayInput {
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

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background)) {
            ConfigurableTouchOverlay(
                client = PreviewInput,
                mouseOutput = null,
                // Previewing a different input mode must not activate it on save.
                touch = (preview ?: draft).copy(enabled = true, keyboardModeEnabled = keyboard),
                onButtonTone = {},
                layoutEditing = true,
                inputEnabled = false,
                draftEditor = true,
            ) { change -> commit(change(draft)) }

            TouchLayoutEditorPanel(
                onDone = { onSave(draft) },
                modifier = Modifier.fillMaxSize(),
                tools = {
                    IconButton(onClick = onDismiss) {
                        Icon(Icons.Rounded.Close, stringResource(R.string.touch_editor_cancel))
                    }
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
                adjustments = if (!adjusting) null else {{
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
                }},
            )
        }
    }
}
