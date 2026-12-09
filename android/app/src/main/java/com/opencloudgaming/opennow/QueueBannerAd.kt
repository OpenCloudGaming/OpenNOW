package com.opencloudgaming.opennow

import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.currentStateAsState
import com.google.android.gms.ads.AdListener
import com.google.android.gms.ads.AdSize
import com.google.android.gms.ads.AdView
import com.google.android.gms.ads.LoadAdError
import kotlinx.coroutines.delay

private const val QUEUE_BANNER_TAG = "QueueBannerAd"
private const val QUEUE_BANNER_RETRY_MS = 60_000L
// Leave time for AdMob's longest configurable refresh (150 seconds) and its request to finish.
private const val QUEUE_BANNER_FALLBACK_REFRESH_MS = 185_000L

@Composable
internal fun QueueBannerAd(sessionId: String, containerColor: Color) {
    val activity = LocalActivity.current as? ComponentActivity ?: return
    val lifecycleState by activity.lifecycle.currentStateAsState()
    if (lifecycleState != Lifecycle.State.RESUMED) return

    val consent = rememberAdConsent(activity)
    if (!consent.canRequestAds || consent.showingForm) return

    var initialized by remember(activity) { mutableStateOf(false) }
    LaunchedEffect(activity) {
        while (!initialized) {
            initialized = initializeGoogleAds(activity.applicationContext)
            if (!initialized) delay(QUEUE_BANNER_RETRY_MS)
        }
    }
    if (!initialized) return

    BoxWithConstraints(
        Modifier.fillMaxWidth().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)),
        contentAlignment = Alignment.Center,
    ) {
        val minWidth = AdSize.BANNER.width.dp
        if (maxWidth < minWidth) return@BoxWithConstraints
        val horizontalPadding = minOf(12.dp, (maxWidth - minWidth) / 2)
        val widthDp = minOf(maxWidth - horizontalPadding * 2, 620.dp).value.toInt()
        val orientation = LocalConfiguration.current.orientation
        val adSize = remember(activity, widthDp, orientation) {
            // The standard adaptive size keeps the footer compact in both orientations.
            @Suppress("DEPRECATION")
            AdSize.getCurrentOrientationAnchoredAdaptiveBannerAdSize(activity, widthDp)
        }
        if (adSize != AdSize.INVALID) {
            key(activity, sessionId, adSize) {
                QueueBannerView(activity, adSize, containerColor)
            }
        }
    }
}

@Composable
private fun QueueBannerView(activity: ComponentActivity, adSize: AdSize, containerColor: Color) {
    val banner = remember {
        AdView(activity).apply {
            adUnitId = BuildConfig.QUEUE_BANNER_AD_UNIT_ID
            setAdSize(adSize)
        }
    }
    var hasAd by remember { mutableStateOf(false) }
    DisposableEffect(banner) {
        val handler = Handler(Looper.getMainLooper())
        var disposed = false
        val requestAd = object : Runnable {
            override fun run() {
                // A request that never calls back can be retried once the SDK is idle.
                handler.postDelayed(this, QUEUE_BANNER_FALLBACK_REFRESH_MS)
                if (activity.lifecycle.currentState == Lifecycle.State.RESUMED && !banner.isLoading) {
                    try {
                        banner.loadAd(googleAdRequest())
                    } catch (error: RuntimeException) {
                        Log.w(QUEUE_BANNER_TAG, "Banner request could not start", error)
                    }
                }
            }
        }
        fun scheduleRequest(delayMs: Long) {
            if (disposed) return
            handler.removeCallbacks(requestAd)
            handler.postDelayed(requestAd, delayMs)
        }
        banner.adListener = object : AdListener() {
            override fun onAdLoaded() {
                if (disposed) return
                hasAd = true
                scheduleRequest(QUEUE_BANNER_FALLBACK_REFRESH_MS)
            }

            override fun onAdFailedToLoad(error: LoadAdError) {
                Log.d(QUEUE_BANNER_TAG, "Banner load failed (${error.code})")
                scheduleRequest(if (hasAd) QUEUE_BANNER_FALLBACK_REFRESH_MS else QUEUE_BANNER_RETRY_MS)
            }
        }
        handler.post(requestAd)
        onDispose {
            disposed = true
            handler.removeCallbacks(requestAd)
            banner.destroy()
        }
    }

    val footer = if (hasAd) {
        Modifier.fillMaxWidth()
            .background(containerColor, RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp))
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom))
            .padding(vertical = 8.dp)
    } else {
        Modifier
    }
    Column(footer, horizontalAlignment = Alignment.CenterHorizontally) {
        if (hasAd) {
            Text(
                formattedAppMessageBody(
                    stringResource(R.string.queue_banner_upgrade, GFN_MEMBERSHIP_URL),
                    MaterialTheme.colorScheme.primary,
                    MaterialTheme.colorScheme.error,
                ),
                modifier = Modifier.padding(horizontal = 12.dp).padding(bottom = 8.dp),
                color = TextPrimary,
                style = MaterialTheme.typography.bodyMedium,
                textAlign = TextAlign.Center,
            )
        }
        AndroidView(
            factory = { banner },
            modifier = Modifier.size(adSize.width.dp, if (hasAd) adSize.height.dp else 0.dp),
        )
    }
}
