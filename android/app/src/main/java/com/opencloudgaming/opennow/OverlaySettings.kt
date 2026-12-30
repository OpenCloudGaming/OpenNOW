package com.opencloudgaming.opennow

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.OpenWith
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import com.opencloudgaming.opennow.ui.controls.ControlNavigationRow
import kotlinx.serialization.Serializable
import kotlin.math.roundToInt

@Serializable
data class OverlayAppearance(
    val textScale: Float = 1f,
    val opacity: Float = 1f,
    val shadow: Boolean = false,
    val locked: Boolean = false,
    val customAlerts: Boolean = false,
    val pingMs: Int = 80,
    val lossPercent: Float = 1f,
) {
    internal fun normalized() = copy(
        textScale = textScale.takeIf { it.isFinite() }?.coerceIn(.75f, 1.75f) ?: 1f,
        opacity = opacity.takeIf { it.isFinite() }?.coerceIn(.1f, 1f) ?: 1f,
        pingMs = pingMs.coerceIn(10, 300),
        lossPercent = lossPercent.takeIf { it.isFinite() }?.coerceIn(.1f, 10f) ?: 1f,
    )

    internal fun pingLevel(ms: Int) = if (!customAlerts) StreamQuality.latency(ms)
        else if (ms >= pingMs) StreamQualityLevel.Poor else StreamQualityLevel.Good

    internal fun lossLevel(percent: Double) = if (!customAlerts) StreamQuality.packetLoss(percent)
        else if (percent >= lossPercent.toDouble().roundToTenths()) StreamQualityLevel.Poor else StreamQualityLevel.Good

    private fun Double.roundToTenths() = (this * 10).roundToInt() / 10.0
}

internal fun AppSettings.overlayX(): Float = streamStatsCustomX ?: when (streamStatsPosition) {
    StreamStatsPosition.Left -> 0f
    StreamStatsPosition.Center -> .5f
    StreamStatsPosition.Right -> 1f
}

/** The same physical, cutout-safe coordinates are used for editing and playback, including RTL. */
@Composable
internal fun PositionedStatusBar(
    settings: AppSettings,
    editing: Boolean,
    onMove: (Float, Float) -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable (Modifier) -> Unit,
) {
    val movable = editing && !settings.overlay.locked
    val commit by rememberUpdatedState(onMove)
    BoxWithConstraints(modifier.fillMaxSize().displayCutoutPadding()) {
        var measured by remember { mutableStateOf(IntSize.Zero) }
        val dx = (constraints.maxWidth - measured.width).coerceAtLeast(0).toFloat()
        val dy = (constraints.maxHeight - measured.height).coerceAtLeast(0).toFloat()
        val x = settings.overlayX()
        val y = settings.streamStatsCustomY ?: 0f
        var drag by remember(x, y, movable, constraints) { mutableStateOf(Offset.Zero) }
        val positionX = (x * dx + drag.x).coerceIn(0f, dx)
        val positionY = (y * dy + drag.y).coerceIn(0f, dy)
        val currentMax by rememberUpdatedState(Offset(dx, dy))
        content(streamStatusBarPlacement(positionX, positionY)
            .onSizeChanged { measured = it }
            .then(if (!movable) Modifier else Modifier.pointerInput(x, y, constraints) {
                detectDragGestures(
                    onDragCancel = { drag = Offset.Zero },
                    onDragEnd = {
                        val max = currentMax
                        commit(if (max.x == 0f) x else (x + drag.x / max.x).coerceIn(0f, 1f),
                            if (max.y == 0f) y else (y + drag.y / max.y).coerceIn(0f, 1f))
                        drag = Offset.Zero
                    },
                ) { change, delta ->
                    change.consume()
                    drag += delta
                }
            }))
    }
}

@Composable
private fun SampleMonitor(settings: AppSettings, modifier: Modifier) {
    StreamStatsPill(
        streamStats = StreamRuntimeStats(fps = settings.stream.fps, pingMs = 42, bitrateKbps = 28600,
            decodeMs = 3.2, jitterMs = 1.8, packetLossPct = .5),
        streamSettings = settings.stream, style = settings.streamStatsStyle, metrics = settings.streamStatsMetrics,
        sessionStartBatteryPercent = 100, sessionStartedAtMs = 1_000L, sessionNowMs = 745_000L,
        backgroundAlpha = settings.streamStatsBackgroundAlpha(), serverLocation = "US West",
        keyboardButtonEnabled = !settings.hideStreamButtons, onKeyboardOpen = {},
        onTouchControlsToggle = if (settings.showTouchControlsStatusButton) ({}) else null,
        modifier = modifier, appearance = settings.overlay, preview = true,
    )
}

