package com.opencloudgaming.opennow.boosteroid

import android.view.KeyEvent
import android.view.MotionEvent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.opencloudgaming.opennow.AppSettings
import com.opencloudgaming.opennow.BOOSTEROID_GAME_PREFIX
import com.opencloudgaming.opennow.PartnerOverlay
import com.opencloudgaming.opennow.PartnerStreamOverlay
import com.opencloudgaming.opennow.OpenNowViewModel
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.StreamKeyboardBar
import com.opencloudgaming.opennow.StreamRuntimeStats
import com.opencloudgaming.opennow.TouchMouseState
import com.opencloudgaming.opennow.StreamTouchLayoutOverlay
import com.opencloudgaming.opennow.TouchLayoutEditorPanel
import com.opencloudgaming.opennow.parseResolutionPixelsOrNull
import com.opencloudgaming.opennow.rememberPhysicalControllerConnected
import com.opencloudgaming.opennow.streamResolutionPixels
import com.opencloudgaming.opennow.touchSettingsFor

@Composable
internal fun BoosteroidStreamScreen(
    launch: BoosteroidLaunch,
    session: BoosteroidSession,
    tv: Boolean,
    settings: AppSettings,
    viewModel: OpenNowViewModel,
    stretchToFit: Boolean,
    model: BoosteroidController,
    onFirstFrame: () -> Unit,
    onInputChanged: (BoosteroidStreamClient?, Boolean) -> Unit,
) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val controllerConnected = rememberPhysicalControllerConnected(enabled = true)
    val gameKey = "$BOOSTEROID_GAME_PREFIX${launch.appId}"
    val gameLayouts = settings.gameTouchLayouts[gameKey]
    val activeTouchLayout = gameLayouts?.selected
    val touchSettings = remember(settings.androidTouch, activeTouchLayout) {
        settings.touchSettingsFor(activeTouchLayout)
    }
    var overlay by remember(session) { mutableStateOf<PartnerOverlay?>(null) }
    val keyboardOpen = overlay == PartnerOverlay.Keyboard
    var keyboardText by remember(session) { mutableStateOf(TextFieldValue()) }
    var touchControls by remember(session, controllerConnected) {
        mutableStateOf(!tv && !controllerConnected && settings.androidTouch.enabled)
    }
    val touchLayoutEditing = overlay == PartnerOverlay.EditTouch
    var firstFrame by remember(session) { mutableStateOf(false) }
    var cursor by remember(session) { mutableStateOf<StreamRemoteCursorState?>(null) }
    var stats by remember(session) { mutableStateOf(StreamRuntimeStats()) }
    val client = remember(session) {
        boosteroidResult {
            BoosteroidStreamClient(
                context = context,
                onState = {},
                onError = { model.streamError(session) },
                onSafeVideoFallbackRequired = { model.recover(session, fallback = true) },
                onSessionRecoveryRequired = { model.recover(session, fallback = false) },
                onStats = { stats = it },
                onRemoteCursor = { cursor = it },
                onFirstFrame = { firstFrame = true; onFirstFrame() },
            )
        }.getOrNull()
    }
    val touchMouse = remember(client) { TouchMouseState() }
    LaunchedEffect(stretchToFit) { touchMouse.reset(client) }
    val menuVisible = overlay != null
    BackHandler {
        if (!firstFrame) model.stop()
        else overlay = if (menuVisible) null else PartnerOverlay.Menu
    }
    LaunchedEffect(client, session) {
        if (client == null) model.streamError(session)
        else client.start(session, launch.settings)
    }
    SideEffect {
        onInputChanged(client, menuVisible)
        client?.setVirtualControllerVisible(touchControls && firstFrame && !menuVisible)
        if (menuVisible) touchMouse.reset(client)
    }
    DisposableEffect(client, lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_PAUSE) touchMouse.reset(client)
        }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            touchMouse.reset(client)
            onInputChanged(null, false)
            client?.release()
        }
    }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        if (client != null) {
            val remoteResolution = parseResolutionPixelsOrNull(stats.resolution)
                ?: streamResolutionPixels(launch.settings)
            val aspect = remoteResolution.first.toFloat() / remoteResolution.second
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { client.createRenderer(it).apply { updateStretchToFit(stretchToFit) } },
                update = { renderer ->
                    renderer.updateStretchToFit(stretchToFit)
                    renderer.setOnTouchListener { view, event ->
                        if (menuVisible) {
                            false
                        } else if (event.isFromSource(android.view.InputDevice.SOURCE_MOUSE)) {
                            client.dispatchMotion(event)
                        } else {
                            touchMouse.handle(
                                event = event,
                                enabled = firstFrame,
                                client = client,
                                ignoredPointerIds = emptySet(),
                                width = view.width,
                                height = view.height,
                                stretchToFit = stretchToFit,
                                renderingAspectRatio = aspect,
                            )
                        }
                    }
                },
                onRelease = client::releaseRenderer,
            )
            cursor?.takeIf { firstFrame && it.absolute && it.visible && !menuVisible }?.let {
                BoosteroidCursor(it, aspect, stretchToFit)
            }
            if (firstFrame && ((touchControls && !menuVisible) || touchLayoutEditing)) {
                StreamTouchLayoutOverlay(
                    client = client,
                    mouseOutput = client,
                    touch = touchSettings.copy(enabled = true),
                    gameKey = gameKey,
                    layoutId = activeTouchLayout?.id,
                    viewModel = viewModel,
                    onButtonTone = {},
                    layoutEditing = touchLayoutEditing,
                    inputEnabled = !menuVisible,
                )
            }
            if (touchLayoutEditing) {
                TouchLayoutEditorPanel(
                    onDone = { overlay = null },
                    modifier = Modifier.fillMaxSize(),
                )
            }
            if (keyboardOpen) {
                StreamKeyboardBar(
                    value = keyboardText,
                    onValueChange = { keyboardText = it },
                    clearConfirmationEnabled = false,
                    onClear = { keyboardText = TextFieldValue() },
                    onDisableClearConfirmation = {},
                    onEnter = {
                        client.submitText(keyboardText.text)
                        keyboardText = TextFieldValue()
                    },
                    onEsc = { client.sendKeyCode(KeyEvent.KEYCODE_ESCAPE) },
                    onDone = { overlay = null },
                    modifier = Modifier.align(Alignment.BottomCenter),
                )
            }
        }
        if (!firstFrame && !menuVisible) {
            Column(Modifier.align(Alignment.Center), horizontalAlignment = Alignment.CenterHorizontally) {
                CircularProgressIndicator(Modifier.size(32.dp))
                Text(
                    stringResource(R.string.boosteroid_connecting),
                    color = Color.White,
                    modifier = Modifier.padding(10.dp),
                )
                TextButton(onClick = model::stop) { Text(stringResource(R.string.action_cancel)) }
            }
        }
        if (firstFrame && client != null) key(session) {
            PartnerStreamOverlay(
                gameKey, launch.title ?: stringResource(R.string.settings_section_stream),
                settings, launch.settings, tv, stats, viewModel, overlay,
                show = { overlay = it }, touchVisible = touchControls, setTouchVisible = { touchControls = it },
                setMuted = client::setAudioMuted, openProviderMenu = client::openSteamMenu, onExit = model::stop,
                controllerMouse = if (controllerConnected) ({ client.setControllerMouseAssist(true) }) else null,
            )
        }
    }
}

@Composable
private fun BoosteroidCursor(cursor: StreamRemoteCursorState, aspect: Float, stretchToFit: Boolean) {
    val bitmap = cursor.bitmap
    val image = remember(bitmap) { bitmap?.asImageBitmap() }
    Canvas(Modifier.fillMaxSize()) {
        val width = if (stretchToFit) size.width else size.width.coerceAtMost(size.height * aspect)
        val height = if (stretchToFit) size.height else width / aspect
        val position = Offset(
            (size.width - width) / 2f + width * cursor.normalizedX,
            (size.height - height) / 2f + height * cursor.normalizedY,
        )
        if (image != null) {
            drawImage(image, topLeft = position - Offset(cursor.hotSpotX, cursor.hotSpotY))
        } else {
            drawCircle(Color.Black, radius = 5.dp.toPx(), center = position)
            drawCircle(Color.White, radius = 3.dp.toPx(), center = position)
        }
    }
}
