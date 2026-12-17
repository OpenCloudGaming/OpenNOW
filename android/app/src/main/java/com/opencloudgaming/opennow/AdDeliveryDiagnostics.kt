package com.opencloudgaming.opennow

import com.google.android.gms.ads.AdRequest
import com.google.android.gms.ads.LoadAdError
import com.google.android.gms.ads.MobileAds
import java.util.concurrent.atomic.AtomicIntegerArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

// Process-local counters only. Never retain ad objects, response IDs, consent choices or error text.
internal enum class AdEvent {
    Request, Loaded, Impression, NoFill, NetworkError, InvalidRequest, InternalError, OtherLoadError,
    StartFailed, Timeout, Deferred, RejectedCreative, ShowFailed, ConsentUpdateFailed,
    ConsentFormFailed, InitializationFailed,
}

internal class AdDeliveryCounters {
    private val counts = AtomicIntegerArray(AdEvent.entries.size)

    fun record(event: AdEvent) {
        counts.incrementAndGet(event.ordinal)
    }

    fun loadFailed(error: LoadAdError) = record(adFailureEvent(error.domain, error.code))

    fun snapshot() = buildJsonObject {
        for (event in AdEvent.entries) {
            val count = counts.get(event.ordinal)
            if (count > 0) put(event.name, count)
        }
    }
}

internal fun adFailureEvent(domain: String, code: Int): AdEvent {
    if (domain != MobileAds.ERROR_DOMAIN) return AdEvent.OtherLoadError
    return when (code) {
        AdRequest.ERROR_CODE_NO_FILL, AdRequest.ERROR_CODE_MEDIATION_NO_FILL -> AdEvent.NoFill
        AdRequest.ERROR_CODE_NETWORK_ERROR -> AdEvent.NetworkError
        AdRequest.ERROR_CODE_INTERNAL_ERROR -> AdEvent.InternalError
        AdRequest.ERROR_CODE_INVALID_REQUEST -> AdEvent.InvalidRequest
        else -> AdEvent.OtherLoadError
    }
}

internal object AdDeliveryDiagnostics {
    val setup = AdDeliveryCounters()
    val store = AdDeliveryCounters()
    val library = AdDeliveryCounters()
    val inlineCatalog = AdDeliveryCounters()
    val queue = AdDeliveryCounters()
    val rewarded = AdDeliveryCounters()

    fun snapshot() = buildJsonObject {
        put("setup", setup.snapshot())
        put("store", store.snapshot())
        put("library", library.snapshot())
        put("inlineCatalog", inlineCatalog.snapshot())
        put("queue", queue.snapshot())
        put("rewarded", rewarded.snapshot())
    }
}
