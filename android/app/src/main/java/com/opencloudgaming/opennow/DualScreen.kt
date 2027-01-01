package com.opencloudgaming.opennow

import android.app.Activity
import android.app.ActivityManager
import android.app.ActivityOptions
import android.content.Context
import android.content.Intent
import android.hardware.display.DisplayManager
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import android.view.Display
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.launch
import java.lang.ref.WeakReference
import java.util.Locale

private const val DUAL_SCREEN_LOG_TAG = "OpenNOWDualScreen"
private const val DECK_RELAUNCH_GUARD_MS = 2_000L
private const val DECK_UP_NEXT_LIMIT = 2

enum class DualScreenPhase {
    SignedOut,
    Browse,
    Launching,
    Streaming,
}

/** Everything the bottom screen renders. Derived from the ViewModel; never written by the deck. */
data class DualScreenSnapshot(
    val phase: DualScreenPhase,
    val accountName: String?,
    val membershipTier: String?,
    val remainingHours: Double?,
    val unlimitedHours: Boolean,
    val page: AppPage,
    val catalogSearch: String,
    val librarySearch: String,
    val streamPreset: StreamPreset,
    val playMode: BottomScreenPlayMode,
    val gameTitle: String?,
    val launchPhase: String,
    val queuePosition: Int?,
    val targetFps: Int?,
    val stats: StreamRuntimeStats?,
    val settings: AppSettings,
    val streamGame: GameInfo?,
    /** Most recently played games, the same list the Store's Continue playing rail shows. */
    val upNext: List<GameInfo>,
    /** Configured region, or null for automatic routing. */
    val regionName: String?,
    val regionPingMs: Long?,
    val sessionStartedAtMs: Long?,
    val launchMinimized: Boolean,
    /** Settings the running or starting session uses. */
    val sessionSettings: StreamSettings,
    val catalogSortOptions: List<CatalogSortOption>,
    val catalogSortId: String,
    val catalogFilterGroups: List<CatalogFilterGroup>,
    val catalogFilterIds: List<String>,
    val librarySortId: String,
    val libraryFilterIds: List<String>,
    /** Library games the deck derives its launcher filters from. */
    val libraryGames: List<GameInfo>,
)

internal fun dualScreenPhase(state: OpenNowUiState): DualScreenPhase = when {
    state.authSession == null -> DualScreenPhase.SignedOut
    state.streamStatus == "streaming" -> DualScreenPhase.Streaming
    state.streamStatus != "idle" -> DualScreenPhase.Launching
    else -> DualScreenPhase.Browse
}

internal fun dualScreenSnapshot(state: OpenNowUiState, stats: StreamRuntimeStats?): DualScreenSnapshot {
    val phase = dualScreenPhase(state)
    val subscription = state.subscriptionInfo
    return DualScreenSnapshot(
        phase = phase,
        accountName = state.authSession?.user?.displayName,
        membershipTier = subscription?.membershipTier ?: state.authSession?.user?.membershipTier,
        remainingHours = subscription?.remainingHours,
        unlimitedHours = subscription?.isUnlimited == true,
        page = state.page,
        catalogSearch = state.catalogSearch,
        librarySearch = state.librarySearch,
        streamPreset = state.settings.streamPreset,
        playMode = state.settings.bottomScreenPlayMode,
        gameTitle = state.streamGame?.title,
        launchPhase = state.launchPhase,
        queuePosition = state.queuePosition,
        targetFps = (state.activeStreamSettings ?: state.settings.stream).fps,
        stats = stats.takeIf { phase == DualScreenPhase.Streaming },
        settings = state.settings,
        streamGame = state.streamGame,
        // Only the home deck shows it; skip the sort while stats tick during a stream.
        upNext = if (phase == DualScreenPhase.Browse) {
            storeStartRailGroups(
                games = state.games,
                libraryGames = state.libraryGames,
                favoriteIds = state.settings.favoriteGameIds,
                queuedGameKeys = state.queuedGameKeys,
                dismissedContinuePlaying = state.dismissedContinuePlaying,
            ).continuePlaying.take(DECK_UP_NEXT_LIMIT)
        } else {
            emptyList()
        },
        regionName = state.regions.firstOrNull { it.url == state.settings.stream.region }?.name,
        regionPingMs = state.regions.firstOrNull { it.url == state.settings.stream.region }?.pingMs
            ?: state.regions.mapNotNull { it.pingMs }.minOrNull(),
        sessionStartedAtMs = state.streamSession?.timerStartedAtMs,
        launchMinimized = state.streamLaunchMinimized,
        sessionSettings = state.activeStreamSettings ?: state.settings.stream,
        catalogSortOptions = state.catalogResult.sortOptions,
        catalogSortId = state.catalogSortId,
        catalogFilterGroups = catalogVisibleFilterGroups(state.catalogResult.filterGroups),
        catalogFilterIds = state.catalogFilterIds,
        librarySortId = state.librarySortId,
        libraryFilterIds = state.libraryFilterIds,
        libraryGames = state.libraryGames,
    )
}

