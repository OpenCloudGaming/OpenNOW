package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.DragIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

@Composable
internal fun StreamTouchLayoutOverlay(
    client: TouchOverlayInput,
    mouseOutput: TouchMouseOutput?,
    touch: AndroidTouchSettings,
    gameKey: String?,
    layoutId: String?,
    viewModel: OpenNowViewModel,
    onButtonTone: () -> Unit,
    layoutEditing: Boolean,
    inputEnabled: Boolean,
    inputResetKey: Any = Unit,
    controlsHidden: Boolean = false,
    modifier: Modifier = Modifier,
) {
    // The editor's pending offsets belong to the layout that was open when the drag started.
    key(gameKey, layoutId) {
        ConfigurableTouchOverlay(
            client, mouseOutput, touch, onButtonTone, layoutEditing, inputEnabled,
            inputResetKey, controlsHidden, modifier = modifier,
        ) { update -> viewModel.updateTouchLayout(gameKey, layoutId, update) }
    }
}

internal enum class TouchGroupSize(
    val title: Int,
    val value: (AndroidTouchSettings) -> Float,
    val resize: AndroidTouchSettings.(Float) -> AndroidTouchSettings,
) {
    Dpad(R.string.settings_touch_dpad_size, AndroidTouchSettings::dpadScale, { copy(dpadScale = it) }),
    LeftStick(R.string.settings_touch_left_stick_size, AndroidTouchSettings::leftStickScale, { copy(leftStickScale = it) }),
    RightStick(R.string.settings_touch_right_stick_size, AndroidTouchSettings::rightStickScale, { copy(rightStickScale = it) }),
}

internal val LocalTouchResize = staticCompositionLocalOf<((TouchGroupSize) -> Unit)?> { null }

@Composable
internal fun ConfigurableTouchOverlay(
    client: TouchOverlayInput,
    mouseOutput: TouchMouseOutput?,
    touch: AndroidTouchSettings,
    onButtonTone: () -> Unit,
    layoutEditing: Boolean,
    inputEnabled: Boolean,
    inputResetKey: Any = Unit,
    controlsHidden: Boolean = false,
    draftEditor: Boolean = false,
    modifier: Modifier = Modifier,
    update: ((AndroidTouchSettings) -> AndroidTouchSettings) -> Unit,
) {
    var resizing by remember(layoutEditing) { mutableStateOf<TouchGroupSize?>(null) }
    val resize = remember(layoutEditing) { { group: TouchGroupSize -> resizing = group } }
    CompositionLocalProvider(LocalTouchResize provides resize.takeIf { layoutEditing }) {
        TouchOverlay(
            client = client,
            mouseOutput = mouseOutput,
            touch = touch,
            onButtonTone = onButtonTone,
            layoutEditing = layoutEditing,
            onSaveAllOffsets = { offsets ->
                update { it.copy(offsets = it.offsets + offsets) }
            },
            onButtonEdit = { edited ->
                update { it.copy(buttonAppearances = edited.buttonAppearances, keyboardButtons = edited.keyboardButtons) }
            },
            onKeyboardButtonAdd = { actionId ->
                newKeyboardOverlayButton(actionId)?.let { button ->
                    update { it.withKeyboardButtonAdded(button) }
                }
            },
            onKeyboardButtonRemove = { buttonId ->
                update { it.withKeyboardButtonRemoved(buttonId) }
            },
            onKeyboardStickVisibleChange = { visible ->
                update { it.withControlVisible(TouchControlGroup.LeftStick, visible) }
            },
            onKeyboardStickChange = { scale, sprint ->
                update { it.copy(leftStickScale = scale, keyboardSprintLock = sprint) }
            },
            inputEnabled = inputEnabled,
            inputResetKey = inputResetKey,
            controlsHidden = controlsHidden,
            draftEditor = draftEditor,
            modifier = modifier,
        )
    }
    if (layoutEditing) resizing?.let { group ->
        TouchStickSizeDialog(
            title = stringResource(group.title),
            scale = group.value(touch),
            onSave = { value, _ -> update { group.resize(it, value) } },
            onRemove = null,
            onDismiss = { resizing = null },
        )
    }
}

/** Editor chrome can be moved away from any control, including controls in the middle. */
@Composable
internal fun TouchLayoutEditorPanel(
    onDone: () -> Unit,
    modifier: Modifier = Modifier,
    tools: (@Composable RowScope.() -> Unit)? = null,
    adjustments: (@Composable () -> Unit)? = null,
) {
    BoxWithConstraints(modifier.safeDrawingPadding().padding(8.dp)) {
        // Leave the top shoulder buttons clear in portrait and the middle clear during play.
        var offset by remember(maxWidth, maxHeight) { mutableStateOf(TouchOffset()) }
        val compactTools = tools != null && maxWidth < 340.dp
        val dock = when {
            maxHeight > maxWidth -> androidx.compose.ui.BiasAlignment(0f, -0.35f)
            tools != null -> Alignment.Center
            else -> Alignment.TopCenter
        }
        Column(
            modifier = Modifier.align(dock)
                .draggableTouchOverlay(true, offset.x.dp, offset.y.dp, { x, y -> offset = TouchOffset(x, y) })
                .widthIn(max = 360.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Surface(
                shape = RoundedCornerShape(20.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.96f),
                contentColor = MaterialTheme.colorScheme.onSurface,
                shadowElevation = 4.dp,
            ) {
                Column(Modifier.padding(horizontal = 8.dp, vertical = 4.dp)) {
                    Row(
                        Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Icon(Icons.Rounded.DragIndicator,
                            contentDescription = stringResource(R.string.touch_drag_label),
                            modifier = Modifier.size(24.dp))
                        if (tools == null) {
                            Text(stringResource(R.string.touch_layout_edit_hint),
                                modifier = Modifier.weight(1f).padding(horizontal = 8.dp),
                                style = MaterialTheme.typography.bodySmall)
                        } else tools()
                        Button(
                            onClick = onDone,
                            shape = RoundedCornerShape(999.dp),
                            contentPadding = PaddingValues(horizontal = if (compactTools) 6.dp else 14.dp, vertical = 8.dp),
                        ) {
                            if (!compactTools) {
                                Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(Modifier.width(4.dp))
                            }
                            Text(stringResource(if (tools == null) R.string.stream_panel_done else R.string.touch_editor_save),
                                style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
                        }
                    }
                    if (adjustments != null) adjustments()
                    else if (tools != null) {
                        Text(stringResource(R.string.touch_layout_edit_hint),
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                            style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        }
    }
}
