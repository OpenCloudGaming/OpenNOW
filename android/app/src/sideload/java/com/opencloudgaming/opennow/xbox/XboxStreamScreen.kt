package com.opencloudgaming.opennow.xbox

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.material3.Button
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.opencloudgaming.opennow.*
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.xbox.api.XCloudApiClient
import com.opencloudgaming.opennow.xbox.webrtc.XCloudWebRtcClient
import kotlinx.coroutines.*
import org.webrtc.SurfaceViewRenderer

internal class XboxLaunch(
    val game: GameInfo, val settings: StreamSettings, val host: String, val token: String, val path: String,
)

@Composable
internal fun XboxStreamScreen(
    launch: XboxLaunch?,
    queueSeconds: Int,
    api: XCloudApiClient,
    state: OpenNowUiState,
    viewModel: OpenNowViewModel,
    stop: () -> Unit,
    route: (XboxInput?) -> Unit,
    connected: (XboxLaunch) -> Unit,
    ended: (XboxLaunch, Boolean) -> Unit,
) {
    var menu by remember(launch) { mutableStateOf(false) }
    val playing = state.streamStatus == "streaming"
    val stopping = state.streamStatus == "stopping"
    BackHandler { if (playing) menu = !menu else stop() }
    Box(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
        if (launch != null) key(launch) {
            val context = LocalContext.current
            val padConnected = rememberPhysicalControllerConnected(enabled = true)
            var touch by remember(padConnected) {
                mutableStateOf(!state.androidTvProfile && !padConnected && state.settings.androidTouch.enabled)
            }
            val input = remember { XboxInput { menu = true } }
            val renderer = remember { SurfaceViewRenderer(context).apply { keepScreenOn = true } }
            var client by remember { mutableStateOf<XCloudWebRtcClient?>(null) }
            var summary by remember { mutableStateOf("") }
            val fill = state.settings.stretchStreamToFit
            AndroidView(factory = { renderer }, modifier = Modifier.fillMaxSize())
            LaunchedEffect(launch) {
                val (width, height) = streamResolutionPixels(launch.settings)
                val firstFrame = CompletableDeferred<Unit>()
                try {
                    coroutineScope {
                        val rtc = XCloudWebRtcClient(
                            context, api, this, renderer, input.pad, width, height, launch.settings.maxBitrateMbps * 1000,
                            isHudEnabled = { menu },
                            onStats = { summary = "${it.width}×${it.height} · ${it.fps.toInt()} FPS" },
                            onSessionEnded = { _, graceful -> launch { ended(launch, !graceful) } },
                        )
                        client = rtc
                        rtc.initRenderer(fill) { firstFrame.complete(Unit) }
                        withTimeout(90_000) {
                            rtc.connect(launch.host, launch.token, launch.path)
                            firstFrame.await()
                        }
                        connected(launch)
                        awaitCancellation()
                    }
                } catch (_: TimeoutCancellationException) {
                    ended(launch, true)
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    ended(launch, true)
                } finally {
                    client?.close()
                    client = null
                }
            }
            LaunchedEffect(fill) { client?.setScalingType(fill) }
            DisposableEffect(playing, menu) {
                route(input.takeIf { playing && !menu })
                onDispose { route(null); input.reset() }
            }
            if (playing && !menu) {
                if (touch) {
                    val gameKey = launch.game.id
                    val layout = state.settings.gameTouchLayouts[gameKey]?.selected
                    StreamTouchLayoutOverlay(
                        client = input, mouseOutput = null,
                        touch = state.settings.touchSettingsFor(layout).copy(enabled = true),
                        gameKey = gameKey, layoutId = layout?.id, viewModel = viewModel,
                        onButtonTone = {}, layoutEditing = false, inputEnabled = true,
                    )
                }
                if (!state.androidTvProfile) TextButton(
                    onClick = { menu = true },
                    modifier = Modifier.align(Alignment.TopEnd).windowInsetsPadding(WindowInsets.safeDrawing),
                ) { Text(stringResource(R.string.stream_panel_title), color = Color.White) }
            }
            if (playing && menu) {
                Surface(shape = MaterialTheme.shapes.medium) {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(launch.game.title, style = MaterialTheme.typography.titleMedium)
                        if (summary.isNotEmpty()) Text(summary)
                        FlowRow {
                            Button(onClick = { menu = false }) { Text(stringResource(R.string.action_resume)) }
                            TextButton(onClick = { client?.sendXboxGuideTap(); menu = false }) {
                                Text(stringResource(R.string.xbox_name))
                            }
                            if (!state.androidTvProfile) TextButton(onClick = { touch = !touch }) {
                                Text(stringResource(if (touch) R.string.boosteroid_hide_controls else R.string.boosteroid_controls))
                            }
                            TextButton(onClick = stop) { Text(stringResource(R.string.boosteroid_end_session)) }
                        }
                    }
                }
            }
        }
        if (!playing) Column(horizontalAlignment = Alignment.CenterHorizontally) {
            CircularProgressIndicator()
            Text(stringResource(when {
                stopping -> R.string.boosteroid_ending
                launch == null -> R.string.boosteroid_launching
                else -> R.string.boosteroid_connecting
            }), color = Color.White, modifier = Modifier.padding(10.dp))
            if (!stopping && launch == null && queueSeconds > 0) {
                Text(stringResource(R.string.xbox_queue_estimate, queueSeconds), color = Color.White)
            }
            if (!stopping) TextButton(onClick = stop) { Text(stringResource(R.string.action_cancel)) }
        }
    }
}
