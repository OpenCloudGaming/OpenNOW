package com.opencloudgaming.opennow

import android.content.Context
import android.text.format.DateFormat
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.FlowColumn
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Keyboard
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material.icons.automirrored.rounded.BatteryUnknown
import androidx.compose.material.icons.rounded.Battery0Bar
import androidx.compose.material.icons.rounded.Battery1Bar
import androidx.compose.material.icons.rounded.Battery2Bar
import androidx.compose.material.icons.rounded.Battery3Bar
import androidx.compose.material.icons.rounded.Battery4Bar
import androidx.compose.material.icons.rounded.Battery5Bar
import androidx.compose.material.icons.rounded.Battery6Bar
import androidx.compose.material.icons.rounded.BatteryFull
import androidx.compose.material.icons.rounded.Bolt
import androidx.compose.material.icons.rounded.SignalCellular0Bar
import androidx.compose.material.icons.rounded.SignalCellular4Bar
import androidx.compose.material.icons.rounded.SignalCellularAlt
import androidx.compose.material.icons.rounded.SignalCellularAlt1Bar
import androidx.compose.material.icons.rounded.SignalCellularAlt2Bar
import androidx.compose.material.icons.rounded.SignalWifi0Bar
import androidx.compose.material.icons.rounded.Wifi
import androidx.compose.material.icons.rounded.Wifi1Bar
import androidx.compose.material.icons.rounded.Wifi2Bar
import androidx.compose.material.icons.rounded.WifiOff
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.AbsoluteAlignment
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import java.util.Locale
import java.util.Date
import kotlin.math.roundToInt
import com.opencloudgaming.opennow.ui.theme.OpenNowPalette
import com.opencloudgaming.opennow.ui.theme.OpenNowRadius
import com.opencloudgaming.opennow.ui.theme.OpenNowSpacing
import com.opencloudgaming.opennow.ui.theme.numeric
import com.opencloudgaming.opennow.ui.theme.tint

@Composable
internal fun StreamKeyboardBar(
    value: TextFieldValue,
    onValueChange: (TextFieldValue) -> Unit,
    clearConfirmationEnabled: Boolean,
    onClear: () -> Unit,
    onDisableClearConfirmation: () -> Unit,
    onEnter: () -> Unit,
    onEsc: () -> Unit,
    onDone: () -> Unit,
    modifier: Modifier = Modifier,
) {
    PreventImeWindowPan()
    val inputFocusRequester = remember { FocusRequester() }
    val keyboardController = LocalSoftwareKeyboardController.current
    val focusManager = LocalFocusManager.current
    var clearConfirmationOpen by remember { mutableStateOf(false) }
    var neverAskAgain by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(80)
        runCatching { inputFocusRequester.requestFocus() }
        keyboardController?.show()
    }
    Surface(
        modifier = modifier
            .fillMaxWidth()
            // The keyboard bar registered no passthrough bounds at all, so on a phone every tap on
            // it — including on the text field — was also forwarded into the game as touch input.
            .streamTouchPassthrough(PASSTHROUGH_ID_KEYBOARD),
        // imePadding on the parent keeps this single compact row directly above the system IME.
        shape = RoundedCornerShape(topStart = OpenNowRadius.lg, topEnd = OpenNowRadius.lg),
        color = OpenNowPalette.PanelOverVideo,
        border = streamPanelBorder(hairline = true),
        tonalElevation = 8.dp,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = OpenNowSpacing.sm, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            OutlinedTextField(
                value = value,
                onValueChange = onValueChange,
                modifier = Modifier
                    .weight(1f)
                    .height(52.dp)
                    .focusRequester(inputFocusRequester),
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyLarge.copy(
                    color = Color.White,
                    fontWeight = FontWeight.Medium,
                ),
                placeholder = { Text(stringResource(R.string.stream_text_placeholder), color = TextMuted) },
                colors = OutlinedTextFieldDefaults.colors(
                    focusedTextColor = Color.White,
                    unfocusedTextColor = Color.White,
                    cursorColor = MaterialTheme.colorScheme.primary,
                    focusedBorderColor = MaterialTheme.colorScheme.primary,
                    unfocusedBorderColor = Color.White.copy(alpha = 0.72f),
                    focusedContainerColor = Color.Black.copy(alpha = 0.52f),
                    unfocusedContainerColor = Color.Black.copy(alpha = 0.42f),
                ),
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Text,
                    autoCorrectEnabled = false,
                    imeAction = ImeAction.Send,
                ),
                keyboardActions = KeyboardActions(onSend = { onEnter() }),
            )
            TextButton(
                onClick = {
                    val start = value.selection.min
                    val text = value.text.replaceRange(start, value.selection.max, "@")
                    onValueChange(TextFieldValue(text, selection = TextRange(start + 1)))
                },
                contentPadding = PaddingValues(horizontal = 10.dp),
            ) {
                Text("@")
            }
            TextButton(
                onClick = {
                    if (clearConfirmationEnabled) {
                        neverAskAgain = false
                        clearConfirmationOpen = true
                    } else {
                        onClear()
                    }
                },
                contentPadding = PaddingValues(horizontal = 10.dp),
            ) {
                Text(stringResource(R.string.stream_panel_clear))
            }
            OutlinedButton(onClick = onEnter, contentPadding = PaddingValues(horizontal = 12.dp)) { Text(stringResource(R.string.stream_panel_key_enter)) }
            TextButton(onClick = onEsc, contentPadding = PaddingValues(horizontal = 10.dp)) { Text(stringResource(R.string.stream_panel_key_esc)) }
            TextButton(
                onClick = {
                    keyboardController?.hide()
                    focusManager.clearFocus(force = true)
                    onDone()
                },
                contentPadding = PaddingValues(horizontal = 10.dp),
            ) { Text(stringResource(R.string.stream_panel_done)) }
        }
    }
    if (clearConfirmationOpen) {
        OpenNowAlertDialog(
            onDismissRequest = { clearConfirmationOpen = false },
            title = { Text(stringResource(R.string.stream_keyboard_clear_confirm_title)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text(stringResource(R.string.stream_keyboard_clear_confirm_body))
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable { neverAskAgain = !neverAskAgain },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Checkbox(
                            checked = neverAskAgain,
                            onCheckedChange = null,
                        )
                        Text(stringResource(R.string.stream_keyboard_clear_never_ask_again))
                    }
                }
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        clearConfirmationOpen = false
                        if (neverAskAgain) onDisableClearConfirmation()
                        onClear()
                    },
                ) {
                    Text(stringResource(R.string.stream_panel_clear))
                }
            },
            dismissButton = {
                TextButton(onClick = { clearConfirmationOpen = false }) {
                    Text(stringResource(R.string.action_cancel))
                }
            },
        )
    }
}