@Composable
internal fun OverlaySettings(settings: AppSettings, search: String, update: (AppSettings) -> Unit) {
    var positioning by remember { mutableStateOf(false) }
    val appearance = settings.overlay
    val available = availableStreamStatusItems()
    val enabled = available.any { it.enabledIn(settings) }
    fun customize(next: OverlayAppearance) = update(settings.copy(overlay = next))
    if (positioning) {
        var draft by remember { mutableStateOf(settings) }
        OfflineCanvas(onDismiss = { positioning = false }) { screenshot ->
            PositionedStatusBar(draft, true, { x, y ->
                draft = draft.copy(streamStatsCustomX = x, streamStatsCustomY = y)
            }) { position -> SampleMonitor(draft, position.testTag("monitor-position")) }
            TouchLayoutEditorPanel(
                onDone = {
                    update(settings.copy(streamStatsCustomX = draft.streamStatsCustomX, streamStatsCustomY = draft.streamStatsCustomY))
                    positioning = false
                },
                modifier = Modifier.fillMaxSize(),
                tools = {
                    CanvasCancel { positioning = false }
                    screenshot()
                },
                adjustments = { Text(stringResource(R.string.overlay_drag), Modifier.padding(8.dp),
                    style = MaterialTheme.typography.bodySmall) },
            )
        }
    }
    SearchableSettingsSection(search, stringResource(R.string.settings_section_status_bar),
        "overlay", "performance monitor", "position", "stats", "layout", "lock", "status bar", "warnings", "ping", "latency", "packet loss", "jitter") {
        Box(Modifier.fillMaxWidth().background(Color.Black.copy(alpha = .46f), RoundedCornerShape(16.dp))
            .padding(vertical = 12.dp), contentAlignment = Alignment.Center) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Text(stringResource(if (enabled) R.string.overlay_sample else R.string.overlay_empty),
                    style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (enabled) SampleMonitor(settings, Modifier)
            }
        }
        SettingSwitch(stringResource(R.string.settings_show_stats), settings.showStatsOnLaunch) {
            update(settings.copy(showStatsOnLaunch = it))
        }
        SettingSwitch(stringResource(R.string.settings_remove_warnings), settings.hideStreamWarnings) {
            update(settings.copy(hideStreamWarnings = it))
        }
        ControlNavigationRow(stringResource(R.string.overlay_edit), { positioning = true },
            leadingIcon = Icons.Outlined.OpenWith, enabled = enabled && !appearance.locked)
        SettingSwitch(stringResource(R.string.overlay_lock), appearance.locked) { customize(appearance.copy(locked = it)) }
        if (!appearance.locked) {
            ChoiceRow(stringResource(R.string.settings_stats_position), StreamStatsPosition.entries.map { it.label },
                if (settings.streamStatsCustomX != null) stringResource(R.string.stream_statusbar_custom_position)
                else settings.streamStatsPosition.label) { label ->
                val position = StreamStatsPosition.entries.first { it.label == label }
                update(settings.copy(streamStatsPosition = position, streamStatsCustomX = null, streamStatsCustomY = null))
            }
        }
    }
    SearchableSettingsSection(search, stringResource(R.string.overlay_appearance), "overlay", "style", "text", "size", "opacity", "shadow", "badge") {
        ChoiceMenuRow(stringResource(R.string.overlay_layout),
            StreamStatsStyle.entries.map { ChoiceMenuOption(it.name, it.label) }, settings.streamStatsStyle.label) {
            update(settings.copy(streamStatsStyle = StreamStatsStyle.valueOf(it)))
        }
        NumberSlider(stringResource(R.string.overlay_size), appearance.textScale, .75f, 1.75f, .05f) {
            customize(appearance.copy(textScale = it))
        }
        NumberSlider(stringResource(R.string.overlay_opacity), appearance.opacity, .1f, 1f, .05f,
            valueFormatter = { "${(it * 100).roundToInt()}%" }) {
            customize(appearance.copy(opacity = it))
        }
        SettingSwitch(stringResource(R.string.overlay_shadow), appearance.shadow) { customize(appearance.copy(shadow = it)) }
        SettingSwitch(stringResource(R.string.stream_statusbar_background), settings.streamStatsBackgroundEnabled) {
            update(settings.copy(streamStatsBackgroundEnabled = it))
        }
        if (settings.streamStatsBackgroundEnabled) NumberSlider(stringResource(R.string.stream_statusbar_background_opacity),
            settings.streamStatsBackgroundOpacity, 0f, 1f, .01f) { update(settings.copy(streamStatsBackgroundOpacity = it)) }
    }
    SearchableSettingsSection(search, stringResource(R.string.overlay_alerts), "overlay", "ping", "loss", "threshold") {
        SettingSwitch(stringResource(R.string.overlay_custom), appearance.customAlerts) { customize(appearance.copy(customAlerts = it)) }
        if (appearance.customAlerts) {
            NumberSlider(stringResource(R.string.overlay_ping), appearance.pingMs.toFloat(), 10f, 300f, 5f, "ms") {
                customize(appearance.copy(pingMs = it.roundToInt()))
            }
            NumberSlider(stringResource(R.string.overlay_loss), appearance.lossPercent, .1f, 10f, .1f, "%") {
                customize(appearance.copy(lossPercent = it))
            }
        }
    }
    val primary = listOf(StreamStatusItem.Fps, StreamStatusItem.Ping, StreamStatusItem.PacketLoss,
        StreamStatusItem.Latency, StreamStatusItem.Bitrate, StreamStatusItem.Playtime)
    val items = primary + (available - primary.toSet())
    val labels = items.map { stringResource(it.labelRes) }
    SearchableSettingsSection(search, stringResource(R.string.overlay_metrics), "overlay", "stats", "fps", "dec", "jitter", *labels.toTypedArray()) {
        items.forEachIndexed { index, item ->
            SettingSwitch(labels[index], item.enabledIn(settings)) { update(item.setEnabled(settings, it)) }
        }
    }
}
