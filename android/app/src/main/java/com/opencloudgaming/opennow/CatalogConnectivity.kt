package com.opencloudgaming.opennow

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext

/** One foreground observer supplies both the Store notice and artwork sizing without UI-thread IPC. */
internal class CatalogConnectivity {
    private val _offline = MutableStateFlow(false)
    val offline = _offline.asStateFlow()

    @Volatile
    var artworkWidth = DEFAULT_WIDTH
        private set

    suspend fun observe(context: Context) = withContext(Dispatchers.IO) {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return@withContext
        val updates = Channel<NetworkCapabilities?>(Channel.CONFLATED)
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
                updates.trySend(capabilities)
            }

            override fun onLost(network: Network) {
                updates.trySend(null)
            }
        }
        try {
            manager.registerDefaultNetworkCallback(callback)
            try {
                // An offline device may never receive a callback. Drain events queued during
                // the initial query afterwards so a concurrent network switch always wins.
                update(manager.getNetworkCapabilities(manager.activeNetwork))
                for (capabilities in updates) update(capabilities)
            } finally {
                manager.unregisterNetworkCallback(callback)
            }
        } catch (error: RuntimeException) {
            currentCoroutineContext().ensureActive()
            Log.w(OPENNOW_DEBUG_LOG_TAG, "Cannot monitor catalog connectivity", error)
            _offline.value = false
            artworkWidth = DEFAULT_WIDTH
        } finally {
            updates.close()
        }
    }

    private fun update(capabilities: NetworkCapabilities?) {
        val downstreamKbps = capabilities?.linkDownstreamBandwidthKbps ?: 0
        artworkWidth = when {
            downstreamKbps >= 25_000 -> 1920
            downstreamKbps >= 10_000 -> 1600
            downstreamKbps >= 3_000 -> 1280
            downstreamKbps > 0 -> 960
            capabilities?.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) == true -> 1600
            capabilities?.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) == true -> 960
            else -> DEFAULT_WIDTH
        }
        _offline.value = capabilities?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) != true
    }

    companion object {
        const val DEFAULT_WIDTH = 1280
    }
}
