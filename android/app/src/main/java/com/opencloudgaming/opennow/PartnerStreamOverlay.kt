package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.*
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.ControlActionRow
import com.opencloudgaming.opennow.ui.controls.ControlNavigationRow
import com.opencloudgaming.opennow.ui.controls.ControlSection
import com.opencloudgaming.opennow.ui.controls.ControlSwitchRow
import com.opencloudgaming.opennow.ui.theme.OpenNowSpacing
import kotlinx.coroutines.delay

internal enum class PartnerOverlay { Menu, Keyboard, EditTouch, MoveStatus, ConfirmExit }

@Composable
internal fun BoxScope.PartnerStreamOverlay(
    gameKey: String,
    gameTitle: String,
    settings: AppSettings,
    stream: StreamSettings,
    tv: Boolean,
    stats: StreamRuntimeStats,
    viewModel: OpenNowViewModel,
    overlay: PartnerOverlay?,
    show: (PartnerOverlay?) -> Unit,
    touchVisible: Boolean,
    setTouchVisible: (Boolean) -> Unit,
    setMuted: (Boolean) -> Unit,
    openProviderMenu: () -> Unit,
    onExit: () -> Unit,
    controllerMouse: (() -> Unit)? = null,
    capture: StreamCaptureActions? = null,
    keyboardAvailable: Boolean = !gameKey.startsWith(XBOX_GAME_PREFIX),
    nativeTouch: Boolean = false,
    setNativeTouch: ((Boolean) -> Unit)? = null,
    timerRow: (@Composable () -> Unit)? = null,
) {
    val openMenu by rememberUpdatedState {
        if (overlay == null) {
            NativeStreamInputRouter.setStreamUiActive(true)
            viewModel.releasePartnerInput()
            show(PartnerOverlay.Menu)
        }
    }
    DisposableEffect(tv, settings.streamMenuShortcut, settings.stickMenuShortcut) {
        NativeStreamInputRouter.setAndroidTvProfile(tv)
        NativeStreamInputRouter.setStreamMenuShortcuts(settings.streamMenuShortcut, settings.stickMenuShortcut)
        NativeStreamInputRouter.setSystemMenuHandler { openMenu() }
        onDispose {
            NativeStreamInputRouter.setSystemMenuHandler(null)
            NativeStreamInputRouter.setStreamUiActive(false)
            NativeStreamInputRouter.setAndroidTvProfile(false)
            NativeStreamInputRouter.setStreamMenuShortcuts()
        }
    }
    SideEffect { NativeStreamInputRouter.setStreamUiActive(overlay != null) }
    val xbox = gameKey.startsWith(XBOX_GAME_PREFIX)
    val statusItems = availableStreamStatusItems()
    val available = remember(xbox, tv, keyboardAvailable, statusItems) {
        statusItems.filter {
            when (it) {
                StreamStatusItem.Keyboard -> keyboardAvailable
                StreamStatusItem.TouchControls -> !tv
                StreamStatusItem.Latency -> xbox
                StreamStatusItem.Server, StreamStatusItem.PacketLoss, StreamStatusItem.DlssFrameGeneration,
                StreamStatusItem.DlssSuperResolution, StreamStatusItem.DlssRayReconstruction -> false
                else -> true
            }
        }
    }
    val metrics = settings.streamStatsMetrics.copy(
        location = false, packetLoss = false, latency = xbox && settings.streamStatsMetrics.latency,
        dlssFrameGeneration = false, dlssSuperResolution = false, dlssRayReconstruction = false,
    )
    val context = LocalContext.current
    val audio = remember(context) { AndroidNerdAudioController(context.applicationContext) }
    DisposableEffect(audio) { onDispose { audio.release() } }
    val tone = { audio.playButtonTone(settings.controllerUiSounds) }
    var muted by remember { mutableStateOf(false) }
    val visible = settings.showStatsOnLaunch
    val moving = overlay == PartnerOverlay.MoveStatus
    val started = remember { System.currentTimeMillis() }
    val battery = rememberSessionStartBatteryPercent(gameKey)
    if (visible && (overlay == null || moving)) {
        var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
        LaunchedEffect(metrics.playtime) {
            while (metrics.playtime) {
                now = System.currentTimeMillis()
                delay(1000)
            }
        }
        PositionedStatusBar(settings, moving, onMove = { x, y ->
            viewModel.updateSettings(settings.copy(streamStatsCustomX = x, streamStatsCustomY = y))
        }) { position ->
            StreamStatsPill(
                streamStats = stats, streamSettings = stream, style = settings.streamStatsStyle,
                metrics = metrics, sessionStartBatteryPercent = battery, sessionStartedAtMs = started,
                sessionNowMs = now, backgroundAlpha = settings.streamStatsBackgroundAlpha(), serverLocation = null,
                keyboardButtonEnabled = keyboardAvailable && !settings.hideStreamButtons,
                onKeyboardOpen = { if (!moving) show(PartnerOverlay.Keyboard) },
                touchControlsHidden = !touchVisible,
                onTouchControlsToggle = if (!tv && settings.showTouchControlsStatusButton) {
                    { setTouchVisible(!touchVisible) }
                } else null,
                touchControlsToggleEnabled = !moving, modifier = position, appearance = settings.overlay,
            )
        }
    }
    StreamRecordingIndicator(capture?.recordingPhase)
    if (moving) {
        Button(onClick = { show(null) }, modifier = Modifier.align(Alignment.BottomCenter).padding(bottom = 24.dp)) {
            Text(stringResource(R.string.stream_panel_done))
        }
    }
    AnimatedStreamMenu(overlay == PartnerOverlay.Menu, Modifier.align(Alignment.BottomEnd)) {
        var page by remember { mutableStateOf(StreamControlsPage.Main) }
        val summary = listOfNotNull(stats.resolution, stats.fps?.let { stringResource(R.string.boosteroid_fps, it) }, stats.codec)
        StreamPanelFrame(
            gameTitle, summary.joinToString(" · ").ifEmpty { null }, page,
            onBack = { page = StreamControlsPage.Main }, onClose = { show(null) }, onButtonTone = tone,
        ) { current, _ ->
            when (current) {
                StreamControlsPage.StatusBar -> statusBarPageItems(
                    settings = settings, statsVisible = visible, statusBarDragging = moving,
                    touchControlsVisible = touchVisible, availableItems = available,
                    onStatsToggle = { viewModel.updateSettings(settings.copy(showStatsOnLaunch = !visible)) },
                    onStatusBarDraggingToggle = { show(PartnerOverlay.MoveStatus) },
                    onStatsStyleCycle = { viewModel.updateSettings(settings.copy(streamStatsStyle = settings.streamStatsStyle.next())) },
                    onStatsPositionCycle = {
                        viewModel.updateSettings(settings.copy(streamStatsPosition = settings.streamStatsPosition.next(),
                            streamStatsCustomX = null, streamStatsCustomY = null))
                    },
                    onStatusBarItemChange = { item, enabled -> viewModel.updateSettings(item.setEnabled(settings, enabled)) },
                    onStatsBackgroundEnabledChange = { viewModel.updateSettings(settings.copy(streamStatsBackgroundEnabled = it)) },
                    onStatsBackgroundOpacityChange = { viewModel.updateSettings(settings.copy(streamStatsBackgroundOpacity = it)) },
                    onButtonTone = tone,
                )
                StreamControlsPage.TouchControls -> {
                    item {
                        ControlSwitchRow(label = stringResource(R.string.common_visible), checked = touchVisible,
                            onCheckedChange = { tone(); setTouchVisible(it) })
                    }
                    if (setNativeTouch != null) item {
                        ControlSwitchRow(label = stringResource(R.string.stream_input_use_native_touch),
                            checked = nativeTouch, onCheckedChange = {
                                tone()
                                setNativeTouch(it)
                                if (it && !touchVisible) setTouchVisible(true)
                            })
                    }
                    if (!nativeTouch) item {
                        ControlActionRow(label = stringResource(R.string.controls_edit_layout),
                            actionLabel = stringResource(R.string.action_open), onClick = {
                                tone()
                                setTouchVisible(true)
                                show(PartnerOverlay.EditTouch)
                            })
                    }
                    if (!nativeTouch) item {
                        val layouts = settings.gameTouchLayouts[gameKey]
                        val touch = settings.touchSettingsFor(layouts?.selected)
                        GameTouchLayoutPicker(gameKey, gameTitle, layouts, touch, !xbox && touch.keyboardModeEnabled, viewModel)
                    }
                }
                StreamControlsPage.Main -> {
                    if (timerRow != null) item { timerRow() }
                    if (capture != null) item { StreamCaptureButtons(capture, tone) }
                    item {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(OpenNowSpacing.sm)) {
                            OutlinedButton(
                                onClick = {
                                    tone()
                                    if (xbox) { openProviderMenu(); show(null) } else show(PartnerOverlay.Keyboard)
                                },
                                modifier = Modifier.weight(1f),
                            ) { Text(stringResource(if (xbox) R.string.xbox_guide else R.string.stream_panel_keyboard)) }
                            StreamExitButton(Modifier.weight(1f)) { tone(); show(PartnerOverlay.ConfirmExit) }
                        }
                    }
                    if (xbox && keyboardAvailable) item {
                        ControlActionRow(label = stringResource(R.string.stream_panel_keyboard),
                            actionLabel = stringResource(R.string.action_open),
                            onClick = { tone(); show(PartnerOverlay.Keyboard) })
                    }
                    if (!tv) item {
                        ControlNavigationRow(label = stringResource(R.string.controls_title),
                            onClick = { tone(); page = StreamControlsPage.TouchControls },
                            value = if (nativeTouch && touchVisible) stringResource(R.string.stream_input_use_native_touch)
                                else onOffLabel(touchVisible))
                    }
                    item {
                        ControlSection(stringResource(R.string.stream_panel_section_display)) {
                            StreamAudioRow(muted) { tone(); muted = !muted; setMuted(muted) }
                            StreamStatusBarRow(settings.copy(streamStatsMetrics = metrics), visible) {
                                tone()
                                page = StreamControlsPage.StatusBar
                            }
                            if (xbox) {
                                XboxScreenFitRow(settings.xboxScreenFit, viewModel::setXboxScreenFit)
                            } else ControlSwitchRow(label = stringResource(R.string.stream_panel_stretch_to_fit),
                                checked = settings.stretchStreamToFit, onCheckedChange = viewModel::setStretchStreamToFit,
                                value = onOffLabel(settings.stretchStreamToFit))
                        }
                    }
                    if (!xbox) item {
                        ControlActionRow(label = stringResource(R.string.stream_panel_steam_menu),
                            actionLabel = stringResource(R.string.action_open),
                            onClick = { tone(); openProviderMenu(); show(null) })
                    }
                    if (controllerMouse != null) item {
                        ControlActionRow(label = stringResource(R.string.stream_panel_controller_mouse),
                            actionLabel = stringResource(R.string.action_open),
                            onClick = { tone(); controllerMouse(); show(null) })
                    }
                }
                else -> Unit
            }
        }
    }
    if (overlay == PartnerOverlay.ConfirmExit) {
        AnimatedLaunchOverlay(Modifier.align(Alignment.Center)) {
            StreamExitConfirmation(gameTitle, onKeepPlaying = { show(null) }, onExit = onExit)
        }
    }
}