/** Requests the deck sends back; MainActivity applies them through the ViewModel on the main thread. */
sealed interface DualScreenAction {
    data class Navigate(val page: AppPage) : DualScreenAction
    data class Search(val query: String) : DualScreenAction
    data class ApplyPreset(val preset: StreamPreset) : DualScreenAction
    data class SetPlayMode(val mode: BottomScreenPlayMode) : DualScreenAction
    data object CancelLaunch : DualScreenAction
    data object OpenStreamMenu : DualScreenAction
    data object ToggleStatsOverlay : DualScreenAction
    data object EndSession : DualScreenAction
    data class Play(val game: GameInfo) : DualScreenAction
    data class OpenGame(val game: GameInfo) : DualScreenAction
    data object RestoreLaunch : DualScreenAction
    data object SignIn : DualScreenAction
    data object SignInWithCode : DualScreenAction
    /** Sort and filter apply to the Library while it is open, otherwise to the Store. */
    data class SetSort(val sortId: String) : DualScreenAction
    data class ToggleFilter(val filterId: String) : DualScreenAction
    data object ClearFilters : DualScreenAction
}

/**
 * A large touch version of the setting that holds controller focus on the top screen. The
 * callbacks are the setting's own, so the bottom screen writes through exactly the same path.
 */
internal sealed interface SettingInspection {
    val label: String
    val description: String?

    data class Switch(
        override val label: String,
        override val description: String?,
        val checked: Boolean,
        val enabled: Boolean,
        val onCheckedChange: (Boolean) -> Unit,
    ) : SettingInspection

    data class Choice(
        override val label: String,
        override val description: String?,
        val options: List<ChoiceMenuOption>,
        val selectedLabel: String,
        val onSelect: (String) -> Unit,
    ) : SettingInspection

    data class Slider(
        override val label: String,
        override val description: String?,
        val value: Float,
        val min: Float,
        val max: Float,
        val step: Float,
        val valueText: String,
        val onChange: (Float) -> Unit,
    ) : SettingInspection
}

/** Top-screen UI whose rendering currently lives on the bottom screen. */
internal class HostedBottomContent(val owner: Any, val scale: Float, val content: @Composable () -> Unit)

/**
 * Process-wide link between MainActivity (top screen, owns the ViewModel) and
 * [DualScreenActivity] (bottom screen). Both activities live in one process, so a bounded
 * in-memory channel is enough; nothing here is persisted or crosses a process boundary.
 */
object DualScreenBridge {
    private val _snapshot = MutableStateFlow<DualScreenSnapshot?>(null)
    val snapshot: StateFlow<DualScreenSnapshot?> = _snapshot.asStateFlow()

