package com.opencloudgaming.opennow

import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
internal fun TouchPresetLibrary(
    presets: List<TouchControlPreset>,
    onChange: (List<TouchControlPreset>) -> Unit,
    onSave: () -> Unit,
    onExamples: () -> Unit,
    onCommunity: () -> Unit,
) {
    val context = LocalContext.current
    val clipboard = context.getSystemService(android.content.ClipboardManager::class.java)
    val scope = rememberCoroutineScope()
    var importing by remember { mutableStateOf(false) }
    var pending by remember { mutableStateOf<TouchControlPreset?>(null) }
    pending?.let { preset ->
        PresetImportPreview(preset, { pending = null }, canImport = presets.size < MAX_TOUCH_PRESETS) {
            onChange(presets + preset)
            pending = null
            Toast.makeText(context, R.string.touch_preset_import_done, Toast.LENGTH_SHORT).show()
        }
    }
    val canAdd = presets.size < MAX_TOUCH_PRESETS && !importing
    fun readPreset(fromFile: Boolean = false, read: () -> String?) {
        importing = true
        scope.launch(Dispatchers.Main.immediate) {
            try {
                val preset = withContext(Dispatchers.IO) {
                    runCatching { read()?.let { importLocalPreset(it, fromFile) } }.getOrNull()
                }
                if (preset == null) Toast.makeText(context, R.string.touch_preset_invalid, Toast.LENGTH_SHORT).show()
                else pending = preset
            } finally {
                importing = false
            }
        }
    }
    val openFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri?.scheme == "content") readPreset(fromFile = true) {
            context.contentResolver.openInputStream(uri)?.bufferedReader()?.use { reader ->
                val buffer = CharArray(8192)
                val text = StringBuilder()
                while (true) {
                    val count = reader.read(buffer)
                    if (count <= 0) break
                    if (text.length + count > MAX_TOUCH_PRESET_FILE) return@use null
                    text.append(buffer, 0, count)
                }
                text.toString().removePrefix("\uFEFF")
            }
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
        ControlSection("") {
            ControlNavigationRow(stringResource(R.string.touch_preset_save_current), onSave,
                enabled = canAdd, leadingIcon = Icons.Outlined.Add)
            ControlNavigationRow(stringResource(R.string.touch_preset_examples), onExamples, leadingIcon = Icons.Outlined.Palette)
            ControlNavigationRow(stringResource(R.string.touch_community), onCommunity,
                value = stringResource(R.string.touch_preset_browse), leadingIcon = Icons.Outlined.Public)
            ControlNavigationRow(stringResource(R.string.touch_share_preset), { openPresetSite(context, "?share=1") },
                enabled = presets.isNotEmpty(), leadingIcon = Icons.Outlined.Share,
                value = stringResource(if (presets.isEmpty()) R.string.touch_preset_no_saved else R.string.touch_share_hint))
        }
        if (presets.size >= MAX_TOUCH_PRESETS) Text(stringResource(R.string.touch_preset_limit))
        ControlSection(stringResource(R.string.touch_preset_import)) {
            ControlNavigationRow(stringResource(R.string.touch_import_file), { openFile.launch(arrayOf("*/*")) },
                enabled = canAdd, value = "YAML · JSON", leadingIcon = Icons.Outlined.FolderOpen)
            ControlNavigationRow(stringResource(R.string.touch_import_clipboard), {
                // Read only literal text. Never resolve a clipboard URI or launch an embedded intent.
                val code = clipboard?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text
                    ?.takeIf { it.length <= MAX_TOUCH_PRESET_CODE }?.toString()
                readPreset { code }
            }, enabled = canAdd, leadingIcon = Icons.Outlined.ContentPaste)
        }
        if (presets.isNotEmpty()) SettingsGroupHeading(stringResource(R.string.touch_preset_library))
    }
}

