package com.opencloudgaming.opennow.xbox

import android.view.InputDevice
import android.view.MotionEvent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.Lifecycle
import androidx.compose.ui.viewinterop.AndroidView
import com.opencloudgaming.opennow.*
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.xbox.api.XCloudApiClient
import com.opencloudgaming.opennow.xbox.webrtc.XCloudWebRtcClient
import kotlinx.coroutines.*
import kotlin.math.roundToInt

internal class XboxLaunch(
    val game: GameInfo, val settings: StreamSettings, val host: String, val token: String, val path: String,
)

@Composable
internal fun XboxStreamScreen(
    launch: XboxLaunch?,
    api: XCloudApiClient,
    state: OpenNowUiState,
    viewModel: OpenNowViewModel,
    diagnostics: PartnerDiagnostics,
    stop: () -> Unit,
    route: (XboxInput?) -> Unit,
    connected: (XboxLaunch) -> Unit,
    ended: (XboxLaunch, Boolean) -> Unit,
) {
    var overlay by remember(launch) { mutableStateOf<PartnerOverlay?>(null) }
    val playing = state.streamStatus == "streaming"
    val stopping = state.streamStatus == "stopping"
    BackHandler {
        if (playing) overlay = if (overlay == null) PartnerOverlay.Menu else null
        else if (!stopping) stop()
    }
    Box(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
        if (launch != null) key(launch) {
            val context = LocalContext.current
            val padConnected = rememberPhysicalControllerConnected(
                enabled = !state.androidTvProfile && state.settings.xboxTouchControls == null,
            )
            val touch = state.settings.showXboxGamepad(state.androidTvProfile, padConnected)
            val gameKey = launch.game.id
            val touchSupported = !state.androidTvProfile && catalogClaimsTouchSupport(launch.game)
            var useNative by remember {
                mutableStateOf(touchSupported && state.settings.androidTouch.effectiveNativeTouchMode() != NativeTouchMode.Off &&
                    state.settings.gameTouchLayouts[gameKey]?.selected == null)
            }
            val nativeTouch = touchSupported && useNative && touch
            val keyboardAvailable = launch.game.variants.any { "MKB" in it.supportedControls }
            val input = remember { XboxInput { overlay = PartnerOverlay.Menu } }
            val statsEnabled by rememberUpdatedState(state.settings.showStatsOnLaunch)
            val renderer = remember { StreamVideoSurface(context, hdr = false).apply { keepScreenOn = true } }
            var client by remember { mutableStateOf<XCloudWebRtcClient?>(null) }
            var stats by remember { mutableStateOf(StreamRuntimeStats()) }
            val keyboard = client?.keyboard
            val prompt = keyboard?.pending
            val allowInput = playing && overlay == null && prompt == null
            val fingers = remember { NativeTouchDispatcher { client?.sendTouch(it) == true } }
            XboxVideoSurface(renderer, state.settings.xboxScreenFit, fingers = fingers.takeIf { nativeTouch && allowInput })
            DisposableEffect(client, nativeTouch, allowInput, state.settings.xboxScreenFit) {
                client?.setTouchEnabled(nativeTouch)
                onDispose { fingers.cancelAll() }
            }
            LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { fingers.cancelAll() }
            LaunchedEffect(launch) {
                val firstFrame = CompletableDeferred<Unit>()
                var step = "webrtc_setup"
                try {
                    coroutineScope {
                        val rtc = XCloudWebRtcClient(
                            context, api, this, renderer, input.pad, launch.settings,
                            touchSupported = touchSupported, initialTouchEnabled = nativeTouch,
                            isHudEnabled = { statsEnabled || overlay == PartnerOverlay.Menu },
                            onStats = {
                                stats = StreamRuntimeStats(
                                    resolution = if (it.width > 0 && it.height > 0) "${it.width}x${it.height}" else null,
                                    fps = it.fps.roundToInt(), codec = client?.videoCodec?.ifBlank { null },
                                    pingMs = it.pingMs.roundToInt().takeIf { ping -> ping > 0 },
                                    bitrateKbps = (it.bitrateMbps * 1000).roundToInt(),
                                    decodeMs = it.decodeTimeMs, jitterMs = it.jitterMs,
                                )
                            },
                            onSessionEnded = { reason, graceful, error ->
                                launch {
                                    if (graceful) diagnostics.event("stream ended reason=$reason")
                                    else diagnostics.failure(reason, error)
                                    ended(launch, !graceful)
                                }
                            },
                        )
                        client = rtc
                        rtc.initRenderer { firstFrame.complete(Unit) }
                        withTimeout(90_000) {
                            step = "webrtc_connect"
                            rtc.connect(launch.host, launch.token, launch.path)
                            step = "first_frame"
                            firstFrame.await()
                        }
                        step = "stream"
                        connected(launch)
                        awaitCancellation()
                    }
                } catch (_: TimeoutCancellationException) {
                    diagnostics.failure("$step reason=timeout")
                    ended(launch, true)
                } catch (e: CancellationException) {
                    throw e
                } catch (error: Exception) {
                    diagnostics.failure(step, error)
                    ended(launch, true)
                } finally {
                    val closing = client
                    client = null
                    closing?.close()
                }
            }
            DisposableEffect(allowInput) {
                route(input.takeIf { allowInput })
                onDispose { route(null); input.reset() }
            }
            if (playing) {
                if (prompt != null) key(prompt) {
                    XboxKeyboardDialog(prompt) { keyboard.finish(prompt, it) }
                }
                if (overlay == PartnerOverlay.Keyboard && prompt == null && keyboardAvailable) {
                    XboxKeyboardBar(Modifier.align(Alignment.BottomCenter).imePadding(),
                        send = { client?.sendKeys(it) == true }, close = { overlay = null })
                }
                val playtime = client?.playtime?.takeIf { state.settings.sessionCounterEnabled }
                if (playtime != null) XboxTimeWarnings(playtime, state.settings.hideStreamWarnings)
                val editing = overlay == PartnerOverlay.EditTouch
                if ((touch && !nativeTouch && allowInput) || editing) {
                    XboxGamepad(input, state.settings, gameKey, viewModel, editing, allowInput)
                }
                if (editing) TouchLayoutEditorPanel(onDone = { overlay = null }, modifier = Modifier.fillMaxSize())
                val capture = client?.let {
                    rememberStreamCaptureActions(
                        it.capture, launch.path, playing, launch.game.title, state.settings,
                        onFolderSelected = viewModel::setRecordingDirectory,
                    )
                }
                PartnerStreamOverlay(
                    gameKey, launch.game.title, state.settings, launch.settings, state.androidTvProfile, stats,
                    viewModel, overlay, show = { overlay = it }, touchVisible = touch, setTouchVisible = viewModel::setXboxTouchControls,
                    setMuted = { client?.setAudioMuted(it) }, openProviderMenu = { client?.sendXboxGuideTap() },
                    onExit = stop, capture = capture, keyboardAvailable = keyboardAvailable,
                    nativeTouch = touchSupported && useNative,
                    setNativeTouch = if (touchSupported) { enabled -> useNative = enabled } else null,
                    timerRow = if (playtime != null) { { XboxTimeRow(playtime) } } else null,
                )
            }
        }
        if (stopping) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                CircularProgressIndicator()
                Text(stringResource(R.string.boosteroid_ending), color = Color.White, modifier = Modifier.padding(10.dp))
            }
        } else if (!playing) {
            QueueLoadingScreen(state, viewModel)
        }
    }
}