    private val _actions = MutableSharedFlow<DualScreenAction>(
        extraBufferCapacity = 16,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    val actions: SharedFlow<DualScreenAction> = _actions.asSharedFlow()

    private val _deckReady = MutableStateFlow(false)
    /** True while the deck activity exists, so top-screen UI may move onto the bottom screen. */
    val deckReady: StateFlow<Boolean> = _deckReady.asStateFlow()

    /** Compose state, read by the deck's composition and written by the top screen's. */
    internal val hostedContent = mutableStateOf<HostedBottomContent?>(null)
    internal val inspection = mutableStateOf<Pair<Any, SettingInspection>?>(null)

    private var deck: WeakReference<Activity>? = null
    private var mainDispatcher: WeakReference<Activity>? = null

    internal fun publish(snapshot: DualScreenSnapshot) {
        _snapshot.value = snapshot
    }

    fun dispatch(action: DualScreenAction) {
        _actions.tryEmit(action)
    }

    internal fun attachDeck(activity: Activity) {
        deck = WeakReference(activity)
        _deckReady.value = true
    }

    internal fun detachDeck(activity: Activity) {
        if (deck?.get() === activity) {
            deck = null
            _deckReady.value = false
        }
    }

    internal fun host(owner: Any, scale: Float, content: @Composable () -> Unit) {
        hostedContent.value = HostedBottomContent(owner, scale, content)
    }

    internal fun release(owner: Any) {
        if (hostedContent.value?.owner === owner) hostedContent.value = null
    }

    internal fun inspect(owner: Any, inspection: SettingInspection) {
        this.inspection.value = owner to inspection
    }

    internal fun clearInspection(owner: Any) {
        if (inspection.value?.first === owner) inspection.value = null
    }

    internal fun runningDeck(): Activity? = deck?.get()?.takeUnless { it.isFinishing || it.isDestroyed }

    internal fun attachMain(activity: Activity) {
        mainDispatcher = WeakReference(activity)
    }

    internal fun detachMain(activity: Activity) {
        if (mainDispatcher?.get() === activity) mainDispatcher = null
    }

    /**
     * Gives the top screen back the system's focused display. A touch on the bottom screen while
     * its window is focusable, or launching the deck, makes the bottom display the focused one;
     * once the deck is non-focusable again the next controller button has no focused window to go
     * to, which Android reports as "OpenNOW isn't responding" after five seconds.
     */
    internal fun returnFocusToTopScreen() {
        val main = mainDispatcher?.get()?.takeUnless { it.isFinishing || it.isDestroyed } ?: return
        val manager = main.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager ?: return
        runCatching { manager.moveTaskToFront(main.taskId, 0) }
            .onFailure { Log.w(DUAL_SCREEN_LOG_TAG, "Could not return focus to the top screen", it) }
    }

    /** Hardware buttons that land on the bottom screen are handed to the game window instead. */
    internal fun forwardToMain(dispatch: (Activity) -> Boolean): Boolean {
        val main = mainDispatcher?.get()?.takeUnless { it.isFinishing || it.isDestroyed } ?: return false
        return dispatch(main)
    }
}

/** The parts of a [Display] that decide whether it is a built-in second screen. */
internal data class BottomScreenCandidate(val displayId: Int, val state: Int, val flags: Int)

/**
 * Picks the built-in second screen, or null on single-screen devices so the app stays exactly the
 * normal one-screen app.
 *
 * Android marks HDMI, USB-C, Miracast and cast displays as presentation displays, while a second
 * built-in panel (the AYN Thor's 3.92" bottom screen) is a plain public display. So a phone or a
 * docked handheld plugged into a TV never turns into a dual-screen deck. Firmware on the known
 * dual-screen handhelds may still flag its bottom panel as a presentation display; those devices
 * accept it, preferring the lowest id because built-in panels register at boot, before a dock.
 */
internal fun selectBottomScreenDisplayId(candidates: List<BottomScreenCandidate>, knownDualScreenDevice: Boolean): Int? {
    val usable = candidates.filter {
        it.displayId != Display.DEFAULT_DISPLAY &&
            it.state != Display.STATE_OFF &&
            it.flags and Display.FLAG_PRIVATE == 0
    }
    return usable.filter { it.flags and Display.FLAG_PRESENTATION == 0 }.minByOrNull { it.displayId }?.displayId
        ?: usable.takeIf { knownDualScreenDevice }?.minByOrNull { it.displayId }?.displayId
}

/** Android handhelds that ship with a second built-in screen. Kept narrow on purpose. */
internal fun isKnownDualScreenDevice(
    manufacturer: String?,
    brand: String?,
    model: String?,
    device: String?,
    product: String?,
): Boolean {
    val identity = listOf(manufacturer, brand, model, device, product)
        .joinToString(" ") { it.orEmpty() }
        .lowercase(Locale.US)
        .replace(Regex("[^a-z0-9]+"), " ")
    val tokens = identity.split(' ').filterTo(mutableSetOf()) { it.isNotBlank() }
    return (tokens.contains("ayn") && tokens.contains("thor")) ||
        (tokens.contains("ayaneo") && (tokens.contains("ds") || identity.contains("pocketds"))) ||
        (tokens.contains("anbernic") && (identity.contains("rg ds") || identity.contains("rgds")))
}

private val knownDualScreenDevice: Boolean by lazy {
    isKnownDualScreenDevice(Build.MANUFACTURER, Build.BRAND, Build.MODEL, Build.DEVICE, Build.PRODUCT)
}

internal fun selectBottomScreenDisplay(displays: Array<Display>): Display? {
    val id = selectBottomScreenDisplayId(
        displays.map { BottomScreenCandidate(it.displayId, it.state, it.flags) },
        knownDualScreenDevice,
    )
    return displays.firstOrNull { it.displayId == id }
}

internal fun Context.hasBottomScreenDisplay(): Boolean {
    val displayManager = getSystemService(Context.DISPLAY_SERVICE) as? DisplayManager ?: return false
    return selectBottomScreenDisplay(displayManager.displays) != null
}

/**
 * Owned by MainActivity. Shows the deck on the second display while the app is in the
 * foreground, applies deck actions to the ViewModel, and removes the deck when it is no longer
 * wanted (setting off, display gone, picture-in-picture, or the app leaving the foreground).
 */
class DualScreenController(
    private val activity: MainActivity,
    private val viewModel: OpenNowViewModel,
) {
    private val displayManager = activity.getSystemService(Context.DISPLAY_SERVICE) as DisplayManager
    private val mainHandler = Handler(Looper.getMainLooper())
    private val bottomDisplay = MutableStateFlow(currentBottomDisplayId())
    private var launchFailedForDisplay: Int? = null
    private var lastLaunchRequestMs = 0L

    private val displayListener = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(displayId: Int) = refreshDisplay()
        override fun onDisplayRemoved(displayId: Int) = refreshDisplay()
        override fun onDisplayChanged(displayId: Int) = refreshDisplay()
    }

