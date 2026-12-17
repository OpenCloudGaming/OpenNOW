package com.opencloudgaming.opennow

import android.content.Context
import android.graphics.drawable.GradientDrawable
import android.util.Log
import android.view.LayoutInflater
import android.widget.ImageView
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridItemScope
import androidx.compose.foundation.lazy.grid.LazyGridLayoutInfo
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.isVisible
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.withResumed
import com.google.android.gms.ads.AdListener
import com.google.android.gms.ads.AdLoader
import com.google.android.gms.ads.LoadAdError
import com.google.android.gms.ads.nativead.MediaView
import com.google.android.gms.ads.nativead.NativeAd
import com.google.android.gms.ads.nativead.NativeAdView
import kotlin.coroutines.resume
import kotlin.time.Duration.Companion.minutes
import kotlin.time.Duration.Companion.seconds
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

private const val CATALOG_ADS_TAG = "CatalogAds"
private const val CATALOG_AD_KEY_PREFIX = "catalog-ad-after-"
private const val CATALOG_TOP_AD_KEY = "catalog-top-ad"
internal const val CATALOG_AD_CONTENT_TYPE = "catalog-native-ad"
private const val TARGET_GAMES_BETWEEN_ADS = 30
private val catalogAdRequests = Semaphore(2)
private val CATALOG_AD_LIFETIME = 55.minutes
private val CATALOG_AD_RETRY_DELAY = 30.seconds

@Stable
internal class CatalogAdAccess(
    val activity: ComponentActivity,
    val consent: AdConsent,
    val policy: OpenNowAdPolicy,
) {
    val storeTopAd = mutableStateOf<NativeAd?>(null)
    val libraryTopAd = mutableStateOf<NativeAd?>(null)
    val canShowAds: Boolean get() = consent.canRequestAds && !consent.showingForm
    fun canShowTopAd(page: AppPage): Boolean = policy.topAdEnabled(page) && canShowAds
}

@Stable
internal class CatalogAdSlots(val interval: Int) {
    // Keep only filled rows. A first-page preview expanding to the full list keeps its loads.
    private val ads = mutableStateMapOf<Int, NativeAd>()
    fun stops(gameCount: Int) = interval..gameCount step interval

    operator fun get(stop: Int): NativeAd? = ads[stop]

    fun set(stop: Int, ad: NativeAd?) {
        if (ad == null) ads.remove(stop) else ads[stop] = ad
    }
}

internal fun OpenNowAdPolicy.topAdEnabled(page: AppPage): Boolean = when (page) {
    AppPage.Home -> store
    AppPage.Library -> library
    else -> false
}

internal fun canShowCatalogAds(state: OpenNowUiState): Boolean {
    val policy = state.adPolicy ?: return false
    if (!policy.catalog && !policy.topAdEnabled(state.page)) return false
    if ((state.page != AppPage.Home && state.page != AppPage.Library) || state.androidPictureInPictureActive) return false
    if (state.streamStatus == "idle") return true
    if (state.streamStatus != "queue" || !state.streamLaunchMinimized ||
        shouldWaitForQueueAdPlayback(state.streamSession?.adState)
    ) return false
    return when (queueLaunchStatus(state).kind) {
        QueueLaunchStatusKind.QueuePosition, QueueLaunchStatusKind.WaitingForRig -> true
        else -> false
    }
}

@Composable
internal fun rememberCatalogAdAccess(policy: OpenNowAdPolicy?, topPage: AppPage?): CatalogAdAccess? {
    if (policy == null) return null
    val activity = LocalActivity.current as? ComponentActivity ?: return null
    val consent = rememberAdConsent(activity)
    val access = remember(activity, consent, policy) { CatalogAdAccess(activity, consent, policy) }
    val visibleTopPage by rememberUpdatedState(topPage)
    if (access.canShowAds) {
        LaunchedEffect(access) {
            if (policy.store) launch {
                keepTopCatalogAdLoaded(access, access.storeTopAd, AdDeliveryDiagnostics.store) {
                    visibleTopPage == AppPage.Home
                }
            }
            if (policy.library) launch {
                keepTopCatalogAdLoaded(access, access.libraryTopAd, AdDeliveryDiagnostics.library) {
                    visibleTopPage == AppPage.Library
                }
            }
        }
    }
    return access
}

