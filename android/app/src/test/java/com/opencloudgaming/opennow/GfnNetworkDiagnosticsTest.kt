package com.opencloudgaming.opennow

import java.net.ServerSocket
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GfnNetworkDiagnosticsTest {
    private val wifi = AndroidRuntimeDiagnosticsSnapshot(
        networkKind = AndroidNetworkKind.Wifi,
        wifiBand = AndroidWifiBand.FiveGhz,
        networkSignalBars = 4,
    )
    private val NetworkTestResult.advice get() = recommendations(StreamSettings()).firstOrNull()?.message
    private fun measurement(name: String, vararg samples: Long) =
        RegionMeasurement(StreamRegion(name, "https://$name.example/"), samples.toList())

    @Test fun probesOncePerAdvertisedEndpointAndRanksByMedian() = runBlocking {
        val near = measurement("near", 23, 21, 25, 28, 24)
        val far = measurement("far", 145, 144, 138, 139, 160)
        val missing = measurement("missing")
        val routes = listOf(missing, far, near, near)
        val results = measureRegions(routes.map { it.region }) { url ->
            routes.first { it.region.url == url }.samples
        }
        assertEquals(listOf(near, far, missing), results)
        val report = NetworkTestResult(wifi, results)
        assertEquals(24L, report.best?.ping)
        assertNull(report.advice)
    }

    @Test fun onlySuggestsDistanceWhenAllRegionsAreSlowAndBestIsSteady() {
        val far = measurement("Mumbai", 102, 99, 102, 112, 103)
        val report = NetworkTestResult(wifi, listOf(far))
        assertEquals(R.string.network_test_distance, report.advice)
        assertEquals(R.string.network_test_partial, report.copy(regions = listOf(far, measurement("other"))).advice)
        assertEquals(R.string.network_test_vpn, report.copy(vpn = true).advice)
        assertEquals(R.string.network_test_weak, report.copy(wifiDbm = -80).advice)
        val unstable = report.copy(regions = listOf(measurement("a", 90, 110, 100, 190, 110)))
        assertEquals(R.string.network_test_wifi, unstable.copy(network = wifi.copy(wifiBand = AndroidWifiBand.TwoPointFourGhz)).advice)
        assertEquals(R.string.network_test_mobile, unstable.copy(network = wifi.copy(networkKind = AndroidNetworkKind.Cellular)).advice)
        assertEquals(R.string.network_test_unstable, unstable.advice)
    }

    @Test fun distinguishesUnavailableFromUnreliableAndDoesNotRecommendOneReply() {
        val empty = NetworkTestResult(wifi)
        assertEquals(R.string.network_test_empty, empty.advice)
        assertEquals(R.string.network_test_changed, empty.copy(networkChanged = true).advice)
        assertEquals(R.string.network_test_offline, empty.copy(network = wifi.copy(networkKind = AndroidNetworkKind.None)).advice)
        assertEquals(R.string.network_test_failed, empty.copy(regions = listOf(measurement("a"))).advice)
        val partial = empty.copy(regions = listOf(measurement("a", 12)))
        assertNull(partial.best)
        assertEquals(R.string.network_test_unstable, partial.advice)
    }

    @Test fun prefersSteadyRouteAndExplainsWhereToSwitch() {
        val flaky = measurement("flaky", 12, 18, 15)
        val stable = measurement("stable", 20, 21, 19, 22, 20)
        val result = NetworkTestResult(wifi, listOf(flaky, stable))
        assertEquals(stable, result.best)
        assertEquals(R.string.network_test_change_region, result.recommendations(StreamSettings(region = flaky.region.url)).single().message)
        assertTrue(result.recommendations(StreamSettings()).isEmpty())
    }

    @Test fun separatesStreamTargetFromBitrateLimitAndChecksLoad() {
        val result = NetworkTestResult(wifi, listOf(measurement("near", 20, 19, 21, 23, 20)),
            udp = UdpCheck(listOf(15, 16, 18, 19), 4), speedRequested = true,
            download = TransferMeasurement(48_000, 90), upload = TransferMeasurement(7_000, 24))
        val stream = StreamSettings(maxBitrateMbps = 75)
        assertEquals(listOf(NetworkAdvice(R.string.network_test_loaded, 70), NetworkAdvice(R.string.network_test_limit, 40)),
            result.recommendations(stream))
        assertTrue(result.copy(download = TransferMeasurement(100_000)).recommendations(stream).isEmpty())
        assertEquals(R.string.network_test_lower_profile, result.copy(download = TransferMeasurement(19_000)).advice)
        assertEquals(R.string.network_test_slow, result.copy(download = TransferMeasurement(10_000)).advice)
        assertEquals(R.string.network_test_speed_failed, result.copy(download = null).advice)
        assertEquals(R.string.network_test_portal, result.copy(captivePortal = true).recommendations(stream).single().message)
        assertEquals(R.string.network_test_changed, result.copy(networkChanged = true).recommendations(stream).single().message)
    }

    @Test fun distinguishesMissedUdpRepliesAndJitterFromRegionalLatency() {
        val result = NetworkTestResult(wifi, listOf(measurement("near", 20, 19, 21, 23, 20)))
        val jitter = UdpCheck(listOf(15, 65, 15), 3)
        assertEquals(50, jitter.jitterMs)
        assertEquals(R.string.network_test_unstable, result.copy(udp = jitter).advice)
        assertEquals(R.string.network_test_unstable, result.copy(udp = UdpCheck(listOf(11, 12, 11), 5)).advice)
        assertEquals(R.string.network_test_udp_failed, result.copy(udp = UdpCheck(emptyList(), 3)).advice)
    }

    @Test fun tcpProbeUsesTheAdvertisedPortAndHandlesFailure() = runBlocking {
        val url = ServerSocket(0).use { server ->
            val url = "https://127.0.0.1:${server.localPort}/"
            assertEquals(3, regionPingSamples(url, count = 3, warmUp = true).size)
            url
        }
        assertTrue(regionPingSamples(url, count = 1).isEmpty())
        assertTrue(regionPingSamples("invalid", count = 1).isEmpty())
    }
}