    fun start() {
        DualScreenBridge.attachMain(activity)
        activity.lifecycleScope.launch {
            activity.repeatOnLifecycle(Lifecycle.State.STARTED) {
                displayManager.registerDisplayListener(displayListener, mainHandler)
                refreshDisplay()
                try {
                    launch {
                        DualScreenBridge.actions.collect(::apply)
                    }
                    if (
                        Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
                        bottomDisplay.value != null &&
                        viewModel.state.value.settings.bottomScreenEnabled
                    ) launch {
                        // The AYN Thor has a volume per screen and plays an app with an activity on
                        // the bottom one, as the deck is, at that volume. The exception is the app
                        // that took the audio focus from the top screen, and that only counts
                        // before the deck opens: afterwards the request belongs to the bottom one.
                        val audioManager = activity.getSystemService(AudioManager::class.java)
                        val gameFocus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
                            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_GAME).build())
                            .build()
                        audioManager.requestAudioFocus(gameFocus)
                        try {
                            awaitCancellation()
                        } finally {
                            // Waking the device up would be too late to ask for it again.
                            if (activity.getSystemService(PowerManager::class.java).isInteractive) {
                                audioManager.abandonAudioFocusRequest(gameFocus)
                            }
                        }
                    }
                    // The snapshot sorts the whole catalogue for Up next; build it off the main
                    // thread so a busy state stream cannot starve input dispatch.
                    combine(viewModel.state, viewModel.streamRuntimeStats, bottomDisplay) { state, stats, displayId ->
                        val wanted = displayId != null &&
                            state.settings.bottomScreenEnabled &&
                            !state.androidPictureInPictureActive &&
                            !state.androidTvProfile
                        dualScreenSnapshot(state, stats) to displayId.takeIf { wanted }
                    }.conflate().flowOn(Dispatchers.Default).collect { (snapshot, displayId) ->
                        DualScreenBridge.publish(snapshot)
                        if (displayId != null) showDeck(displayId) else finishDeck()
                    }
                } finally {
                    displayManager.unregisterDisplayListener(displayListener)
                    // Leaving the foreground hides the deck; returning relaunches it.
                    if (!activity.isChangingConfigurations) finishDeck()
                }
            }
        }
    }

    fun destroy() {
        DualScreenBridge.detachMain(activity)
    }

    private fun refreshDisplay() {
        bottomDisplay.value = currentBottomDisplayId()
    }

    private fun currentBottomDisplayId(): Int? =
        selectBottomScreenDisplay(displayManager.displays)?.displayId

    private fun showDeck(displayId: Int) {
        val running = DualScreenBridge.runningDeck()
        if (running != null) {
            @Suppress("DEPRECATION")
            if (running.windowManager.defaultDisplay.displayId == displayId) return
            running.finish()
        }
        if (launchFailedForDisplay == displayId || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        // State emits several times a second while streaming; the deck attaches asynchronously.
        val now = android.os.SystemClock.elapsedRealtime()
        if (now - lastLaunchRequestMs < DECK_RELAUNCH_GUARD_MS) return
        lastLaunchRequestMs = now
        val intent = Intent(activity, DualScreenActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION)
        val options = ActivityOptions.makeBasic().setLaunchDisplayId(displayId)
        try {
            activity.startActivity(intent, options.toBundle())
        } catch (error: RuntimeException) {
            // Some firmware refuses third-party activities on secondary panels; keep the
            // single-screen app fully usable and do not retry on every state emission.
            launchFailedForDisplay = displayId
            Log.w(DUAL_SCREEN_LOG_TAG, "Could not open the bottom screen deck on display $displayId", error)
        }
    }

    private fun libraryPageOpen(): Boolean = viewModel.state.value.page == AppPage.Library

    private fun finishDeck() {
        DualScreenBridge.runningDeck()?.finish()
    }

    private fun apply(action: DualScreenAction) {
        when (action) {
            is DualScreenAction.Navigate -> viewModel.setPage(action.page)
            is DualScreenAction.Search -> {
                if (viewModel.state.value.page == AppPage.Library) {
                    viewModel.setLibrarySearch(action.query)
                } else {
                    if (viewModel.state.value.page != AppPage.Home) viewModel.setPage(AppPage.Home)
                    viewModel.setCatalogSearch(action.query)
                }
            }
            is DualScreenAction.ApplyPreset -> viewModel.applyStreamPreset(action.preset)
            is DualScreenAction.SetPlayMode -> {
                val settings = viewModel.state.value.settings
                viewModel.updateSettings(settings.copy(bottomScreenPlayMode = action.mode))
            }
            DualScreenAction.CancelLaunch -> viewModel.stopStream()
            DualScreenAction.OpenStreamMenu -> viewModel.requestStreamMenu()
            DualScreenAction.ToggleStatsOverlay -> viewModel.toggleStreamStatsOverlay()
            DualScreenAction.EndSession -> viewModel.stopStream()
            is DualScreenAction.Play -> viewModel.play(action.game)
            is DualScreenAction.OpenGame -> viewModel.selectGame(action.game)
            DualScreenAction.RestoreLaunch -> viewModel.restoreStreamLaunch()
            DualScreenAction.SignIn -> viewModel.login()
            DualScreenAction.SignInWithCode -> viewModel.loginWithCode()
            is DualScreenAction.SetSort -> if (libraryPageOpen()) viewModel.setLibrarySort(action.sortId) else viewModel.setCatalogSort(action.sortId)
            is DualScreenAction.ToggleFilter -> if (libraryPageOpen()) {
                viewModel.toggleLibraryFilter(action.filterId)
            } else {
                viewModel.toggleCatalogFilter(action.filterId)
            }
            DualScreenAction.ClearFilters -> if (libraryPageOpen()) viewModel.clearLibraryFilters() else viewModel.clearCatalogFilters()
        }
    }
}

