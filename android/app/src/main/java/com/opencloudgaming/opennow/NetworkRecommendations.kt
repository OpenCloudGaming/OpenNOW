package com.opencloudgaming.opennow

import androidx.annotation.StringRes

internal data class NetworkAdvice(@StringRes val message: Int, val value: Int? = null)

// Approximate GFN bandwidth tiers. A configured maximum is a ceiling, not a minimum requirement.
internal fun networkTargetMbps(stream: StreamSettings): Int {
    val (width, height) = streamResolutionPixels(stream)
    val pixels = width.toLong() * height
    return when {
        pixels > 3840L * 2160 -> 65
        stream.fps >= 240 -> 55
        pixels > 3840L * 1440 -> 45
        pixels > 1920L * 1080 || stream.fps > 60 -> 35
        pixels > 1280L * 720 -> 25
        else -> 15
    }
}

internal fun NetworkTestResult.recommendations(stream: StreamSettings): List<NetworkAdvice> = buildList {
    fun tip(@StringRes id: Int, value: Int? = null) { add(NetworkAdvice(id, value)) }
    if (networkChanged) return@buildList tip(R.string.network_test_changed)
    if (network.networkKind == AndroidNetworkKind.None) return@buildList tip(R.string.network_test_offline)
    if (captivePortal) return@buildList tip(R.string.network_test_portal)

    val high = (best?.ping ?: 0) >= HIGH_PING_MS
    val unstable = best?.steady == false || udp?.unstable == true
    val downloadKbps = download?.kbps
    val target = networkTargetMbps(stream)
    val slow = downloadKbps != null && downloadKbps < target * 1000
    val increase = if (loadedPingMs != null && best?.ping != null) (loadedPingMs - best.ping).toInt() else 0
    val selected = regions.find { it.region.url == stream.region }
    val wifi = network.networkKind == AndroidNetworkKind.Wifi
    when {
        regions.isEmpty() -> tip(R.string.network_test_empty)
        regions.none { it.ping != null } -> tip(R.string.network_test_failed)
        best == null -> tip(R.string.network_test_unstable)
        selected != null && selected != best &&
            (!selected.reliable || selected.ping!! - best.ping!! >= 15 || (!selected.steady && best.steady)) ->
            tip(R.string.network_test_change_region)
    }

    if (vpn && (best == null || high || unstable || slow)) tip(R.string.network_test_vpn)
    if (udp != null && udp.repliesMs.isEmpty()) tip(R.string.network_test_udp_failed)
    if (increase >= 30) tip(R.string.network_test_loaded, increase)
    when {
        wifi && wifiDbm != null && wifiDbm <= -75 -> tip(R.string.network_test_weak)
        wifi && network.wifiBand == AndroidWifiBand.TwoPointFourGhz && (unstable || slow || high) ->
            tip(R.string.network_test_wifi)
        network.networkKind == AndroidNetworkKind.Cellular && (unstable || slow || high) ->
            tip(R.string.network_test_mobile)
        unstable && best != null && udp?.repliesMs?.isEmpty() != true -> tip(R.string.network_test_unstable)
    }

    if (high && regions.any { !it.reliable }) tip(R.string.network_test_partial)
    else if (high && !unstable && !vpn && (wifiDbm ?: 0) > -75) tip(R.string.network_test_distance)

    if (downloadKbps != null) {
        val safeCap = downloadKbps / STREAM_NETWORK_HEADROOM_KBPS_PER_MBPS
        when {
            downloadKbps < 15_000 -> tip(R.string.network_test_slow)
            slow -> tip(R.string.network_test_lower_profile, target)
            safeCap >= target && safeCap < stream.maxBitrateMbps -> tip(R.string.network_test_limit, safeCap)
        }
    }
    if (speedRequested && (download == null || upload == null)) tip(R.string.network_test_speed_failed)
}