@Composable
internal fun CatalogAdPrivacyOptions(access: CatalogAdAccess?) {
    if (access != null) AdPrivacyChoices(access.activity, access.consent)
}

internal fun catalogAdInterval(columns: Int): Int =
    ((TARGET_GAMES_BETWEEN_ADS + columns - 1) / columns) * columns

internal fun catalogAdPrefetchStops(gameCount: Int, visible: IntRange, interval: Int): IntProgression {
    val firstStop = ((visible.first - 1) / interval + 1) * interval
    return firstStop..minOf(gameCount, visible.last + interval * 2) step interval
}

internal fun catalogGameGridIndex(gameIndex: Int, adInterval: Int?, headerCount: Int): Int =
    headerCount + gameIndex + (adInterval?.let { gameIndex / it } ?: 0)

private suspend fun keepTopCatalogAdLoaded(
    access: CatalogAdAccess,
    slot: MutableState<NativeAd?>,
    stats: AdDeliveryCounters,
    isVisiblePage: () -> Boolean,
) {
    while (true) {
        snapshotFlow { access.canShowAds && isVisiblePage() }.first { it }
        val ad = requestCatalogNativeAd(access, BuildConfig.CATALOG_TOP_NATIVE_AD_UNIT_ID, stats, isVisiblePage)
            ?: continue
        try {
            slot.value = ad
            delay(CATALOG_AD_LIFETIME)
        } finally {
            slot.value = null
            ad.destroy()
        }
    }
}

@Composable
internal fun rememberCatalogNativeAds(
    access: CatalogAdAccess?,
    gameCount: Int,
    grid: LazyGridState,
): CatalogAdSlots? {
    if (access?.canShowAds != true || !access.policy.catalog || gameCount < TARGET_GAMES_BETWEEN_ADS) return null
    val interval by remember(grid) {
        derivedStateOf { grid.layoutInfo.maxSpan.takeIf { it > 0 }?.let(::catalogAdInterval) }
    }
    val adInterval = interval?.takeIf { gameCount >= it } ?: return null
    val slots = remember(access, grid, adInterval) { CatalogAdSlots(adInterval) }
    val currentGameCount by rememberUpdatedState(gameCount)

    LaunchedEffect(slots) {
        val window by derivedStateOf {
            if (grid.isScrollInProgress) return@derivedStateOf null
            val count = currentGameCount
            val visible = visibleCatalogGameCounts(grid.layoutInfo, count, adInterval) ?: (1..1)
            catalogAdPrefetchStops(count, visible, adInterval)
        }
        fun nextStop() = window?.firstOrNull { slots[it] == null }

        val expirations = mutableMapOf<Int, Job>()

        fun evict(stop: Int) {
            expirations.remove(stop)?.cancel()
            val ad = slots[stop] ?: return
            slots.set(stop, null)
            ad.destroy()
        }

        try {
            coroutineScope {
                launch {
                    snapshotFlow { window }.filterNotNull().collect { wanted ->
                        val firstRetained = wanted.first - adInterval
                        expirations.keys.filter { it !in firstRetained..wanted.last }.forEach(::evict)
                    }
                }
                while (true) {
                    snapshotFlow { access.canShowAds && nextStop() != null }.first { it }
                    val ad = requestCatalogNativeAd(
                        access, BuildConfig.CATALOG_INLINE_NATIVE_AD_UNIT_ID, AdDeliveryDiagnostics.inlineCatalog,
                    ) { nextStop() != null } ?: continue
                    var assigned = false
                    try {
                        // Recheck the idle viewport after a load so a fling never inflates a native ad.
                        snapshotFlow { grid.isScrollInProgress }.first { !it }
                        val stop = nextStop() ?: continue
                        slots.set(stop, ad)
                        assigned = true
                        expirations[stop] = launch {
                            delay(CATALOG_AD_LIFETIME)
                            expirations.remove(stop)
                            slots.set(stop, null)
                            ad.destroy()
                        }
                    } finally {
                        if (!assigned) ad.destroy()
                    }
                }
            }
        } finally {
            expirations.keys.toList().forEach(::evict)
        }
    }
    return slots
}