internal const val MAX_STREAM_KEYBOARD_TEXT_LENGTH = 4096

/** Saved positions and drag deltas are measured from the physical top-left of the stream. */
internal fun BoxScope.streamStatusBarPlacement(x: Float, y: Float): Modifier =
    Modifier.align(AbsoluteAlignment.TopLeft).absoluteOffset { IntOffset(x.roundToInt(), y.roundToInt()) }

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun StreamStatsPill(
    streamStats: StreamRuntimeStats,
    streamSettings: StreamSettings,
    style: StreamStatsStyle,
    metrics: StreamStatsMetrics,
    sessionStartBatteryPercent: Int?,
    sessionStartedAtMs: Long,
    sessionNowMs: Long,
    backgroundAlpha: Float,
    serverLocation: String?,
    keyboardButtonEnabled: Boolean,
    onKeyboardOpen: () -> Unit,
    modifier: Modifier = Modifier,
    touchControlsHidden: Boolean = false,
    onTouchControlsToggle: (() -> Unit)? = null,
    touchControlsToggleEnabled: Boolean = true,
    appearance: OverlayAppearance = OverlayAppearance(),
    preview: Boolean = false,
) {
    val hasBattery = rememberDeviceHasBattery()
    val visibleMetrics = remember(metrics, hasBattery) { metrics.forDevice(hasBattery) }
    val hasMetrics = remember(visibleMetrics) { visibleMetrics.enabledCount() != 0 }
    if (!hasMetrics && !keyboardButtonEnabled && onTouchControlsToggle == null) return
    val detailed = style == StreamStatsStyle.Detailed
    val vertical = style == StreamStatsStyle.Vertical
    val badge = style == StreamStatsStyle.Badge
    val compact = !vertical && !detailed
    val deviceStatus = if (preview) CompactStreamDeviceStatus(
        batteryPercent = 78, networkKind = AndroidNetworkKind.Wifi, networkBars = 4, wifiName = "Wi-Fi",
    ) else rememberCompactStreamDeviceStatus(visibleMetrics)
    val touchControlsButton: @Composable () -> Unit = {
        if (onTouchControlsToggle != null) {
            StreamStatusButton(
                icon = if (touchControlsHidden) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                description = if (touchControlsHidden) R.string.stream_statusbar_show_touch_controls
                    else R.string.stream_statusbar_hide_touch_controls,
                passthroughId = PASSTHROUGH_ID_STATUS_BAR_TOUCH_CONTROLS,
                onClick = onTouchControlsToggle,
                enabled = touchControlsToggleEnabled,
                preview = preview,
            )
        }
    }
    val keyboardButton: @Composable () -> Unit = {
        if (keyboardButtonEnabled) {
            StreamStatusButton(
                icon = Icons.Rounded.Keyboard,
                description = R.string.stream_panel_cd_keyboard,
                passthroughId = PASSTHROUGH_ID_STATUS_BAR_KEYBOARD,
                onClick = onKeyboardOpen,
                preview = preview,
            )
        }
    }
    val typography = MaterialTheme.typography
    // Incoming stats change frequently, but the HUD font and shadow usually stay fixed.
    val overlayTypography = remember(typography, appearance.textScale, appearance.shadow) {
        typography.copy(labelSmall = typography.labelSmall.copy(
            fontSize = typography.labelSmall.fontSize * appearance.textScale,
            lineHeight = typography.labelSmall.lineHeight * appearance.textScale,
            shadow = if (appearance.shadow) Shadow(Color.Black, androidx.compose.ui.geometry.Offset(1f, 2f), 4f) else null,
        ))
    }
    MaterialTheme(typography = overlayTypography) {
        Surface(
            modifier = modifier.alpha(appearance.opacity).padding(if (badge) 4.dp else OpenNowSpacing.sm)
                .widthIn(max = if (detailed) 300.dp else 720.dp),
            shape = RoundedCornerShape(if (badge) 8.dp else if (compact && !metrics.hasDlss) 20.dp else OpenNowRadius.lg),
            color = Panel.copy(alpha = backgroundAlpha),
            border = if (glassEnabled && backgroundAlpha > 0f) glassRim(opacity = backgroundAlpha) else null,
            tonalElevation = 0.dp,
        ) {
            Column(Modifier.padding(horizontal = if (badge) 6.dp else OpenNowSpacing.md,
                vertical = if (badge) 2.dp else if (compact) 6.dp else OpenNowSpacing.sm),
                verticalArrangement = Arrangement.spacedBy(OpenNowSpacing.xs)) {
                val items: @Composable (Modifier) -> Unit = { itemModifier ->
                    if (compact) touchControlsButton()
                    StreamStatsMetricItems(
                        streamStats, streamSettings, visibleMetrics, deviceStatus, sessionStartBatteryPercent,
                        sessionStartedAtMs, sessionNowMs, serverLocation, appearance, badge, itemModifier,
                    )
                    if (!compact) touchControlsButton()
                    keyboardButton()
                }
                if (vertical) {
                    FlowColumn(verticalArrangement = Arrangement.spacedBy(4.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp)) { items(Modifier) }
                } else {
                    FlowRow(
                        modifier = if (detailed) Modifier.fillMaxWidth() else Modifier,
                        maxItemsInEachRow = if (detailed) 2 else Int.MAX_VALUE,
                        horizontalArrangement = Arrangement.spacedBy(if (badge) 6.dp else OpenNowSpacing.md),
                        verticalArrangement = Arrangement.spacedBy(if (badge) 2.dp else 6.dp),
                        itemVerticalAlignment = Alignment.CenterVertically,
                    ) { items(if (detailed) Modifier.weight(1f) else Modifier) }
                }
                DlssStatsRow(metrics, streamStats.dlss, compact)
            }
        }
    }
}