@Composable
internal fun SavedTouchPreset(
    preset: TouchControlPreset,
    touch: AndroidTouchSettings,
    onChange: (AndroidTouchSettings) -> Unit,
    onReplace: (TouchControlPreset) -> Unit,
    onDelete: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current
    val window = LocalWindowInfo.current.containerSize
    val viewport = with(LocalDensity.current) { TouchViewport(window.width / density, window.height / density) }
    var confirm by rememberSaveable { mutableStateOf(false) }
    fun notice(message: Int) = Toast.makeText(context, message, Toast.LENGTH_SHORT).show()
    var preparing by remember(preset.id) { mutableStateOf(false) }
    var pendingYaml by remember(preset.id) { mutableStateOf<String?>(null) }
    val saveFile = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/yaml")) { uri ->
        val prepared = pendingYaml
        pendingYaml = null
        if (uri?.scheme == "content") scope.launch(Dispatchers.Main.immediate) {
            val ok = withContext(Dispatchers.IO) {
                runCatching {
                    // Rebuild if Android recreated the activity while the picker was open.
                    val yaml = prepared ?: exportTouchPreset(preset.withSourceViewport(viewport))
                    require(yaml.length <= MAX_TOUCH_PRESET_FILE)
                    checkNotNull(context.contentResolver.openOutputStream(uri, "wt")).bufferedWriter().use { it.write(yaml) }
                }.isSuccess
            }
            notice(if (ok) R.string.touch_preset_saved else R.string.touch_preset_failed)
        }
    }
    ControlSection("") {
        Text(preset.name, style = MaterialTheme.typography.titleMedium)
        Text(listOf(preset.genre.name, preset.description).filter(String::isNotBlank).joinToString(" · "),
            color = controlRowStyle().supportingColor, style = MaterialTheme.typography.bodySmall)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { onChange(touch.applyingTouchPreset(preset)); notice(R.string.touch_preset_applied) }) {
                Text(stringResource(R.string.touch_preset_load))
            }
            OutlinedButton(enabled = !preparing && pendingYaml == null, onClick = {
                preparing = true
                scope.launch {
                    val yaml = withContext(Dispatchers.Default) {
                        runCatching { exportTouchPreset(preset.withSourceViewport(viewport)) }.getOrNull()
                    }
                    preparing = false
                    when {
                        yaml == null -> notice(R.string.touch_preset_failed)
                        yaml.length > MAX_TOUCH_PRESET_FILE -> notice(R.string.game_touch_layout_share_too_large)
                        else -> {
                            pendingYaml = yaml
                            saveFile.launch(preset.name.replace(Regex("[^\\p{L}\\p{N} _-]"), "_") + ".yaml")
                        }
                    }
                }
            }) { Text(stringResource(R.string.touch_preset_export_yaml)) }
            OutlinedButton(onClick = {
                scope.launch(Dispatchers.Main.immediate) {
                    val code = withContext(Dispatchers.Default) {
                        runCatching { preset.withSourceViewport(viewport).shareText() }.getOrNull()
                    }
                    if (code == null) notice(R.string.touch_preset_failed)
                    else if (code.text.length <= MAX_TOUCH_PRESET_CODE) {
                        val copied = runCatching { clipboard.setText(AnnotatedString(code.text)) }.isSuccess
                        notice(when {
                            !copied -> R.string.touch_preset_failed
                            code.omittedImages -> R.string.touch_preset_without_images
                            else -> R.string.touch_preset_copy_done
                        })
                    } else notice(R.string.game_touch_layout_share_too_large)
                }
            }) { Text(stringResource(R.string.touch_preset_copy)) }
        }
        FlowRow {
            TextButton(onClick = {
                onReplace(preset.copy(controls = touch.normalizedPresetControls()))
                notice(R.string.touch_preset_saved)
            }) { Text(stringResource(R.string.touch_preset_replace)) }
            TextButton(onClick = { confirm = true }) {
                Text(stringResource(R.string.touch_preset_delete), color = MaterialTheme.colorScheme.error)
            }
        }
    }
    if (confirm) AlertDialog(
        onDismissRequest = { confirm = false },
        title = { Text(stringResource(R.string.touch_preset_confirm_delete, preset.name)) },
        confirmButton = { TextButton(onClick = { confirm = false; onDelete() }) { Text(stringResource(R.string.touch_preset_delete)) } },
        dismissButton = { TextButton(onClick = { confirm = false }) { Text(stringResource(R.string.touch_editor_cancel)) } },
    )
}

@Composable
internal fun SaveTouchPreset(touch: AndroidTouchSettings, onSave: (TouchControlPreset) -> Unit) {
    var name by rememberSaveable { mutableStateOf("") }
    var description by rememberSaveable { mutableStateOf("") }
    var genre by rememberSaveable { mutableStateOf(TouchPresetGenre.Custom) }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        OutlinedTextField(name, { name = it.take(64) }, singleLine = true,
            label = { Text(stringResource(R.string.touch_preset_name)) }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(description, { description = it.take(240) }, maxLines = 3,
            label = { Text(stringResource(R.string.touch_preset_description)) }, modifier = Modifier.fillMaxWidth())
        Text(stringResource(R.string.touch_preset_genre), style = MaterialTheme.typography.labelLarge)
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TouchPresetGenre.entries.forEach { entry ->
                FilterChip(selected = genre == entry, onClick = { genre = entry }, label = { Text(entry.name) })
            }
        }
        Button(onClick = { onSave(newTouchPreset(name, touch, genre, description)) },
            enabled = name.isNotBlank(), modifier = Modifier.fillMaxWidth()) {
            Text(stringResource(R.string.touch_preset_save))
        }
    }
}

@Composable
internal fun TouchExamples(touch: AndroidTouchSettings, onChange: (AndroidTouchSettings) -> Unit) {
    val context = LocalContext.current
    fun apply(next: AndroidTouchSettings) {
        onChange(next)
        Toast.makeText(context, R.string.touch_preset_applied, Toast.LENGTH_SHORT).show()
    }
    Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
        ControlSection(stringResource(R.string.controls_templates)) {
            clawPresets().forEach { preset ->
                ControlActionRow(preset.name, stringResource(R.string.touch_preset_load),
                    { apply(touch.applyingGamepadStarter(preset)) }, value = preset.description)
            }
        }
        ControlSection(stringResource(R.string.touch_presets_builtin)) {
            remember { builtinTouchPresets() }.forEach { preset ->
                ControlActionRow(preset.name, stringResource(R.string.touch_preset_load),
                    { apply(touch.applyingGamepadStarter(preset)) }, value = preset.description)
            }
        }
        ControlSection(stringResource(R.string.touch_themes)) {
            TouchControllerSkinPreview(touch.touchControllerStyle, touch.touchSkinTint, touch.opacity,
                touch.buttonBackgroundOpacity, touch.touchButtonLabels)
            TouchTheme.entries.forEach { theme ->
                ControlActionRow(stringResource(theme.titleRes), stringResource(R.string.touch_preset_load),
                    { apply(theme.apply(touch)) })
            }
        }
    }
}

@Composable
internal fun clawPresets(): List<TouchControlPreset> = listOf(
    R.string.controls_two to R.string.controls_two_hint,
    R.string.controls_three to R.string.controls_three_hint,
    R.string.controls_four to R.string.controls_four_hint,
).mapIndexed { index, (name, hint) ->
    val fingers = index + 2
    TouchControlPreset("claw-$fingers", stringResource(name), remember(fingers) { clawControls(fingers) },
        description = stringResource(hint))
}