@Composable
internal fun XboxVideoSurface(
    renderer: StreamVideoSurface,
    fit: XboxScreenFit,
    cutout: WindowInsets = WindowInsets.displayCutout,
    fingers: NativeTouchDispatcher? = null,
) {
    // Only the picture can extend behind a camera cutout. Controls keep their own safe bounds.
    AndroidView(
        factory = { renderer },
        modifier = Modifier.fillMaxSize().then(
            if (fit == XboxScreenFit.NoMargins) Modifier else Modifier.windowInsetsPadding(cutout),
        ),
        update = { view ->
            view.updateVideoScale(fit.scale)
            if (fingers == null) view.setOnTouchListener(null)
            else view.setOnTouchListener { _, event ->
                if (!event.isFromSource(InputDevice.SOURCE_TOUCHSCREEN)) return@setOnTouchListener false
                if (event.actionMasked == MotionEvent.ACTION_DOWN) fingers.cancelAll()
                val video = view.laidOutVideoBounds() ?: return@setOnTouchListener fingers.cancelAll()
                val bounds = if (fit == XboxScreenFit.Fill) xboxCropBounds(video, view.currentDecodedSize()) else video
                fingers.dispatch(event, bounds, emptySet())
            }
        },
    )
}

@Composable
internal fun XboxGamepad(
    input: XboxInput,
    settings: AppSettings,
    gameKey: String,
    viewModel: OpenNowViewModel,
    editing: Boolean,
    allowInput: Boolean,
) {
    val layout = settings.gameTouchLayouts[gameKey]?.selected
    val haptics = LocalOpenNowHaptics.current
    StreamTouchLayoutOverlay(
        client = input, mouseOutput = null,
        touch = settings.touchSettingsFor(layout).copy(enabled = true, keyboardModeEnabled = false),
        gameKey = gameKey, layoutId = layout?.id, viewModel = viewModel,
        onButtonTone = { haptics?.play(HapticCue.Activate) },
        layoutEditing = editing, inputEnabled = allowInput,
    )
}

// Fill center-crops the source. Map touches against the full image, including its clipped edges.
internal fun xboxCropBounds(video: StreamVideoBounds, frame: Pair<Int, Int>?): StreamVideoBounds {
    if (frame == null || frame.first <= 0 || frame.second <= 0) return video
    val scale = maxOf(video.width / frame.first, video.height / frame.second)
    val width = frame.first * scale
    val height = frame.second * scale
    return StreamVideoBounds(video.left + (video.width - width) / 2, video.top + (video.height - height) / 2, width, height)
}