internal fun visibleCatalogGameCounts(layout: LazyGridLayoutInfo, gameCount: Int, interval: Int): IntRange? {
    // catalogGameItems places all games and inline ads after the headers.
    val headerCount = layout.totalItemsCount - gameCount - gameCount / interval
    if (headerCount < 0) return null
    var first = Int.MAX_VALUE
    var last = 0
    for (item in layout.visibleItemsInfo) {
        val itemCount = item.index - headerCount + 1
        if (itemCount <= 0) continue
        val position = itemCount - itemCount / (interval + 1)
        first = minOf(first, position)
        last = maxOf(last, position)
    }
    return (first..last).takeUnless { it.isEmpty() }
}

internal fun LazyGridScope.catalogTopAdItem(access: CatalogAdAccess?, page: AppPage) {
    if (access?.canShowTopAd(page) != true) return
    // The leading key stays in place so a filled ad can appear at the top without a scroll reset.
    item(key = CATALOG_TOP_AD_KEY, span = { GridItemSpan(maxLineSpan) }, contentType = CATALOG_AD_CONTENT_TYPE) {
        CatalogTopAdRow(access, page)
    }
}

@Composable
internal fun CatalogTopAdRow(access: CatalogAdAccess?, page: AppPage, modifier: Modifier = Modifier) {
    if (access?.canShowTopAd(page) != true) return
    val slot = if (page == AppPage.Library) access.libraryTopAd else access.storeTopAd
    CatalogAdRow(slot.value, compact = true, modifier = modifier)
}

/** Appends the games and inline ads after all headers so prefetch can read their grid indices. */
internal fun LazyGridScope.catalogGameItems(
    games: List<GameInfo>,
    ads: CatalogAdSlots?,
    gameContentType: String,
    gameContent: @Composable LazyGridItemScope.(GameInfo) -> Unit,
) {
    var start = 0
    if (ads != null) for (stop in ads.stops(games.size)) {
        items(games.subList(start, stop), key = { it.id }, contentType = { gameContentType }, itemContent = gameContent)
        item(
            key = "$CATALOG_AD_KEY_PREFIX$stop",
            span = { GridItemSpan(maxLineSpan) },
            contentType = CATALOG_AD_CONTENT_TYPE,
        ) {
            CatalogAdRow(ads[stop], compact = false)
        }
        start = stop
    }
    items(games.subList(start, games.size), key = { it.id }, contentType = { gameContentType }, itemContent = gameContent)
}

@Composable
internal fun CatalogAdRow(ad: NativeAd?, compact: Boolean, modifier: Modifier = Modifier) {
    if (ad == null) return
    val fontScale = LocalDensity.current.fontScale.coerceAtLeast(1f)
    val height = if (compact) 84.dp else 136.dp
    val row = modifier.fillMaxWidth().height(height * fontScale)
    CatalogNativeAdCard(ad, compact, row)
}

private suspend fun requestCatalogNativeAd(
    access: CatalogAdAccess,
    adUnitId: String,
    stats: AdDeliveryCounters,
    isWanted: () -> Boolean,
): NativeAd? {
    val activity = access.activity
    val lifecycle = activity.lifecycle
    fun eligible() = lifecycle.currentState == Lifecycle.State.RESUMED && access.canShowAds && isWanted()
    lifecycle.withResumed {}
    if (!eligible()) return null
    val app = activity.applicationContext
    if (!initializeGoogleAds(app)) {
        delay(CATALOG_AD_RETRY_DELAY)
        return null
    }
    if (!eligible()) return null
    var deferred = false
    val ad = catalogAdRequests.withPermit {
        if (!eligible()) return null
        val requestContext = currentCoroutineContext()
        var loaded: NativeAd? = null
        var delivered = false
        try {
            requestContext.ensureActive()
            // The SDK cannot cancel an issued load. Hold the permit through its callback or deadline,
            // even if the placement disappears, so rapid navigation cannot pile up requests.
            val completed = withContext(NonCancellable) {
                withTimeoutOrNull(GOOGLE_AD_LOAD_TIMEOUT) {
                    loaded = loadCatalogNativeAd(app, adUnitId, stats) {
                        deferred = !requestContext.isActive || !eligible()
                        !deferred
                    }
                    true
                } == true
            }
            if (!completed) {
                stats.record(AdEvent.Timeout)
                Log.d(CATALOG_ADS_TAG, "Native ad request timed out")
            }
            requestContext.ensureActive()
            delivered = completed && access.canShowAds
            loaded.takeIf { delivered }
        } finally {
            if (!delivered) loaded?.destroy()
        }
    }
    // Only back off after failure. Leaving the tab or starting a scroll before dispatch
    // should wait on the caller's visibility gate, without consuming a request permit.
    if (ad == null && !deferred) delay(CATALOG_AD_RETRY_DELAY)
    return ad
}

