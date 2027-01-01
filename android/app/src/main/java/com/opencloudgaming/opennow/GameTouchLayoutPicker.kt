package com.opencloudgaming.opennow

import android.content.Intent
import android.widget.Toast
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.ControlNavigationRow

@Composable
internal fun GameTouchLayoutPicker(
    gameKey: String,
    gameTitle: String?,
    layouts: GameTouchLayouts?,
    touchSettings: AndroidTouchSettings,
    keyboardOverlayActive: Boolean,
    viewModel: OpenNowViewModel,
    onKeyboardLayout: () -> Unit = {},
) {
    GameTouchLayoutPicker(
        gameTitle = gameTitle,
        layouts = layouts ?: GameTouchLayouts(),
        onSelect = { viewModel.selectGameTouchLayout(gameKey, it) },
        onCreate = { viewModel.createGameTouchLayout(gameKey, it) },
        onDelete = { viewModel.deleteGameTouchLayout(gameKey, it) },
        onAdd = { name, controls ->
            viewModel.addGameTouchLayout(gameKey, name, controls)
            if (controls.keyboardModeEnabled) onKeyboardLayout()
        },
        hudBase = touchSettings.takeIf { keyboardOverlayActive },
    )
}

@Composable
internal fun GameTouchLayoutPicker(
    gameTitle: String?,
    layouts: GameTouchLayouts,
    onSelect: (String?) -> Unit,
    onCreate: (String) -> Unit,
    onDelete: (String) -> Unit,
    onAdd: ((String, AndroidTouchSettings) -> Unit)? = null,
    hudBase: AndroidTouchSettings? = null,
    checkHudSupport: suspend () -> Boolean = ::isGameTouchHudSupported,
) {
    val context = LocalContext.current
    val shareScope = rememberCoroutineScope()
    var open by rememberSaveable { mutableStateOf(false) }
    var creating by rememberSaveable { mutableStateOf(false) }
    var name by rememberSaveable { mutableStateOf("") }
    var deletingId by rememberSaveable { mutableStateOf<String?>(null) }
    var importing by rememberSaveable { mutableStateOf(false) }
    var generating by rememberSaveable { mutableStateOf(false) }
    val hudSupported = if (open && onAdd != null) {
        produceState(false) { value = checkHudSupport() }.value
    } else {
        false
    }
    val selected = layouts.selected
    val defaultName = stringResource(R.string.game_touch_layout_default)
    ControlNavigationRow(
        label = stringResource(R.string.game_touch_layouts),
        value = selected?.name ?: defaultName,
        onClick = {
            generating = false
            open = true
        },
    )
    val deleting = deletingId?.let { id -> layouts.layouts.firstOrNull { it.id == id } }
    when {
        deleting != null -> AlertDialog(
            onDismissRequest = { deletingId = null },
            title = { Text(stringResource(R.string.game_touch_layout_delete_title, deleting.name)) },
            text = { Text(stringResource(R.string.game_touch_layout_delete_hint)) },
            confirmButton = {
                TextButton(onClick = { onDelete(deleting.id); deletingId = null }) {
                    Text(stringResource(R.string.touch_preset_delete))
                }
            },
            dismissButton = {
                TextButton(onClick = { deletingId = null }) { Text(stringResource(R.string.action_cancel)) }
            },
        )
        creating -> AlertDialog(
            onDismissRequest = { creating = false },
            title = { Text(stringResource(R.string.game_touch_layout_new)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Text(stringResource(R.string.game_touch_layout_new_hint, selected?.name ?: defaultName))
                    OutlinedTextField(
                        value = name,
                        onValueChange = { name = it.filterNot(Char::isISOControl).take(MAX_GAME_TOUCH_LAYOUT_NAME_LENGTH) },
                        label = { Text(stringResource(R.string.game_touch_layout_name)) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                    )
                }
            },
            confirmButton = {
                TextButton(
                    enabled = name.isNotBlank(),
                    onClick = { onCreate(name); creating = false; open = false },
                ) {
                    Text(stringResource(R.string.action_save))
                }
            },
            dismissButton = {
                TextButton(onClick = { creating = false }) { Text(stringResource(R.string.action_cancel)) }
            },
        )
        importing && onAdd != null -> ImportGameTouchLayoutDialog(
            onDismiss = { importing = false },
            onImport = { preset ->
                onAdd(preset.name, preset.controls)
                importing = false
                open = false
            },
        )
        generating && onAdd != null && hudBase != null && hudSupported -> GameTouchHudDialog(
            gameTitle = gameTitle.orEmpty(),
            onDismiss = { generating = false },
            onSave = { layoutName, buttons ->
                onAdd(layoutName, hudBase.withGeneratedHud(buttons))
                generating = false
                open = false
            },
        )
        open -> AlertDialog(
            onDismissRequest = { open = false },
            title = { Text(stringResource(R.string.game_touch_layouts)) },
            text = {
                Column {
                    gameTitle?.takeIf(String::isNotBlank)?.let {
                        Text(it, style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(bottom = 8.dp))
                    }
                    LazyColumn(Modifier.weight(1f, fill = false).heightIn(max = 240.dp).selectableGroup()) {
                        item {
                            GameTouchLayoutOption(defaultName, selected == null) {
                                onSelect(null)
                                open = false
                            }
                        }
                        items(layouts.layouts, key = { it.id }) { layout ->
                            GameTouchLayoutOption(layout.name, selected?.id == layout.id) {
                                onSelect(layout.id)
                                open = false
                            }
                        }
                    }
                    FlowRow {
                        if (onAdd != null) {
                            TextButton(onClick = { importing = true }) {
                                Text(stringResource(R.string.game_touch_layout_import))
                            }
                            if (hudSupported) {
                                TextButton(onClick = { generating = true }, enabled = hudBase != null) {
                                    Text(stringResource(R.string.game_touch_layout_generate))
                                }
                            }
                        }
                        if (selected != null) {
                            if (onAdd != null) TextButton(onClick = {
                                shareScope.launch {
                                    val code = withContext(Dispatchers.Default) { selected.shareCode() }
                                    if (code.text.length > MAX_TOUCH_PRESET_CODE) {
                                        Toast.makeText(context, R.string.game_touch_layout_share_too_large, Toast.LENGTH_LONG).show()
                                        return@launch
                                    }
                                    if (code.omittedImages) {
                                        Toast.makeText(context, R.string.touch_preset_without_images, Toast.LENGTH_LONG).show()
                                    }
                                    val send = Intent(Intent.ACTION_SEND).setType("text/plain")
                                        .putExtra(Intent.EXTRA_TEXT, code.text)
                                    context.startActivity(Intent.createChooser(send, null))
                                }
                            }) {
                                Text(stringResource(R.string.game_touch_layout_share))
                            }
                            TextButton(onClick = { deletingId = selected.id }) {
                                Text(stringResource(R.string.game_touch_layout_delete_selected))
                            }
                        }
                    }
                    if (hudSupported && hudBase == null) {
                        Text(stringResource(R.string.game_touch_layout_generate_keyboard_hint),
                            style = MaterialTheme.typography.bodySmall)
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { name = ""; creating = true }) {
                    Text(stringResource(R.string.game_touch_layout_new))
                }
            },
            dismissButton = {
                TextButton(onClick = { open = false }) { Text(stringResource(R.string.touch_editor_close)) }
            },
        )
    }
}

@Composable
private fun ImportGameTouchLayoutDialog(onDismiss: () -> Unit, onImport: (TouchControlPreset) -> Unit) {
    var code by remember { mutableStateOf("") }
    var invalid by remember { mutableStateOf(false) }
    var pending by remember { mutableStateOf<TouchControlPreset?>(null) }
    var parsing by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    pending?.let { preset ->
        PresetImportPreview(preset, { pending = null }) { onImport(preset) }
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.game_touch_layout_import)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Text(stringResource(R.string.game_touch_layout_import_hint))
                OutlinedTextField(
                    value = code,
                    enabled = !parsing,
                    onValueChange = { code = it.take(MAX_TOUCH_PRESET_CODE + 1); invalid = false },
                    label = { Text(stringResource(R.string.touch_preset_code)) },
                    isError = invalid,
                    supportingText = if (invalid) ({ Text(stringResource(R.string.touch_preset_invalid)) }) else null,
                    maxLines = 4,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(enabled = !parsing && code.isNotBlank(), onClick = {
                val input = code
                parsing = true
                scope.launch {
                    pending = withContext(Dispatchers.Default) { importLocalPreset(input) }
                    invalid = pending == null
                    parsing = false
                }
            }) { Text(stringResource(R.string.touch_preset_preview)) }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}

@Composable
private fun GameTouchLayoutOption(name: String, selected: Boolean, onSelect: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth()
            .heightIn(min = 48.dp)
            .selectable(selected = selected, role = Role.RadioButton, onClick = onSelect)
            .padding(vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null)
        Text(name, modifier = Modifier.padding(start = 12.dp))
    }
}

/** Selecting a saved preset takes a per-game snapshot, independent of later global edits. */
@Composable
internal fun LaunchTouchProfileDialog(
    settings: AppSettings,
    layouts: GameTouchLayouts,
    onSelect: (String?) -> Unit,
    onAdd: (TouchControlPreset) -> Unit,
    onDismiss: () -> Unit,
) {
    val templates = clawPresets()
    fun choose(preset: TouchControlPreset) {
        val controls = preset.controls.normalizedTouchControls()
        val name = cleanLayoutName(preset.name)
        val existing = layouts.layouts.firstOrNull { it.name == name && it.controls == controls }
        if (existing == null) onAdd(preset) else onSelect(existing.id)
        onDismiss()
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.game_touch_layouts)) },
        text = {
            LazyColumn(Modifier.selectableGroup()) {
                item {
                    GameTouchLayoutOption(stringResource(R.string.game_touch_layout_default), layouts.selected == null) {
                        onSelect(null)
                        onDismiss()
                    }
                }
                items(layouts.layouts) { layout ->
                    GameTouchLayoutOption(layout.name, layouts.selectedId == layout.id) {
                        onSelect(layout.id)
                        onDismiss()
                    }
                }
                if (settings.touchControlPresets.isNotEmpty()) {
                    item { ProfileHeading(stringResource(R.string.controls_saved)) }
                    items(settings.touchControlPresets) { preset ->
                        GameTouchLayoutOption(preset.name, false) { choose(preset) }
                    }
                }
                item { ProfileHeading(stringResource(R.string.controls_templates)) }
                items(templates) { preset ->
                    GameTouchLayoutOption(preset.name, false) {
                        choose(preset.copy(controls = settings.androidTouch.applyingGamepadStarter(preset)))
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) }
        },
    )
}

@Composable
private fun ProfileHeading(label: String) {
    Text(label, Modifier.padding(vertical = 8.dp), style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary)
}
