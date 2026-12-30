package com.opencloudgaming.opennow

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable

private val batterylessStatusItems = StreamStatusItem.entries.filterNot {
    it == StreamStatusItem.Battery || it == StreamStatusItem.SessionBattery
}

@Composable
internal fun availableStreamStatusItems(): List<StreamStatusItem> =
    if (rememberDeviceHasBattery()) StreamStatusItem.entries else batterylessStatusItems

internal fun StreamStatsMetrics.forDevice(hasBattery: Boolean): StreamStatsMetrics =
    if (hasBattery || (!battery && !sessionBattery)) this else copy(battery = false, sessionBattery = false)

internal const val DEFAULT_STREAM_STATS_BACKGROUND_OPACITY = 0.60f

internal fun AppSettings.streamStatsBackgroundAlpha(): Float = if (!streamStatsBackgroundEnabled) {
    0f
} else {
    streamStatsBackgroundOpacity.takeIf { it.isFinite() }?.coerceIn(0f, 1f)
        ?: DEFAULT_STREAM_STATS_BACKGROUND_OPACITY
}

/**
 * The items that can appear in the in-stream status line.
 *
 * This is shared by the live Stream Controls panel and first-run setup so both surfaces always
 * expose the same choices and write the same persisted fields.
 */
internal enum class StreamStatusItem(
    @StringRes val labelRes: Int,
    @StringRes val previewValueRes: Int?,
) {
    Keyboard(R.string.stream_statusbar_metric_keyboard, null),
    TouchControls(R.string.stream_statusbar_touch_controls_button, null),
    Fps(R.string.stream_statusbar_metric_fps, R.string.setup_play_metric_fps_preview),
    Ping(R.string.stream_statusbar_metric_ping, R.string.setup_play_metric_ping_preview),
    Bitrate(R.string.stream_statusbar_metric_bitrate, R.string.setup_play_metric_bitrate_preview),
    Battery(R.string.stream_statusbar_metric_battery, R.string.setup_play_metric_battery_preview),
    SessionBattery(R.string.stream_statusbar_metric_session_battery, R.string.setup_play_metric_session_battery_preview),
    Playtime(R.string.stream_statusbar_metric_playtime, R.string.setup_play_metric_playtime_preview),
    Clock(R.string.stream_statusbar_metric_clock, R.string.setup_play_metric_clock_preview),
    Connection(R.string.stream_statusbar_metric_connection, R.string.setup_play_metric_connection_preview),
    WifiSsid(R.string.stream_statusbar_metric_wifi_ssid, R.string.setup_play_metric_wifi_ssid_preview),
    Resolution(R.string.stream_statusbar_metric_resolution, R.string.setup_play_metric_resolution_preview),
    Codec(R.string.stream_statusbar_metric_codec, R.string.setup_play_metric_codec_preview),
    Server(R.string.stream_statusbar_metric_server, R.string.setup_play_metric_server_preview),
    Latency(R.string.stream_statusbar_metric_latency, R.string.setup_play_metric_latency_preview),
    PacketLoss(R.string.stream_statusbar_metric_loss, R.string.setup_play_metric_loss_preview),
    DlssFrameGeneration(R.string.stream_statusbar_metric_dlss_fg, null),
    DlssSuperResolution(R.string.stream_statusbar_metric_dlss_sr, null),
    DlssRayReconstruction(R.string.stream_statusbar_metric_dlss_rr, null),
    ;

    fun enabledIn(settings: AppSettings): Boolean = when (this) {
        Keyboard -> !settings.hideStreamButtons
        TouchControls -> settings.showTouchControlsStatusButton
        Fps -> settings.streamStatsMetrics.fps
        Ping -> settings.streamStatsMetrics.ping
        Bitrate -> settings.streamStatsMetrics.bitrate
        Battery -> settings.streamStatsMetrics.battery
        SessionBattery -> settings.streamStatsMetrics.sessionBattery
        Playtime -> settings.streamStatsMetrics.playtime
        Clock -> settings.streamStatsMetrics.clock
        Connection -> settings.streamStatsMetrics.connection
        WifiSsid -> settings.streamStatsMetrics.wifiSsid
        Resolution -> settings.streamStatsMetrics.resolution
        Codec -> settings.streamStatsMetrics.codec
        Server -> settings.streamStatsMetrics.location
        Latency -> settings.streamStatsMetrics.latency
        PacketLoss -> settings.streamStatsMetrics.packetLoss
        DlssFrameGeneration -> settings.streamStatsMetrics.dlssFrameGeneration
        DlssSuperResolution -> settings.streamStatsMetrics.dlssSuperResolution
        DlssRayReconstruction -> settings.streamStatsMetrics.dlssRayReconstruction
    }

    fun setEnabled(settings: AppSettings, enabled: Boolean): AppSettings {
        if (enabledIn(settings) == enabled) return settings
        val metrics = settings.streamStatsMetrics
        val updatedMetrics = when (this) {
            Keyboard -> return settings.copy(hideStreamButtons = !enabled)
            TouchControls -> return settings.copy(showTouchControlsStatusButton = enabled)
            Fps -> metrics.copy(fps = enabled)
            Ping -> metrics.copy(ping = enabled)
            Bitrate -> metrics.copy(bitrate = enabled)
            Battery -> metrics.copy(battery = enabled)
            SessionBattery -> metrics.copy(sessionBattery = enabled)
            Playtime -> metrics.copy(playtime = enabled)
            Clock -> metrics.copy(clock = enabled)
            Connection -> metrics.copy(connection = enabled)
            WifiSsid -> metrics.copy(wifiSsid = enabled)
            Resolution -> metrics.copy(resolution = enabled)
            Codec -> metrics.copy(codec = enabled)
            Server -> metrics.copy(location = enabled)
            Latency -> metrics.copy(latency = enabled)
            PacketLoss -> metrics.copy(packetLoss = enabled)
            DlssFrameGeneration -> metrics.copy(dlssFrameGeneration = enabled)
            DlssSuperResolution -> metrics.copy(dlssSuperResolution = enabled)
            DlssRayReconstruction -> metrics.copy(dlssRayReconstruction = enabled)
        }
        return settings.copy(streamStatsMetrics = updatedMetrics)
    }
}
