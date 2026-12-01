package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.Column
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
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.ControlNavigationRow

@Composable
internal fun GameTouchLayoutPicker(
    gameKey: String,
    gameTitle: String?,
    layouts: GameTouchLayouts?,
    viewModel: OpenNowViewModel,
) {
    GameTouchLayoutPicker(
        gameTitle = gameTitle,
        layouts = layouts ?: GameTouchLayouts(),
        onSelect = { viewModel.selectGameTouchLayout(gameKey, it) },
        onCreate = { viewModel.createGameTouchLayout(gameKey, it) },
        onDelete = { viewModel.deleteGameTouchLayout(gameKey, it) },
    )
}

@Composable
internal fun GameTouchLayoutPicker(
    gameTitle: String?,
    layouts: GameTouchLayouts,
    onSelect: (String?) -> Unit,
    onCreate: (String) -> Unit,
    onDelete: (String) -> Unit,
) {
    var open by rememberSaveable { mutableStateOf(false) }
    var creating by rememberSaveable { mutableStateOf(false) }
    var name by rememberSaveable { mutableStateOf("") }
    var deletingId by rememberSaveable { mutableStateOf<String?>(null) }
    val selected = layouts.selected
    val defaultName = stringResource(R.string.game_touch_layout_default)
    ControlNavigationRow(
        label = stringResource(R.string.game_touch_layouts),
        value = selected?.name ?: defaultName,
        onClick = { open = true },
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
                    if (selected != null) {
                        TextButton(onClick = { deletingId = selected.id }) {
                            Text(stringResource(R.string.game_touch_layout_delete_selected))
                        }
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