@Composable
private fun StreamStatusButton(
    icon: ImageVector,
    @StringRes description: Int,
    passthroughId: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
    preview: Boolean = false,
) {
    Box(
        modifier = Modifier.size(28.dp).then(if (preview) Modifier else Modifier
            .streamTouchPassthrough(passthroughId, inflate = 8.dp)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = stringResource(description),
            tint = TextPrimary,
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
internal fun StreamNetworkQualityNotice(
    warning: StreamNetworkWarning,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier
            .padding(horizontal = 8.dp)
            .widthIn(max = 520.dp)
            .semantics { contentDescription = warning.message },
        shape = RoundedCornerShape(OpenNowRadius.md),
        color = Color(0xff4a2f0b).copy(alpha = 0.92f),
        border = BorderStroke(1.dp, OpenNowPalette.StatusNotice.copy(alpha = 0.62f)),
        tonalElevation = 0.dp,
    ) {
        Text(
            text = warning.message,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            color = Color(0xffffd38a),
            style = MaterialTheme.typography.labelMedium.copy(textDirection = TextDirection.ContentOrLtr),
            fontWeight = FontWeight.SemiBold,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun StreamStatsMetricItems(
    streamStats: StreamRuntimeStats,
    streamSettings: StreamSettings,
    metrics: StreamStatsMetrics,
    deviceStatus: CompactStreamDeviceStatus,
    sessionStartBatteryPercent: Int?,
    sessionStartedAtMs: Long,
    sessionNowMs: Long,
    serverLocation: String?,
    appearance: OverlayAppearance,
    badge: Boolean,
    /** Applied to every item; the expanded layout passes a weight so its two columns line up. */
    itemModifier: Modifier = Modifier,
) {
    // The target is what the user asked for; streamStats.fps is what is actually arriving.
    val targetFps = streamSettings.fps
    if (metrics.fps) {
        val fps = streamStats.fps
        StreamStatsText(
            value = "FPS ${fps ?: NO_STAT_VALUE}",
            modifier = itemModifier,
            quality = fps?.let { StreamQuality.frameRate(it.toDouble(), targetFps) },
            contentDescription = fps?.let { stringResource(R.string.stream_stats_cd_fps, it) },
        )
    }
    if (metrics.ping) {
        val ping = streamStats.pingMs
        StreamStatsText(
            value = if (badge && ping != null) "${ping}ms" else stringResource(R.string.stream_stats_ping, ping?.let { "${it}ms" } ?: NO_STAT_VALUE),
            modifier = itemModifier,
            quality = ping?.let(appearance::pingLevel),
            contentDescription = ping?.let { stringResource(R.string.stream_stats_cd_ping, it) },
        )
    }
    if (metrics.latency) {
        streamStats.decodeMs?.let { decode ->
            StreamStatsText(
                value = stringResource(R.string.stream_stats_decode, "%.1f".format(Locale.US, decode)),
                modifier = itemModifier,
                quality = StreamQuality.decode(decode, targetFps, streamStats.fps?.toDouble()),
                contentDescription = stringResource(R.string.stream_stats_cd_decode, "%.1f".format(Locale.US, decode)),
            )
        }
        streamStats.jitterMs?.let { jitter ->
            StreamStatsText(
                value = stringResource(R.string.stream_stats_jitter, "%.1f".format(Locale.US, jitter)),
                modifier = itemModifier,
                quality = StreamQuality.jitter(jitter),
                contentDescription = stringResource(R.string.stream_stats_cd_jitter, "%.1f".format(Locale.US, jitter)),
            )
        }
    }
    if (metrics.packetLoss) {
        streamStats.packetLossPct?.let { loss ->
            // %.2f, matching the session report — %.1f hid the 0.5% boundary the ladder cares about.
            val formatted = "%.2f".format(Locale.US, loss)
            StreamStatsText(
                value = if (badge) "$formatted%" else stringResource(R.string.stream_stats_loss, formatted),
                modifier = itemModifier,
                quality = appearance.lossLevel(loss),
                contentDescription = stringResource(R.string.stream_stats_cd_loss, formatted),
            )
        }
    }
    if (metrics.bitrate) {
        StreamStatsText(
            if (badge) formatRuntimeBitrate(streamStats.bitrateKbps) else formatRuntimeBitrateStatus(
                actualBitrateKbps = streamStats.bitrateKbps,
                requestedMaxBitrateMbps = streamSettings.maxBitrateMbps,
            ),
            modifier = itemModifier,
        )
    }
    if (metrics.battery) {
        StreamBatteryIndicator(deviceStatus, itemModifier)
    }
    if (metrics.sessionBattery) {
        SessionBatteryIndicator(sessionStartBatteryPercent, deviceStatus.batteryPercent, itemModifier)
    }
    if (metrics.playtime) {
        val elapsed = formatSessionTimerDuration(sessionElapsedSeconds(sessionStartedAtMs, sessionNowMs))
        StreamStatsText(
            value = if (badge) elapsed else stringResource(R.string.stream_stats_playtime, elapsed),
            modifier = itemModifier,
            contentDescription = stringResource(R.string.stream_stats_playtime_cd, elapsed),
        )
    }
    if (metrics.clock) {
        StreamClockIndicator(itemModifier)
    }
    if (metrics.connection) {
        StreamNetworkIndicator(deviceStatus, itemModifier)
    }
    if (metrics.wifiSsid && deviceStatus.networkKind == AndroidNetworkKind.Wifi) {
        val ssid = deviceStatus.wifiName
        StreamStatsText(
            value = ssid ?: stringResource(R.string.stream_stats_wifi_ssid_unavailable),
            modifier = itemModifier.widthIn(max = 160.dp),
            contentDescription = ssid?.let { stringResource(R.string.stream_stats_wifi_ssid_cd, it) },
        )
    }
    if (metrics.resolution) {
        StreamStatsText(
            streamStats.resolution?.let(::formatRuntimeResolution)
                ?: formatRuntimeResolution(normalizeStreamResolutionForAspect(streamSettings.resolution, streamSettings.aspectRatio)),
            modifier = itemModifier,
        )
    }
    if (metrics.codec) {
        StreamStatsText(streamStats.codec?.takeIf { it.isNotBlank() } ?: streamSettings.codec.name, modifier = itemModifier)
    }
    if (metrics.location && !serverLocation.isNullOrBlank()) {
        val displayName = serverLocation.removePrefix("NPA-").removePrefix("NP-").uppercase()
        StreamStatsText(displayName, modifier = itemModifier)
    }
}

/** Start below the ordinary metrics and keep each DLSS reading together when wrapping. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun DlssStatsRow(metrics: StreamStatsMetrics, report: DlssRuntimeStats?, compact: Boolean) {
    if (!metrics.hasDlss) return
    FlowRow(
        maxItemsInEachRow = if (compact) Int.MAX_VALUE else 1,
        horizontalArrangement = Arrangement.spacedBy(OpenNowSpacing.md),
        verticalArrangement = Arrangement.spacedBy(OpenNowSpacing.xs),
    ) {
        DlssMetricItems(metrics, report, compact)
    }
}

@Composable
private fun DlssMetricItems(metrics: StreamStatsMetrics, report: DlssRuntimeStats?, compact: Boolean) {
    @Composable
    fun metric(item: StreamStatusItem, active: Boolean?, model: Int?, detail: String = "") {
        val label = stringResource(item.labelRes)
        val value = when (active) {
            null -> NO_STAT_VALUE
            false -> stringResource(R.string.stream_stats_dlss_inactive)
            true -> {
                val preset = dlssModelLabel(model ?: 0, compact)
                listOf(preset, detail).filter { it.isNotEmpty() }.joinToString(" · ")
                    .ifEmpty { stringResource(R.string.common_active) }
            }
        }
        StreamStatsText(value = "$label $value")
    }

    if (metrics.dlssFrameGeneration) {
        val mode = when (report?.fgMode) {
            1 -> stringResource(R.string.stream_stats_dlss_dynamic)
            2 -> stringResource(R.string.stream_stats_dlss_fixed)
            else -> ""
        }
        val multiplier = report?.currentMultiplier?.takeIf { it > 0 }
            ?.let { stringResource(R.string.settings_dlss_multiplier, it) }.orEmpty()
        metric(StreamStatusItem.DlssFrameGeneration, report?.frameGenerationActive, report?.fgModel, "$mode $multiplier".trim())
    }
    if (metrics.dlssSuperResolution) {
        val mode = DlssSuperResolutionMode.entries.firstOrNull { it.wireValue == report?.srMode }
            ?.takeUnless { it == DlssSuperResolutionMode.InGame }
            ?.let { stringResource(it.labelRes) }.orEmpty()
        val scale = report?.srScale?.let { "$it%" }.orEmpty()
        metric(StreamStatusItem.DlssSuperResolution, report?.superResolutionActive, report?.srModel, "$mode $scale".trim())
    }
    if (metrics.dlssRayReconstruction) {
        metric(StreamStatusItem.DlssRayReconstruction, report?.rayReconstructionActive, report?.rrModel)
    }
}

/** Shown in place of a metric that has not been measured yet. */
private const val NO_STAT_VALUE = "--"

@Composable
private fun StreamClockIndicator(modifier: Modifier = Modifier) {
    val context = LocalContext.current
    var nowMs by remember { mutableStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            nowMs = System.currentTimeMillis()
            // The clock needs minute precision, independently of the optional playtime timer.
            delay(60_000L - nowMs % 60_000L)
        }
    }
    val time = DateFormat.getTimeFormat(context).format(Date(nowMs))
    StreamStatsText(
        value = time,
        modifier = modifier,
        contentDescription = stringResource(R.string.stream_stats_clock_cd, time),
    )
}

@Composable
private fun StreamStatsText(
    value: String,
    modifier: Modifier = Modifier,
    quality: StreamQualityLevel? = null,
    contentDescription: String? = null,
) {
    // Colour alone used to carry the warning, which says nothing to a colour-blind user or to
    // TalkBack. The quality level is spelled out in the description instead.
    val qualityLabel = quality?.let { stringResource(it.labelRes()) }
    val describedAs = contentDescription?.let { base ->
        if (qualityLabel != null) "$base, $qualityLabel" else base
    }
    Text(
        value,
        modifier = if (describedAs != null) {
            modifier.semantics { this.contentDescription = describedAs }
        } else {
            modifier
        },
        color = quality?.tint() ?: TextPrimary,
        // Tabular figures: without these every value is a different width each tick, so the whole
        // row reflows roughly once a second.
        style = MaterialTheme.typography.labelSmall.numeric(),
        fontWeight = FontWeight.SemiBold,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@StringRes
internal fun StreamQualityLevel.labelRes(): Int = when (this) {
    StreamQualityLevel.Good -> R.string.stream_quality_good
    StreamQualityLevel.Fair -> R.string.stream_quality_fair
    StreamQualityLevel.Poor -> R.string.stream_quality_poor
}

private data class CompactStreamDeviceStatus(
    val batteryPercent: Int? = null,
    val batteryCharging: Boolean = false,
    val networkKind: AndroidNetworkKind = AndroidNetworkKind.Unknown,
    val networkBars: Int? = null,
    val cellularGeneration: String? = null,
    val wifiName: String? = null,
)

@Composable
internal fun rememberSessionStartBatteryPercent(sessionId: String?): Int? {
    val context = LocalContext.current
    val appContext = remember(context) { context.applicationContext }
    var startPercent by rememberSaveable(sessionId) { mutableStateOf<Int?>(null) }
    LaunchedEffect(appContext, sessionId) {
        if (sessionId != null && startPercent == null) {
            startPercent = withContext(Dispatchers.IO) { AndroidRuntimeDiagnostics.batteryPercent(appContext) }
        }
    }
    return startPercent
}

@Composable
private fun rememberCompactStreamDeviceStatus(metrics: StreamStatsMetrics): CompactStreamDeviceStatus {
    val includeWifiName = metrics.wifiSsid
    val includeBattery = metrics.battery || metrics.sessionBattery
    if (!includeBattery && !metrics.connection && !includeWifiName) return remember { CompactStreamDeviceStatus() }
    val context = LocalContext.current
    val appContext = remember(context) { context.applicationContext }
    var status by remember(appContext, includeWifiName, includeBattery) { mutableStateOf(CompactStreamDeviceStatus()) }
    LaunchedEffect(appContext, includeWifiName, includeBattery) {
        while (true) {
            status = withContext(Dispatchers.IO) { readCompactStreamDeviceStatus(appContext, includeWifiName, includeBattery) }
            delay(COMPACT_STREAM_DEVICE_STATUS_REFRESH_MS)
        }
    }
    return status
}

private fun readCompactStreamDeviceStatus(context: Context, includeWifiName: Boolean, includeBattery: Boolean): CompactStreamDeviceStatus {
    val diagnostics = if (includeBattery) AndroidRuntimeDiagnostics.snapshot(context)
        else AndroidRuntimeDiagnostics.networkSnapshot(context)
    return CompactStreamDeviceStatus(
        batteryPercent = diagnostics.batteryPercent,
        batteryCharging = diagnostics.batteryCharging,
        networkKind = diagnostics.networkKind,
        networkBars = diagnostics.networkSignalBars,
        cellularGeneration = diagnostics.cellularGeneration,
        wifiName = if (includeWifiName && diagnostics.networkKind == AndroidNetworkKind.Wifi) readStreamWifiName(context) else null,
    )
}

@Composable
private fun StreamBatteryIndicator(status: CompactStreamDeviceStatus, modifier: Modifier = Modifier) {
    val description = status.batteryPercent?.let { percent ->
        "Battery $percent percent${if (status.batteryCharging) ", charging" else ""}"
    } ?: "Battery unknown"
    val level = streamBatteryLevel(status.batteryPercent)
    val batteryIcon = when (level) {
        StreamBatteryLevel.Unknown -> Icons.AutoMirrored.Rounded.BatteryUnknown
        StreamBatteryLevel.Empty -> Icons.Rounded.Battery0Bar
        StreamBatteryLevel.One -> Icons.Rounded.Battery1Bar
        StreamBatteryLevel.Two -> Icons.Rounded.Battery2Bar
        StreamBatteryLevel.Three -> Icons.Rounded.Battery3Bar
        StreamBatteryLevel.Four -> Icons.Rounded.Battery4Bar
        StreamBatteryLevel.Five -> Icons.Rounded.Battery5Bar
        StreamBatteryLevel.Six -> Icons.Rounded.Battery6Bar
        StreamBatteryLevel.Full -> Icons.Rounded.BatteryFull
    }
    val batteryTint = when {
        status.batteryCharging -> Green
        status.batteryPercent != null && status.batteryPercent <= 20 -> MaterialTheme.colorScheme.error
        else -> TextPrimary
    }
    Row(
        modifier = modifier.semantics { contentDescription = description },
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(18.dp)) {
            Icon(
                imageVector = batteryIcon,
                contentDescription = null,
                tint = batteryTint,
                modifier = Modifier.matchParentSize().graphicsLayer { rotationZ = 90f },
            )
            if (status.batteryCharging) {
                Icon(
                    imageVector = Icons.Rounded.Bolt,
                    contentDescription = null,
                    tint = batteryTint,
                    modifier = Modifier.align(Alignment.Center).size(10.dp),
                )
            }
        }
        Text(
            status.batteryPercent?.let { "$it%" } ?: "--%",
            color = batteryTint,
            style = MaterialTheme.typography.labelSmall,
            maxLines = 1,
        )
    }
}

@Composable
private fun SessionBatteryIndicator(startPercent: Int?, currentPercent: Int?, modifier: Modifier = Modifier) {
    val change = if (startPercent != null && currentPercent != null) startPercent - currentPercent else null
    val text = when {
        change == null -> stringResource(R.string.stream_stats_session_battery_unknown)
        change >= 0 -> stringResource(R.string.stream_stats_session_battery_used, change)
        else -> stringResource(R.string.stream_stats_session_battery_charged, -change)
    }
    val description = when {
        change == null -> stringResource(R.string.stream_stats_session_battery_cd_unknown)
        change >= 0 -> stringResource(R.string.stream_stats_session_battery_cd_used, change)
        else -> stringResource(R.string.stream_stats_session_battery_cd_charged, -change)
    }
    StreamStatsText(text, modifier = modifier, contentDescription = description)
}

@Composable
private fun StreamNetworkIndicator(status: CompactStreamDeviceStatus, modifier: Modifier = Modifier) {
    val bars = status.networkBars?.coerceIn(0, 4)
    val label = when (status.networkKind) {
        AndroidNetworkKind.Cellular -> status.cellularGeneration ?: status.networkKind.label
        AndroidNetworkKind.Ethernet,
        AndroidNetworkKind.Other,
        AndroidNetworkKind.None,
        AndroidNetworkKind.Unknown,
        -> status.networkKind.label
        AndroidNetworkKind.Wifi -> null
    }
    val description = "${label ?: status.networkKind.label} signal ${bars?.toString() ?: "unknown"} bars"
    Row(
        modifier = modifier.semantics { contentDescription = description },
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (label != null) {
            Text(
                label,
                color = TextPrimary,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
            )
        }
        if (status.networkKind == AndroidNetworkKind.Wifi) {
            Icon(
                imageVector = when (bars) {
                    4 -> Icons.Rounded.Wifi
                    3 -> Icons.Rounded.Wifi
                    2 -> Icons.Rounded.Wifi2Bar
                    1 -> Icons.Rounded.Wifi1Bar
                    0 -> Icons.Rounded.SignalWifi0Bar
                    else -> Icons.Rounded.WifiOff
                },
                contentDescription = null,
                tint = TextPrimary,
                modifier = Modifier.size(20.dp),
            )
        } else if (status.networkKind == AndroidNetworkKind.Cellular || status.networkKind == AndroidNetworkKind.Other || status.networkKind == AndroidNetworkKind.Unknown) {
            Icon(
                imageVector = when (bars) {
                    4 -> Icons.Rounded.SignalCellular4Bar
                    3 -> Icons.Rounded.SignalCellularAlt
                    2 -> Icons.Rounded.SignalCellularAlt2Bar
                    1 -> Icons.Rounded.SignalCellularAlt1Bar
                    else -> Icons.Rounded.SignalCellular0Bar
                },
                contentDescription = null,
                tint = TextPrimary,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

internal fun formatRuntimeResolution(resolution: String): String {
    val parts = resolution.lowercase(Locale.US).split("x", limit = 2)
    return if (parts.size == 2 && parts.all { it.trim().isNotBlank() }) {
        "${parts[0].trim()}x${parts[1].trim()}"
    } else {
        resolution
    }
}

internal fun formatRuntimeBitrate(bitrateKbps: Int?): String {
    val kbps = bitrateKbps ?: return "--"
    return if (kbps >= 1000) {
        "${(kbps / 1000.0).let { kotlin.math.round(it * 10.0) / 10.0 }} Mbps"
    } else {
        "$kbps Kbps"
    }
}

internal fun formatRuntimeBitrateStatus(
    actualBitrateKbps: Int?,
    requestedMaxBitrateMbps: Int,
): String = "${formatRuntimeBitrate(actualBitrateKbps)} / ${requestedMaxBitrateMbps.coerceAtLeast(1)} Mbps max"

internal fun shouldHideStreamStatusText(status: String): Boolean =
    status.trim().replace('_', ' ').let {
        it.equals("Streaming", ignoreCase = true) ||
            it.equals("ICE CONNECTED", ignoreCase = true) ||
            it.equals("ICE COMPLETED", ignoreCase = true)
    }

internal data class InitialStreamConnectionStatus(
    val phase: String,
    val title: String,
    val detail: String,
)

internal fun initialStreamConnectionStatus(nativeState: String): InitialStreamConnectionStatus {
    val normalized = nativeState.trim().replace('_', ' ')
    return when {
        normalized.equals("Preparing", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Preparing",
            title = "Preparing your stream",
            detail = "Getting the secure video connection ready.",
        )
        // The signaling socket can be open before the server offers a media connection.
        normalized.startsWith("Connecting signaling", ignoreCase = true) ||
            normalized.startsWith("Waiting for offer", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Connecting",
            title = "Connecting to your game",
            detail = "Opening a secure connection to the streaming server.",
        )
        normalized.equals("ICE CHECKING", ignoreCase = true) ||
            normalized.equals("ICE NEW", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Securing connection",
            title = "Almost ready",
            detail = "Checking the best route for the live video stream.",
        )
        normalized.equals("ICE DISCONNECTED", ignoreCase = true) ||
            normalized.equals("ICE FAILED", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Retrying",
            title = "Connection interrupted",
            detail = "OpenNOW is retrying the initial stream connection.",
        )
        normalized.startsWith("Recovering video", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Recovering video",
            title = "Waiting for a clear frame",
            detail = "Requesting a fresh video frame before showing the stream.",
        )
        normalized.contains("safe H264 profile", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Optimizing video",
            title = "Trying a compatible video mode",
            detail = "Restarting the initial video connection with safer settings.",
        )
        normalized.startsWith("Reconnecting", ignoreCase = true) ||
            normalized.startsWith("Timed out waiting for video offer", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Retrying connection",
            title = "Connecting again",
            detail = "The initial connection did not finish, so OpenNOW is retrying it.",
        )
        normalized.startsWith("Recovering cloud session", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Checking session",
            title = "Restoring your game session",
            detail = "Checking the existing cloud session before continuing.",
        )
        normalized.equals("Streaming", ignoreCase = true) -> InitialStreamConnectionStatus(
            phase = "Starting video",
            title = "Connection established",
            detail = "Waiting for the first video frame to appear.",
        )
        else -> InitialStreamConnectionStatus(
            phase = "Starting stream",
            title = "Preparing your game",
            detail = "OpenNOW is waiting for the live video to begin.",
        )
    }
}

@Composable
internal fun InitialStreamConnectionOverlay(
    gameTitle: String?,
    status: InitialStreamConnectionStatus,
    modifier: Modifier = Modifier,
) {
    BoxWithConstraints(
        modifier
            .fillMaxSize()
            .background(Color.Black.copy(alpha = 0.18f))
            .padding(24.dp),
        contentAlignment = Alignment.Center,
    ) {
        val cardWidthFraction = if (maxWidth > maxHeight) 0.54f else 0.9f
        Surface(
            modifier = Modifier
                .fillMaxWidth(cardWidthFraction)
                .widthIn(max = 560.dp),
            shape = streamPanelShape(22.dp),
            border = streamPanelBorder(),
            color = Panel.copy(alpha = 0.96f),
            contentColor = TextPrimary,
            tonalElevation = 10.dp,
        ) {
            Row(
                Modifier.padding(horizontal = 22.dp, vertical = 20.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(18.dp),
            ) {
                CircularProgressIndicator(
                    modifier = Modifier
                        .size(38.dp)
                        .semantics { contentDescription = status.phase },
                    strokeWidth = 3.dp,
                    color = MaterialTheme.colorScheme.primary,
                )
                Column(
                    Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Text(
                        gameTitle?.takeIf { it.isNotBlank() } ?: "OpenNOW stream",
                        color = MaterialTheme.colorScheme.primary,
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        status.title,
                        style = MaterialTheme.typography.titleLarge,
                        fontWeight = FontWeight.Bold,
                    )
                    Text(
                        status.detail,
                        color = TextMuted,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Text(
                        status.phase,
                        color = TextMuted.copy(alpha = 0.78f),
                        style = MaterialTheme.typography.labelSmall,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
            }
        }
    }
}

@Composable
internal fun StreamExitConfirmation(
    gameTitle: String,
    onKeepPlaying: () -> Unit,
    onExit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val keepPlayingFocusRequester = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        requestFocusWithRetry(keepPlayingFocusRequester)
    }
    val scrimInteraction = remember { MutableInteractionSource() }
    Box(
        Modifier
            .fillMaxSize()
            // The scrim covers everything, so it reports the full screen — otherwise a mis-tap on
            // "Exit Stream" also lands in the game underneath.
            .streamTouchPassthrough(PASSTHROUGH_ID_EXIT, inflate = 0.dp)
            .background(OpenNowPalette.StreamScrim)
            // Outside taps still dismiss. The scrim must never take focus from a TV action.
            .focusProperties { canFocus = false }
            .clickable(
                interactionSource = scrimInteraction,
                indication = null,
                onClick = onKeepPlaying,
            ),
        contentAlignment = Alignment.Center,
    ) {
        StreamPanelSurface(
            modifier = modifier
                .padding(OpenNowSpacing.xl)
                .widthIn(max = 440.dp)
                .fillMaxWidth(),
            elevation = 8.dp,
        ) { fill ->
            Column(
                fill.verticalScroll(rememberScrollState()).padding(OpenNowSpacing.lg + 2.dp),
                verticalArrangement = Arrangement.spacedBy(OpenNowSpacing.md),
            ) {
                Text(
                    stringResource(R.string.stream_exit_eyebrow),
                    color = TextMuted,
                    style = MaterialTheme.typography.labelMedium,
                    fontWeight = FontWeight.Bold,
                )
                Text(stringResource(R.string.stream_exit_title), style = MaterialTheme.typography.titleLarge)
                Text(stringResource(R.string.stream_exit_body, gameTitle), color = TextMuted)
                Text(
                    stringResource(R.string.stream_exit_caveat),
                    color = TextMuted,
                    style = MaterialTheme.typography.bodySmall,
                )
                // Let translated labels wrap without constraining their intrinsic height.
                val actionPadding = PaddingValues(horizontal = 10.dp, vertical = 8.dp)
                val showFocus = LocalControllerFocusEnabled.current
                var keepFocused by remember { mutableStateOf(false) }
                var exitFocused by remember { mutableStateOf(false) }
                val focusRing = BorderStroke(2.dp, TextPrimary)
                Row(
                    horizontalArrangement = Arrangement.spacedBy(OpenNowSpacing.md),
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth().lockedFocusGroup(),
                ) {
                    OutlinedButton(
                        onClick = onKeepPlaying,
                        modifier = Modifier
                            .weight(1f)
                            .focusRequester(keepPlayingFocusRequester)
                            .onFocusChanged { keepFocused = it.isFocused },
                        border = if (showFocus && keepFocused) focusRing else ButtonDefaults.outlinedButtonBorder(),
                        contentPadding = actionPadding,
                    ) { Text(stringResource(R.string.stream_exit_keep_playing), Modifier.fillMaxWidth(), textAlign = TextAlign.Center) }
                    Button(
                        onClick = onExit,
                        modifier = Modifier.weight(1f).onFocusChanged { exitFocused = it.isFocused },
                        border = if (showFocus && exitFocused) focusRing else null,
                        contentPadding = actionPadding,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = OpenNowPalette.AccentSwitchRed,
                            contentColor = OpenNowPalette.OnAccent,
                        ),
                    ) {
                        Text(stringResource(R.string.stream_exit_confirm), Modifier.fillMaxWidth(), textAlign = TextAlign.Center)
                    }
                }
            }
        }
    }
}
