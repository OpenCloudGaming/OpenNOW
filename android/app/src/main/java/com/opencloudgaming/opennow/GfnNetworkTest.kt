package com.opencloudgaming.opennow

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Dns
import okhttp3.OkHttpClient

private const val SAMPLE_COUNT = 5
internal const val HIGH_PING_MS = 80L

internal enum class NetworkTestStep(val label: Int) {
    Connection(R.string.network_test_connection),
    Regions(R.string.network_test_quick_regions),
    Stability(R.string.network_test_stability),
    Download(R.string.network_test_download),
    Upload(R.string.network_test_upload),
}

internal data class RegionMeasurement(val region: StreamRegion, val samples: List<Long>) {
    val ping = samples.sorted().let { it.getOrNull(it.size / 2) }
    val reliable = samples.size > SAMPLE_COUNT / 2
    val steady = samples.size == SAMPLE_COUNT && samples.max() - samples.min() <= 25L
}

internal data class NetworkTestResult(
    val network: AndroidRuntimeDiagnosticsSnapshot,
    val regions: List<RegionMeasurement> = emptyList(),
    val vpn: Boolean = false,
    val networkChanged: Boolean = false,
    val captivePortal: Boolean = false,
    val wifiDbm: Int? = null,
    val metered: Boolean = false,
    val udp: UdpCheck? = null,
    val speedRequested: Boolean = false,
    val download: TransferMeasurement? = null,
    val upload: TransferMeasurement? = null,
) {
    // Favor a steady route when its median is within 10 ms of a less reliable one.
    val best = regions.firstOrNull { it.reliable }?.let { fastest ->
        regions.firstOrNull { it.steady && it.ping!! <= fastest.ping!! + 10 && it.ping < HIGH_PING_MS }
            ?: fastest
    }
    val loadedPingMs = listOfNotNull(download?.loadedPingMs, upload?.loadedPingMs).maxOrNull()
}

internal suspend fun measureRegions(
    regions: List<StreamRegion>,
    probe: suspend (String) -> List<Long> = { regionPingSamples(it, SAMPLE_COUNT) },
): List<RegionMeasurement> = coroutineScope {
    val slots = Semaphore(8)
    regions.distinctBy { it.url }.map { region ->
        async(Dispatchers.IO) {
            slots.withPermit { RegionMeasurement(region, probe(region.url)) }
        }
    }.awaitAll().sortedBy { it.ping ?: Long.MAX_VALUE }
}

internal suspend fun testGfnNetwork(
    context: Context,
    provider: LoginProvider,
    token: String?,
    servers: GfnServerInfoRepository,
    includeSpeed: Boolean,
    onStep: (NetworkTestStep) -> Unit,
): NetworkTestResult = withContext(Dispatchers.IO) {
    onStep(NetworkTestStep.Connection)
    val connectivity = context.getSystemService(ConnectivityManager::class.java)
    val active = connectivity?.activeNetwork
    val network = AndroidRuntimeDiagnostics.networkSnapshot(context)
    if (active == null) return@withContext NetworkTestResult(network)
    val caps = connectivity.getNetworkCapabilities(active)
    val connection = NetworkTestResult(
        network = network,
        vpn = caps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true,
        captivePortal = caps?.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL) == true,
        metered = connectivity.isActiveNetworkMetered,
        wifiDbm = if (Build.VERSION.SDK_INT >= 29 && network.networkKind == AndroidNetworkKind.Wifi)
            caps?.signalStrength?.takeIf { it in -120..-1 } else null,
    )
    if (connection.captivePortal) return@withContext connection
    fun changed() = connectivity.activeNetwork != active
    val interrupted = NetworkTestResult(network, networkChanged = true)

    onStep(NetworkTestStep.Regions)
    val regions = withTimeoutOrNull(10_000) { servers.regions(token, provider.streamingServiceUrl) }.orEmpty()
    if (changed()) return@withContext interrupted
    val measurements = measureRegions(regions)
    if (changed()) return@withContext interrupted

    onStep(NetworkTestStep.Stability)
    val udp = checkUdp()
    if (changed()) return@withContext interrupted
    val basic = connection.copy(regions = measurements, udp = udp)
    if (!includeSpeed) return@withContext basic

    // Bind large transfers to the starting network so a Wi-Fi drop cannot spill onto cellular.
    val client = OkHttpClient.Builder().socketFactory(active.socketFactory).dns(object : Dns {
        override fun lookup(hostname: String) = active.getAllByName(hostname).toList()
    }).build()
    val speed = NetworkSpeedTest(client)
    onStep(NetworkTestStep.Download)
    val down = speed.measure(upload = false, basic.best?.region)
    if (changed()) return@withContext interrupted
    onStep(NetworkTestStep.Upload)
    val up = speed.measure(upload = true, basic.best?.region)
    if (changed()) interrupted else basic.copy(speedRequested = true, download = down, upload = up)
}