internal fun membershipTierLabel(tier: String?): String =
    tier?.lowercase(Locale.getDefault())?.replaceFirstChar { it.titlecase(Locale.getDefault()) } ?: "–"

/**
 * True on the top screen while the deck is up: sort and filter live on the deck, and the catalog
 * uses the AYN Tour layout (dense square tiles, label headers, split hero).
 */
internal val LocalDualScreenTopLayout = staticCompositionLocalOf { false }

/** Whether top-screen UI should currently render on the bottom screen instead. */
@Composable
internal fun rememberBottomScreenHosting(settings: AppSettings): Boolean {
    val deckReady by DualScreenBridge.deckReady.collectAsState()
    return deckReady && settings.bottomScreenEnabled
}

/** Panels laid out for the 6" screen get a denser scale so they fit the 3.92" one unchanged. */
internal const val BOTTOM_SCREEN_PANEL_SCALE = 0.85f

/**
 * Renders [content] on the bottom screen while this call stays in the composition. The content
 * keeps reading the caller's state, so both screens see one source of truth.
 */
@Composable
internal fun HostOnBottomScreen(scale: Float = BOTTOM_SCREEN_PANEL_SCALE, content: @Composable () -> Unit) {
    val latest by rememberUpdatedState(content)
    val owner = remember { Any() }
    DisposableEffect(owner, scale) {
        DualScreenBridge.host(owner, scale) { latest() }
        onDispose { DualScreenBridge.release(owner) }
    }
}
