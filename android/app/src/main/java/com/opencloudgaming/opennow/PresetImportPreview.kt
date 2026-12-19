package com.opencloudgaming.opennow

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.activity.compose.LocalActivity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Fullscreen
import androidx.compose.material.icons.outlined.FullscreenExit
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp

// Keep the overlay's edge correction inside the simulated screen, even when the dialog scrolls.
internal class TouchPreviewViewport {
    var coordinates: LayoutCoordinates? = null
}

internal val LocalTouchPreview = staticCompositionLocalOf<TouchPreviewViewport?> { null }

@Composable
internal fun PresetImportPreview(
    preset: TouchControlPreset,
    onDismiss: () -> Unit,
    canImport: Boolean = true,
    onImport: () -> Unit,
) {
    val window = LocalWindowInfo.current.containerSize
    var expanded by remember(preset.id) { mutableStateOf(false) }
    var confirming by remember(preset.id) { mutableStateOf(false) }
    val screen = IntSize(maxOf(window.width, window.height).coerceAtLeast(1),
        minOf(window.width, window.height).coerceAtLeast(1))
    val controls = remember(preset) { preset.controls.copy(enabled = true) }
    val actions: @Composable () -> Unit = {
        if (expanded) {
            IconButton(onClick = { expanded = false }) {
                Icon(Icons.Outlined.FullscreenExit, stringResource(R.string.touch_preset_collapse))
            }
        } else {
            IconButton(onClick = { expanded = true }) {
                Icon(Icons.Outlined.Fullscreen, stringResource(R.string.touch_preset_expand))
            }
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.stream_panel_exit)) }
        }
        Button(onClick = { confirming = true }, enabled = canImport) {
            Text(stringResource(R.string.touch_preset_import))
        }
    }
    if (expanded) {
        val activity = LocalActivity.current as? MainActivity
        DisposableEffect(activity) {
            activity?.setPresetFullscreen(true)
            onDispose { activity?.setPresetFullscreen(false) }
        }
        Dialog(
            onDismissRequest = { expanded = false },
            properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
        ) {
            val dialog = LocalView.current.parent as? DialogWindowProvider
            LaunchedEffect(dialog) { dialog?.window?.let { applyOpenNowSystemBars(it, true) } }
            Box(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
                PresetCanvas(controls, screen, Modifier.aspectRatio(screen.width.toFloat() / screen.height))
                Surface(
                    modifier = Modifier.align(Alignment.TopCenter).displayCutoutPadding().padding(top = 8.dp),
                    shape = MaterialTheme.shapes.extraLarge,
                    tonalElevation = 6.dp,
                ) {
                    Row(Modifier.padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)) { actions() }
                }
            }
        }
    } else {
        TouchEditorDialog(title = preset.name, wideLayout = true, onDismiss = onDismiss, actions = actions) {
            Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth()) {
                if (!canImport) Text(stringResource(R.string.touch_preset_limit), color = MaterialTheme.colorScheme.error)
                PresetCanvas(controls, screen, Modifier.aspectRatio(screen.width.toFloat() / screen.height))
            }
        }
    }
    if (confirming) {
        AlertDialog(
            onDismissRequest = { confirming = false },
            title = { Text(stringResource(R.string.touch_preset_risk)) },
            text = { Text(stringResource(R.string.touch_preset_warning)) },
            dismissButton = {
                TextButton(onClick = { confirming = false }) { Text(stringResource(R.string.action_cancel)) }
            },
            confirmButton = {
                Button(onClick = { confirming = false; onImport() }, enabled = canImport) {
                    Text(stringResource(R.string.touch_preset_confirm))
                }
            },
        )
    }
}

@Composable
private fun PresetCanvas(controls: AndroidTouchSettings, screen: IntSize, modifier: Modifier) {
    Box(modifier.clip(MaterialTheme.shapes.medium)
        .background(Brush.linearGradient(listOf(Color(0xFF344355), Color(0xFF151C26))))
        .testTag("preset-preview")) {
        val viewport = remember { TouchPreviewViewport() }
        CompositionLocalProvider(LocalTouchPreview provides viewport) {
            // Measure at streaming resolution, then scale the finished layout as one unit.
            ConfigurableTouchOverlay(
                client = PreviewInput,
                mouseOutput = null,
                touch = controls,
                onButtonTone = {},
                layoutEditing = false,
                inputEnabled = false,
                draftEditor = true,
                update = {},
                modifier = Modifier.fillMaxSize().clearAndSetSemantics { }
                    .layout { measurable, bounds ->
                        val child = measurable.measure(Constraints.fixed(screen.width, screen.height))
                        val scale = bounds.maxWidth.toFloat() / screen.width
                        layout(bounds.maxWidth, bounds.maxHeight) {
                            child.placeWithLayer(0, 0) {
                                transformOrigin = TransformOrigin(0f, 0f)
                                scaleX = scale
                                scaleY = scale
                            }
                        }
                    }.onPlaced { viewport.coordinates = it },
            )
        }
    }
}
