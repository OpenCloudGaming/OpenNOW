package com.opencloudgaming.opennow

import android.widget.Toast
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ArrowUpward
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import com.opencloudgaming.opennow.ui.controls.ControlActionRow
import com.opencloudgaming.opennow.ui.controls.ControlSection
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
private fun controllerApi(): ControllerPresetsApi {
    val app = LocalContext.current.applicationContext as OpenNowApplication
    return remember(app) { ControllerPresetsApi(app.httpClient, voterKey = { presetVoterKey(app) }) }
}

@Composable
internal fun CommunityTouchPresets(
    presets: List<TouchControlPreset>,
    onChange: (List<TouchControlPreset>) -> Unit,
    modifier: Modifier = Modifier,
    api: ControllerPresetsApi = controllerApi(),
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var voting by remember { mutableStateOf(emptySet<String>()) }
    var refreshing by remember { mutableStateOf(false) }
    var entries by remember { mutableStateOf<List<CommunityPreset>?>(null) }
    var failed by remember { mutableStateOf(false) }
    var attempt by remember { mutableIntStateOf(0) }
    var importing by remember { mutableStateOf<ControllerLink.Import?>(null) }
    val lifecycle = LocalLifecycleOwner.current
    LaunchedEffect(attempt, lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            failed = false
            if (voting.isNotEmpty()) return@repeatOnLifecycle
            refreshing = true
            try {
                entries = api.list()
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) { failed = true }
            finally { refreshing = false }
        }
    }
    var query by rememberSaveable { mutableStateOf("") }
    val matches = remember(entries, query) {
        val term = query.trim()
        if (term.isEmpty()) entries.orEmpty() else entries.orEmpty().filter { preset ->
            preset.name.contains(term, ignoreCase = true) ||
                preset.author?.contains(term, ignoreCase = true) == true ||
                preset.description.contains(term, ignoreCase = true) ||
                preset.genre.contains(term, ignoreCase = true)
        }
    }
    LazyColumn(modifier, contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            NativeSearchField(
                query = query,
                onQueryChange = { query = it },
                placeholder = stringResource(R.string.touch_preset_search),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (failed) item {
            ControlActionRow(stringResource(R.string.touch_preset_failed), stringResource(R.string.touch_preset_retry), { attempt++ })
        } else if (entries == null) item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
        else if (entries.isNullOrEmpty()) item { Text(stringResource(R.string.touch_preset_empty)) }
        else if (matches.isEmpty()) item { Text(stringResource(R.string.touch_preset_no_matches)) }
        items(matches, key = { it.id }) { item ->
            ControlSection("") {
                Text(item.name, style = MaterialTheme.typography.titleMedium)
                item.author?.let {
                    Text(stringResource(R.string.touch_preset_author, it), style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (item.description.isNotBlank()) Text(item.description, style = MaterialTheme.typography.bodyMedium)
                Text(item.genre.replaceFirstChar(Char::uppercase),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = { importing = ControllerLink.Import(item.id) }) {
                        Text(stringResource(R.string.touch_preset_preview))
                    }
                    FilterChip(
                        selected = item.voted,
                        enabled = !refreshing && item.id !in voting,
                        onClick = {
                            if (item.id in voting) return@FilterChip
                            voting += item.id
                            scope.launch {
                                try {
                                    val result = api.vote(item.id, !item.voted)
                                    entries = entries?.map {
                                        if (it.id == item.id) it.copy(voted = result.voted, votes = result.votes) else it
                                    }
                                } catch (e: CancellationException) { throw e }
                                catch (_: Exception) {
                                    Toast.makeText(context, R.string.touch_preset_vote_failed, Toast.LENGTH_SHORT).show()
                                } finally { voting -= item.id }
                            }
                        },
                        leadingIcon = {
                            Icon(Icons.Outlined.ArrowUpward,
                                stringResource(if (item.voted) R.string.touch_preset_unvote else R.string.touch_preset_vote),
                                Modifier.size(FilterChipDefaults.IconSize))
                        },
                        label = { Text(item.votes.toString()) },
                    )
                }
            }
        }
    }
    importing?.let { ControllerLinkDialog(it, presets, onChange, { importing = null }, api) }
}

@Composable
internal fun ControllerLinkDialog(
    link: ControllerLink,
    presets: List<TouchControlPreset>,
    onChange: (List<TouchControlPreset>) -> Unit,
    onClose: () -> Unit,
    api: ControllerPresetsApi = controllerApi(),
) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    var attempt by remember { mutableIntStateOf(0) }
    var downloaded by remember(link) { mutableStateOf<TouchControlPreset?>(null) }
    var share by remember(link) { mutableStateOf<ControllerShareStatus?>(null) }
    var selectedId by remember(link) { mutableStateOf<String?>(null) }
    var sending by remember(link) { mutableStateOf(false) }
    var showRules by remember(link, selectedId) { mutableStateOf(false) }
    var failure by remember(link) { mutableStateOf<String?>(null) }
    val selected = presets.find { it.id == selectedId }
    val reviewId = share?.takeIf { it.selected }?.reviewId
    val window = LocalWindowInfo.current.containerSize
    val viewport = with(LocalDensity.current) { TouchViewport(window.width / density, window.height / density) }
    fun failed(e: Exception) {
        if (e is CancellationException) throw e
        failure = when {
            e is InvalidControllerPreset -> context.getString(R.string.touch_preset_invalid)
            e is ControllerRequestError && e.status == 404 && link is ControllerLink.Share -> context.getString(R.string.touch_preset_expired)
            e is ControllerRequestError && e.status == 400 -> e.detail ?: context.getString(R.string.touch_preset_failed)
            else -> context.getString(R.string.touch_preset_failed)
        }
    }
    LaunchedEffect(link, attempt, sending, lifecycle) {
        if (sending || failure != null || share?.selected == true) return@LaunchedEffect
        try {
            when (link) {
                is ControllerLink.Import -> downloaded = api.download(link.id)
                is ControllerLink.Share -> lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                    while (share?.selected != true) {
                        share = api.pick(link.token)
                        if (share?.selected != true) delay(4000)
                    }
                }
            }
        } catch (e: Exception) { failed(e) }
    }
    downloaded?.let { preset ->
        PresetImportPreview(preset, onClose, canImport = presets.size < MAX_TOUCH_PRESETS) {
            onChange(presets + preset)
            Toast.makeText(context, R.string.touch_preset_import_done, Toast.LENGTH_SHORT).show()
            onClose()
        }
        return
    }
    TouchEditorDialog(
        title = stringResource(if (link is ControllerLink.Share) R.string.touch_preset_choose else R.string.touch_preset_review),
        onDismiss = onClose,
        actions = {
            TextButton(onClick = onClose) { Text(stringResource(R.string.touch_editor_close)) }
            if (failure != null) TextButton(onClick = { failure = null; attempt++ }) { Text(stringResource(R.string.touch_preset_retry)) }
            else if (reviewId != null) {
                Button(onClick = {
                    if (openPresetSite(context, "?review=" + android.net.Uri.encode(reviewId))) onClose()
                }) { Text(stringResource(R.string.touch_preset_review_online)) }
            } else if (link is ControllerLink.Share && selected != null && share?.selected == false) {
                Button(enabled = !sending, onClick = { showRules = true }) {
                    Text(stringResource(R.string.touch_preset_send))
                }
            }
        },
    ) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            when {
                failure != null -> Text(failure.orEmpty(), color = MaterialTheme.colorScheme.error)
                sending -> Text(stringResource(R.string.touch_preset_sending))
                share?.selected == true -> Text(stringResource(R.string.touch_preset_selected))
                share != null -> {
                    share?.author?.let { Text(stringResource(R.string.touch_preset_publish_as, it)) }
                    Text(stringResource(R.string.touch_preset_match, share?.code.orEmpty()))
                    if (presets.isEmpty()) Text(stringResource(R.string.touch_preset_no_saved))
                    presets.forEach { preset ->
                        if (preset.id == selectedId) Button(onClick = { selectedId = null }, modifier = Modifier.fillMaxWidth()) {
                            Text(preset.name)
                        } else OutlinedButton(onClick = { selectedId = preset.id }, modifier = Modifier.fillMaxWidth()) {
                            Text(preset.name)
                        }
                    }
                }
                else -> Text(stringResource(R.string.touch_preset_loading))
            }
        }
    }
    if (showRules && link is ControllerLink.Share && selected != null && share?.selected == false) {
        AlertDialog(
            onDismissRequest = { showRules = false },
            title = { Text(stringResource(R.string.touch_share_rules_title)) },
            text = { Text(stringResource(R.string.touch_share_rules)) },
            dismissButton = {
                TextButton(onClick = { showRules = false }) { Text(stringResource(R.string.action_cancel)) }
            },
            confirmButton = {
                Button(enabled = !sending, onClick = {
                    showRules = false
                    sending = true
                    scope.launch {
                        try {
                            share = api.pick(link.token, selected.withSourceViewport(viewport))
                        } catch (e: Exception) { failed(e) }
                        finally { sending = false }
                    }
                }) { Text(stringResource(R.string.touch_share_acknowledge)) }
            },
        )
    }
}