private suspend fun loadCatalogNativeAd(
    app: Context,
    adUnitId: String,
    stats: AdDeliveryCounters,
    canRequest: () -> Boolean,
): NativeAd? = suspendCancellableCoroutine { result ->
    CoroutineScope(result.context).launch(Dispatchers.IO) {
        try {
            val loader = AdLoader.Builder(app, adUnitId)
                .forNativeAd { ad ->
                    stats.record(AdEvent.Loaded)
                    // Catalog placements use image-only units to avoid video work while browsing.
                    if (ad.mediaContent?.hasVideoContent() == true || ad.headline.isNullOrBlank()) {
                        stats.record(AdEvent.RejectedCreative)
                        Log.d(CATALOG_ADS_TAG, "Native creative does not fit the image placement")
                        ad.destroy()
                        result.resume(null)
                    } else {
                        result.resume(ad) { _, undelivered, _ -> undelivered.destroy() }
                    }
                }
                .withAdListener(object : AdListener() {
                    override fun onAdImpression() = stats.record(AdEvent.Impression)

                    override fun onAdFailedToLoad(error: LoadAdError) {
                        stats.loadFailed(error)
                        Log.d(CATALOG_ADS_TAG, "Native ad unavailable (${error.domain}/${error.code})")
                        result.resume(null)
                    }
                })
                .build()
            withContext(Dispatchers.Main.immediate) {
                if (canRequest()) {
                    stats.record(AdEvent.Request)
                    loader.loadAd(googleAdRequest())
                } else {
                    stats.record(AdEvent.Deferred)
                    result.resume(null)
                }
            }
        } catch (error: CancellationException) {
            throw error
        } catch (error: RuntimeException) {
            stats.record(AdEvent.StartFailed)
            Log.w(CATALOG_ADS_TAG, "Native ad request failed", error)
            result.resume(null)
        }
    }
}

@Composable
private fun CatalogNativeAdCard(ad: NativeAd, compact: Boolean, modifier: Modifier) = key(ad, compact) {
    val colors = MaterialTheme.colorScheme
    val layout = if (compact) R.layout.store_compact_native_ad else R.layout.store_native_ad
    AndroidView(
        factory = { context ->
            val card = LayoutInflater.from(context).inflate(layout, null) as NativeAdView
            card.background = GradientDrawable().apply { cornerRadius = 12 * card.resources.displayMetrics.density }
            val headline = card.findViewById<TextView>(R.id.store_ad_headline)
            val icon = card.findViewById<ImageView>(R.id.store_ad_icon)
            val media = card.findViewById<MediaView>(R.id.store_ad_media)
            val action = card.findViewById<TextView>(R.id.store_ad_action)
            headline.text = ad.headline
            icon.setImageDrawable(ad.icon?.drawable)
            icon.isVisible = icon.drawable != null
            media.isVisible = ad.mediaContent?.mainImage != null
            media.setImageScaleType(ImageView.ScaleType.FIT_CENTER)
            action.text = ad.callToAction
            action.isVisible = !ad.callToAction.isNullOrBlank()
            card.headlineView = headline
            if (icon.isVisible) card.iconView = icon
            if (media.isVisible) {
                card.mediaView = media
                media.mediaContent = ad.mediaContent
            }
            if (action.isVisible) card.callToActionView = action
            card.setNativeAd(ad)
            card
        },
        modifier = modifier,
        onRelease = { it.destroy() },
        update = { card ->
            (card.background as GradientDrawable).setColor(colors.surfaceContainerHigh.toArgb())
            card.findViewById<TextView>(R.id.store_ad_attribution_label).setTextColor(colors.onSurfaceVariant.toArgb())
            card.findViewById<TextView>(R.id.store_ad_headline).setTextColor(colors.onSurface.toArgb())
            card.findViewById<TextView>(R.id.store_ad_action).setTextColor(colors.primary.toArgb())
        },
    )
}
