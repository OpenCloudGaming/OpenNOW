package com.opencloudgaming.opennow

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

private const val GEMINI_NANO_DEVICE_SUPPORT_URL = "https://developers.google.com/ml-kit/genai/#device-support"

@Composable
internal fun GameTouchHudDialog(
    gameTitle: String,
    onDismiss: () -> Unit,
    onSave: (String, List<GeneratedHudButton>) -> Unit,
) {
    val context = LocalContext.current
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    val defaultName = stringResource(R.string.game_touch_layout_hud_default_name)
    var name by rememberSaveable { mutableStateOf(defaultName) }
    var pcBindings by rememberSaveable { mutableStateOf("") }
    var screenshot by remember { mutableStateOf<Uri?>(null) }
    var buttons by remember { mutableStateOf(emptyList<GeneratedHudButton>()) }
    var progress by remember { mutableStateOf<Int?>(null) }
    var error by remember { mutableStateOf<Int?>(null) }
    val photoPicker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) {
            screenshot = uri
            buttons = emptyList()
            error = null
        }
    }
    val busy = progress != null
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.game_touch_layout_generate)) },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(stringResource(R.string.game_touch_layout_hud_hint))
                OutlinedButton(enabled = !busy, onClick = {
                    photoPicker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                }) {
                    Text(stringResource(if (screenshot == null) R.string.game_touch_layout_hud_choose
                        else R.string.game_touch_layout_hud_replace))
                }
                if (buttons.isEmpty()) {
                    OutlinedTextField(
                        value = pcBindings,
                        onValueChange = { pcBindings = it.take(320) },
                        label = { Text(stringResource(R.string.game_touch_layout_hud_bindings)) },
                        enabled = !busy,
                        maxLines = 3,
                        modifier = Modifier.fillMaxWidth(),
                    )
                } else {
                    Text(stringResource(R.string.game_touch_layout_hud_review))
                    buttons.forEach { button ->
                        val key = keyboardButtonOption(button.actionId)?.capLabel ?: button.actionId
                        Text(stringResource(R.string.game_touch_layout_hud_binding, button.label, key))
                    }
                    OutlinedTextField(
                        value = name,
                        onValueChange = { name = it.filterNot(Char::isISOControl).take(MAX_GAME_TOUCH_LAYOUT_NAME_LENGTH) },
                        label = { Text(stringResource(R.string.game_touch_layout_name)) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                progress?.let {
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                    Text(stringResource(it))
                }
                error?.let { Text(stringResource(it), color = MaterialTheme.colorScheme.error) }
                if (error == R.string.game_touch_layout_hud_unavailable) {
                    TextButton(onClick = {
                        scope.launch {
                            openExternalUrlOrCopy(
                                context,
                                clipboard,
                                GEMINI_NANO_DEVICE_SUPPORT_URL,
                                context.getString(R.string.game_touch_layout_hud_help_link_copied),
                            )
                        }
                    }) {
                        Text(stringResource(R.string.game_touch_layout_hud_learn_more))
                    }
                }
            }
        },
        confirmButton = {
            if (buttons.isNotEmpty()) {
                TextButton(enabled = name.isNotBlank(), onClick = { onSave(name, buttons) }) {
                    Text(stringResource(R.string.action_save))
                }
            } else {
                TextButton(enabled = screenshot != null && !busy, onClick = {
                    val source = screenshot ?: return@TextButton
                    if (!gameTouchHudGeneratorSupported()) return@TextButton
                    progress = R.string.game_touch_layout_hud_generating
                    error = null
                    scope.launch {
                        try {
                            buttons = withTimeoutOrNull(300_000) {
                                generateGameTouchHud(context, source, gameTitle, pcBindings) {
                                    progress = R.string.game_touch_layout_hud_downloading
                                }
                            }.orEmpty()
                            if (buttons.isEmpty()) error = R.string.game_touch_layout_hud_error
                        } catch (cancel: CancellationException) {
                            throw cancel
                        } catch (_: HudModelUnavailable) {
                            error = R.string.game_touch_layout_hud_unavailable
                        } catch (_: HudModelDownloading) {
                            error = R.string.game_touch_layout_hud_download_in_progress
                        } catch (_: Exception) {
                            error = R.string.game_touch_layout_hud_error
                        } finally {
                            progress = null
                        }
                    }
                }) { Text(stringResource(R.string.game_touch_layout_hud_generate_action)) }
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.action_cancel)) } },
    )
}
