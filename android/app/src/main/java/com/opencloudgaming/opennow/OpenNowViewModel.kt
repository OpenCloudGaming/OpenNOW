package com.opencloudgaming.opennow

import android.app.Application
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.util.Log
import android.view.KeyEvent
import android.view.MotionEvent
import android.widget.Toast
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.withContext
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.distinctUntilChangedBy
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

enum class AppPage {
    Home,
    Library,
    Settings,
    Stream,
}

enum class SettingsRouteTarget {
    BugReports,
    Account,
    Updates,
    Stream,
    Interface,
}

internal fun canMinimizeStreamLaunch(streamStatus: String, sessionReady: Boolean): Boolean =
    streamStatus != "idle" && !sessionReady

internal fun manuallySelectedServerForReport(
    streamingBaseUrlOverride: String?,
    configuredRegion: String,
): Boolean = !streamingBaseUrlOverride.isNullOrBlank() || configuredRegion.isNotBlank()

/** Signaling EOF, ICE disconnect and ICE failure can all describe one interruption. */
internal class StreamLossProbeGate {
    private var lastSessionId: String? = null
    private var lastProbeMs = 0L

    fun tryAcquire(state: OpenNowUiState, sessionId: String, nowMs: Long): Boolean {
        if (state.streamStatus != "streaming" || state.streamSession?.sessionId != sessionId || sessionId.isBlank()) return false
        if (lastSessionId == sessionId && nowMs - lastProbeMs < 15_000L) return false
        lastSessionId = sessionId
        lastProbeMs = nowMs
        return true
    }
}

/** Keep both observations visible even when periodic snapshots omit HTTP bodies. */
internal fun recoverySessionProbeDebugSummary(response: GfnSessionDiagnosticResponse): String? {
    val early = response.operation.startsWith("session.loss.probe.")
    if (!early && !response.operation.startsWith("session.recovery.probe")) return null
    val payload = runCatching { OpenNowJson.parseToJsonElement(response.responseBody).jsonObject }.getOrNull()
    val requestStatus = payload?.get("requestStatus") as? JsonObject
    val session = payload?.get("session") as? JsonObject
    fun JsonObject?.intValue(key: String): Int? =
        (this?.get(key) as? JsonPrimitive)?.intOrNull
    fun JsonObject?.stringValue(key: String): String? =
        (this?.get(key) as? JsonPrimitive)?.contentOrNull?.let(::sanitizeDiagnosticText)?.take(96)
    val sessionId = response.url.toHttpUrlOrNull()
        ?.pathSegments
        ?.lastOrNull()
        ?.takeIf { it.isNotBlank() }
        ?.let(::shortDebugId)
        .orEmpty()
    return buildString {
        append(if (early) "Stream loss GET" else "Old session GET")
        if (sessionId.isNotBlank()) append(" session=$sessionId")
        append(" source=${response.operation}")
        append(" http=${response.statusCode}")
        append(" requestStatus=${requestStatus.intValue("statusCode") ?: "unknown"}")
        append(" description=${requestStatus.stringValue("statusDescription").orEmpty().ifBlank { "unknown" }}")
        append(" unifiedError=${requestStatus.stringValue("unifiedErrorCode").orEmpty().ifBlank { "unknown" }}")
        append(" sessionStatus=${session.intValue("status") ?: "unknown"}")
        append(" sessionError=${session.intValue("errorCode") ?: "unknown"}")
        val seat = session?.get("seatSetupInfo") as? JsonObject
        seat.intValue("seatSetupStep")?.let { append(" seat=$it") }
        session.intValue("userIdleWarningTimeoutInMs")?.let { append(" idleWarningMs=$it") }
        for (key in listOf("terminationReason", "endReason", "disconnectReason", "errorDescription", "statusDescription")) {
            session.stringValue(key)?.takeIf { it.isNotBlank() }?.let { append(" $key=$it") }
        }
    }
}

internal fun knownSessionRecoveryCandidate(
    session: SessionInfo,
    appId: Int,
    fallbackActive: ActiveSessionInfo?,
    settings: StreamSettings,
): ActiveSessionInfo? {
    if (session.serverIp.isBlank() || appId <= 0) return null
    val (width, height) = streamResolutionPixels(settings)
    return ActiveSessionInfo(
        sessionId = session.sessionId,
        appId = appId,
        gpuType = session.gpuType ?: fallbackActive?.gpuType,
        status = session.status.takeIf { it in setOf(2, 3) } ?: 2,
        queuePosition = session.queuePosition,
        seatSetupStep = session.seatSetupStep,
        streamingBaseUrl = session.streamingBaseUrl ?: fallbackActive?.streamingBaseUrl,
        serverIp = session.serverIp,
        signalingUrl = session.signalingUrl.takeIf { it.isNotBlank() } ?: fallbackActive?.signalingUrl,
        resolution = fallbackActive?.resolution ?: "${width}x$height",
        fps = fallbackActive?.fps ?: settings.fps,
        settingsSignature = fallbackActive?.settingsSignature ?: streamSettingsSessionSignature(settings),
    )
}

private const val ANDROID_UPDATE_LAUNCH_CHECK_DELAY_MS = 5_000L
internal const val ANDROID_UPDATE_PERIODIC_CHECK_INTERVAL_MS = 6L * 60L * 60L * 1000L
private const val ANDROID_UPDATE_STREAMING_RETRY_DELAY_MS = 30_000L
private const val CATALOG_SEARCH_DEBOUNCE_MS = 250L
private const val DEBUG_EVENT_LIMIT = 140
private const val DEBUG_EVENT_MESSAGE_LIMIT = 640
private const val LOGIN_PHASE_GETTING_TOKENS = "Getting sign-in tokens"
private const val ACTIVE_DIAGNOSTIC_SNAPSHOT_INTERVAL_MS = 30_000L
private const val IDLE_DIAGNOSTIC_SNAPSHOT_INTERVAL_MS = 300_000L

enum class StreamStopOrigin {
    StreamExitConfirmation,
    NoActiveStream,
    QueueCancel,
    MinimizedQueueCancel,
    TvRemote,
}

internal class StreamSessionRecoveryTracker {
    private var sessionId: String? = null
    private var attempts: Int = 0

    fun nextAttempt(currentSessionId: String): Int {
        if (sessionId != currentSessionId) {
            sessionId = currentSessionId
            attempts = 0
        }
        attempts += 1
        return attempts
    }

    fun reset() {
        sessionId = null
        attempts = 0
    }
}

internal enum class StreamSessionRecoveryDisposition {
    ReclaimAllocatedSession,
    ReportEndedSession,
    ReportRecoveryExhausted,
}

private const val MAX_STREAM_SESSION_RECOVERY_ATTEMPTS = 3

/**
 * Retry the allocated session within a bounded budget. The cloud session can still be resumed
 * manually when automatic recovery ends.
 */
internal fun streamSessionRecoveryDisposition(
    recoveryAttempt: Int,
    probedStatus: Int?,
): StreamSessionRecoveryDisposition {
    require(recoveryAttempt > 0)
    return when {
        probedStatus != null && isTerminalSessionStatus(probedStatus) ->
            StreamSessionRecoveryDisposition.ReportEndedSession
        recoveryAttempt > MAX_STREAM_SESSION_RECOVERY_ATTEMPTS ->
            StreamSessionRecoveryDisposition.ReportRecoveryExhausted
        else -> StreamSessionRecoveryDisposition.ReclaimAllocatedSession
    }
}

/** A removed WebRTC peer needs a new registration, not a new allocation. Reuse only the
 * first fresh, complete confirmation of this exact session. Repeated failures take the
 * full lookup and validation path within the existing session recovery budget.
 */
internal fun canReuseWebRtcPeerProbe(
    mode: StreamSessionRecoveryMode,
    attempt: Int,
    previousSessionId: String,
    probe: SessionInfo,
    settings: StreamSettings,
): Boolean {
    if (mode != StreamSessionRecoveryMode.RefreshWebRtcPeer || attempt != 1) return false
    if (previousSessionId.isBlank() || probe.sessionId != previousSessionId || !probe.isReadyForStream()) return false
    if (probe.nativeTransportRequired || probe.usesNvstTransport(settings)) return false
    val monitor = probe.monitorSnapshot ?: return false
    return parseResolutionPixelsOrNull(monitor.returnedResolution) == streamResolutionPixels(settings) &&
        monitor.returnedFps == settings.fps
}

internal fun isLikelyDirectSessionServerUrl(value: String): Boolean {
    val host = value.toHttpUrlOrNull()?.host ?: return false
    fun isIpv4Parts(parts: List<String>): Boolean =
        parts.size == 4 && parts.all { part -> part.toIntOrNull() in 0..255 }

    return isIpv4Parts(host.split('.')) || isIpv4Parts(host.substringBefore('.').split('-'))
}

private data class DebugLogEvent(
    val timestampMs: Long,
    val category: String,
    val message: String,
)

private data class TimedStreamRuntimeStats(
    val capturedAtMs: Long,
    val sessionId: String?,
    val stats: StreamRuntimeStats,
)

data class ActiveSessionDecision(
    val activeSession: ActiveSessionInfo,
    val requestedGameTitle: String,
)

@Immutable
data class DiagnosticShareState(
    val awaitingConsent: Boolean = false,
    val uploading: Boolean = false,
    val pasteUrl: String? = null,
    val clipboardSummary: String? = null,
    val error: String? = null,
)

@Immutable
data class BugReportSubmissionState(
    val uploading: Boolean = false,
    val submitted: Boolean = false,
    val reference: String? = null,
    val error: String? = null,
)

private data class PendingActiveSessionLaunch(
    val game: GameInfo,
    val launchAppId: String,
    val baseUrl: String,
    val settings: StreamSettings,
    val requestedSettings: StreamSettings,
    val accountLinked: Boolean,
    val activeSession: ActiveSessionInfo,
    val returnPage: AppPage,
)

data class PendingBatteryOptimizationLaunch(
    val game: GameInfo,
    val streamingBaseUrlOverride: String?,
    val skipPrintedWaste: Boolean,
    val skipStoreChoice: Boolean,
    val skipMembershipNotice: Boolean,
    val streamSettingsOverride: StreamSettings?,
)

data class PendingLaunchRecovery(
    val game: GameInfo,
    val streamingBaseUrlOverride: String?,
    val lowerSettings: StreamSettings,
    val errorMessage: String,
)

enum class StorePersonalRail {
    ContinuePlaying,
    InQueue,
}

// Let Compose compare instances. Structural equality can traverse the entire catalog.
data class OpenNowUiState(
    val initializing: Boolean = false,
    val page: AppPage = AppPage.Home,
    val authSession: AuthSession? = null,
    val partner: PartnerPresentation = PartnerPresentation(),
    val providers: List<LoginProvider> = listOf(defaultProvider()),
    val selectedProvider: LoginProvider = defaultProvider(),
    val savedAccounts: List<SavedAccount> = emptyList(),
    val subscriptionInfo: SubscriptionInfo? = null,
    val accountConnectors: List<AccountConnector> = emptyList(),
    val loadingAccountConnectors: Boolean = false,
    val connectorActionStore: String? = null,
    val regions: List<StreamRegion> = emptyList(),
    val games: List<GameInfo> = emptyList(),
    /** Dedicated provider-ordered feed for the portrait Store hero. */
    val newlyAddedGames: List<GameInfo> = emptyList(),
    val libraryGames: List<GameInfo> = emptyList(),
    val queuedGameKeys: List<String> = emptyList(),
    val dismissedContinuePlaying: Map<String, String> = emptyMap(),
    val catalogResult: CatalogBrowseResult = CatalogBrowseResult(emptyList()),
    val catalogSearch: String = "",
    val librarySearch: String = "",
    val xboxLibrarySearch: String = "",
    val xboxLibraryFilterIds: List<String> = emptyList(),
    val catalogSortId: String = DEFAULT_CATALOG_SORT_ID,
    val catalogFilterIds: List<String> = emptyList(),
    val libraryFilterIds: List<String> = emptyList(),
    val librarySortId: String = LIBRARY_SORT_DEFAULT,
    val loadingGames: Boolean = false,
    /** True only while the selected Store search/sort/filter combination has no cached result. */
    val catalogQueryLoading: Boolean = false,
    val settingsRefreshing: Boolean = false,
    val settingsRouteTarget: SettingsRouteTarget? = null,
    val settings: AppSettings = AppSettings(),
    val androidTvProfile: Boolean = false,
    val adPolicy: OpenNowAdPolicy? = OpenNowAdPolicy(),
    val adSupportId: String? = null,
    val appearanceCustomizationUnlocked: Boolean = false,
    val supportNoticeDismissed: Boolean = false,
    val codecReport: RuntimeCodecReport? = null,
    val recommendedStreamSettings: StreamSettings? = null,
    val selectedGame: GameInfo? = null,
    val selectedGameRail: StorePersonalRail? = null,
    val removingLibraryGameId: String? = null,
    val activeSession: ActiveSessionInfo? = null,
    val activeSessionDecision: ActiveSessionDecision? = null,
    val streamSession: SessionInfo? = null,
    // Detach the renderer during recovery without losing the allocation targeted by Cancel.
    val recoveringSession: SessionInfo? = null,
    // A same-endpoint recovery can finish before Compose observes the intermediate null session.
    val streamRecoveryGeneration: Long = 0,
    val manuallySelectedServerForReport: Boolean = false,
    val activeStreamSettings: StreamSettings? = null,
    val resumedStreamSession: Boolean = false,
    val streamVideoRecoveryReason: String? = null,
    val streamInputModeAtLaunch: StreamInputMode? = null,
    val awaitingLaunchInputModeChoice: Boolean = false,
    val streamGame: GameInfo? = null,
    val streamLaunchMinimized: Boolean = false,
    val streamReturnPage: AppPage? = null,
    val launchPhase: String = "",
    val queuePosition: Int? = null,
    val queueAdActiveId: String? = null,
    val streamStatus: String = "idle",
    val error: String? = null,
    val deviceLoginPrompt: DeviceLoginPrompt? = null,
    val pendingStoreChoiceGame: GameInfo? = null,
    /** Set when Play was pressed on a game whose membership tier this account cannot meet. */
    val pendingMembershipNotice: PendingMembershipNotice? = null,
    /** Set when CloudMatch says the signed-in NVIDIA account has no playable plan. */
    val pendingGfnMembershipActivation: Boolean = false,
    val pendingBatteryOptimizationLaunch: PendingBatteryOptimizationLaunch? = null,
    val pendingLaunchRecovery: PendingLaunchRecovery? = null,
    val pendingPrintedWasteGame: GameInfo? = null,
    val printedWasteQueue: PrintedWasteQueueSnapshot? = null,
    val printedWasteMapping: Map<String, PrintedWasteServerMappingEntry> = emptyMap(),
    val printedWastePings: Map<String, Long?> = emptyMap(),
    val printedWasteLoading: Boolean = false,
    val appMessage: AppMessage? = null,
    val androidUpdate: AndroidUpdateState = AndroidUpdateState(),
    val dismissedAndroidUpdateNoticeKey: String? = null,
    val androidPictureInPictureActive: Boolean = false,
    val diagnosticShare: DiagnosticShareState = DiagnosticShareState(),
    val bugReportSubmission: BugReportSubmissionState = BugReportSubmissionState(),
    val bugReportThreads: AndroidBugReportThreadsState = AndroidBugReportThreadsState(),
    val publishedBugs: AndroidPublishedBugsState = AndroidPublishedBugsState(),
    val bugReportVersionCheck: AndroidBugReportVersionCheckState = AndroidBugReportVersionCheckState(),
    val loginToolsVisible: Boolean = false,
    val localTvConnector: LocalTvConnectorState = LocalTvConnectorState(),
    val remoteStreamMenuRequestToken: Int = 0,
    val remoteStatsToggleRequestToken: Int = 0,
    val sessionReport: SessionReport? = null,
)

internal fun OpenNowUiState.isAndroidUpdateCheckBlockedByStream(): Boolean =
    streamStatus != "idle" || streamSession != null || activeStreamSettings != null

/**
 * Whether the catalogue currently has anything to show.
 *
 * This includes disk caches and partial results; it does not prove the latest refresh succeeded.
 */
internal fun OpenNowUiState.hasLoadedCatalogGames(): Boolean =
    games.isNotEmpty() || catalogResult.games.isNotEmpty() || libraryGames.isNotEmpty()

/**
 * The catalogue was fetched exactly once per ViewModel with no retry, so a single failed attempt —
 * no network yet on a cold start, or sockets torn down while an aggressive OEM memory manager held
 * the process frozen — left the Store empty until the reader happened to pull-to-refresh. These
 * bound an automatic ladder instead.
 */
internal const val CATALOG_RETRY_MAX_ATTEMPTS = 4
internal const val CATALOG_RETRY_BASE_DELAY_MS = 2_000L
internal const val CATALOG_RETRY_MAX_DELAY_MS = 30_000L

// A CDN block has already survived the alternate endpoint. Wait for a manual refresh
// or foreground transition instead of repeating the same catalog and sign-in requests.
internal fun shouldScheduleCatalogRetry(error: Throwable, attempt: Int): Boolean =
    error !is GfnGraphQlBlockedException && attempt < CATALOG_RETRY_MAX_ATTEMPTS

internal fun catalogRetryDelayMs(attempt: Int): Long =
    (CATALOG_RETRY_BASE_DELAY_MS shl attempt.coerceIn(0, 16)).coerceAtMost(CATALOG_RETRY_MAX_DELAY_MS)

/**
 * [loadAttempted] keeps the foreground hook from racing the first-run load: on a cold start the
 * Activity resumes before the bootstrap has asked for anything, and firing here would run a second
 * identical fetch alongside it.
 */
/**
 * Whether the Store should still read as loading after the cache has been applied.
 *
 * The old rule asked whether a cache entry existed for this exact query, not whether anything
 * landed on screen. Priming from a library-only cache satisfied that test while leaving `games`
 * empty, which dropped the spinner and rendered "No games loaded" over a fetch that was still in
 * flight — the empty state, shown as if the request had already come back with nothing.
 */
internal const val CATALOG_SORT_DEFAULT = DEFAULT_CATALOG_SORT_ID

/**
 * A query narrower than "the whole catalogue in its default order".
 *
 * Cached results are keyed by the exact query that produced them, so a scoped query cannot borrow
 * the unscoped cache: showing default-ordered games under a user-chosen sort would be visibly
 * wrong rather than merely stale.
 */
internal fun isScopedCatalogQuery(
    searchQuery: String,
    sortId: String,
    filterIds: List<String>,
): Boolean = searchQuery.isNotBlank() || filterIds.isNotEmpty() || sortId != CATALOG_SORT_DEFAULT

/** Identifies the catalogue cache entry a query reads from. Filters sort to match the store's key. */
internal data class CatalogCacheKey(
    val userId: String,
    val baseUrl: String,
    val searchQuery: String,
    val sortId: String,
    val filterIds: List<String>,
) {
    companion object {
        fun of(
            userId: String,
            baseUrl: String,
            searchQuery: String,
            sortId: String,
            filterIds: List<String>,
        ): CatalogCacheKey = CatalogCacheKey(userId, baseUrl, searchQuery, sortId, filterIds.sorted())
    }
}

internal class CatalogCacheSnapshot(
    val key: CatalogCacheKey,
    val main: List<GameInfo>?,
    val library: List<GameInfo>?,
    val catalog: CatalogBrowseResult?,
    val newlyAdded: CatalogBrowseResult? = null,
)

internal fun isNewlyAddedCatalogQuery(
    searchQuery: String,
    sortId: String,
    filterIds: List<String>,
): Boolean = searchQuery.isBlank() &&
    filterIds.isEmpty() &&
    catalogSortKind(sortId) == CatalogSortKind.NewlyAdded

/** The games a primed snapshot can put on the Store grid, or empty when it has nothing usable. */
internal fun primedStoreGames(snapshot: CatalogCacheSnapshot): List<GameInfo> {
    snapshot.catalog?.let { return it.games }
    val scoped = isScopedCatalogQuery(snapshot.key.searchQuery, snapshot.key.sortId, snapshot.key.filterIds)
    return if (scoped) emptyList() else snapshot.main.orEmpty()
}

internal fun catalogStillLoadingAfterCache(
    hasGamesToShow: Boolean,
    keepRefreshVisible: Boolean,
): Boolean = !hasGamesToShow || keepRefreshVisible

internal fun shouldRetryCatalogLoad(
    signedIn: Boolean,
    loadAttempted: Boolean,
    hasGames: Boolean,
    loadInFlight: Boolean,
    streamActive: Boolean,
    loadFailed: Boolean = false,
): Boolean = signedIn && loadAttempted && (loadFailed || !hasGames) && !loadInFlight && !streamActive

internal fun OpenNowUiState.sessionForStop(): SessionInfo? = recoveringSession ?: streamSession

internal fun OpenNowUiState.withActiveSessionLookup(result: Result<ActiveSessionInfo?>): OpenNowUiState {
    // Only a successful, empty response establishes that Resume should disappear.
    if (streamStatus != "idle" || result.isFailure) return this
    return copy(activeSession = result.getOrNull())
}

internal fun OpenNowUiState.isNativeStreamReady(): Boolean =
    streamStatus in setOf("connecting", "streaming") &&
        streamSession?.isReadyForStream() == true

/**
 * Native-touch capability is a local catalogue filter, so mobile must inspect every server page
 * before applying it. Other mobile browsing remains bounded. TV keeps the smallest startup request,
 * then uses the normal bounded budget for an explicit search or filter so scoped results are complete.
 */
internal fun catalogPageLimit(
    androidTvProfile: Boolean,
    filterIds: List<String>,
    searchQuery: String = "",
): Int = when {
    androidTvProfile && searchQuery.isBlank() && filterIds.isEmpty() -> 1
    androidTvProfile -> TV_SCOPED_CATALOG_REQUEST_PAGES
    CATALOG_FILTER_TOUCHSCREEN in filterIds -> MAX_CATALOG_REQUEST_PAGES
    else -> 3
}

private const val TV_SCOPED_CATALOG_REQUEST_PAGES = 3

private fun List<GameInfo>.withHydratedGameDetails(details: GameInfo): List<GameInfo> {
    val detailsKey = gameTrackingKey(details)
    return map { game ->
        if (gameTrackingKey(game) == detailsKey) mergeGameInfo(game, details) else game
    }
}

internal fun shouldHydrateGameDetails(game: GameInfo): Boolean =
    !game.uuid.isNullOrBlank() &&
        (game.genres.isEmpty() ||
            (game.description.isNullOrBlank() && game.longDescription.isNullOrBlank()))

class OpenNowViewModel(application: Application) : AndroidViewModel(application) {
    private val openNowApplication = application as OpenNowApplication
    private val http: OkHttpClient = openNowApplication.httpClient
    private val settingsStore = SettingsStore(application)
    private val monetizationPreferences = AppMonetizationPreferences(application)
    private val spaceUiEnablement = SpaceUiEnablement(
        hasConfirmed = settingsStore::hasConfirmedSpaceUiEnable,
        rememberConfirmation = settingsStore::confirmSpaceUiEnable,
        setEnabled = { enabled -> settingsStore.update { it.copy(experimentalSpaceUi = enabled) } },
    )
    internal val spaceUiEnableConfirmationPending = spaceUiEnablement.confirmationPending
    private val sessionTimerAnchorStore = SessionTimerAnchorStore(application)
    private val authStore = openNowApplication.authStore
    private val authRepository = openNowApplication.authRepository
    private val serverInfoRepository = openNowApplication.serverInfoRepository
    private val catalogRepository = GfnCatalogRepository(http, serverInfoRepository) {
        gfnLocaleForAndroidLanguageTag(currentAndroidAppLocale(getApplication()).effectiveLanguageTag)
    }
    private val catalogCacheStore = openNowApplication.catalogCacheStore
    private val queuedGameStore = QueuedGameStore(application)
    private val gameInputModeStore = GameInputModeStore(application)
    private val continuePlayingDismissalStore = ContinuePlayingDismissalStore(application)
    private val subscriptionRepository = GfnSubscriptionRepository(http)
    private val accountConnectorRepository = GfnAccountConnectorRepository(http)
    private val printedWasteRepository = PrintedWasteRepository(http)
    private val sessionRepository = GfnSessionRepository(
        authStore = authStore,
        http = http,
        serverInfoRepository = serverInfoRepository,
        physicalDisplayResolutionProvider = { application.physicalStreamDisplayResolution() },
        diagnosticsSink = { response -> recordSessionDiagnosticResponse(response) },
        isAndroidTv = isAndroidTvProfile(application),
    )
    private val adPolicies = OpenNowAdPolicyRepository(http)
    private val appMessages = AppMessageRepository(application, http)
    private var appMessageCheckAt = 0L
    private val appMessageMutex = Mutex()
    private val appMessageAckMutex = Mutex()
    private val appUpdater = AndroidAppUpdater(application, http)
    private val androidUpdateNoticeStore = AndroidUpdateNoticeStore(application)
    private val localTvConnector = openNowApplication.localTvConnector
    private val diagnosticHistoryStore = openNowApplication.diagnosticHistoryStore
    private val streamDiagnosticCheckpointStore = openNowApplication.streamDiagnosticCheckpointStore
    private val queueAdReportMutex = Mutex()
    private val accountConnectorRefreshMutex = Mutex()
    private val runtimeResolutionRefreshKeys = mutableSetOf<String>()
    private var lastLoggedStreamMode: ActiveStreamModeStatus? = null
    private val debugEventsLock = Any()
    private val debugEvents = ArrayDeque<DebugLogEvent>()
    private val authRestoreMutex = Mutex()
    @Volatile
    private var latestStreamRuntimeStats: TimedStreamRuntimeStats? = null
    private var streamReportLaunchProfile: StreamReportLaunchProfile? = null
    private val diagnosticStreamHistory = DiagnosticStreamHistory()
    @Volatile private var lastCompletedStreamDiagnostics: Lazy<JsonObject>? = null
    @Volatile private var lastDiagnosticSession: SessionInfo? = null
    @Volatile private var lastDiagnosticSessionReport: SessionReport? = null
    @Volatile private var streamSessionReportAccumulator: StreamSessionReportAccumulator? = null
    private val streamRuntimeDiagnosticsSampler = StreamRuntimeDiagnosticsSampler(
        scope = viewModelScope,
        readSnapshot = { includeDevice ->
            if (includeDevice) AndroidRuntimeDiagnostics.snapshot(application)
            else AndroidRuntimeDiagnostics.networkSnapshot(application)
        },
    )
    private var sessionReportFinalizedForStop: Boolean = false
    private var deviceRecommendation: AndroidDeviceRecommendation? = null
    /**
     * Completes when the codec probe has landed.
     *
     * The probe is no longer on the path to first paint, so anything that depends on device
     * capability — only stream launch does — waits on this instead of on startup order.
     */
    private val deviceCapabilityProbe = CompletableDeferred<Unit>()
    private val settingsDiagnosticTapTracker = RapidTapTracker()
    private val loginIconTapTracker = RapidTapTracker()
    private val streamSessionRecoveryTracker = StreamSessionRecoveryTracker()
    private val streamLossProbeGate = StreamLossProbeGate()
    private val nvstAttachmentResumeGate = NvstAttachmentResumeGate()

    private val initialAuthSession = authStore.activeSession()
    private val androidTvProfile = isAndroidTvProfile(application)
    private val initialSettings = settingsStore.settings.value.let { current ->
        if (androidTvProfile && current.tvLayoutProfileVersion < TV_LAYOUT_PROFILE_VERSION) {
            settingsStore.update { saved ->
                saved.copy(
                    // 36dp on every edge consumed 144 physical pixels per axis at the
                    // common TV density. Migrate only the legacy default; preserve custom values.
                    tvSafeAreaPaddingDp = if (saved.tvSafeAreaPaddingDp == 36f) 16f else saved.tvSafeAreaPaddingDp,
                    tvLayoutProfileVersion = TV_LAYOUT_PROFILE_VERSION,
                )
            }
            settingsStore.settings.value
        } else {
            current
        }
    }
    /** Last library read whole from the account. The saved copy shown at startup can be a part of it. */
    private val accountLibrary = MutableStateFlow<Pair<AuthSession, List<GameInfo>>?>(null)
    private val _state = MutableStateFlow(
        OpenNowUiState(
            page = defaultLaunchAppPage(initialSettings),
            authSession = initialAuthSession,
            providers = initialProviders(initialAuthSession),
            selectedProvider = authStore.state.value.selectedProvider ?: initialAuthSession?.provider ?: defaultProvider(),
            savedAccounts = authStore.state.value.sessions.map { session -> session.toSavedAccount() },
            loadingGames = initialAuthSession != null,
            settings = initialSettings,
            catalogSortId = initialSettings.catalogSortId,
            catalogFilterIds = initialSettings.catalogFilterIds,
            librarySortId = initialSettings.librarySortId,
            libraryFilterIds = initialSettings.libraryFilterIds,
            androidTvProfile = androidTvProfile,
            adPolicy = null, // Wait for the first bounded check before loading an ad.
            appearanceCustomizationUnlocked = monetizationPreferences.customizationUnlocked,
            supportNoticeDismissed = monetizationPreferences.supportNoticeDismissed,
            androidUpdate = appUpdater.state.value,
            dismissedAndroidUpdateNoticeKey = androidUpdateNoticeStore.dismissedKey(),
            queuedGameKeys = queuedGameStore.load(),
            dismissedContinuePlaying = continuePlayingDismissalStore.load(),
        ),
    )
    val state: StateFlow<OpenNowUiState> = _state.asStateFlow()
    private val _queueWait = MutableStateFlow<QueueWaitUpdate?>(null)
    internal val queueWait = _queueWait.asStateFlow()

    private val retainedPartnerFailure by lazy { diagnosticHistoryStore.lastPartnerFailure() }
    private val latestPartnerFailure = MutableStateFlow<PreviousDiagnosticSnapshot?>(null)
    private val partners = createPartners(application, viewModelScope, ::recordPartnerEvent)
    private val partner get() = partners.firstOrNull { it.active }
    private fun partnerFor(game: GameInfo) = partner?.takeIf { it.providerCode == game.partnerCode }

    internal val screenState: StateFlow<OpenNowUiState> = if (partners.isEmpty()) state else
        combine(state, combine(partners.map { it.presentation }) { it }, OpenNowUiState::withPartners)
            .stateIn(viewModelScope, SharingStarted.Eagerly, state.value)

    private var gamesJob: Job? = null
    private var gameDetailsJob: Job? = null
    private var launchJob: Job? = null
    private var printedWasteLoadJob: Job? = null
    private var activeSubscriptionJob: Job? = null
    private var pendingActiveSessionLaunch: PendingActiveSessionLaunch? = null
    private var launchInputModeChoice: CompletableDeferred<LaunchInputModeChoice>? = null
    private var loginJob: Job? = null
    private var androidUpdateJob: Job? = null
    private var androidUpdateAutoJob: Job? = null
    private var bugReportUpdateVerificationJob: Job? = null
    private var bugReportUpdateCheckActive: Boolean = false
    private var settingsRefreshJob: Job? = null
    private var authRefreshJob: Job? = null
    private var accountLinkRefreshJob: Job? = null
    private var catalogRetryJob: Job? = null
    /** Handed to [refreshAfterAuth] so startup parses the cache once, not twice. */
    @Volatile
    private var primedCatalogCache: CatalogCacheSnapshot? = null
    private var catalogRetryAttempt = 0
    /** False until the first fetch has been asked for; see [shouldRetryCatalogLoad]. */
    private var catalogLoadAttempted = false
    /** Cached/partial games must not suppress recovery after a failed network refresh. */
    private var catalogLoadFailed = false

    init {
        viewModelScope.launch {
            settingsStore.settings.collect { next ->
                _state.update { it.copy(settings = next) }
            }
        }
        if (androidTvProfile) {
            viewModelScope.launch {
                settingsStore.settings
                    .map { it.localTvRemoteEnabled }
                    .distinctUntilChanged()
                    .collect { enabled ->
                        if (enabled) localTvConnector.startHosting() else localTvConnector.stopHosting()
                    }
            }
        }
        viewModelScope.launch {
            localTvConnector.state.collect { next ->
                _state.update { it.copy(localTvConnector = next) }
            }
        }
        viewModelScope.launch {
            localTvConnector.launchRequests.collect { request ->
                if (!state.value.androidTvProfile) return@collect
                val allGames = state.value.games + state.value.libraryGames
                val game = allGames.firstOrNull { game ->
                    game.id == request.gameId ||
                        game.uuid == request.gameId ||
                        game.launchAppId == request.gameId ||
                        game.variants.any { it.id == request.gameId }
                } ?: GameInfo(
                    id = request.gameId,
                    uuid = request.gameId,
                    launchAppId = request.gameId.takeIf { it.all(Char::isDigit) },
                    title = request.title ?: "Game ${request.gameId}",
                    variants = listOf(GameVariant(id = request.gameId, store = "Unknown")),
                )
                recordDebugEvent("tv-connector", "Accepted encrypted local launch game=${game.title}")
                play(game)
            }
        }
        viewModelScope.launch {
            localTvConnector.signInRequests.collect { transferredSession ->
                if (!state.value.androidTvProfile) return@collect
                acceptLocalTvSignIn(transferredSession)
            }
        }
        viewModelScope.launch {
            localTvConnector.remoteRequests.collect { request ->
                if (!state.value.androidTvProfile) return@collect
                handleLocalTvRemoteRequest(request)
            }
        }
        viewModelScope.launch {
            appUpdater.state.collect { next ->
                _state.update { it.copy(androidUpdate = next) }
            }
        }
        viewModelScope.launch {
            state
                .map { it.isAndroidUpdateCheckBlockedByStream() to it.androidUpdate.status }
                .distinctUntilChanged()
                .collect { (blocked, updateStatus) ->
                    if (blocked && updateStatus == AndroidUpdateStatus.Checking && !bugReportUpdateCheckActive) {
                        cancelAndroidUpdateCheckForStreaming()
                    }
                }
        }
        if (appUpdater.state.value.updateChecksSupported) {
            startAndroidUpdateAutoChecks()
        }
        viewModelScope.launch {
            combine(
                combine(accountLibrary, state.map { it.authSession }) { loaded, session ->
                    loaded?.takeIf { (account) -> session.isSameAuthAccount(account) }?.second
                }.distinctUntilChanged { old, new -> old === new },
                state.map { it.settings }.distinctUntilChangedBy {
                    val favorites = if (it.frontendGameFilesOnlyFavorites) it.favoriteGameIds else null
                    listOf(it.frontendGameFilesUri, it.defaultGameVariantIds, favorites)
                },
                ::Pair,
            ).collectLatest { (library, settings) ->
                val folder = settings.frontendGameFilesUri
                if (library == null || folder == null) return@collectLatest
                delay(1_000)
                withContext(Dispatchers.IO) {
                    runCatching {
                        val games = library.filter { !settings.frontendGameFilesOnlyFavorites || it.id in settings.favoriteGameIds }
                        FrontendGameFiles.sync(getApplication(), Uri.parse(folder), games, settings.defaultGameVariantIds)
                    }.onFailure { recordDebugEvent("library", "Frontend game files failed error=${it.debugMessage()}") }
                }
            }
        }
        startDiagnosticSnapshotPersistence()
        startStreamDiagnosticCheckpoints()
        primeCatalogFromCache()
        startDeviceCapabilityProbe()
        initialize()
    }

    internal suspend fun monitorAdPolicy() {
        adPolicies.monitor { policy, id ->
            _state.update { it.copy(adPolicy = policy, adSupportId = id) }
        }
    }

    suspend fun checkAppMessage() {
        if (state.value.isAndroidUpdateCheckBlockedByStream()) return
        if (!appMessageMutex.tryLock()) return
        try {
            val now = android.os.SystemClock.elapsedRealtime()
            if (appMessageCheckAt != 0L && now - appMessageCheckAt < APP_MESSAGE_CHECK_INTERVAL_MS) return
            appMessageCheckAt = now
            val message = appMessages.fetch()
            _state.update { it.copy(appMessage = message?.takeIf(appMessages::isUnacknowledged)) }
        } catch (error: CancellationException) {
            appMessageCheckAt = 0L
            throw error
        } catch (_: Exception) {
            // Optional announcements must not interrupt login, launching, or offline use.
        } finally {
            appMessageMutex.unlock()
        }
    }

    fun acknowledgeAppMessage(message: AppMessage) {
        viewModelScope.launch {
            if (!appMessageAckMutex.tryLock()) return@launch
            try {
                val saved = withContext(Dispatchers.IO) { appMessages.acknowledge(message) }
                if (saved) _state.update { current ->
                    current.copy(appMessage = current.appMessage?.takeIf { it.id > message.id })
                }
            } finally {
                appMessageAckMutex.unlock()
            }
        }
    }

    private fun recordPartnerEvent(provider: String, message: String, failed: Boolean) {
        recordDebugEvent(provider, message)
        if (failed) latestPartnerFailure.value = PreviousDiagnosticSnapshot(
            System.currentTimeMillis(), "build=${BuildConfig.VERSION_CODE} [$provider] $message",
        )
    }

    private fun startDiagnosticSnapshotPersistence() {
        if (partners.isNotEmpty()) viewModelScope.launch(Dispatchers.IO) {
            openNowApplication.awaitDiagnosticsReady()
            latestPartnerFailure.collect { failure ->
                if (failure == null) return@collect
                runCatching { diagnosticHistoryStore.savePartnerFailure(failure.capturedAtEpochMs, failure.text) }
                    .onFailure { Log.w(OPENNOW_DEBUG_LOG_TAG, "Could not persist provider failure") }
                delay(2_000L) // StateFlow conflates bursts to the most recent failure.
            }
        }
        viewModelScope.launch {
            state
                .map(::hasStreamDiagnosticActivity)
                .distinctUntilChanged()
                .collectLatest { streamActive ->
                    persistCurrentDiagnosticSnapshot()
                    val intervalMs = if (streamActive) {
                        ACTIVE_DIAGNOSTIC_SNAPSHOT_INTERVAL_MS
                    } else {
                        IDLE_DIAGNOSTIC_SNAPSHOT_INTERVAL_MS
                    }
                    while (true) {
                        delay(intervalMs)
                        persistCurrentDiagnosticSnapshot()
                    }
                }
        }
    }

    private fun hasStreamDiagnosticActivity(snapshot: OpenNowUiState): Boolean =
        snapshot.streamStatus != "idle" || snapshot.streamSession != null || snapshot.activeStreamSettings != null

    private fun startStreamDiagnosticCheckpoints() {
        viewModelScope.launch(Dispatchers.IO) {
            openNowApplication.awaitDiagnosticsReady()
            var wasActive = false
            state.map(::hasStreamDiagnosticActivity).distinctUntilChanged().collectLatest { active ->
                if (!active && !wasActive) return@collectLatest
                wasActive = active
                do {
                    runCatching { saveStreamDiagnosticCheckpoint() }.onFailure { error ->
                        Log.w(OPENNOW_DEBUG_LOG_TAG, "Could not save stream checkpoint", error)
                    }
                    if (active) delay(STREAM_DIAGNOSTIC_CHECKPOINT_INTERVAL_MS)
                } while (active)
            }
        }
    }

    private fun saveStreamDiagnosticCheckpoint() {
        val snapshot = state.value
        val now = System.currentTimeMillis()
        val uptimeMs = SystemClock.elapsedRealtime()
        val events = synchronized(debugEventsLock) { debugEvents.takeLast(8) }
        val samples = diagnosticStreamHistory.recentSamples(5)
        val decoderEvents = NativeInputDiagnostics.recentStreamStartupEvents()
        val body = buildString {
            appendLine("App: ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
            appendLine("Game: ${snapshot.streamGame?.title.orEmpty().take(160)} | state=${snapshot.streamStatus} | phase=${snapshot.launchPhase} | queue=${snapshot.queuePosition}")
            snapshot.activeStreamSettings?.let { appendLine("Profile: ${it.debugSummary()}") }
            snapshot.error?.let { appendLine("Error: ${it.lineSequence().first().take(360)}") }
            for (sample in samples) {
                val stats = sample.stats
                appendLine("${diagnosticTimestamp(sample.capturedAtEpochMs)} media codec=${stats.codec} res=${stats.resolution} receivedFps=${stats.receivedFps} decodedFps=${stats.decodedFps} fps=${stats.fps} bitrateKbps=${stats.bitrateKbps} pingMs=${stats.pingMs} lossPct=${stats.packetLossPct}")
            }
            for (event in events) {
                appendLine("${diagnosticTimestamp(event.timestampMs)} [${event.category}] ${event.message.take(360)}")
            }
            for (event in decoderEvents) {
                val detail = event.message.lineSequence().first().take(360)
                appendLine("uptimeMs=${event.elapsedMs} [video] $detail")
            }
        }
        streamDiagnosticCheckpointStore.save(now, uptimeMs, body)
    }

    private suspend fun persistCurrentDiagnosticSnapshot() {
        withContext(Dispatchers.IO) {
            openNowApplication.awaitDiagnosticsReady()
            runCatching {
                val current = currentDebugLogText(forHistory = true)
                diagnosticHistoryStore.saveCurrent(current)
            }
                .onFailure { error ->
                    Log.w(OPENNOW_DEBUG_LOG_TAG, "Could not persist diagnostic history", error)
                }
        }
    }

    private fun recordDebugEvent(category: String, message: String) {
        val oneLineMessage = message
            .lineSequence()
            .joinToString(" ") { it.trim() }
            .take(DEBUG_EVENT_MESSAGE_LIMIT)
        val event = DebugLogEvent(
            timestampMs = System.currentTimeMillis(),
            category = category,
            message = oneLineMessage,
        )
        synchronized(debugEventsLock) {
            debugEvents.addLast(event)
            while (debugEvents.size > DEBUG_EVENT_LIMIT) {
                debugEvents.removeFirst()
            }
        }
        if (BuildConfig.DEBUG) Log.d(OPENNOW_DEBUG_LOG_TAG, "${event.category}: ${event.message}")
    }

    private fun debugEventSnapshot(): List<DebugLogEvent> =
        synchronized(debugEventsLock) { debugEvents.toList() }

    private fun recordSessionDiagnosticResponse(response: GfnSessionDiagnosticResponse) {
        // API bodies have a single bounded owner; avoid parsing/pretty-printing every poll twice.
        recoverySessionProbeDebugSummary(response)?.let { summary -> recordDebugEvent("recovery", summary) }
    }

    private fun defaultLaunchAppPage(settings: AppSettings = settingsStore.settings.value): AppPage =
        when (settings.launchPage) {
            AppLaunchPage.Store -> AppPage.Home
            AppLaunchPage.Library -> AppPage.Library
        }

    /**
     * Paints the last known catalogue before any network work begins.
     *
     * The cache was only opened inside [refreshAfterAuth], which sits behind a codec probe, a token
     * restore and a provider fetch — two network round trips. That left a complete, warm catalogue
     * sitting on disk while the reader watched a skeleton for ten seconds, for no reason: the cache
     * key needs nothing but the session already on disk, so this runs concurrently with startup
     * rather than after it.
     */
    private fun primeCatalogFromCache() {
        val session = initialAuthSession ?: return
        viewModelScope.launch {
            val key = CatalogCacheKey.of(
                userId = session.user.userId,
                baseUrl = effectiveStreamingBaseUrl(session),
                searchQuery = state.value.catalogSearch,
                sortId = state.value.catalogSortId,
                filterIds = state.value.catalogFilterIds,
            )
            val snapshot = withContext(Dispatchers.IO) {
                runCatching {
                    CatalogCacheSnapshot(
                        key = key,
                        main = catalogCacheStore.loadMainGames(key.userId, key.baseUrl),
                        library = catalogCacheStore.loadLibraryGames(key.userId, key.baseUrl),
                        catalog = catalogCacheStore.loadCatalog(
                            userId = key.userId,
                            providerStreamingBaseUrl = key.baseUrl,
                            searchQuery = key.searchQuery,
                            sortId = key.sortId,
                            filterIds = key.filterIds,
                        ),
                        newlyAdded = catalogCacheStore.loadCatalog(
                            userId = key.userId,
                            providerStreamingBaseUrl = key.baseUrl,
                            searchQuery = "",
                            sortId = NEWLY_ADDED_CATALOG_SORT_ID,
                            filterIds = emptyList(),
                        ),
                    )
                }.getOrNull()
            } ?: return@launch
            primedCatalogCache = snapshot
            applyPrimedCatalogCache(snapshot)
        }
    }

    private fun applyPrimedCatalogCache(snapshot: CatalogCacheSnapshot) {
        val cachedGfnThursdayGames = gfnThursdayCatalogGames(snapshot.main.orEmpty())
        val gfnThursdayQuery = isNewlyAddedCatalogQuery(
            searchQuery = snapshot.key.searchQuery,
            sortId = snapshot.key.sortId,
            filterIds = snapshot.key.filterIds,
        )
        val officialCachedCatalog = if (gfnThursdayQuery && cachedGfnThursdayGames.isNotEmpty()) {
            catalogResultWithGfnThursdayGames(
                fallback = snapshot.catalog ?: CatalogBrowseResult(
                    games = emptyList(),
                    selectedSortId = NEWLY_ADDED_CATALOG_SORT_ID,
                ),
                games = cachedGfnThursdayGames,
            )
        } else {
            snapshot.catalog
        }
        val storeGames = officialCachedCatalog?.games ?: primedStoreGames(snapshot)
        val libraryGames = snapshot.library.orEmpty()
        val newlyAddedGames = cachedGfnThursdayGames
            .ifEmpty { snapshot.newlyAdded?.games.orEmpty() }
        if (storeGames.isEmpty() && libraryGames.isEmpty() && newlyAddedGames.isEmpty()) return
        var applied = false
        _state.update { current ->
            // The live fetch always wins. This only fills a screen that is still blank, so a slow
            // disk read can never overwrite results that arrived while it was parsing.
            if (current.hasLoadedCatalogGames()) return@update current
            applied = true
            current.copy(
                games = storeGames,
                newlyAddedGames = newlyAddedGames.ifEmpty { current.newlyAddedGames },
                catalogResult = officialCachedCatalog ?: current.catalogResult,
                libraryGames = libraryGames.ifEmpty { current.libraryGames },
                // A refresh is still on its way; the pull-to-refresh indicator should say so.
                loadingGames = true,
                error = null,
            )
        }
        if (applied) {
            recordDebugEvent(
                "catalog",
                "Primed catalog from cache store=${storeGames.size} library=${libraryGames.size}",
            )
        }
    }

    /**
     * Probes decoder capability, off the path to first paint.
     *
     * [CodecProbe.report] calls `WebRtcRuntime.ensureInitialized`, which loads the multi-megabyte
     * WebRTC native library and stands up a PeerConnectionFactory. Running that before clearing
     * `initializing` meant every cold start paid for the streaming engine before it could draw a
     * catalogue — work that only matters once a stream is actually launched.
     */
    private fun startDeviceCapabilityProbe() {
        viewModelScope.launch {
            val codecReport = runCatching {
                withContext(Dispatchers.Default) { CodecProbe.report(getApplication()) }
            }.getOrElse { error ->
                recordDebugEvent("codec", "Codec probe failed error=${error.debugMessage()}")
                // Leave the report null: every consumer already treats that as "not probed".
                deviceCapabilityProbe.complete(Unit)
                return@launch
            }
            val recommendation = recommendedAndroidStreamProfile(getApplication(), codecReport)
            deviceRecommendation = recommendation
            val currentSettings = settingsStore.settings.value
            val recommendedStream = recommendation.stream.withUserStreamOptionsFrom(currentSettings.stream)
            if (
                currentSettings.streamPreset == StreamPreset.Recommended &&
                currentSettings.stream != recommendedStream
            ) {
                settingsStore.update { settings ->
                    if (settings.streamPreset == StreamPreset.Recommended) {
                        settings.copy(stream = recommendedStream)
                    } else {
                        settings
                    }
                }
            }
            _state.update {
                it.copy(
                    codecReport = codecReport,
                    recommendedStreamSettings = recommendation.stream,
                    settings = settingsStore.settings.value,
                )
            }
            deviceCapabilityProbe.complete(Unit)
        }
    }

    /** Stream launch is the only caller: it must not pick a profile before the device is known. */
    private suspend fun awaitDeviceCapabilityProbe() {
        if (deviceCapabilityProbe.isCompleted) return
        recordDebugEvent("codec", "Waiting on codec probe before launch")
        deviceCapabilityProbe.await()
    }

    fun initialize() {
        viewModelScope.launch {
            // Nothing here touches the streaming engine, so the catalogue can paint immediately.
            _state.update { it.copy(initializing = false) }
            val restoreResult = restoreAuthSession()
            val providers = runCatching { authRepository.loginProviders() }.getOrDefault(listOf(defaultProvider()))
            val restored = restoreResult.getOrNull()
            val activeSession = restored ?: authStore.activeSession()
            val selected = activeSession?.provider ?: authStore.state.value.selectedProvider ?: providers.firstOrNull() ?: defaultProvider()
            val restoreError = restoreResult.exceptionOrNull()?.message?.takeIf { activeSession == null }
            _state.update {
                it.copy(
                    providers = providers,
                    selectedProvider = selected,
                    authSession = activeSession,
                    savedAccounts = authStore.state.value.sessions.map { session -> session.toSavedAccount() },
                    initializing = false,
                    launchPhase = if (it.streamStatus == "idle") "" else it.launchPhase,
                    // refreshAfterAuth runs on the next line, so the Store is about to load. Carrying
                    // a stale false in here renders the empty state over a fetch that is starting.
                    loadingGames = activeSession != null,
                    games = if (activeSession == null) emptyList() else it.games,
                    libraryGames = if (activeSession == null) emptyList() else it.libraryGames,
                    catalogResult = if (activeSession == null) CatalogBrowseResult(emptyList()) else it.catalogResult,
                    error = restoreError ?: it.error,
                )
            }
            if (activeSession != null) {
                refreshAfterAuth(activeSession)
            }
        }
    }

    private fun initialProviders(activeSession: AuthSession?): List<LoginProvider> =
        listOfNotNull(authStore.state.value.selectedProvider, activeSession?.provider, defaultProvider())
            .distinctBy { provider -> provider.code.uppercase(Locale.US) }

    private suspend fun restoreAuthSession(throwOnRefreshFailure: Boolean = false): Result<AuthSession?> =
        authRestoreMutex.withLock {
            runCatching {
                authRepository.restore(
                    throwOnRefreshFailure = throwOnRefreshFailure,
                    removeExpiredSessionOnFailure = !throwOnRefreshFailure,
                )
            }
        }

    /** Returns the in-flight refresh so a caller can wait for a fresh token before retrying. */
    fun refreshAuthSessionIfNeeded(): Job? {
        authRefreshJob?.takeIf { it.isActive }?.let { return it }
        val expectedUserId = state.value.authSession?.user?.userId ?: return null
        val job = viewModelScope.launch {
            try {
                val result = restoreAuthSession(throwOnRefreshFailure = true)
                val refreshed = result.getOrNull()
                if (refreshed != null) {
                    val tokenChanged = refreshed.tokens != state.value.authSession?.tokens
                    _state.update { current ->
                        if (current.authSession?.user?.userId != expectedUserId) {
                            current
                        } else {
                            current.copy(
                                authSession = refreshed,
                                selectedProvider = refreshed.provider,
                                savedAccounts = authStore.state.value.sessions.map { session -> session.toSavedAccount() },
                            )
                        }
                    }
                    if (tokenChanged) {
                        recordDebugEvent("auth", "Refreshed saved sign-in tokens in the background")
                    }
                }
                result.exceptionOrNull()?.let { error ->
                    recordDebugEvent("auth", "Background sign-in refresh failed error=${error.debugMessage()}")
                }
            } finally {
                authRefreshJob = null
            }
        }
        authRefreshJob = job
        return job
    }

    /**
     * Called when the app comes back to the foreground.
     *
     * Two things can leave a signed-in reader looking at an empty or stale Store: the startup fetch
     * failed and its retry ladder ran out, or the process was frozen long enough for its tokens to
     * go stale — and the only in-process token refresh is a 15-minute WorkManager job. Returning to
     * the app is the natural moment to repair both.
     */
    fun onAppForegrounded() {
        // The underlying GFN state can remain signed in while Xbox owns the visible Store.
        partner?.retryFailedCatalog()
        val snapshot = state.value
        if (snapshot.authSession == null) return
        // A fresh visit re-arms the ladder that the last run of failures exhausted.
        catalogRetryAttempt = 0
        if (
            !shouldRetryCatalogLoad(
                signedIn = true,
                loadAttempted = catalogLoadAttempted,
                hasGames = snapshot.hasLoadedCatalogGames(),
                loadFailed = catalogLoadFailed,
                loadInFlight = gamesJob?.isActive == true,
                streamActive = snapshot.isAndroidUpdateCheckBlockedByStream(),
            )
        ) {
            return
        }
        recordDebugEvent("catalog", "Reloading empty or failed catalog after returning to the foreground")
        startCatalogRecovery(delayMs = 0L)
    }

    private fun scheduleCatalogRetry() {
        val delayMs = catalogRetryDelayMs(catalogRetryAttempt)
        catalogRetryAttempt += 1
        recordDebugEvent("catalog", "Scheduling catalog retry attempt=$catalogRetryAttempt inMs=$delayMs")
        startCatalogRecovery(delayMs)
    }

    private fun startCatalogRecovery(delayMs: Long) {
        catalogRetryJob?.cancel()
        catalogRetryJob = viewModelScope.launch {
            if (delayMs > 0L) delay(delayMs)
            // An expired token is the likeliest reason the previous attempt failed, and retrying
            // the catalogue with the same dead token would only burn an attempt.
            refreshAuthSessionIfNeeded()?.join()
            val snapshot = state.value
            val session = snapshot.authSession ?: return@launch
            if (
                !shouldRetryCatalogLoad(
                    signedIn = true,
                    loadAttempted = catalogLoadAttempted,
                    hasGames = snapshot.hasLoadedCatalogGames(),
                    loadFailed = catalogLoadFailed,
                    loadInFlight = gamesJob?.isActive == true,
                    streamActive = snapshot.isAndroidUpdateCheckBlockedByStream(),
                )
            ) {
                return@launch
            }
            refreshAfterAuth(session)
        }
    }

    fun setPage(page: AppPage) {
        _state.update { it.copy(page = page, selectedGame = null) }
    }

    fun recordSettingsIconTap() {
        if (settingsDiagnosticTapTracker.recordTap(SystemClock.elapsedRealtime())) requestDiagnosticShare()
    }

    fun recordLoginIconTap() {
        if (!loginIconTapTracker.recordTap(SystemClock.elapsedRealtime())) return
        _state.update { it.copy(loginToolsVisible = true) }
    }

    fun dismissLoginTools() {
        _state.update { it.copy(loginToolsVisible = false) }
    }

    fun dismissDiagnosticShare() {
        _state.update { it.copy(diagnosticShare = DiagnosticShareState()) }
    }

    fun dismissSessionReport() {
        _state.update { it.copy(sessionReport = null) }
    }

    fun requestDiagnosticShare() {
        _state.update {
            it.copy(diagnosticShare = DiagnosticShareState(awaitingConsent = true))
        }
    }

    fun resetBugReportSubmission() {
        if (state.value.bugReportSubmission.uploading) return
        _state.update { it.copy(bugReportSubmission = BugReportSubmissionState()) }
    }

    // Keep an upload ID after a transport failure so retrying cannot submit the same logs twice.
    private val publishedBugUploadIds = mutableMapOf<String, String>()

    fun refreshPublishedBugs(loadMore: Boolean = false) {
        val current = state.value.publishedBugs
        if (current.loading || current.actingBugId != null || (loadMore && current.nextCursor == null)) return
        _state.update { it.copy(publishedBugs = it.publishedBugs.copy(loading = true, error = null)) }
        viewModelScope.launch {
            try {
                val page = fetchAndroidPublishedBugs(http, androidBugReportReporterId(authStore.stableDeviceId()), if (loadMore) current.nextCursor else null)
                _state.update { it.copy(publishedBugs = it.publishedBugs.copy(
                    loading = false,
                    bugs = if (loadMore) (it.publishedBugs.bugs + page.bugs).distinctBy(AndroidPublishedBug::id) else page.bugs,
                    nextCursor = page.nextCursor,
                    lastRefreshElapsedMs = SystemClock.elapsedRealtime(),
                )) }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                _state.update { it.copy(publishedBugs = it.publishedBugs.copy(loading = false, error = error.message ?: "Could not load published bugs")) }
            }
        }
    }

    fun votePublishedBug(bugId: String) = contributeToPublishedBug(bugId, uploadLogs = false)

    fun uploadPublishedBugLogs(bugId: String) = contributeToPublishedBug(bugId, uploadLogs = true)

    private fun contributeToPublishedBug(bugId: String, uploadLogs: Boolean) {
        val current = state.value.publishedBugs
        if (current.loading || current.actingBugId != null) return
        val bug = current.bugs.firstOrNull { it.id == bugId } ?: return
        if (uploadLogs && !bug.acceptingLogs) return
        _state.update { it.copy(publishedBugs = it.publishedBugs.copy(actingBugId = bugId, uploadingLogs = uploadLogs, error = null, uploadedBugId = null)) }
        viewModelScope.launch {
            try {
                val reporterId = androidBugReportReporterId(authStore.stableDeviceId())
                val updated = if (uploadLogs) {
                    val submissionId = publishedBugUploadIds.getOrPut(bugId) { java.util.UUID.randomUUID().toString() }
                    uploadAndroidPublishedBugLog(http, reporterId, bugId, submissionId, bugReportLogAttachment())
                    publishedBugUploadIds.remove(bugId)
                    null
                } else voteAndroidPublishedBug(http, reporterId, bugId, !bug.voted)
                _state.update { it.copy(publishedBugs = it.publishedBugs.copy(
                    actingBugId = null,
                    uploadingLogs = false,
                    uploadedBugId = if (uploadLogs) bugId else null,
                    bugs = it.publishedBugs.bugs.map { item -> if (item.id == bugId) updated ?: item.copy(logCount = item.logCount + 1) else item },
                )) }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                _state.update { it.copy(publishedBugs = it.publishedBugs.copy(
                    actingBugId = null,
                    uploadingLogs = false,
                    error = error.message ?: "Could not contribute to this bug",
                    bugs = if ((error as? AndroidBugReportUploadException)?.serverCode == "LOG_COLLECTION_PAUSED") {
                        it.publishedBugs.bugs.map { item -> if (item.id == bugId) item.copy(acceptingLogs = false) else item }
                    } else it.publishedBugs.bugs,
                )) }
            }
        }
    }

    private var openReportJob: Job? = null

    fun openBugReportReply(reportId: String) {
        openReportJob?.cancel()
        openReportJob = viewModelScope.launch {
            // Never navigate away from a game in progress for a notification tap.
            screenState.first { it.hasCloudAccount && it.page != AppPage.Stream }
            _state.update {
                it.copy(
                    page = AppPage.Settings,
                    selectedGame = null,
                    settingsRouteTarget = SettingsRouteTarget.BugReports,
                    bugReportThreads = it.bugReportThreads.copy(requestedReportId = reportId),
                )
            }
            refreshBugReportThreads()
        }
    }

    fun consumeBugReportReply(reportId: String) {
        _state.update {
            if (it.bugReportThreads.requestedReportId != reportId) it
            else it.copy(bugReportThreads = it.bugReportThreads.copy(requestedReportId = null))
        }
    }

    fun refreshBugReportThreads() {
        val threadState = state.value.bugReportThreads
        // A refresh used to replace the state while a reply was in flight, re-enabling the Send
        // button and making it possible to post the same comment twice.
        if (threadState.loading || threadState.postingReportId != null || threadState.changingReportId != null) return
        _state.update {
            it.copy(
                bugReportThreads = it.bugReportThreads.copy(
                    loading = true,
                    error = null,
                    errorReportId = null,
                ),
            )
        }
        viewModelScope.launch {
            try {
                val reports = fetchAndroidBugReportThreads(
                    http = http,
                    reporterId = androidBugReportReporterId(authStore.stableDeviceId()),
                )
                openNowApplication.bugReportReplies.sync(reports)
                _state.update {
                    it.copy(
                        bugReportThreads = it.bugReportThreads.copy(
                            loading = false,
                            lastRefreshElapsedMs = SystemClock.elapsedRealtime(),
                            reports = reports,
                            error = null,
                            errorReportId = null,
                        ),
                    )
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                _state.update {
                    it.copy(
                        bugReportThreads = it.bugReportThreads.copy(
                            loading = false,
                            error = error.message ?: "Could not load bug reports",
                            errorReportId = null,
                        ),
                    )
                }
            }
        }
    }

    internal fun commentOnBugReport(
        reportId: String,
        comment: String,
        files: List<AndroidBugReportAttachment>,
        includeLogs: Boolean,
    ) {
        if (state.value.bugReportThreads.postingReportId != null || state.value.bugReportThreads.changingReportId != null) return
        if (state.value.bugReportThreads.reports.any { it.id == reportId && androidBugReportThreadClosed(it.status) }) {
            _state.update {
                it.copy(
                    bugReportThreads = it.bugReportThreads.copy(
                        error = "This report is closed and cannot receive more replies.",
                        errorReportId = reportId,
                    ),
                )
            }
            return
        }
        if (comment.isBlank() && files.isEmpty() && !includeLogs) return
        _state.update {
            it.copy(
                bugReportThreads = it.bugReportThreads.copy(
                    postingReportId = reportId,
                    error = null,
                    errorReportId = null,
                ),
            )
        }
        viewModelScope.launch {
            try {
                val replyFiles = if (includeLogs) {
                    files + bugReportLogAttachment()
                } else files
                val updated = postAndroidBugReportComment(
                    http = http,
                    reporterId = androidBugReportReporterId(authStore.stableDeviceId()),
                    reportId = reportId,
                    comment = comment,
                    files = replyFiles,
                )
                openNowApplication.bugReportReplies.sync(listOf(updated))
                _state.update { current ->
                    val reports = current.bugReportThreads.reports
                        .map { if (it.id == updated.id) updated else it }
                        .sortedByDescending(AndroidBugReportThread::updatedAt)
                    current.copy(
                        bugReportThreads = current.bugReportThreads.copy(
                            reports = reports,
                            postingReportId = null,
                            error = null,
                            errorReportId = null,
                        ),
                    )
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                _state.update {
                    it.copy(
                        bugReportThreads = it.bugReportThreads.copy(
                            postingReportId = null,
                            error = error.message ?: "Could not send comment",
                            errorReportId = reportId,
                        ),
                    )
                }
            }
        }
    }

    fun closeBugReport(reportId: String) = changeBugReport(reportId, delete = false)

    fun deleteBugReport(reportId: String) = changeBugReport(reportId, delete = true)

    private fun changeBugReport(reportId: String, delete: Boolean) {
        val threads = state.value.bugReportThreads
        if (threads.loading || threads.postingReportId != null || threads.changingReportId != null ||
            threads.reports.none { it.id == reportId } ||
            (!delete && threads.reports.any { it.id == reportId && androidBugReportThreadClosed(it.status) })
        ) return
        _state.update {
            it.copy(bugReportThreads = it.bugReportThreads.copy(
                changingReportId = reportId,
                actionError = null,
                actionErrorReportId = null,
            ))
        }
        viewModelScope.launch {
            try {
                val reporterId = androidBugReportReporterId(authStore.stableDeviceId())
                val updated = if (delete) {
                    deleteAndroidBugReport(http, reporterId, reportId)
                    openNowApplication.bugReportReplies.removed(reportId)
                    null
                } else {
                    closeAndroidBugReport(http, reporterId, reportId).also {
                        openNowApplication.bugReportReplies.sync(listOf(it))
                    }
                }
                _state.update { current ->
                    val reports = if (delete) current.bugReportThreads.reports.filterNot { it.id == reportId }
                    else current.bugReportThreads.reports.map { if (it.id == reportId) updated!! else it }
                    current.copy(bugReportThreads = current.bugReportThreads.copy(
                        reports = reports,
                        changingReportId = null,
                        actionError = null,
                        actionErrorReportId = null,
                    ))
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                _state.update {
                    it.copy(bugReportThreads = it.bugReportThreads.copy(
                        changingReportId = null,
                        actionError = error.message ?: "Could not update bug report",
                        actionErrorReportId = reportId,
                    ))
                }
            }
        }
    }

    internal fun submitBugReport(
        title: String,
        description: String,
        knownIssueOverrideKey: String?,
        details: AndroidBugReportDetails = AndroidBugReportDetails(),
        additionalFiles: List<AndroidBugReportAttachment> = emptyList(),
    ) {
        if (state.value.bugReportSubmission.uploading) return
        val snapshot = state.value
        val versionBlock = androidBugReportBlockMessage(
            update = snapshot.androidUpdate,
            versionCheck = snapshot.bugReportVersionCheck,
        )
        val appLocale = currentAndroidAppLocale(getApplication())
        val contentError = androidBugReportTitleError(title)
            ?: androidBugReportDescriptionError(description)
        val validationError = when {
            versionBlock != null -> versionBlock
            !appLocale.bugReportsAllowed ->
                "Set the OpenNOW or device language to English before sending a bug report"
            contentError != null -> contentError
            else -> null
        }
        if (validationError != null) {
            _state.update {
                it.copy(
                    bugReportSubmission = BugReportSubmissionState(error = validationError),
                )
            }
            return
        }
        _state.update {
            it.copy(bugReportSubmission = BugReportSubmissionState(uploading = true))
        }
        viewModelScope.launch {
            try {
                val languageCheck = identifyAndroidBugReportLanguage(title, description)
                val logAttachment = bugReportLogAttachment()
                val logFileName = logAttachment.fileName
                val metadata = buildAndroidBugReportMetadata(
                    logFileName = logFileName,
                    knownIssueOverrideKey = knownIssueOverrideKey,
                    device = AndroidDeviceDiagnostics.snapshot(getApplication()),
                )
                val receipt = uploadAndroidBugReport(
                    http = http,
                    report = AndroidBugReport(
                        title = title,
                        description = description,
                        versionName = BuildConfig.VERSION_NAME,
                        versionCode = BuildConfig.VERSION_CODE.toString(),
                        reporterId = androidBugReportReporterId(authStore.stableDeviceId()),
                        appLanguageSelectionTag = appLocale.bugReportLanguageTag.orEmpty(),
                        languageCheck = languageCheck,
                        metadata = metadata,
                        files = listOf(logAttachment) + additionalFiles.take(ANDROID_BUG_REPORT_MAX_FILES - 1),
                        details = details,
                    ),
                )
                openNowApplication.bugReportReplies.submitted(receipt.reference)
                recordDebugEvent(
                    "bug-report",
                    "PrintedWaste bug report submitted knownIssueOverride=${knownIssueOverrideKey ?: "none"}",
                )
                _state.update {
                    it.copy(
                        bugReportSubmission = BugReportSubmissionState(
                            submitted = true,
                            reference = receipt.reference,
                        ),
                    )
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                recordDebugEvent(
                    "bug-report",
                    "PrintedWaste bug report failed error=${error.debugMessage()}",
                )
                _state.update {
                    it.copy(
                        bugReportSubmission = BugReportSubmissionState(
                            error = error.message ?: "Could not send the bug report",
                        ),
                    )
                }
            }
        }
    }

    fun verifyBugReportVersion() {
        val snapshot = state.value
        if (!snapshot.androidUpdate.installSource.isGooglePlay) return
        if (bugReportUpdateVerificationJob?.isActive == true) return

        _state.update {
            it.copy(
                bugReportVersionCheck = AndroidBugReportVersionCheckState(
                    status = AndroidBugReportVersionCheckStatus.Checking,
                    message = "Checking Google Play...",
                ),
            )
        }
        bugReportUpdateCheckActive = true
        bugReportUpdateVerificationJob = viewModelScope.launch {
            try {
                val existingUpdateCheck = androidUpdateJob?.takeIf { it.isActive }
                if (existingUpdateCheck != null) {
                    existingUpdateCheck.join()
                } else {
                    appUpdater.checkForUpdate()
                }
                val update = appUpdater.state.value
                val versionCheck = when (update.status) {
                    AndroidUpdateStatus.Available,
                    AndroidUpdateStatus.Downloading,
                    AndroidUpdateStatus.Downloaded,
                    -> AndroidBugReportVersionCheckState(
                        status = AndroidBugReportVersionCheckStatus.UpdateRequired,
                        message = update.message,
                    )
                    AndroidUpdateStatus.NotAvailable -> AndroidBugReportVersionCheckState(
                        status = AndroidBugReportVersionCheckStatus.Current,
                        message = update.message,
                    )
                    else -> AndroidBugReportVersionCheckState(
                        status = AndroidBugReportVersionCheckStatus.CheckFailed,
                        message = update.message.takeIf { it.isNotBlank() },
                    )
                }
                recordDebugEvent(
                    "bug-report",
                    "Google Play version preflight result=${versionCheck.status} currentBuild=${update.currentVersionCode} availableBuild=${update.availableVersionCode ?: -1}",
                )
                _state.update { it.copy(bugReportVersionCheck = versionCheck) }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                recordDebugEvent(
                    "bug-report",
                    "Google Play version preflight failed error=${error.debugMessage()}",
                )
                _state.update {
                    it.copy(
                        bugReportVersionCheck = AndroidBugReportVersionCheckState(
                            status = AndroidBugReportVersionCheckStatus.CheckFailed,
                            message = error.message ?: "Google Play update check failed.",
                        ),
                    )
                }
            } finally {
                bugReportUpdateCheckActive = false
                bugReportUpdateVerificationJob = null
            }
        }
    }

    fun startLocalTvConnector() {
        if (!state.value.androidTvProfile) return
        settingsStore.update { it.copy(localTvRemoteEnabled = true) }
        localTvConnector.startHosting()
    }

    fun stopLocalTvConnector() {
        if (state.value.androidTvProfile) {
            settingsStore.update { it.copy(localTvRemoteEnabled = false) }
        }
        localTvConnector.stopHosting()
    }

    fun refreshLocalTvPairingCode() {
        if (!state.value.androidTvProfile || !state.value.settings.localTvRemoteEnabled) return
        localTvConnector.refreshPairingCode()
    }

    fun setLocalTvDeviceTrusted(trusted: Boolean) {
        if (!state.value.androidTvProfile) return
        localTvConnector.setPairedDeviceTrusted(trusted)
    }

    fun setLocalTvTrustRequested(requested: Boolean) {
        if (state.value.androidTvProfile) return
        localTvConnector.setPhoneTrustRequest(requested)
    }

    fun forgetLocalTvConnector() {
        localTvConnector.forgetPhoneTarget()
    }

    fun discoverLocalTvs() {
        if (state.value.androidTvProfile) return
        localTvConnector.discoverTvs()
    }

    fun pairDiscoveredLocalTv(tv: DiscoveredLocalTv, code: String) {
        if (state.value.androidTvProfile) return
        localTvConnector.pairDiscoveredTv(tv, code)
    }

    fun pairLocalTvQrValue(value: String?) {
        if (state.value.androidTvProfile) return
        val uri = value?.trim()?.takeIf(String::isNotBlank)?.let(Uri::parse)
        if (!localTvConnector.isPairUri(uri) || uri == null) {
            localTvConnector.reportPairingError("That QR code is not an OpenNOW TV pairing code")
            return
        }
        localTvConnector.pairPhone(uri)
    }

    fun playOnLocalTv(game: GameInfo) {
        if (partner != null || game.isPartnerGame) return
        if (state.value.androidTvProfile) return
        localTvConnector.sendLaunch(gameTrackingKey(game), game.title)
    }

    fun signInLocalTv() {
        if (state.value.androidTvProfile) return
        val session = state.value.authSession ?: run {
            _state.update { it.copy(error = "Sign in on the phone first") }
            return
        }
        localTvConnector.sendSignIn(session)
    }

    fun switchLocalTvAccount(userId: String) {
        if (state.value.androidTvProfile) return
        val session = authStore.state.value.sessions.firstOrNull { it.user.userId == userId } ?: run {
            _state.update { it.copy(error = "That account is no longer available on this phone") }
            return
        }
        localTvConnector.sendSignIn(session)
    }

    fun sendLocalTvRemoteAction(action: String, value: String? = null) {
        if (state.value.androidTvProfile) return
        localTvConnector.sendRemoteAction(action, value)
    }

    private fun handleLocalTvRemoteRequest(request: LocalTvRemoteRequest) {
        recordDebugEvent("tv-remote", "Accepted encrypted action=${request.action}")
        when (request.action) {
            "open_stream_menu" -> _state.update {
                it.copy(remoteStreamMenuRequestToken = it.remoteStreamMenuRequestToken + 1)
            }
            "toggle_stream_stats" -> _state.update {
                it.copy(remoteStatsToggleRequestToken = it.remoteStatsToggleRequestToken + 1)
            }
            "stop_stream" -> stopStream(StreamStopOrigin.TvRemote)
            "apply_recommended" -> applyStreamPreset(StreamPreset.Recommended)
            "set_codec" -> request.value
                ?.let { value -> runCatching { VideoCodec.valueOf(value) }.getOrNull() }
                ?.let { codec -> updateStreamSettings { it.copy(codec = codec) } }
            "set_resolution" -> request.value
                ?.takeIf { streamAspectRatioForResolution(it) != null }
                ?.let { resolution ->
                    updateStreamSettings {
                        it.copy(
                            resolution = resolution,
                            aspectRatio = streamAspectRatioForResolution(resolution) ?: it.aspectRatio,
                        )
                    }
                }
            "set_fps" -> request.value?.toIntOrNull()
                ?.takeIf { it in setOf(30, 60, 120) }
                ?.let { fps -> updateStreamSettings { it.copy(fps = fps) } }
            "set_background" -> request.value?.toBooleanStrictOrNull()?.let { enabled ->
                settingsStore.update {
                    it.copy(
                        nerdCatalogBackground = enabled,
                        systemWallpaperBackground = false,
                    )
                }
            }
            "set_ui_sounds" -> request.value?.toBooleanStrictOrNull()?.let { enabled ->
                settingsStore.update { it.copy(controllerUiSounds = enabled) }
            }
            "set_safe_area" -> request.value?.toFloatOrNull()?.coerceIn(0f, 120f)?.let { padding ->
                settingsStore.update { it.copy(tvSafeAreaPaddingDp = padding) }
            }
            "set_hide_server_selector" -> request.value?.toBooleanStrictOrNull()?.let { hidden ->
                settingsStore.update { it.copy(hideServerSelector = hidden) }
            }
        }
    }

    private fun acceptLocalTvSignIn(transferredSession: AuthSession) {
        viewModelScope.launch {
            authStore.upsertSession(transferredSession)
            val restored = restoreAuthSession(throwOnRefreshFailure = true).getOrElse { error ->
                authStore.removeSession(transferredSession.user.userId)
                _state.update { it.copy(error = "Phone sign-in could not be verified: ${error.message.orEmpty()}") }
                return@launch
            } ?: run {
                authStore.removeSession(transferredSession.user.userId)
                _state.update { it.copy(error = "Phone sign-in could not be verified") }
                return@launch
            }
            _state.update {
                it.copy(
                    authSession = restored,
                    selectedProvider = restored.provider,
                    savedAccounts = authStore.state.value.sessions.map { saved -> saved.toSavedAccount() },
                    error = null,
                    loadingGames = true,
                )
            }
            Toast.makeText(
                getApplication(),
                getApplication<Application>().getString(R.string.toast_signed_in_from_phone),
                Toast.LENGTH_SHORT,
            ).show()
            recordDebugEvent("tv-connector", "Accepted encrypted local sign-in provider=${restored.provider.code}")
            refreshAfterAuth(restored)
        }
    }

    fun uploadDiagnosticShare() {
        if (state.value.diagnosticShare.uploading) return
        _state.update {
            it.copy(diagnosticShare = DiagnosticShareState(uploading = true))
        }
        viewModelScope.launch {
            val snapshot = screenState.value
            runCatching {
                // Exporting the log already uses a worker, but its continuation returns to Main.
                // Header redaction and the final full-payload scan must stay off Main as well.
                withContext(Dispatchers.IO) {
                    val summaryHeader = diagnosticSummaryHeader(snapshot)
                    val sanitizedLog = sanitizedDebugLogText()
                    val payload = sanitizeDiagnosticExport(
                        buildString {
                            appendLine(summaryHeader)
                            appendLine()
                            append(sanitizedLog)
                        },
                    )
                    summaryHeader to uploadAndroidDiagnosticPaste(http, payload)
                }
            }
                .onSuccess { (summaryHeader, pasteUrl) ->
                    _state.update {
                        it.copy(
                            diagnosticShare = DiagnosticShareState(
                                pasteUrl = pasteUrl,
                                clipboardSummary = "$summaryHeader\nPaste: $pasteUrl",
                            ),
                        )
                    }
                }
                .onFailure { error ->
                    if (error is CancellationException) return@onFailure
                    _state.update {
                        it.copy(
                            diagnosticShare = DiagnosticShareState(
                                awaitingConsent = true,
                                error = error.message ?: "Could not upload diagnostics",
                            ),
                        )
                    }
                }
        }
    }

    private fun diagnosticSummaryHeader(snapshot: OpenNowUiState): String {
        val recommendation = deviceRecommendation
        val model = listOf(Build.MANUFACTURER, Build.MODEL)
            .map(String::trim)
            .filter(String::isNotBlank)
            .distinct()
            .joinToString(" ")
        val accountType = snapshot.subscriptionInfo?.membershipTier
            ?: snapshot.activeCloudAccount?.membershipTier
            ?: "Unknown"
        val provider = snapshot.authSession?.provider?.displayName?.takeIf { it.isNotBlank() } ?: snapshot.activeCloudAccount?.providerCode ?: "Unknown"
        return buildString {
            appendLine("OpenNOW Android ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})")
            appendLine("Client: ${if (snapshot.androidTvProfile) "Android TV" else "Android mobile"}")
            appendLine("Hardware: $model · Android ${Build.VERSION.RELEASE}")
            appendLine("Screen: ${recommendation?.displayWidth ?: "?"}x${recommendation?.displayHeight ?: "?"} · processors ${recommendation?.processorCount ?: "?"} · memory ${recommendation?.totalMemoryMiB?.let { "$it MiB" } ?: "unknown"}")
            appendLine("Membership: $provider · $accountType")
            appendLine("Profile: ${snapshot.settings.streamPreset} · ${snapshot.settings.stream.resolution}@${snapshot.settings.stream.fps} · ${snapshot.settings.stream.codec} · ${snapshot.settings.stream.maxBitrateMbps} Mbps")
            append("Status: ${snapshot.streamStatus} · ${snapshot.error?.take(160)?.let(::sanitizeDiagnosticExport) ?: "no current error"}")
        }
    }

    fun openAndroidUpdateSettings() {
        _state.update {
            it.copy(
                page = AppPage.Settings,
                selectedGame = null,
                settingsRouteTarget = SettingsRouteTarget.Updates,
            )
        }
    }

    fun openAccountSettings() {
        _state.update {
            it.copy(
                page = AppPage.Settings,
                selectedGame = null,
                settingsRouteTarget = SettingsRouteTarget.Account,
            )
        }
    }

    private fun canSwitchCloudAccount(): Boolean =
        partners.none { it.busy } && !screenState.value.isAndroidUpdateCheckBlockedByStream() &&
            !state.value.isAndroidUpdateCheckBlockedByStream() &&
            launchJob?.isActive != true && printedWasteLoadJob?.isActive != true &&
            state.value.pendingPrintedWasteGame == null && state.value.pendingStoreChoiceGame == null &&
            state.value.pendingBatteryOptimizationLaunch == null && state.value.pendingLaunchRecovery == null &&
            state.value.pendingMembershipNotice == null && state.value.activeSessionDecision == null

    internal fun signInToBoosteroid() = signInToPartner(BOOSTEROID_PROVIDER_CODE)

    private fun signInToPartner(code: String) {
        val next = partners.firstOrNull { it.providerCode == code } ?: return
        if (!canSwitchCloudAccount()) return
        cancelLogin()
        _state.update { it.copy(selectedGame = null, selectedGameRail = null, error = null) }
        partner?.takeUnless { it === next }?.switchAway()
        next.signInOrSwitch()
    }

    internal fun cancelPartnerSignIn() { partners.forEach { it.cancelSignIn() } }

    internal fun selectXboxRouting(routing: XboxRouting) {
        if (!canSwitchCloudAccount()) return
        val xbox = partners.firstOrNull { it.providerCode == XBOX_PROVIDER_CODE } ?: return
        xbox.dismissError()
        xbox.selectXboxRouting(routing)
        if (xbox.active) xbox.refresh() else xbox.signInOrSwitch()
    }

    internal fun dismissPartnerError() { partners.forEach { it.dismissError() } }

    internal fun switchCloudAccount(account: SavedAccount) {
        if (!canSwitchCloudAccount()) return
        if (partners.any { it.providerCode == account.providerCode }) {
            signInToPartner(account.providerCode)
        } else {
            partner?.switchAway()
            clearSelectedGame()
            if (state.value.authSession?.user?.userId != account.userId) switchAccount(account.userId)
        }
    }

    internal fun addCloudAccount(provider: LoginProvider) {
        if (!canSwitchCloudAccount()) return
        if (partners.any { it.providerCode == provider.code }) {
            signInToPartner(provider.code)
        } else {
            partner?.switchAway()
            selectProvider(provider)
            login(provider)
        }
    }

    internal fun signOutCloudAccount() {
        if (!canSwitchCloudAccount()) return
        if (partner?.providerCode == XBOX_PROVIDER_CODE) clearXboxLibraryQuery()
        partner?.signOut() ?: logout()
    }

    private fun clearXboxLibraryQuery() {
        _state.update { it.copy(xboxLibrarySearch = "", xboxLibraryFilterIds = emptyList()) }
    }

    internal fun signOutAllCloudAccounts() {
        if (!canSwitchCloudAccount()) return
        clearXboxLibraryQuery()
        partners.forEach { it.signOut() }
        logoutAll()
    }

    internal fun addPartnerLibraryGame(game: GameInfo) {
        partnerFor(game)?.setInstalled(game, true)
    }

    internal fun syncPartnerLibrary(platform: String) {
        partner?.syncLibrary(platform)
    }

    internal fun dispatchPartnerKey(event: KeyEvent): Boolean = partner?.dispatchKey(event) == true

    internal fun dispatchPartnerMotion(event: MotionEvent): Boolean = partner?.dispatchMotion(event) == true

    internal fun releasePartnerInput() { partner?.releaseInput() }

    @Composable
    internal fun PartnerLaunchDialogs() {
        partner?.LaunchDialogs()
    }

    @Composable
    internal fun PartnerStream(state: OpenNowUiState) {
        partner?.Stream(state, this)
    }

    fun openStreamSettings() {
        _state.update {
            it.copy(
                page = AppPage.Settings,
                selectedGame = null,
                settingsRouteTarget = SettingsRouteTarget.Stream,
            )
        }
    }

    fun openInterfaceSettings() {
        _state.update {
            it.copy(
                page = AppPage.Settings,
                selectedGame = null,
                settingsRouteTarget = SettingsRouteTarget.Interface,
            )
        }
    }

    fun consumeSettingsRouteTarget(target: SettingsRouteTarget) {
        _state.update { current ->
            if (current.settingsRouteTarget == target) {
                current.copy(settingsRouteTarget = null)
            } else {
                current
            }
        }
    }

    fun selectProvider(provider: LoginProvider) {
        if (!provider.supportsDeviceCodeLogin && state.value.deviceLoginPrompt != null) {
            loginJob?.cancel()
            loginJob = null
        }
        _state.update {
            it.copy(
                selectedProvider = provider,
                deviceLoginPrompt = if (provider.supportsDeviceCodeLogin) it.deviceLoginPrompt else null,
                launchPhase = if (provider.supportsDeviceCodeLogin) it.launchPhase else "",
            )
        }
    }

    fun login(provider: LoginProvider = state.value.selectedProvider) {
        loginJob?.cancel()
        loginJob = viewModelScope.launch {
            val useDeviceCode = state.value.androidTvProfile && provider.supportsDeviceCodeLogin
            _state.update {
                it.copy(
                    error = null,
                    launchPhase = if (useDeviceCode) "Requesting TV sign-in code" else "Opening ${provider.displayName} login",
                    deviceLoginPrompt = null,
                )
            }
            runCatching {
                loginWithBestAvailableMethod(provider, useDeviceCode)
            }
                .onSuccess { session ->
                    completeLogin(session)
                }
                .onFailure { error ->
                    if (error is CancellationException) return@onFailure
                    _state.update { it.copy(error = error.message ?: "Login failed", launchPhase = "", deviceLoginPrompt = null) }
                }
        }
    }

    fun loginWithCode(provider: LoginProvider = state.value.selectedProvider) {
        if (!provider.supportsDeviceCodeLogin) {
            login(provider)
            return
        }
        loginJob?.cancel()
        loginJob = viewModelScope.launch {
            _state.update {
                it.copy(
                    error = null,
                    launchPhase = "Requesting sign-in code",
                    deviceLoginPrompt = null,
                )
            }
            runCatching {
                loginWithDeviceCode(provider)
            }
                .onSuccess { session ->
                    completeLogin(session)
                }
                .onFailure { error ->
                    if (error is CancellationException) return@onFailure
                    _state.update { it.copy(error = error.message ?: "Code sign-in failed", launchPhase = "", deviceLoginPrompt = null) }
                }
        }
    }

    fun loginWithToken(tokenInput: String, provider: LoginProvider = state.value.selectedProvider) {
        loginJob?.cancel()
        loginJob = viewModelScope.launch {
            _state.update {
                it.copy(
                    error = null,
                    launchPhase = "Checking sign-in token",
                    deviceLoginPrompt = null,
                    loginToolsVisible = false,
                )
            }
            runCatching { authRepository.loginWithToken(provider, tokenInput) }
                .onSuccess { session -> completeLogin(session) }
                .onFailure { error ->
                    if (error is CancellationException) return@onFailure
                    _state.update {
                        it.copy(
                            error = error.message ?: "Token sign-in failed",
                            launchPhase = "",
                            deviceLoginPrompt = null,
                        )
                    }
                }
        }
    }

    private suspend fun completeLogin(session: AuthSession) {
        _state.update {
            it.copy(
                authSession = session,
                selectedProvider = session.provider,
                savedAccounts = authStore.state.value.sessions.map { saved -> saved.toSavedAccount() },
                launchPhase = "",
                deviceLoginPrompt = null,
                error = null,
                page = defaultLaunchAppPage(),
                loginToolsVisible = false,
            )
        }
        refreshAfterAuth(session)
    }

    private suspend fun loginWithBestAvailableMethod(provider: LoginProvider, useDeviceCode: Boolean): AuthSession {
        if (useDeviceCode) {
            return loginWithDeviceCode(provider)
        }

        return try {
            authRepository.login(provider) {
                _state.update { it.copy(launchPhase = LOGIN_PHASE_GETTING_TOKENS, error = null) }
            }
        } catch (error: Throwable) {
            if (error is CancellationException || !isLoopbackLoginFailure(error)) {
                throw error
            }
            if (!provider.supportsDeviceCodeLogin) {
                throw error
            }
            _state.update {
                it.copy(
                    launchPhase = "Requesting sign-in code",
                    error = "Browser sign-in could not reach the local callback. Use this code to finish sign-in.",
                )
            }
            loginWithDeviceCode(provider, clearErrorOnPrompt = false)
        }
    }

    private suspend fun loginWithDeviceCode(provider: LoginProvider, clearErrorOnPrompt: Boolean = true): AuthSession =
        authRepository.loginWithDeviceCode(provider) { prompt ->
            _state.update {
                it.copy(
                    deviceLoginPrompt = prompt,
                    launchPhase = "Waiting for sign-in",
                    error = if (clearErrorOnPrompt) null else it.error,
                )
            }
        }

    private fun isLoopbackLoginFailure(error: Throwable): Boolean {
        val message = generateSequence(error) { it.cause }
            .mapNotNull { it.message }
            .joinToString(" ")
            .lowercase()
        return "oauth callback" in message ||
            "callback ports" in message ||
            "local callback" in message ||
            "localhost" in message ||
            "127.0.0.1" in message
    }

    fun cancelLogin() {
        loginJob?.cancel()
        loginJob = null
        _state.update { it.copy(launchPhase = "", deviceLoginPrompt = null) }
    }

    fun logout() {
        if (launchInputModeChoice != null) cancelLaunchInputModeChoice()
        viewModelScope.launch {
            pendingActiveSessionLaunch = null
            authRepository.logout()
            val nextSession = authStore.activeSession()
            _state.update {
                it.copy(
                    authSession = nextSession,
                    selectedProvider = nextSession?.provider ?: it.selectedProvider,
                    savedAccounts = authStore.state.value.sessions.map { saved -> saved.toSavedAccount() },
                    subscriptionInfo = null,
                    accountConnectors = emptyList(),
                    loadingAccountConnectors = false,
                    connectorActionStore = null,
                    games = emptyList(),
                    newlyAddedGames = emptyList(),
                    libraryGames = emptyList(),
                    libraryFilterIds = emptyList(),
                    streamSession = null,
                    activeStreamSettings = null,
                    activeSession = null,
                    activeSessionDecision = null,
                    deviceLoginPrompt = null,
                    pendingStoreChoiceGame = null,
                    page = AppPage.Home,
                )
            }
            if (nextSession != null) {
                refreshAfterAuth(nextSession)
            }
        }
    }

    fun switchAccount(userId: String) {
        if (launchInputModeChoice != null) cancelLaunchInputModeChoice()
        viewModelScope.launch {
            pendingActiveSessionLaunch = null
            _state.update { it.copy(settingsRefreshing = true, error = null) }
            try {
                authStore.setActiveSession(userId)
                val sessionResult = restoreAuthSession()
                val session = sessionResult.getOrElse { error ->
                    _state.update { current ->
                        current.copy(
                            authSession = authStore.activeSession(),
                            savedAccounts = authStore.state.value.sessions.map { saved -> saved.toSavedAccount() },
                            error = error.message ?: "Could not refresh the selected account. Please sign in again.",
                            settingsRefreshing = false,
                        )
                    }
                    recordDebugEvent("auth", "Account switch refresh failed error=${error.debugMessage()}")
                    return@launch
                }
                if (session == null) {
                    // target session was expired/invalid and got removed.
                    // Fall back to whatever active session is left.
                    val fallbackSession = restoreAuthSession().getOrNull()
                    _state.update { current ->
                        current.copy(
                            authSession = fallbackSession,
                            selectedProvider = fallbackSession?.provider ?: current.selectedProvider,
                            savedAccounts = authStore.state.value.sessions.map { saved -> saved.toSavedAccount() },
                            subscriptionInfo = null,
                            accountConnectors = emptyList(),
                            loadingAccountConnectors = false,
                            connectorActionStore = null,
                            games = emptyList(),
                            newlyAddedGames = emptyList(),
                            libraryGames = emptyList(),
                            catalogResult = CatalogBrowseResult(emptyList()),
                            libraryFilterIds = emptyList(),
                            selectedGame = null,
                            activeSession = null,
                            activeSessionDecision = null,
                            error = "Failed to switch account: session expired. Please log in again.",
                            page = AppPage.Home,
                            settingsRefreshing = false,
                        )
                    }
                    return@launch
                }
                gamesJob?.cancel()
                _state.update { current ->
                    current.copy(
                        authSession = session,
                        selectedProvider = session.provider,
                        savedAccounts = authStore.state.value.sessions.map { saved -> saved.toSavedAccount() },
                        subscriptionInfo = null,
                        accountConnectors = emptyList(),
                        loadingAccountConnectors = false,
                        connectorActionStore = null,
                        games = emptyList(),
                        newlyAddedGames = emptyList(),
                        libraryGames = emptyList(),
                        catalogResult = CatalogBrowseResult(emptyList()),
                        libraryFilterIds = emptyList(),
                        catalogQueryLoading = false,
                        selectedGame = null,
                        activeSession = null,
                        activeSessionDecision = null,
                        error = null,
                        page = AppPage.Home,
                        settingsRefreshing = false,
                    )
                }
                refreshAfterAuth(session)
            } catch (e: Exception) {
                if (e is CancellationException) throw e
                _state.update { current ->
                    current.copy(
                        error = e.message ?: "Failed to switch account",
                        settingsRefreshing = false,
                    )
                }
            }
        }
    }

    fun logoutAll() {
        pendingActiveSessionLaunch = null
        authRepository.logoutAll()
        _state.update {
            it.copy(
                authSession = null,
                savedAccounts = emptyList(),
                subscriptionInfo = null,
                accountConnectors = emptyList(),
                loadingAccountConnectors = false,
                connectorActionStore = null,
                games = emptyList(),
                newlyAddedGames = emptyList(),
                libraryGames = emptyList(),
                libraryFilterIds = emptyList(),
                catalogQueryLoading = false,
                streamSession = null,
                activeStreamSettings = null,
                activeSession = null,
                activeSessionDecision = null,
                deviceLoginPrompt = null,
                pendingStoreChoiceGame = null,
                page = AppPage.Home,
            )
        }
    }

    fun refreshGames() {
        partner?.let { return it.refresh() }
        val session = state.value.authSession ?: return
        catalogRetryJob?.cancel()
        catalogRetryAttempt = 0
        viewModelScope.launch {
            refreshAfterAuth(session, keepRefreshVisibleWithCache = true)
        }
    }

    fun setCatalogSearch(query: String) {
        partner?.let { return it.search(query) }
        _state.update { it.copy(catalogSearch = query, catalogQueryLoading = true) }
        refreshCatalogDebounced(debounceSearch = true)
    }

    fun setLibrarySearch(query: String) {
        val xbox = partner?.providerCode == XBOX_PROVIDER_CODE
        _state.update { if (xbox) it.copy(xboxLibrarySearch = query) else it.copy(librarySearch = query) }
    }

    fun toggleLibraryFilter(filterId: String) {
        val current = if (partner?.providerCode == XBOX_PROVIDER_CODE) state.value.xboxLibraryFilterIds else state.value.libraryFilterIds
        setLibraryFilters(if (filterId in current) current - filterId else current + filterId)
    }

    fun clearLibraryFilters() = setLibraryFilters(emptyList())

    private fun setLibraryFilters(filters: List<String>) {
        if (partner?.providerCode == XBOX_PROVIDER_CODE) {
            _state.update { it.copy(xboxLibraryFilterIds = filters) }
            return
        }
        _state.update { it.copy(libraryFilterIds = filters) }
        settingsStore.update { it.copy(libraryFilterIds = filters) }
    }

    fun setLibrarySort(sortId: String) {
        if (sortId !in setOf(LIBRARY_SORT_DEFAULT, LIBRARY_SORT_RECENT, LIBRARY_SORT_TITLE)) return
        _state.update { it.copy(librarySortId = sortId) }
        settingsStore.update { it.copy(librarySortId = sortId) }
    }

    fun setCatalogSort(sortId: String) {
        if (partner != null) return
        _state.update { it.copy(catalogSortId = sortId, catalogQueryLoading = true) }
        settingsStore.update { it.copy(catalogSortId = sortId) }
        refreshCatalogDebounced()
    }

    fun toggleCatalogFilter(filterId: String) {
        if (partner != null) return
        val nextFilters = state.value.catalogFilterIds.let { current ->
            if (filterId in current) current - filterId else current + filterId
        }
        _state.update { it.copy(catalogFilterIds = nextFilters, catalogQueryLoading = true) }
        settingsStore.update { it.copy(catalogFilterIds = nextFilters) }
        refreshCatalogDebounced()
    }

    fun clearCatalogFilters() {
        if (partner != null) return
        _state.update { it.copy(catalogFilterIds = emptyList(), catalogQueryLoading = true) }
        settingsStore.update { it.copy(catalogFilterIds = emptyList()) }
        refreshCatalogDebounced()
    }

    fun selectGame(game: GameInfo, sourceRail: StorePersonalRail? = null) {
        if (game.isPartnerGame) {
            partnerFor(game)?.selectGame(game)
            return
        }
        if (partner != null) return
        gameDetailsJob?.cancel()
        _state.update { it.copy(selectedGame = game, selectedGameRail = sourceRail) }
        if (!shouldHydrateGameDetails(game)) return
        val auth = state.value.authSession ?: return
        val selectedKey = gameTrackingKey(game)
        gameDetailsJob = viewModelScope.launch {
            val details = try {
                withContext(Dispatchers.IO) {
                    withGfnCatalogAuth(auth) { token ->
                        catalogRepository.hydrateGameDetails(
                            token = token,
                            providerStreamingBaseUrl = effectiveStreamingBaseUrl(auth),
                            game = game,
                        )
                    }
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                recordDebugEvent("catalog", "Game detail metadata failed title=${game.title} error=${error.debugMessage()}")
                return@launch
            }
            _state.update { current ->
                val selected = current.selectedGame
                if (selected == null || gameTrackingKey(selected) != selectedKey) {
                    current
                } else {
                    current.copy(
                        selectedGame = mergeGameInfo(selected, details),
                        games = current.games.withHydratedGameDetails(details),
                        newlyAddedGames = current.newlyAddedGames.withHydratedGameDetails(details),
                        libraryGames = current.libraryGames.withHydratedGameDetails(details),
                        catalogResult = current.catalogResult.copy(
                            games = current.catalogResult.games.withHydratedGameDetails(details),
                        ),
                    )
                }
            }
        }
    }

    fun clearSelectedGame() {
        partner?.let { return it.selectGame(null) }
        gameDetailsJob?.cancel()
        gameDetailsJob = null
        _state.update { it.copy(selectedGame = null, selectedGameRail = null) }
    }

    fun removeLibraryGame(game: GameInfo) {
        if (game.isPartnerGame) {
            partnerFor(game)?.setInstalled(game, false)
            return
        }
        if (partner != null) return
        val session = state.value.authSession ?: return
        val variantIds = game.variants.filter(::isOwnedGameVariant).map { it.id }.filter { it.isNotBlank() }.distinct()
        if (variantIds.isEmpty() || state.value.removingLibraryGameId != null) return
        val gameKey = gameTrackingKey(game)
        _state.update { it.copy(removingLibraryGameId = gameKey) }
        viewModelScope.launch {
            var removedCount = 0
            var removalError: Exception? = null
            try {
                val token = session.tokens.idToken ?: session.tokens.accessToken
                withContext(Dispatchers.IO) {
                    for (variantId in variantIds) {
                        catalogRepository.removeOwnedVariant(token, variantId)
                        removedCount++
                    }
                }
            } catch (error: CancellationException) {
                _state.update { it.copy(removingLibraryGameId = null) }
                throw error
            } catch (error: Exception) {
                removalError = error
                recordDebugEvent("catalog", "Library removal failed game=${game.title} removed=$removedCount/${variantIds.size} error=${error.debugMessage()}")
            }
            if (removedCount > 0) {
                // Cached main/catalog pages also carry ownership flags. Reusing any of them
                // after the mutation can put the removed game straight back into Library.
                runCatching { withContext(Dispatchers.IO) { catalogCacheStore.clear(includePartners = false) } }
                    .onFailure { error -> recordDebugEvent("catalog", "Library cache invalidation failed error=${error.debugMessage()}") }
            }
            if (removalError == null) {
                _state.update { current ->
                    if (current.authSession?.user?.userId != session.user.userId) return@update current
                    val removedGameStillSelected = current.selectedGame?.let { gameTrackingKey(it) == gameKey } == true
                    current.copy(
                        libraryGames = current.libraryGames.filterNot { gameTrackingKey(it) == gameKey },
                        selectedGame = if (removedGameStillSelected) null else current.selectedGame,
                        selectedGameRail = if (removedGameStillSelected) null else current.selectedGameRail,
                    )
                }
            } else {
                val message = if (removedCount > 0) {
                    getApplication<Application>().getString(R.string.library_remove_gfn_game_partial, removedCount, variantIds.size)
                } else {
                    getApplication<Application>().getString(R.string.library_remove_gfn_game_failed)
                }
                Toast.makeText(getApplication(), message, Toast.LENGTH_LONG).show()
            }
            _state.update { it.copy(removingLibraryGameId = null) }
            if (removedCount > 0 && state.value.authSession?.user?.userId == session.user.userId) {
                refreshGames()
            }
        }
    }

    fun setSpaceUiEnabled(enabled: Boolean) {
        spaceUiEnablement.request(enabled)
    }

    internal fun confirmSpaceUiEnable() = spaceUiEnablement.confirm()

    internal fun cancelSpaceUiEnable() = spaceUiEnablement.cancel()

    internal fun unlockAppearanceCustomization() {
        if (monetizationPreferences.customizationUnlocked) return
        monetizationPreferences.unlockCustomization()
        _state.update { it.copy(appearanceCustomizationUnlocked = true) }
    }

    internal fun resetAppearanceAdReward() {
        monetizationPreferences.resetCustomizationUnlock()
        _state.update { it.copy(appearanceCustomizationUnlocked = false) }
    }

    internal fun dismissSupportNotice() {
        if (monetizationPreferences.supportNoticeDismissed) return
        monetizationPreferences.dismissSupportNotice()
        _state.update { it.copy(supportNoticeDismissed = true) }
    }

    fun updateSettings(next: AppSettings) {
        val current = settingsStore.settings.value
        val allowed = keepLockedAppearance(next.copy(gameTouchLayouts = current.gameTouchLayouts), current)
        if (partner != null) {
            if (allowed.stream != screenState.value.settings.stream) partner?.updateStreamSettings(allowed.stream)
            settingsStore.replace(allowed.copy(stream = current.stream, streamPreset = current.streamPreset))
        } else {
            settingsStore.replace(allowed)
        }
    }

    internal fun setXboxScreenFit(mode: XboxScreenFit) {
        settingsStore.update { it.copy(xboxScreenFit = mode) }
    }

    internal fun setXboxTouchControls(visible: Boolean) {
        settingsStore.update { it.copy(xboxTouchControls = visible) }
    }

    internal fun setStretchStreamToFit(enabled: Boolean) {
        settingsStore.update { it.copy(stretchStreamToFit = enabled) }
    }

    internal fun setMouseButtonDragEnabled(enabled: Boolean) {
        settingsStore.update { it.copy(androidTouch = it.androidTouch.copy(mouseButtonDragEnabled = enabled)) }
    }

    internal fun createGameTouchLayout(gameKey: String, name: String) {
        settingsStore.update { it.createGameTouchLayout(gameKey, name) }
    }

    internal fun addGameTouchLayout(gameKey: String, name: String, controls: AndroidTouchSettings) {
        settingsStore.update { it.addGameTouchLayout(gameKey, name, controls) }
    }

    internal fun selectGameTouchLayout(gameKey: String, layoutId: String?) {
        settingsStore.update { it.selectGameTouchLayout(gameKey, layoutId) }
    }

    internal fun deleteGameTouchLayout(gameKey: String, layoutId: String) {
        settingsStore.update { it.deleteGameTouchLayout(gameKey, layoutId) }
    }

    internal fun updateTouchLayout(
        gameKey: String?,
        layoutId: String?,
        transform: (AndroidTouchSettings) -> AndroidTouchSettings,
    ) {
        settingsStore.update { it.updateTouchLayout(gameKey, layoutId, transform) }
    }

    internal fun importTouchControlPreset(preset: TouchControlPreset) {
        val current = state.value
        val gameKey = if (current.isNativeStreamReady()) current.streamGame?.touchLayoutKey() else null
        settingsStore.update { it.importingTouchPreset(preset, gameKey, gamepadOnly = current.xboxActive) }
    }

    internal fun updateTouchPresets(presets: List<TouchControlPreset>) {
        settingsStore.update { it.copy(touchControlPresets = presets) }
    }

    private fun keepLockedAppearance(next: AppSettings, current: AppSettings): AppSettings =
        if (state.value.canCustomizeAppearance) next else next.withAppearanceFrom(current)

    suspend fun restoreSettingsBackup(next: AppSettings): Boolean =
        settingsStore.restore(keepLockedAppearance(next, settingsStore.settings.value))

    internal fun resetInterfaceSettings() = settingsStore.update(AppSettings::resettingInterface)

    fun addLocalApp(packageName: String) {
        if (packageName.isBlank() || packageName == getApplication<Application>().packageName) return
        settingsStore.update { current ->
            current.copy(
                localAppPackageNames = (current.localAppPackageNames + packageName).distinct(),
            )
        }
    }

    fun removeLocalApp(packageName: String) {
        settingsStore.update { current ->
            current.copy(localAppPackageNames = current.localAppPackageNames - packageName)
        }
    }

    fun setLocalAppsCollapsed(collapsed: Boolean) {
        settingsStore.update { current -> current.copy(localAppsCollapsed = collapsed) }
    }

    fun setLandscapeNewGamesHeroCollapsed(collapsed: Boolean) {
        settingsStore.update { current -> current.copy(landscapeNewGamesHeroCollapsed = collapsed) }
    }

    fun checkAndroidUpdate() {
        startAndroidUpdateCheck(automatic = false)
    }

    fun dismissAndroidUpdateNotice() {
        val key = androidUpdateNoticeKey(state.value.androidUpdate) ?: return
        androidUpdateNoticeStore.dismiss(key)
        _state.update { it.copy(dismissedAndroidUpdateNoticeKey = key) }
    }

    fun downloadAndroidUpdate() {
        if (androidUpdateJob?.isActive == true || !state.value.androidUpdate.canDownload) return
        androidUpdateJob = viewModelScope.launch {
            appUpdater.downloadUpdate()
        }
    }

    fun performAndroidUpdatePrimaryAction() {
        val update = state.value.androidUpdate
        if (update.canOpenPlayStore) {
            appUpdater.openPlayStoreListing()
        } else {
            downloadAndroidUpdate()
        }
    }

    fun installAndroidUpdate() {
        if (!state.value.androidUpdate.canInstall) return
        appUpdater.installDownloadedUpdate()
    }

    private fun startAndroidUpdateAutoChecks() {
        if (androidUpdateAutoJob?.isActive == true) return
        if (!state.value.androidUpdate.updateChecksSupported) return
        androidUpdateAutoJob = viewModelScope.launch {
            delay(ANDROID_UPDATE_LAUNCH_CHECK_DELAY_MS)
            while (true) {
                runAutomaticAndroidUpdateCheck()
                delay(ANDROID_UPDATE_PERIODIC_CHECK_INTERVAL_MS)
            }
        }
    }

    private suspend fun runAutomaticAndroidUpdateCheck() {
        if (!state.value.androidUpdate.updateChecksSupported) return
        if (!state.value.settings.autoCheckForUpdates) return
        waitForAndroidUpdateCheckWindow()
        val snapshot = state.value
        if (!snapshot.settings.autoCheckForUpdates || !snapshot.androidUpdate.shouldRunAutomaticCheck()) return
        startAndroidUpdateCheck(automatic = true)?.join()
    }

    private suspend fun waitForAndroidUpdateCheckWindow() {
        while (state.value.isAndroidUpdateCheckBlockedByStream()) {
            delay(ANDROID_UPDATE_STREAMING_RETRY_DELAY_MS)
        }
    }

    private fun startAndroidUpdateCheck(automatic: Boolean): Job? {
        if (androidUpdateJob?.isActive == true) return null
        if (!state.value.androidUpdate.updateChecksSupported) return null
        if (state.value.isAndroidUpdateCheckBlockedByStream()) {
            if (!automatic) {
                appUpdater.markCheckDeferredForStreaming()
            }
            return null
        }
        return viewModelScope.launch {
            if (state.value.isAndroidUpdateCheckBlockedByStream()) {
                if (!automatic) {
                    appUpdater.markCheckDeferredForStreaming()
                }
                return@launch
            }
            appUpdater.checkForUpdate()
        }.also { job ->
            androidUpdateJob = job
        }
    }

    private fun cancelAndroidUpdateCheckForStreaming() {
        if (state.value.androidUpdate.status != AndroidUpdateStatus.Checking) return
        androidUpdateJob?.cancel()
        androidUpdateJob = null
        appUpdater.markCheckDeferredForStreaming()
    }

    internal suspend fun testNetwork(
        includeSpeed: Boolean,
        onStep: (NetworkTestStep) -> Unit,
    ): NetworkTestResult {
        val current = state.value
        val session = current.authSession
        val provider = session?.provider ?: current.selectedProvider
        val token = session?.tokens?.let { it.idToken ?: it.accessToken }
        return testGfnNetwork(getApplication(), provider, token, serverInfoRepository, includeSpeed, onStep)
    }

    fun refreshSettings() {
        partner?.let { return it.refresh() }
        if (settingsRefreshJob?.isActive == true) return
        settingsRefreshJob = viewModelScope.launch {
            _state.update { it.copy(settingsRefreshing = true, error = null) }
            try {
                val updateJob = startAndroidUpdateCheck(automatic = false)
                val session = state.value.authSession
                val accountJob = session?.let { activeSession ->
                    launch { refreshSettingsAccountData(activeSession) }
                }
                val accountConnectorsJob = session?.let { activeSession ->
                    launch { refreshAccountConnectors(activeSession) }
                }
                updateJob?.join()
                accountJob?.join()
                accountConnectorsJob?.join()
            } finally {
                _state.update { it.copy(settingsRefreshing = false) }
            }
        }
    }

    fun resetSettings() {
        Toast.makeText(
            getApplication(),
            getApplication<Application>().getString(R.string.toast_clearing_app_data),
            Toast.LENGTH_SHORT,
        ).show()
        wipeAppDataAndRelaunch(getApplication())
    }

    fun resetStreamTutorial() {
        settingsStore.update { it.copy(androidStreamGuideDismissed = false) }
        Toast.makeText(
            getApplication(),
            getApplication<Application>().getString(R.string.toast_tutorial_reset),
            Toast.LENGTH_SHORT,
        ).show()
    }

    fun clearCatalogCache() {
        viewModelScope.launch {
            val removed = withContext(Dispatchers.IO) { catalogCacheStore.clear() }
            Toast.makeText(
                getApplication(),
                getApplication<Application>().getString(
                    if (removed == 0) R.string.toast_cache_already_clear else R.string.toast_cache_cleared,
                ),
                Toast.LENGTH_SHORT,
            ).show()
            val activePartner = partner
            if (activePartner != null) activePartner.refresh() else state.value.authSession?.let { refreshAfterAuth(it) }
        }
    }

    fun refreshAccountConnectors() {
        val session = state.value.authSession ?: return
        viewModelScope.launch {
            refreshAccountConnectors(session)
        }
    }

    /** Re-checks only the account data needed by the final setup screen. */
    fun refreshGfnMembership() {
        val session = state.value.authSession ?: return
        if (activeSubscriptionJob?.isActive == true) return
        _state.update { current ->
            if (current.authSession?.user?.userId == session.user.userId) {
                current.copy(subscriptionInfo = null)
            } else {
                current
            }
        }
        activeSubscriptionJob = viewModelScope.launch {
            try {
                refreshSettingsAccountData(session)
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                _state.update { current ->
                    if (
                        current.authSession?.user?.userId == session.user.userId &&
                        current.subscriptionInfo == null
                    ) {
                        current.copy(subscriptionInfo = SubscriptionInfo(membershipTier = ""))
                    } else {
                        current
                    }
                }
            }
        }
    }

    private suspend fun refreshAccountConnectors(session: AuthSession): List<AccountConnector>? =
        accountConnectorRefreshMutex.withLock {
            if (!state.value.authSession.isSameAuthAccount(session)) return@withLock null
            val token = accountConnectorAuthToken(session)
            if (!state.value.authSession.isSameAuthAccount(session)) return@withLock null
            _state.update { it.copy(loadingAccountConnectors = true) }
            val result = runCatching { withTimeout(15_000L) { accountConnectorRepository.fetchConnectors(token) } }
                .onSuccess { connectors ->
                    _state.update {
                        if (it.authSession.isSameAuthAccount(session)) {
                            it.copy(accountConnectors = connectors, loadingAccountConnectors = false)
                        } else it
                    }
                }
                .onFailure { error ->
                    if (error is CancellationException) throw error
                    _state.update {
                        if (it.authSession.isSameAuthAccount(session)) {
                            it.copy(loadingAccountConnectors = false, error = error.message ?: "Failed to load account connections")
                        } else it
                    }
                }
            result.getOrNull()
        }

    private suspend fun refreshSettingsAccountData(session: AuthSession) {
        val token = accountConnectorAuthToken(session)
        coroutineScope {
            val subscription = async {
                runCatching {
                    val vpcId = catalogRepository.getVpcId(token, session.provider.streamingServiceUrl)
                    subscriptionRepository.fetchSubscription(token, session.user.userId, vpcId)
                }.getOrNull()
            }
            val regions = async {
                serverInfoRepository.regions(token, session.provider.streamingServiceUrl)
            }
            val fetchedSubscription = subscription.await()
            persistSubscriptionTier(session, fetchedSubscription)
            val fetchedRegions = regions.await()
            _state.update { current ->
                if (!current.authSession.isSameAuthAccount(session)) return@update current
                current.copy(
                    authSession = current.authSession?.withSubscriptionTier(fetchedSubscription),
                    savedAccounts = savedAccountsSnapshot(),
                    subscriptionInfo = fetchedSubscription
                        ?: current.subscriptionInfo
                        ?: SubscriptionInfo(membershipTier = ""),
                    regions = fetchedRegions.ifEmpty { current.regions },
                )
            }
        }
    }

    fun connectAccountConnector(store: String, openUrl: (String) -> Unit) {
        val session = state.value.authSession ?: return
        val initialConnectors = state.value.accountConnectors
        viewModelScope.launch {
            val token = accountConnectorAuthToken(session)
            _state.update { it.copy(connectorActionStore = store, error = null) }
            runCatching { withTimeout(20_000L) { accountConnectorRepository.loginUrl(store, token) } }
                .onSuccess { url ->
                    if (!state.value.authSession.isSameAuthAccount(session)) return@onSuccess
                    _state.update { it.copy(connectorActionStore = null) }
                    openUrl(url)
                    refreshAccountConnectorsAfterLinking(session, store, initialConnectors)
                }
                .onFailure { error ->
                    if (error is CancellationException) return@onFailure
                    val message = error.message
                        ?: getApplication<Application>().getString(R.string.error_store_connect_failed)
                    Toast.makeText(getApplication(), message, Toast.LENGTH_SHORT).show()
                    _state.update { it.copy(connectorActionStore = null, error = message) }
                }
        }
    }

    private suspend fun accountConnectorAuthToken(session: AuthSession): String {
        val latestSession = refreshedSessionOrFallback(
            fallback = session,
            refresh = { authRepository.restore(forceRefresh = false) },
            onFailure = { error ->
                recordDebugEvent("auth", "Account token refresh failed error=${error.debugMessage()}")
            },
        )
        if (!latestSession.isSameAuthAccount(session)) throw CancellationException("The signed-in account changed")
        return latestSession.tokens.idToken ?: latestSession.tokens.accessToken
    }

    private suspend fun launchAuthSession(expected: AuthSession): AuthSession {
        val refreshed = authSessionForLaunch(
            expected = expected,
            load = { authStore.reload(); authStore.activeSession() },
            refresh = { restoreAuthSession(throwOnRefreshFailure = true).getOrThrow() },
        )
        val current = checkNotNull(state.value.authSession) { "Please log in again before starting a game." }
        check(current.user.userId == expected.user.userId && current.provider.idpId == expected.provider.idpId) {
            "The signed-in account changed. Start the game again."
        }
        _state.update { it.copy(authSession = current.copy(tokens = refreshed.tokens), savedAccounts = savedAccountsSnapshot()) }
        return refreshed
    }

    private fun refreshAccountConnectorsAfterLinking(
        session: AuthSession,
        store: String,
        initialConnectors: List<AccountConnector>,
    ) {
        accountLinkRefreshJob?.cancel()
        val baseUrl = effectiveStreamingBaseUrl(session)
        val isCurrentScope = {
            state.value.authSession.isSameAuthAccount(session) &&
                state.value.authSession?.let(::effectiveStreamingBaseUrl) == baseUrl
        }
        accountLinkRefreshJob = viewModelScope.launch {
            refreshLibraryAfterAccountLink(
                store = store,
                initialConnectors = initialConnectors,
                isCurrentScope = isCurrentScope,
                pause = { delay(it) },
                loadConnectors = { refreshAccountConnectors(session) },
                refreshLibrary = refresh@{
                    try {
                        val currentSession = state.value.authSession ?: return@refresh
                        if (isCurrentScope()) {
                            val library = withContext(Dispatchers.IO) {
                                withGfnCatalogAuth(currentSession) { token ->
                                    catalogRepository.fetchLibraryGames(token, baseUrl, isCurrentScope)
                                }.also {
                                    if (isCurrentScope()) catalogCacheStore.saveLibraryGames(session.user.userId, baseUrl, it)
                                }
                            }
                            _state.update { if (isCurrentScope()) it.copy(libraryGames = library) else it }
                            if (isCurrentScope()) accountLibrary.value = session to library
                        }
                    } catch (error: CancellationException) {
                        throw error
                    } catch (error: Exception) {
                        recordDebugEvent("catalog", "Post-link library refresh failed; keeping saved library error=${error.debugMessage()}")
                    }
                },
            )
        }
    }

    fun disconnectAccountConnector(store: String) {
        val session = state.value.authSession ?: return
        viewModelScope.launch {
            val token = accountConnectorAuthToken(session)
            _state.update { it.copy(connectorActionStore = store, error = null) }
            runCatching { accountConnectorRepository.disconnect(store, token) }
                .onSuccess {
                    Toast.makeText(
                        getApplication(),
                        getApplication<Application>().getString(R.string.toast_store_disconnected),
                        Toast.LENGTH_SHORT,
                    ).show()
                    _state.update { it.copy(connectorActionStore = null) }
                    refreshAccountConnectors()
                }
                .onFailure { error ->
                    if (error is CancellationException) return@onFailure
                    val message = error.message
                        ?: getApplication<Application>().getString(R.string.error_store_disconnect_failed)
                    Toast.makeText(getApplication(), message, Toast.LENGTH_SHORT).show()
                    _state.update { it.copy(connectorActionStore = null, error = message) }
                }
        }
    }

    internal fun setFrontendGameFiles(folder: String?) {
        settingsStore.update { it.copy(frontendGameFilesUri = folder) }
    }

    internal fun setRecordingDirectory(folder: String) {
        settingsStore.update { it.copy(recordingDirectoryUri = folder) }
    }

    /** Recording preferences do not change the selected streaming preset or live transport. */
    fun updateRecordingSettings(transform: (StreamSettings) -> StreamSettings) {
        if (partner?.let { it.providerCode != XBOX_PROVIDER_CODE } == true) return
        settingsStore.update { current ->
            current.copy(stream = current.stream.withRecordingOptionsFrom(transform(current.stream)))
        }
    }

    fun updateGameLanguage(language: String) {
        if (partner != null) return
        settingsStore.update { current -> current.copy(stream = current.stream.copy(gameLanguage = language)) }
    }

    fun updateStreamSettings(transform: (StreamSettings) -> StreamSettings) {
        partner?.let { return it.updateStreamSettings(transform(screenState.value.settings.stream)) }
        val snapshot = state.value
        settingsStore.update {
            it.copy(
                stream = transform(it.stream)
                    .withAndroidSettingsAvailability()
                    .withFpsAllowed(snapshot.subscriptionInfo, snapshot.authSession?.user?.membershipTier)
                    .withAndroidHdrCompatibility(androidTvProfile),
                streamPreset = StreamPreset.Custom,
            )
        }
    }

    internal fun setHdrEnabled(enabled: Boolean) {
        if (partner != null) return
        val snapshot = state.value
        if (enabled && !hasHdrStreamingPlan(snapshot.subscriptionInfo, snapshot.authSession?.user?.membershipTier)) return
        settingsStore.update { it.selectingHdr(enabled) }
    }

    fun updateVideoOutput(output: StreamVideoOutput) {
        if (partner != null) return
        settingsStore.update { current -> current.copy(stream = current.stream.copy(videoOutput = output)) }
    }

    internal fun updateDlssOverrides(transform: (DlssOverrides) -> DlssOverrides) {
        if (partner != null) return
        settingsStore.update { current -> current.copy(dlssOverrides = transform(current.dlssOverrides)) }
    }

    fun updateDynamicNetworkAdjustment(enabled: Boolean) {
        if (partner != null) return
        settingsStore.update { current ->
            current.copy(stream = current.stream.copy(experimentalDynamicNetworkAdjustment = enabled))
        }
    }

    fun updateDynamicMinimumBitrate(mbps: Int) {
        if (partner != null) return
        settingsStore.update { current ->
            current.copy(stream = current.stream.copy(experimentalDynamicMinimumBitrateMbps = mbps))
        }
    }

    fun applyStreamPreset(preset: StreamPreset) {
        val snapshot = state.value
        if (partner != null) {
            val stream = screenState.value.settings.stream
            val next = if (preset == StreamPreset.Recommended) {
                (deviceRecommendation ?: recommendedAndroidStreamProfile(getApplication(), snapshot.codecReport)).stream
            } else {
                stream.applyingStreamPreset(preset)
            }
            partner?.updateStreamSettings(next)
            return
        }
        settingsStore.update { settings ->
            val presetStream = (if (preset == StreamPreset.Recommended) {
                (deviceRecommendation ?: recommendedAndroidStreamProfile(getApplication(), snapshot.codecReport)).stream
                    .withoutExperimentalTransportRequests()
            } else {
                settings.stream.applyingStreamPreset(preset)
            }).withUserStreamOptionsFrom(settings.stream)
            settings.copy(
                streamPreset = preset,
                stream = presetStream
                    .withAndroidSettingsAvailability()
                    .withResolutionAllowed(snapshot.subscriptionInfo, snapshot.authSession?.user?.membershipTier)
                    .withFpsAllowed(snapshot.subscriptionInfo, snapshot.authSession?.user?.membershipTier)
                    .withAndroidHdrCompatibility(androidTvProfile),
            )
        }
    }

    fun updateFavorites(gameId: String) {
        settingsStore.update {
            val next = if (gameId in it.favoriteGameIds) it.favoriteGameIds - gameId else it.favoriteGameIds + gameId
            it.copy(favoriteGameIds = next)
        }
    }

    fun removeQueuedGame(game: GameInfo) {
        val next = queuedGameStore.remove(gameTrackingKey(game))
        _state.update { it.copy(queuedGameKeys = next) }
    }

    fun clearQueuedGames() {
        val next = queuedGameStore.removeAll(state.value.queuedGameKeys)
        _state.update { it.copy(queuedGameKeys = next) }
    }

    fun dismissContinuePlaying(game: GameInfo) {
        val lastPlayed = game.recentPlaySortKey() ?: return
        val gameKey = gameTrackingKey(game)
        val dismissed = continuePlayingDismissalStore.dismiss(gameKey, lastPlayed)
        // A game can exist in both sources; clearing its old queue record prevents the same card
        // from jumping into the next rail immediately after the player dismisses it here.
        val queued = queuedGameStore.remove(gameKey)
        _state.update {
            it.copy(
                queuedGameKeys = queued,
                dismissedContinuePlaying = dismissed,
            )
        }
    }

    fun dismissContinuePlayingSection() {
        val snapshot = state.value
        val records = (snapshot.libraryGames + snapshot.games + snapshot.catalogResult.games)
            .distinctBy(::gameTrackingKey)
            .mapNotNull { game ->
                game.recentPlaySortKey()?.let { lastPlayed -> gameTrackingKey(game) to lastPlayed }
            }
        if (records.isEmpty()) return
        val dismissed = continuePlayingDismissalStore.dismissAll(records)
        val queued = queuedGameStore.removeAll(records.map { it.first })
        _state.update {
            it.copy(
                queuedGameKeys = queued,
                dismissedContinuePlaying = dismissed,
            )
        }
    }

    fun setDefaultGameVariant(gameId: String, variantId: String?) {
        settingsStore.update {
            val next = it.defaultGameVariantIds.toMutableMap()
            if (variantId.isNullOrBlank()) {
                next.remove(gameId)
            } else {
                next[gameId] = variantId
            }
            it.copy(defaultGameVariantIds = next)
        }
    }

    fun dismissMembershipNotice() {
        _state.update { it.copy(pendingMembershipNotice = null) }
    }

    fun dismissGfnMembershipActivation() {
        _state.update { it.copy(pendingGfnMembershipActivation = false) }
    }

    /** Launches anyway. The warning informs; it does not decide for the player. */
    fun continuePastMembershipNotice() {
        val pending = state.value.pendingMembershipNotice ?: return
        _state.update { it.copy(pendingMembershipNotice = null) }
        play(
            game = pending.game,
            streamingBaseUrlOverride = pending.streamingBaseUrlOverride,
            skipPrintedWaste = pending.skipPrintedWaste,
            skipStoreChoice = pending.skipStoreChoice,
            skipMembershipNotice = true,
        )
    }

    fun dismissStoreChoice() {
        _state.update { it.copy(pendingStoreChoiceGame = null) }
    }

    fun chooseStore(game: GameInfo) {
        if (partner != null || game.isPartnerGame) return play(game)
        val launchVariants = launchableGameVariants(game.variants)
        if (launchVariants.size > 1) {
            _state.update { it.copy(pendingStoreChoiceGame = game, selectedGame = null, error = null) }
        } else {
            play(game, skipStoreChoice = true)
        }
    }

    fun playVariant(game: GameInfo, variant: GameVariant) {
        _state.update { it.copy(pendingStoreChoiceGame = null) }
        play(game.withSelectedVariant(variant.id), skipStoreChoice = true)
    }

    fun play(
        game: GameInfo,
        streamingBaseUrlOverride: String? = null,
        skipPrintedWaste: Boolean = false,
        skipStoreChoice: Boolean = false,
        skipMembershipNotice: Boolean = false,
        skipBatteryOptimizationPrompt: Boolean = false,
        streamSettingsOverride: StreamSettings? = null,
    ) {
        if (game.isPartnerGame) {
            partnerFor(game)?.play(game, screenState.value.settings.stream)
            return
        }
        if (partner != null) return
        if (state.value.streamStatus == "stopping") return
        if (launchJob?.isActive == true || printedWasteLoadJob?.isActive == true) {
            recordDebugEvent("launch", "Ignored play request while another launch is active game=${game.title}")
            return
        }
        // Warn before launching rather than after: GFN accepts the session and then fails, or
        // silently downgrades, and from the player's side that is indistinguishable from a bug.
        if (!skipMembershipNotice) {
            val requirement = gameMembershipRequirement(
                game = game,
                subscriptionInfo = state.value.subscriptionInfo,
                fallbackMembershipTier = state.value.authSession?.user?.membershipTier,
            )
            if (requirement != null) {
                recordDebugEvent(
                    "launch",
                    "Membership gate game=${game.title} requires=${requirement.requiredPlanLabel} " +
                        "current=${requirement.currentPlanLabel}",
                )
                _state.update {
                    it.copy(
                        pendingMembershipNotice = PendingMembershipNotice(
                            game = game,
                            requirement = requirement,
                            streamingBaseUrlOverride = streamingBaseUrlOverride,
                            skipPrintedWaste = skipPrintedWaste,
                            skipStoreChoice = skipStoreChoice,
                        ),
                        selectedGame = null,
                        error = null,
                    )
                }
                return
            }
        }
        if (!skipStoreChoice) {
            val launchVariants = launchableGameVariants(game.variants)
            val defaultVariantId = state.value.settings.defaultGameVariantIds[game.id]
            val defaultVariant = launchVariants.firstOrNull { it.id == defaultVariantId }
            if (defaultVariant != null) {
                recordDebugEvent("launch", "Using default launcher ${gameStoreDisplayName(defaultVariant.store)} for ${game.title}")
                Toast.makeText(
                    getApplication(),
                    getApplication<Application>().getString(
                        R.string.store_selector_default_launch_notice,
                        gameStoreDisplayName(defaultVariant.store),
                    ),
                    Toast.LENGTH_SHORT,
                ).show()
                play(
                    game.withSelectedVariant(defaultVariant.id),
                    streamingBaseUrlOverride,
                    skipPrintedWaste,
                    skipStoreChoice = true,
                    skipMembershipNotice = true,
                )
                return
            }
            if (launchVariants.size > 1) {
                recordDebugEvent("launch", "Waiting for launcher choice game=${game.title} variants=${launchVariants.size}")
                _state.update { it.copy(pendingStoreChoiceGame = game, selectedGame = null, error = null) }
                return
            }
        }
        launchJob = viewModelScope.launch {
            val auth = state.value.authSession ?: run {
                recordDebugEvent("launch", "Play request ignored without an auth session game=${game.title}")
                return@launch
            }
            // Wait for active subscription fetch to finish so we have accurate membership info to allow resolutions
            activeSubscriptionJob?.join()
            val returnPage = state.value.page.takeUnless { it == AppPage.Stream } ?: state.value.streamReturnPage ?: AppPage.Home
            if (!skipPrintedWaste && streamingBaseUrlOverride == null && shouldUsePrintedWasteQueue(auth)) {
                recordDebugEvent("queue", "Opening PrintedWaste selector game=${game.title}")
                showPrintedWasteSelector(game)
                return@launch
            }
            val application = getApplication<Application>()
            val currentSettings = state.value.settings
            if (
                !skipBatteryOptimizationPrompt &&
                shouldPromptForBatteryOptimization(
                    deviceHasBattery = deviceHasBattery(application),
                    ignoringBatteryOptimizations = isIgnoringBatteryOptimizations(application),
                    promptDismissed = currentSettings.batteryOptimizationPromptDismissed,
                )
            ) {
                recordDebugEvent("launch", "Waiting for battery optimization choice game=${game.title}")
                _state.update {
                    it.copy(
                        pendingBatteryOptimizationLaunch = PendingBatteryOptimizationLaunch(
                            game = game,
                            streamingBaseUrlOverride = streamingBaseUrlOverride,
                            skipPrintedWaste = skipPrintedWaste,
                            skipStoreChoice = skipStoreChoice,
                            skipMembershipNotice = skipMembershipNotice,
                            streamSettingsOverride = streamSettingsOverride,
                        ),
                        selectedGame = null,
                        error = null,
                    )
                }
                return@launch
            }
            awaitDeviceCapabilityProbe()
            val requestedSettings = streamSettingsOverride ?: streamSettingsBeforeDeviceAdjustment()
            var settings = requestedSettings.adjustedForDevice(state.value.codecReport).validatedForHdrLaunch()
            prepareSessionReport(
                gameTitle = game.title,
                selectedSettings = state.value.settings.stream,
                eligibleSettings = requestedSettings,
                initialSettings = settings,
            )
            var baseUrl = auth.provider.streamingBaseForLaunch(state.value.settings.stream.region, streamingBaseUrlOverride)
            val manuallySelectedServer = auth.provider.supportsRegionSelection && manuallySelectedServerForReport(
                streamingBaseUrlOverride = streamingBaseUrlOverride,
                configuredRegion = requestedSettings.region,
            )
            pendingActiveSessionLaunch = null
            recordDebugEvent(
                "launch",
                "Starting launch game=${game.title} base=${hostForDebug(baseUrl)} settings=${settings.debugSummary()} override=${auth.provider.supportsRegionSelection && !streamingBaseUrlOverride.isNullOrBlank()}",
            )
            recordQueuedGame(game)
            _state.update {
                it.copy(
                    streamStatus = "queue",
                    launchPhase = "Resolving game",
                    streamGame = game,
                    manuallySelectedServerForReport = manuallySelectedServer,
                    activeStreamSettings = settings,
                    streamInputModeAtLaunch = null,
                    selectedGame = null,
                    page = AppPage.Stream,
                    streamReturnPage = returnPage,
                    streamLaunchMinimized = false,
                    error = null,
                    pendingGfnMembershipActivation = false,
                    queuePosition = null,
                    queueAdActiveId = null,
                    pendingStoreChoiceGame = null,
                    pendingPrintedWasteGame = null,
                    pendingLaunchRecovery = null,
                    activeSessionDecision = null,
                    printedWastePings = emptyMap(),
                    sessionReport = null,
                )
            }
            runCatching {
                val launchAuth = launchAuthSession(auth)
                val token = launchAuth.gfnRequestToken()
                val requestedVariantId = game.variants.getOrNull(game.selectedVariantIndex)?.id
                    ?: game.variants.firstOrNull()?.id
                var launchGame = game
                var selectedVariant = launchGame.variants.firstOrNull { it.id == requestedVariantId }
                    ?: launchGame.variants.getOrNull(launchGame.selectedVariantIndex)
                    ?: launchGame.variants.firstOrNull()
                _state.update { it.copy(launchPhase = "Refreshing game access") }
                runCatching {
                    catalogRepository.hydrateGameForLaunch(token, baseUrl, launchGame, selectedVariant)
                }.onSuccess { hydrated ->
                    launchGame = hydrated
                    selectedVariant = launchGame.variants.firstOrNull { it.id == requestedVariantId }
                        ?: launchGame.variants.getOrNull(launchGame.selectedVariantIndex)
                        ?: launchGame.variants.firstOrNull()
                }.onFailure { error ->
                    if (error is CancellationException) throw error
                    recordDebugEvent("launch", "Game access refresh failed; using cached metadata error=${error.debugMessage()}")
                }
                val route = resolveGfnLaunchRoute(
                    game = launchGame,
                    providerCode = auth.provider.code,
                    subscription = state.value.subscriptionInfo,
                    defaultBaseUrl = baseUrl,
                    regions = state.value.regions,
                    refreshRegions = {
                        withContext(Dispatchers.IO) {
                            serverInfoRepository.regions(token, auth.provider.streamingServiceUrl)
                        }
                    },
                )
                baseUrl = route.baseUrl
                if (route.storageRegion != null) {
                    recordDebugEvent(
                        "launch",
                        "Using persistent storage region=${route.storageRegion} base=${hostForDebug(baseUrl)} game=${launchGame.title}",
                    )
                    _state.update { it.copy(manuallySelectedServerForReport = false) }
                }
                if (shouldMarkVariantOwnedBeforeLaunch(selectedVariant)) {
                    val unownedVariant = checkNotNull(selectedVariant)
                    _state.update { it.copy(launchPhase = "Marking game as owned") }
                    catalogRepository.addOwnedVariant(token, unownedVariant.id)
                    launchGame = launchGame.withManuallyOwnedVariant(unownedVariant.id)
                    selectedVariant = launchGame.variants.firstOrNull { it.id == unownedVariant.id }
                    recordDebugEvent("launch", "Marked variant as owned in GFN library variant=${unownedVariant.id}")
                }
                val accountLinked = shouldSendAccountLinked(launchGame, selectedVariant)
                _state.update { it.copy(launchPhase = "Resolving game", streamGame = launchGame) }
                val candidateId = selectedVariant?.id ?: launchGame.launchAppId ?: launchGame.uuid ?: launchGame.id
                val launchAppId = candidateId.takeIf { it.all(Char::isDigit) }
                    ?: launchGame.launchAppId?.takeIf { it.all(Char::isDigit) }
                    ?: catalogRepository.resolveLaunchAppId(token, candidateId, baseUrl)
                    ?: error("Could not resolve numeric appId for ${launchGame.title}")
                recordDebugEvent("launch", "Resolved appId=$launchAppId candidate=$candidateId game=${launchGame.title}")

                _state.update { it.copy(launchPhase = "Checking active sessions") }
                val active = sessionRepository.getActiveSessions(token, baseUrl, settings)
                recordDebugEvent("queue", "Active sessions checked count=${active.size} ${active.joinToString(limit = 4) { it.debugSummary() }}")
                val numericLaunchAppId = launchAppId.toIntOrNull()
                val activeConflict = activeSessionLaunchConflict(active, numericLaunchAppId, settings)
                if (activeConflict != null) {
                    pendingActiveSessionLaunch = PendingActiveSessionLaunch(
                        game = launchGame,
                        launchAppId = launchAppId,
                        baseUrl = baseUrl,
                        settings = settings,
                        requestedSettings = requestedSettings,
                        accountLinked = accountLinked,
                        activeSession = activeConflict,
                        returnPage = returnPage,
                    )
                    recordDebugEvent("queue", "Active session decision required ${activeConflict.debugSummary()} requestedApp=$launchAppId")
                    _state.update {
                        it.copy(
                            activeSession = activeConflict,
                            activeSessionDecision = ActiveSessionDecision(
                                activeSession = activeConflict,
                                requestedGameTitle = launchGame.title,
                            ),
                            streamSession = null,
                            launchPhase = "Active session found",
                            queuePosition = activeConflict.queuePosition,
                            queueAdActiveId = null,
                        )
                    }
                    return@runCatching null
                }
                settings = prepareNewSessionInput(launchGame, settings)
                _state.update { it.copy(launchPhase = "Creating session") }
                val created = sessionRepository.createSession(
                    token = token,
                    streamingBaseUrl = baseUrl,
                    appId = launchAppId,
                    internalTitle = launchGame.title,
                    zone = "prod",
                    settings = settings,
                    accountLinked = accountLinked,
                    appLaunchMode = appLaunchModeFor(launchGame, settings),
                    dlssOverrides = dlssRequestFor(auth),
                )
                recordDebugEvent("queue", "Created session ${created.debugSummary()}")
                pollUntilReady(launchAuth, created, settings)
            }.onSuccess { readySession ->
                if (readySession == null) return@onSuccess
                markSessionReadyForNativeStream(readySession, settings)
            }.onFailure { error ->
                if (error is CancellationException) return@onFailure
                recordDebugEvent("launch", "Launch failed game=${game.title} error=${error.debugMessage()}")
                val failureReturnPage = state.value.streamReturnPage ?: AppPage.Home
                val normalizedError = normalizeLaunchError(error, game.title)
                val recovery = if (shouldOfferLowerSettingsRetry(error, settings)) {
                    PendingLaunchRecovery(
                        game = game,
                        streamingBaseUrlOverride = baseUrl,
                        lowerSettings = settings.loweredSessionLaunchProfile(),
                        errorMessage = normalizedError,
                    )
                } else {
                    null
                }
                _state.update {
                    it.copy(
                        error = normalizedError,
                        pendingGfnMembershipActivation = isMissingGfnPlanError(error),
                        pendingLaunchRecovery = recovery,
                        streamStatus = "idle",
                        activeStreamSettings = null,
                        streamReturnPage = null,
                        launchPhase = "",
                        streamLaunchMinimized = false,
                        queuePosition = null,
                        queueAdActiveId = null,
                        pendingStoreChoiceGame = null,
                        activeSessionDecision = null,
                        page = failureReturnPage,
                    )
                }
            }
        }
    }

    fun dismissBatteryOptimizationPrompt() {
        _state.update { it.copy(pendingBatteryOptimizationLaunch = null) }
    }

    fun continueWithoutBatteryOptimization() {
        val pending = state.value.pendingBatteryOptimizationLaunch ?: return
        settingsStore.update { it.copy(batteryOptimizationPromptDismissed = true) }
        _state.update { it.copy(pendingBatteryOptimizationLaunch = null) }
        play(
            game = pending.game,
            streamingBaseUrlOverride = pending.streamingBaseUrlOverride,
            skipPrintedWaste = pending.skipPrintedWaste,
            skipStoreChoice = pending.skipStoreChoice,
            skipMembershipNotice = pending.skipMembershipNotice,
            skipBatteryOptimizationPrompt = true,
            streamSettingsOverride = pending.streamSettingsOverride,
        )
    }

    fun dismissLaunchRecovery() {
        _state.update { it.copy(pendingLaunchRecovery = null) }
    }

    fun retryLaunchWithLowerSettings() {
        val pending = state.value.pendingLaunchRecovery ?: return
        _state.update { it.copy(pendingLaunchRecovery = null, error = null) }
        play(
            game = pending.game,
            streamingBaseUrlOverride = pending.streamingBaseUrlOverride,
            skipPrintedWaste = true,
            skipStoreChoice = true,
            skipMembershipNotice = true,
            skipBatteryOptimizationPrompt = true,
            streamSettingsOverride = pending.lowerSettings,
        )
    }

    private fun recordQueuedGame(game: GameInfo) {
        val gameKey = gameTrackingKey(game)
        val next = queuedGameStore.record(gameKey)
        val dismissed = continuePlayingDismissalStore.restore(gameKey)
        _state.update {
            it.copy(
                queuedGameKeys = next,
                dismissedContinuePlaying = dismissed,
            )
        }
    }

    private fun StreamSettings.forReadySession(session: SessionInfo): StreamSettings {
        val mode = state.value.streamInputModeAtLaunch
        val settings = (if (mode != null) forStreamInputMode(mode) else this).forNegotiatedHdr(session)
        if (hdrEnabled && !settings.hdrEnabled) recordDebugEvent("stream", "HDR unavailable for this session, using SDR")
        return settings
    }

    private fun markSessionReadyForNativeStream(readySession: SessionInfo, requested: StreamSettings) {
        val settings = requested.forReadySession(readySession)
        val anchoredSession = readySession.withSessionTimerAnchor()
        if (streamReportLaunchProfile == null) {
            prepareSessionReport(
                gameTitle = state.value.streamGame?.title.orEmpty(),
                selectedSettings = state.value.settings.stream,
                eligibleSettings = settings,
                initialSettings = settings,
            )
        }
        recordDebugEvent("stream", "Session ready for native stream ${anchoredSession.debugSummary()}")
        _state.update {
            it.copy(
                streamSession = anchoredSession,
                activeStreamSettings = settings,
                streamStatus = "connecting",
                launchPhase = "Connecting stream",
                streamLaunchMinimized = false,
                queuePosition = null,
                queueAdActiveId = null,
                activeSessionDecision = null,
                page = AppPage.Stream,
            )
        }
    }

    private fun prepareSessionReport(
        gameTitle: String,
        selectedSettings: StreamSettings,
        eligibleSettings: StreamSettings,
        initialSettings: StreamSettings,
        resumedSession: Boolean = false,
    ) {
        streamSessionRecoveryTracker.reset()
        lastLoggedStreamMode = null
        runtimeResolutionRefreshKeys.clear()
        _state.update { it.copy(resumedStreamSession = resumedSession, streamVideoRecoveryReason = null) }
        if (!sessionReportFinalizedForStop && diagnosticStreamHistory.capture().samples.isNotEmpty()) {
            retainMeasuredStream(streamSessionReportAccumulator?.finish(System.currentTimeMillis()))
        }
        lastDiagnosticSessionReport = null
        lastDiagnosticSession = null
        latestStreamRuntimeStats = null
        diagnosticStreamHistory.clear()
        streamReportLaunchProfile = StreamReportLaunchProfile(
            gameTitle = gameTitle,
            selectedSettings = selectedSettings,
            eligibleSettings = eligibleSettings,
            initialSettings = initialSettings,
            resumedSession = resumedSession,
        )
        recordDebugEvent(
            "launch",
            "Launch profile requested=${eligibleSettings.debugSummary()} initial=${initialSettings.debugSummary()} " +
                "resumed=$resumedSession",
        )
        streamSessionReportAccumulator = null
        streamRuntimeDiagnosticsSampler.reset()
        sessionReportFinalizedForStop = false
    }

    private fun ensureSessionReportAccumulator(nowMs: Long = System.currentTimeMillis()) {
        if (sessionReportFinalizedForStop || streamSessionReportAccumulator != null) return
        val snapshot = state.value
        if (snapshot.streamSession == null || snapshot.streamStatus !in setOf("connecting", "streaming")) return
        val initialSettings = snapshot.activeStreamSettings ?: return
        val profile = streamReportLaunchProfile ?: StreamReportLaunchProfile(
            gameTitle = snapshot.streamGame?.title.orEmpty(),
            selectedSettings = snapshot.settings.stream,
            eligibleSettings = initialSettings,
            initialSettings = initialSettings,
            resumedSession = snapshot.resumedStreamSession,
        ).also { streamReportLaunchProfile = it }
        streamSessionReportAccumulator = StreamSessionReportAccumulator(profile, startedAtMs = nowMs)
        streamRuntimeDiagnosticsSampler.reset()
    }

    private fun finishSessionReport(nowMs: Long = System.currentTimeMillis()): SessionReport? {
        if (sessionReportFinalizedForStop) return null
        sessionReportFinalizedForStop = true
        lastDiagnosticSession = state.value.streamSession ?: lastDiagnosticSession
        val report = streamSessionReportAccumulator?.finish(nowMs)
        lastDiagnosticSessionReport = report
        retainMeasuredStream(report, nowMs)
        if (report != null) {
            recordDebugEvent(
                "stream",
                "Session report score=${report.score} samples=${report.sampleCount} " +
                    "ping=${report.averagePingMs ?: -1} loss=${report.packetLossPct ?: -1.0} " +
                    "bitrate=${report.averageBitrateKbps ?: -1}",
            )
        }
        streamSessionReportAccumulator = null
        streamReportLaunchProfile = null
        streamRuntimeDiagnosticsSampler.reset()
        return report
    }

    private fun retainMeasuredStream(report: SessionReport?, capturedAtMs: Long = System.currentTimeMillis()) {
        val history = diagnosticStreamHistory.capture()
        if (history.samples.isEmpty()) return
        val snapshot = state.value
        val anchor = DiagnosticTimeAnchor(capturedAtMs, SystemClock.elapsedRealtime())
        val game = snapshot.streamGame?.title ?: report?.gameTitle ?: streamReportLaunchProfile?.gameTitle
        val session = snapshot.streamSession ?: lastDiagnosticSession
        val settings = snapshot.activeStreamSettings ?: streamReportLaunchProfile?.initialSettings
        val input = NativeInputDiagnostics.capture()
        val retained = lazy {
            buildJsonObject {
                put("capturedAt", diagnosticTimestamp(capturedAtMs))
                put("capturedAtEpochMs", capturedAtMs)
                put("lastSampleCapturedAtEpochMs", history.samples.last().capturedAtEpochMs)
                put("game", game)
                session?.let { put("session", OpenNowJson.encodeToJsonElement(it)) }
                settings?.let { put("settings", OpenNowJson.encodeToJsonElement(it)) }
                put("samples", OpenNowJson.encodeToJsonElement(history.samples))
                put("totalSamples", history.totalSamples)
                put("evictedSamples", history.evictedSamples)
                report?.let { put("sessionReport", OpenNowJson.encodeToJsonElement(it)) }
                put("input", input.toJson(anchor))
            }
        }
        lastCompletedStreamDiagnostics = retained
        viewModelScope.launch(Dispatchers.IO) {
            openNowApplication.awaitDiagnosticsReady()
            runCatching { diagnosticHistoryStore.saveLastStream(capturedAtMs, retained.value) }
                .onFailure { error -> Log.w(OPENNOW_DEBUG_LOG_TAG, "Could not retain last stream diagnostics", error) }
        }
    }

    fun stopStream(origin: StreamStopOrigin) {
        partner?.let { return it.stop() }
        val beforeStop = state.value
        if (beforeStop.streamStatus == "stopping") return
        streamSessionRecoveryTracker.reset()
        nvstAttachmentResumeGate.reset()
        val completedSessionReport = finishSessionReport()
        val shouldShowCompletedSessionReport = beforeStop.settings.showSessionReportAfterStream
        recordDebugEvent(
            "stream",
            "Stop requested origin=$origin status=${beforeStop.streamStatus} session=${beforeStop.streamSession?.shortDebugId().orEmpty()} game=${beforeStop.streamGame?.title.orEmpty()} recoveryJobActive=${launchJob?.isActive == true}",
        )
        launchJob?.cancel()
        launchJob = null
        if (beforeStop.pendingPrintedWasteGame != null) dismissPrintedWasteSelector()
        pendingActiveSessionLaunch = null
        // Stop local retries before awaiting CloudMatch's DELETE response. The cloud session
        // remains available to the request below, but is no longer eligible for attachment.
        _state.update { it.copy(streamStatus = "stopping", launchPhase = "Ending session") }
        viewModelScope.launch {
            val auth = state.value.authSession
            val snapshot = state.value
            val returnPage = snapshot.streamReturnPage ?: AppPage.Home
            val session = beforeStop.sessionForStop()
            val streamSettings = snapshot.activeStreamSettings ?: effectiveStreamSettings()
            if (auth != null && session != null) {
                recordDebugEvent("stream", "Cloud stop request started origin=$origin session=${session.shortDebugId()}")
                runCatching { sessionRepository.stopSession(auth.tokens.idToken ?: auth.tokens.accessToken, session, streamSettings) }
                    .onSuccess {
                        sessionTimerAnchorStore.clear(session.sessionId)
                        recordDebugEvent("stream", "Stopped cloud session ${session.shortDebugId()}")
                    }
                    .onFailure { error -> recordDebugEvent("stream", "Failed to stop cloud session ${session.shortDebugId()} error=${error.debugMessage()}") }
            } else if (auth != null) {
                val token = auth.tokens.idToken ?: auth.tokens.accessToken
                val active = snapshot.activeSession
                    ?: runCatching {
                        sessionRepository.getActiveSessions(token, effectiveStreamingBaseUrl(auth), streamSettings)
                            .firstOrNull { it.status in setOf(1, 2, 3) }
                    }.getOrNull()
                if (active != null) {
                    recordDebugEvent("stream", "Cloud stop request started origin=$origin activeSession=${active.shortDebugId()}")
                    runCatching { sessionRepository.stopActiveSession(token, active, streamSettings) }
                        .onSuccess {
                            sessionTimerAnchorStore.clear(active.sessionId)
                            recordDebugEvent("stream", "Stopped active session ${active.shortDebugId()}")
                        }
                        .onFailure { error -> recordDebugEvent("stream", "Failed to stop active session ${active.shortDebugId()} error=${error.debugMessage()}") }
                } else {
                    recordDebugEvent("stream", "No cloud session found to stop")
                }
            }
            _state.update {
                it.copy(
                    streamSession = null,
                    recoveringSession = null,
                    activeSession = null,
                    activeStreamSettings = null,
                    streamInputModeAtLaunch = null,
                    streamGame = null,
                    streamStatus = "idle",
                    streamLaunchMinimized = false,
                    streamReturnPage = null,
                    launchPhase = "",
                    queuePosition = null,
                    queueAdActiveId = null,
                    pendingStoreChoiceGame = null,
                    activeSessionDecision = null,
                    page = returnPage,
                    sessionReport = if (shouldShowCompletedSessionReport) {
                        completedSessionReport ?: it.sessionReport
                    } else {
                        null
                    },
                )
            }
            refreshActiveSession()
            if (auth != null && session != null && state.value.authSession.isSameAuthAccount(auth)) {
                refreshSubscription(auth)
            }
            recordDebugEvent("stream", "Stream state reset returnPage=$returnPage")
        }
    }

    fun refreshPrintedWasteQueues() {
        val game = state.value.pendingPrintedWasteGame ?: return
        if (printedWasteLoadJob?.isActive == true) return
        startPrintedWasteQueueLoad(game)
    }

    fun minimizeStreamLaunch() {
        partner?.let { return it.setLaunchMinimized(true) }
        recordDebugEvent("queue", "Minimize launch requested status=${state.value.streamStatus} phase=${state.value.launchPhase}")
        _state.update { current ->
            if (!canMinimizeStreamLaunch(current.streamStatus, current.streamSession?.isReadyForStream() == true)) {
                current
            } else {
                current.copy(streamLaunchMinimized = true, page = current.streamReturnPage ?: AppPage.Home)
            }
        }
    }

    fun restoreStreamLaunch() {
        partner?.let { return it.setLaunchMinimized(false) }
        recordDebugEvent("queue", "Restore launch requested status=${state.value.streamStatus} phase=${state.value.launchPhase}")
        _state.update { current ->
            if (current.streamStatus == "idle") current else current.copy(streamLaunchMinimized = false, page = AppPage.Stream)
        }
    }

    fun dismissActiveSessionDecision() {
        val pending = pendingActiveSessionLaunch
        recordDebugEvent("queue", "Active session decision dismissed session=${pending?.activeSession?.shortDebugId().orEmpty()}")
        pendingActiveSessionLaunch = null
        val returnPage = pending?.returnPage ?: state.value.streamReturnPage ?: AppPage.Home
        _state.update {
            it.copy(
                streamStatus = "idle",
                activeStreamSettings = null,
                streamInputModeAtLaunch = null,
                streamGame = null,
                streamSession = null,
                activeSessionDecision = null,
                streamReturnPage = null,
                launchPhase = "",
                streamLaunchMinimized = false,
                queuePosition = null,
                queueAdActiveId = null,
                page = returnPage,
            )
        }
    }

    fun terminateActiveSessionAndStartNew() {
        if (launchJob?.isActive == true) {
            recordDebugEvent("queue", "Ignored replace active session request while another launch is active")
            return
        }
        val pending = pendingActiveSessionLaunch ?: run {
            recordDebugEvent("queue", "Replace active session ignored without pending launch")
            return
        }
        pendingActiveSessionLaunch = null
        recordDebugEvent("queue", "Replace active session requested active=${pending.activeSession.debugSummary()} game=${pending.game.title}")
        launchJob = viewModelScope.launch {
            val auth = state.value.authSession ?: run {
                recordDebugEvent("queue", "Replace active session ignored without an auth session")
                return@launch
            }
            _state.update {
                it.copy(
                    streamStatus = "queue",
                    launchPhase = "Ending active session",
                    activeSession = pending.activeSession,
                    activeSessionDecision = null,
                    streamSession = null,
                    streamGame = pending.game,
                    activeStreamSettings = pending.settings,
                    page = AppPage.Stream,
                    streamReturnPage = pending.returnPage,
                    streamLaunchMinimized = false,
                    error = null,
                    pendingGfnMembershipActivation = false,
                    queuePosition = null,
                    queueAdActiveId = null,
                    sessionReport = null,
                )
            }
            var settings = pending.settings
            runCatching {
                val launchAuth = launchAuthSession(auth)
                val token = launchAuth.gfnRequestToken()
                settings = prepareNewSessionInput(pending.game, settings)
                val appLaunchMode = appLaunchModeFor(pending.game, settings)
                runCatching { sessionRepository.stopActiveSession(token, pending.activeSession, pending.settings) }
                    .onSuccess {
                        sessionTimerAnchorStore.clear(pending.activeSession.sessionId)
                        recordDebugEvent("queue", "Stopped active session before new launch ${pending.activeSession.shortDebugId()}")
                    }
                    .onFailure { error -> recordDebugEvent("queue", "Failed to stop active session before new launch ${pending.activeSession.shortDebugId()} error=${error.debugMessage()}") }
                _state.update { it.copy(activeSession = null, launchPhase = "Creating session") }
                val created = sessionRepository.createSession(
                    token = token,
                    streamingBaseUrl = auth.provider.streamingBaseForLaunch(pending.baseUrl),
                    appId = pending.launchAppId,
                    internalTitle = pending.game.title,
                    zone = "prod",
                    settings = settings,
                    accountLinked = pending.accountLinked,
                    appLaunchMode = appLaunchMode,
                    dlssOverrides = dlssRequestFor(auth),
                )
                recordDebugEvent("queue", "Created replacement session ${created.debugSummary()}")
                pollUntilReady(launchAuth, created, settings)
            }.onSuccess { readySession ->
                markSessionReadyForNativeStream(readySession, settings)
            }.onFailure { error ->
                if (error is CancellationException) return@onFailure
                recordDebugEvent("launch", "Replace active session launch failed game=${pending.game.title} error=${error.debugMessage()}")
                val returnPage = state.value.streamReturnPage ?: pending.returnPage
                val normalizedError = normalizeLaunchError(error, pending.game.title)
                val recovery = if (shouldOfferLowerSettingsRetry(error, settings)) {
                    PendingLaunchRecovery(
                        game = pending.game,
                        streamingBaseUrlOverride = pending.baseUrl,
                        lowerSettings = settings.loweredSessionLaunchProfile(),
                        errorMessage = normalizedError,
                    )
                } else {
                    null
                }
                _state.update {
                    it.copy(
                        error = normalizedError,
                        pendingGfnMembershipActivation = isMissingGfnPlanError(error),
                        pendingLaunchRecovery = recovery,
                        streamStatus = "idle",
                        activeStreamSettings = null,
                        streamReturnPage = null,
                        activeSessionDecision = null,
                        launchPhase = "",
                        streamLaunchMinimized = false,
                        queuePosition = null,
                        queueAdActiveId = null,
                        pendingStoreChoiceGame = null,
                        page = returnPage,
                    )
                }
            }
        }
    }

    fun resumeActiveSession() {
        partner?.let { return it.resume(screenState.value.settings.stream) }
        if (state.value.streamStatus == "stopping") return
        if (launchJob?.isActive == true) {
            recordDebugEvent("queue", "Ignored resume request while another launch is active")
            return
        }
        pendingActiveSessionLaunch?.let { pending ->
            resumePendingActiveSession(pending)
            return
        }
        recordDebugEvent("queue", "Resume active session requested cached=${state.value.activeSession?.debugSummary().orEmpty()}")
        launchJob = viewModelScope.launch {
            val auth = state.value.authSession ?: run {
                recordDebugEvent("queue", "Resume ignored without an auth session")
                return@launch
            }
            val settings = streamSettingsBeforeDeviceAdjustment().adjustedForDevice(state.value.codecReport)
            val baseUrl = effectiveStreamingBaseUrl(auth)
            val cachedActive = state.value.activeSession
            val returnPage = state.value.page.takeUnless { it == AppPage.Stream } ?: state.value.streamReturnPage ?: AppPage.Home
            _state.update {
                it.copy(
                    streamStatus = "queue",
                    launchPhase = "Checking active sessions",
                    activeStreamSettings = settings,
                    page = AppPage.Stream,
                    streamReturnPage = returnPage,
                    streamLaunchMinimized = false,
                    selectedGame = null,
                    pendingStoreChoiceGame = null,
                    pendingPrintedWasteGame = null,
                    activeSessionDecision = null,
                    error = null,
                    pendingGfnMembershipActivation = false,
                    queuePosition = null,
                    queueAdActiveId = null,
                    sessionReport = null,
                )
            }
            runCatching {
                val launchAuth = launchAuthSession(auth)
                val token = launchAuth.gfnRequestToken()
                val active = cachedActive ?: sessionRepository.getActiveSessions(token, baseUrl, settings)
                    .let { activeSessionLaunchConflict(it, launchAppId = null, settings = settings) }
                    ?: error("No active cloud session was found. Start a game to create a new one.")
                val resumeSettings = resumeSettingsForActiveSession(active, settings)
                prepareSessionReport(
                    gameTitle = gameForActiveSession(active)?.title.orEmpty(),
                    selectedSettings = state.value.settings.stream,
                    eligibleSettings = streamSettingsBeforeDeviceAdjustment(),
                    initialSettings = resumeSettings,
                    resumedSession = true,
                )
                recordDebugEvent("queue", "Resume found active ${active.debugSummary()} base=${hostForDebug(baseUrl)} settings=${resumeSettings.debugSummary()}")
                val matchingGame = gameForActiveSession(active)
                _state.update {
                    it.copy(
                        activeSession = active,
                        streamGame = matchingGame,
                        streamSession = active.toPendingSession(zone = "prod"),
                        activeStreamSettings = resumeSettings,
                        launchPhase = if (active.isReadyForClaim()) "Resuming session" else loadingPhaseFor(active.toPendingSession(zone = "prod")),
                    )
                }
                resumeKnownActiveSession(launchAuth, active, resumeSettings, baseUrl)
            }.onSuccess { readySession ->
                recordDebugEvent("stream", "Resume ready for native stream ${readySession.debugSummary()}")
                markSessionReadyForNativeStream(readySession, state.value.activeStreamSettings ?: settings)
            }.onFailure { error ->
                if (error is CancellationException) return@onFailure
                recordDebugEvent("queue", "Resume failed error=${error.debugMessage()}")
                val failureReturnPage = state.value.streamReturnPage ?: AppPage.Home
                val normalizedError = normalizeLaunchError(error, state.value.streamGame?.title)
                val forgetActiveSession = shouldForgetActiveSessionAfterResumeFailure(error)
                _state.update {
                    it.copy(
                        error = normalizedError,
                        activeSession = if (forgetActiveSession) null else it.activeSession,
                        streamSession = if (forgetActiveSession) null else it.streamSession,
                        pendingGfnMembershipActivation = isMissingGfnPlanError(error),
                        streamStatus = "idle",
                        activeStreamSettings = null,
                        streamReturnPage = null,
                        launchPhase = "",
                        streamLaunchMinimized = false,
                        queuePosition = null,
                        queueAdActiveId = null,
                        pendingStoreChoiceGame = null,
                        pendingPrintedWasteGame = null,
                        activeSessionDecision = null,
                        page = failureReturnPage,
                    )
                }
            }
        }
    }

    private fun resumePendingActiveSession(pending: PendingActiveSessionLaunch) {
        pendingActiveSessionLaunch = null
        recordDebugEvent("queue", "Resume pending active session requested active=${pending.activeSession.debugSummary()} requestedGame=${pending.game.title}")
        launchJob = viewModelScope.launch {
            val auth = state.value.authSession ?: run {
                recordDebugEvent("queue", "Pending resume ignored without an auth session")
                return@launch
            }
            val resumeSettings = resumeSettingsForActiveSession(pending.activeSession, pending.settings)
            val pendingSession = pending.activeSession.toPendingSession(zone = "prod")
            prepareSessionReport(
                gameTitle = gameForActiveSession(pending.activeSession)?.title ?: pending.game.title,
                selectedSettings = state.value.settings.stream,
                eligibleSettings = pending.requestedSettings,
                initialSettings = resumeSettings,
                resumedSession = true,
            )
            _state.update {
                it.copy(
                    streamStatus = "queue",
                    launchPhase = if (pending.activeSession.isReadyForClaim()) "Resuming session" else loadingPhaseFor(pendingSession),
                    activeSession = pending.activeSession,
                    activeSessionDecision = null,
                    streamSession = pendingSession,
                    streamGame = gameForActiveSession(pending.activeSession) ?: pending.game.takeIf { pending.activeSession.appId == pending.launchAppId.toIntOrNull() },
                    activeStreamSettings = resumeSettings,
                    page = AppPage.Stream,
                    streamReturnPage = pending.returnPage,
                    streamLaunchMinimized = false,
                    error = null,
                    pendingGfnMembershipActivation = false,
                    queuePosition = queueDisplayPosition(pendingSession),
                    queueAdActiveId = null,
                    sessionReport = null,
                )
            }
            runCatching {
                resumeKnownActiveSession(launchAuthSession(auth), pending.activeSession, resumeSettings, pending.baseUrl)
            }.onSuccess { readySession ->
                recordDebugEvent("stream", "Pending resume ready for native stream ${readySession.debugSummary()}")
                markSessionReadyForNativeStream(readySession, resumeSettings)
            }.onFailure { error ->
                if (error is CancellationException) return@onFailure
                recordDebugEvent("queue", "Pending resume failed error=${error.debugMessage()}")
                val normalizedError = normalizeLaunchError(error, pending.game.title)
                val forgetActiveSession = shouldForgetActiveSessionAfterResumeFailure(error)
                _state.update {
                    it.copy(
                        error = normalizedError,
                        activeSession = if (forgetActiveSession) null else it.activeSession,
                        streamSession = if (forgetActiveSession) null else it.streamSession,
                        pendingGfnMembershipActivation = isMissingGfnPlanError(error),
                        streamStatus = "idle",
                        activeStreamSettings = null,
                        streamReturnPage = null,
                        activeSessionDecision = null,
                        launchPhase = "",
                        streamLaunchMinimized = false,
                        queuePosition = null,
                        queueAdActiveId = null,
                        pendingStoreChoiceGame = null,
                        pendingPrintedWasteGame = null,
                        page = pending.returnPage,
                    )
                }
            }
        }
    }

    fun launchWithPrintedWaste(zoneUrl: String?) {
        val snapshot = state.value
        val game = snapshot.pendingPrintedWasteGame ?: return
        if (zoneUrl != null) {
            val options = snapshot.printedWasteOptions()
            if (options.none { it.routingUrl == zoneUrl }) {
                if (options.none { it.routingUrl != null }) useDefaultForPrintedWasteMaintenance()
                else refreshPrintedWasteQueues()
                return
            }
        }
        printedWasteLoadJob?.cancel()
        recordDebugEvent("queue", "PrintedWaste selection game=${game.title} zone=${hostForDebug(zoneUrl)} auto=${zoneUrl == null}")
        launchJob?.cancel()
        launchJob = null
        _state.update {
            it.copy(
                pendingPrintedWasteGame = null,
                printedWasteLoading = false,
            )
        }
        play(game, streamingBaseUrlOverride = zoneUrl, skipPrintedWaste = true, skipStoreChoice = true)
    }

    internal fun onPrintedWasteOptionsExpired(game: GameInfo) {
        val snapshot = state.value
        if (snapshot.pendingPrintedWasteGame !== game || snapshot.printedWasteLoading) return
        if (snapshot.printedWasteOptions().none { it.routingUrl != null }) useDefaultForPrintedWasteMaintenance()
    }

    private fun OpenNowUiState.printedWasteOptions() = printedWasteZoneOptions(
        printedWasteQueue, printedWasteMapping, regions, printedWastePings, printedWasteQueue?.nowEpochMs() ?: 0L,
    )

    private fun useDefaultForPrintedWasteMaintenance() {
        recordDebugEvent("queue", "PrintedWaste has no selectable servers, using default routing")
        Toast.makeText(getApplication(), R.string.catalog_queue_maintenance, Toast.LENGTH_LONG).show()
        launchWithPrintedWaste(null)
    }

    private fun dlssRequestFor(auth: AuthSession): JsonObject? {
        val snapshot = state.value
        if (!snapshot.authSession.isSameAuthAccount(auth)) return null
        return snapshot.settings.dlssOverrides.sessionRequest(snapshot.subscriptionInfo?.availableDlssOverrides(auth.user.membershipTier))
    }

    private fun effectiveStreamSettings(): StreamSettings {
        return streamSettingsBeforeDeviceAdjustment().adjustedForDevice(state.value.codecReport)
            .withHdrDeviceSupport(getApplication())
    }

    private suspend fun StreamSettings.validatedForHdrLaunch(): StreamSettings {
        if (!hdrEnabled) return this
        val snapshot = state.value
        if (!snapshot.settings.nerdMode || !snapshot.settings.stream.hdrEnabled ||
            !hasHdrStreamingPlan(snapshot.subscriptionInfo, snapshot.authSession?.user?.membershipTier)
        ) return withoutHdrTransport()
        return withContext(Dispatchers.Default) { withHdrDeviceSupport(getApplication()) }
    }

    private suspend fun resumeSettingsForActiveSession(active: ActiveSessionInfo, requested: StreamSettings): StreamSettings {
        val resolution = active.resolution?.takeIf { parseResolutionPixelsOrNull(it) != null }
        return requested
            .let { settings ->
                if (resolution == null) {
                    settings
                } else {
                    settings.copy(
                        resolution = resolution,
                        aspectRatio = streamAspectRatioForResolution(resolution) ?: settings.aspectRatio,
                    )
                }
            }
            .let { settings -> active.fps?.takeIf { it > 0 }?.let { settings.copy(fps = it) } ?: settings }
            .withCodecColorCompatibility()
            .validatedForHdrLaunch()
    }

    private fun gameForActiveSession(active: ActiveSessionInfo): GameInfo? =
        (state.value.games + state.value.libraryGames)
            .firstOrNull { game ->
                game.launchAppId == active.appId.toString() ||
                    game.variants.any { variant -> variant.id == active.appId.toString() }
            }

    private fun streamSettingsBeforeDeviceAdjustment(): StreamSettings {
        val snapshot = state.value
        return snapshot.settings.stream.eligibleForAndroidLaunch(
            subscriptionInfo = snapshot.subscriptionInfo,
            fallbackMembershipTier = snapshot.authSession?.user?.membershipTier,
            androidTvProfile = androidTvProfile,
        )
    }

    internal fun requestedStreamSettingsForActiveSession(transportSettings: StreamSettings): StreamSettings =
        streamReportLaunchProfile?.eligibleSettings ?: transportSettings

    private suspend fun resolveFallbackLaunchAppId(
        token: String,
        game: GameInfo?,
        active: ActiveSessionInfo?,
        baseUrl: String,
    ): String {
        if (game == null) {
            return active?.appId?.takeIf { it > 0 }?.toString()
                ?: error("Could not resolve appId for safe H264 retry.")
        }
        val selectedVariant = game.variants.getOrNull(game.selectedVariantIndex) ?: game.variants.firstOrNull()
        val candidateId = selectedVariant?.id ?: game.launchAppId ?: game.uuid ?: game.id
        return candidateId.takeIf { it.all(Char::isDigit) }
            ?: game.launchAppId?.takeIf { it.all(Char::isDigit) }
            ?: active?.appId?.takeIf { it > 0 }?.toString()
            ?: catalogRepository.resolveLaunchAppId(token, candidateId, baseUrl)
            ?: error("Could not resolve numeric appId for ${game.title}")
    }

    private fun String.isLikelyDirectServerUrl(): Boolean {
        return isLikelyDirectSessionServerUrl(this)
    }

    fun dismissPrintedWasteSelector() {
        printedWasteLoadJob?.cancel()
        _state.update {
            it.copy(
                pendingPrintedWasteGame = null,
                printedWasteLoading = false,
            )
        }
    }

    fun reportQueueAd(
        adId: String,
        action: String,
        watchedTimeInMs: Long? = null,
        pausedTimeInMs: Long? = null,
        cancelReason: String? = null,
        errorInfo: String? = null,
    ) {
        viewModelScope.launch {
            val auth = state.value.authSession ?: run {
                recordDebugEvent("ad", "Ignoring ad report without auth ad=${shortDebugId(adId)} action=$action")
                return@launch
            }
            val session = state.value.streamSession ?: run {
                recordDebugEvent("ad", "Ignoring ad report without session ad=${shortDebugId(adId)} action=$action")
                return@launch
            }
            val normalizedAction = action.lowercase()
            val isTerminalAction = normalizedAction == "finish" || normalizedAction == "cancel"
            recordDebugEvent(
                "ad",
                "Report action=$normalizedAction ad=${shortDebugId(adId)} session=${session.shortDebugId()} watched=${watchedTimeInMs ?: 0} reason=${cancelReason.orEmpty()}",
            )
            if (!isTerminalAction) {
                _state.update {
                    it.copy(queueAdActiveId = adId)
                }
            }
            runCatching {
                queueAdReportMutex.withLock {
                    val reportSession = state.value.streamSession
                        ?.takeIf { it.sessionId == session.sessionId }
                        ?: session
                    if (isTerminalAction) {
                        val nextAdId = nextSessionAdId(reportSession.adState, adId)
                        _state.update { current ->
                            val currentSession = current.streamSession
                            if (currentSession?.sessionId == reportSession.sessionId) {
                                current.copy(
                                    streamSession = removeSessionAdItem(currentSession, adId),
                                    queueAdActiveId = nextAdId,
                                )
                            } else {
                                current
                            }
                        }
                    }
                    sessionRepository.reportSessionAd(
                        token = auth.tokens.idToken ?: auth.tokens.accessToken,
                        session = reportSession,
                        adId = adId,
                        action = normalizedAction,
                        settings = state.value.settings.stream,
                        watchedTimeInMs = watchedTimeInMs,
                        pausedTimeInMs = pausedTimeInMs ?: 0L,
                        cancelReason = cancelReason,
                        errorInfo = errorInfo,
                    )
                }
            }.onSuccess { updated ->
                recordDebugEvent("ad", "Report accepted action=$normalizedAction updated=${updated.debugSummary()}")
                _state.update { current ->
                    val previous = current.streamSession?.takeIf { it.sessionId == updated.sessionId } ?: session
                    val merged = mergeQueueAdReportResult(
                        previous = previous,
                        updated = updated,
                        adId = adId,
                        terminalAction = isTerminalAction,
                    )
                    current.copy(
                        streamSession = merged,
                        queuePosition = stableQueueDisplayPosition(current, merged),
                        queueAdActiveId = chooseQueueAdActiveId(current.queueAdActiveId, merged),
                    )
                }
            }.onFailure { error ->
                recordDebugEvent("ad", "Report failed action=$normalizedAction ad=${shortDebugId(adId)} error=${error.debugMessage()}")
                _state.update { current ->
                    val currentSession = current.streamSession
                    if (normalizedAction == "finish" && currentSession?.adState != null) {
                        current.copy(
                            streamSession = currentSession.copy(
                                adState = currentSession.adState.copy(
                                    sessionAds = emptyList(),
                                    ads = emptyList(),
                                    serverSentEmptyAds = false,
                                ),
                            ),
                            queueAdActiveId = null,
                        )
                    } else {
                        current.copy(error = error.message ?: "Queue ad update failed")
                    }
                }
            }
        }
    }

    fun prepareStreamMediaMemory() {
        openNowApplication.releaseCachedArtworkForStream()
    }

    fun markStreamConnected() {
        if (state.value.streamStatus !in setOf("connecting", "streaming")) return
        ensureSessionReportAccumulator()
        if (state.value.streamStatus == "streaming") return
        recordDebugEvent("stream", "Native stream connected session=${state.value.streamSession?.shortDebugId().orEmpty()} game=${state.value.streamGame?.title.orEmpty()}")
        _state.update { it.copy(streamStatus = "streaming", launchPhase = "") }
        openNowApplication.releaseCachedArtworkForStream()
    }

    internal fun markStreamVideoRecovered() {
        if (state.value.isNativeStreamReady()) streamSessionRecoveryTracker.reset()
    }

    fun setAndroidPictureInPictureActive(active: Boolean) {
        _state.update { current ->
            if (current.androidPictureInPictureActive == active) current else current.copy(androidPictureInPictureActive = active)
        }
    }

    fun updateStreamRuntimeStats(stats: StreamRuntimeStats) {
        if (!stats.hasDebugValues()) return
        val now = System.currentTimeMillis()
        ensureSessionReportAccumulator(now)
        val accumulator = streamSessionReportAccumulator
        // Record every media sample immediately. Binder diagnostics must not delay input/UI work
        // or reorder the consecutive samples used to detect decoder overload.
        accumulator?.record(stats)
        diagnosticStreamHistory.record(now, stats)
        lastDiagnosticSession = state.value.streamSession ?: lastDiagnosticSession
        val sessionId = state.value.streamSession?.sessionId
        latestStreamRuntimeStats = TimedStreamRuntimeStats(
            capturedAtMs = now,
            sessionId = sessionId,
            stats = stats,
        )
        if (accumulator == null || sessionId == null) return
        streamRuntimeDiagnosticsSampler.sampleIfDue { diagnostics, includeDevice ->
            // A completed sample belongs only to the session/report that requested it.
            if (state.value.streamSession?.sessionId != sessionId || streamSessionReportAccumulator !== accumulator) {
                return@sampleIfDue
            }
            accumulator.recordNetwork(diagnostics)
            if (includeDevice) {
                val transportSettings = state.value.activeStreamSettings ?: return@sampleIfDue
                val requestedSettings = requestedStreamSettingsForActiveSession(transportSettings)
                recordDebugEvent(
                    "runtime",
                    "stats requestedMaxBitrateMbps=${requestedSettings.maxBitrateMbps} transportMaxBitrateMbps=${transportSettings.maxBitrateMbps} " +
                        "${stats.debugSummary()} runtime ${diagnostics.debugSummary()}",
                )
            }
        }
    }

    fun markStreamError(message: String) {
        if (state.value.streamStatus == "stopping") return
        retainMeasuredStream(streamSessionReportAccumulator?.finish(System.currentTimeMillis()))
        recordDebugEvent("stream", "Native stream error message=${message.take(DEBUG_EVENT_MESSAGE_LIMIT)} session=${state.value.streamSession?.shortDebugId().orEmpty()}")
        _state.update { it.copy(error = message, streamStatus = "idle", activeStreamSettings = null, launchPhase = "") }
    }

    fun recordNativeStreamState(message: String) {
        recordDebugEvent("native", "state=$message session=${state.value.streamSession?.shortDebugId().orEmpty()}")
    }

    fun recordLocalVideoTransportFallback(reason: String, fallbackSettings: StreamSettings) {
        ensureSessionReportAccumulator()
        val currentSettings = state.value.activeStreamSettings ?: effectiveStreamSettings()
        _state.update { current ->
            if (current.streamSession == null || current.streamStatus in setOf("idle", "stopping")) {
                current
            } else {
                current.copy(activeStreamSettings = fallbackSettings, streamVideoRecoveryReason = reason)
            }
        }
        streamSessionReportAccumulator?.recordRecovery(reason, fallbackSettings)
        recordDebugEvent(
            "recovery",
            "Restarted local transport with codec fallback while keeping cloud session reason=${reason.take(DEBUG_EVENT_MESSAGE_LIMIT)} current=${currentSettings.debugSummary()} fallback=${fallbackSettings.debugSummary()}",
        )
    }

    internal fun recordActiveStreamMode(status: ActiveStreamModeStatus, recoveryReason: String?) {
        ensureSessionReportAccumulator()
        streamSessionReportAccumulator?.recordActiveMode(status)
        if (lastLoggedStreamMode != status) {
            lastLoggedStreamMode = status
            recordDebugEvent("stream", "Active stream mode ${status.diagnosticSummary(recoveryReason)}")
        }
        if (status.resolutionSource == null) return
        val current = state.value
        val currentSettings = current.activeStreamSettings ?: effectiveStreamSettings()
        val refreshKey = listOf(
            current.streamSession?.sessionId.orEmpty(),
            streamSettingsSessionSignature(currentSettings),
            status.displayedResolution,
            status.requestedResolution,
            status.serverNegotiatedResolution.orEmpty(),
            status.serverFinalSelectedResolution.orEmpty(),
            status.resolutionSource.name,
            status.safeVideoRecoveryActive.toString(),
            status.profileChangeSource?.name.orEmpty(),
            status.transportCodec.name,
        ).joinToString("|")
        if (runtimeResolutionRefreshKeys.add(refreshKey)) {
            refreshRuntimeSessionSnapshot(status)
        }
    }

    private fun refreshRuntimeSessionSnapshot(observedMode: ActiveStreamModeStatus) {
        val initial = state.value
        val auth = initial.authSession ?: return
        val session = initial.streamSession ?: return
        val settings = initial.activeStreamSettings ?: effectiveStreamSettings()
        viewModelScope.launch {
            val latest = runCatching {
                sessionRepository.pollSession(
                    token = auth.tokens.idToken ?: auth.tokens.accessToken,
                    streamingBaseUrl = session.streamingBaseUrl ?: effectiveStreamingBaseUrl(auth),
                    serverIp = session.serverIp,
                    zone = session.zone,
                    sessionId = session.sessionId,
                    clientId = session.clientId,
                    deviceId = session.deviceId,
                    settings = settings,
                )
            }.getOrElse { error ->
                if (error is CancellationException) throw error
                recordDebugEvent(
                    "stream",
                    "Runtime mode server snapshot failed session=${session.shortDebugId()} " +
                        "displayed=${observedMode.displayedResolution} error=${error.debugMessage()}",
                )
                return@launch
            }
            if (state.value.streamSession?.sessionId != session.sessionId) return@launch
            recordDebugEvent(
                "stream",
                "Runtime mode server snapshot session=${session.shortDebugId()} status=${latest.status} " +
                    "source=${observedMode.resolutionSource?.name.orEmpty()} displayed=${observedMode.displayedResolution} " +
                    "${latest.monitorSnapshot?.debugSummary().orEmpty()}",
            )
            _state.update { current ->
                val currentSession = current.streamSession
                if (currentSession?.sessionId != session.sessionId) {
                    current
                } else {
                    current.copy(
                        streamSession = currentSession.copy(
                            status = latest.status,
                            negotiatedStreamProfile = latest.negotiatedStreamProfile,
                            monitorSnapshot = latest.monitorSnapshot,
                            requestedStreamingFeatures = latest.requestedStreamingFeatures,
                            finalizedStreamingFeatures = latest.finalizedStreamingFeatures,
                        ),
                    )
                }
            }
        }
    }

    // Independent of launchJob. An early response can still be ready while the server is
    // winding down, so only the fresh recovery GET may decide whether to reattach.
    internal fun probeStreamLoss(sessionId: String, trigger: StreamLossTrigger) {
        val snapshot = state.value
        val session = snapshot.streamSession ?: return
        val auth = snapshot.authSession ?: return
        if (!streamLossProbeGate.tryAcquire(snapshot, sessionId, SystemClock.elapsedRealtime())) return
        val settings = snapshot.activeStreamSettings ?: effectiveStreamSettings()
        val base = session.streamingBaseUrl ?: effectiveStreamingBaseUrl(auth)
        val now = System.currentTimeMillis()
        val limit = smartSessionLimitFor(snapshot.subscriptionInfo, auth.user.membershipTier, auth.provider.code)
        val elapsed = session.timerStartedAtMs?.let { sessionElapsedSeconds(it, now) }
        val stats = latestStreamRuntimeStats?.takeIf { it.sessionId == sessionId }
        recordDebugEvent(
            "recovery",
            "Stream loss GET started session=${session.shortDebugId()} trigger=$trigger priorStatus=${session.status} " +
                "tier=${limit.tierLabel} elapsedSec=${elapsed ?: "unknown"} estimatedLimitSec=${limit.duration.inWholeSeconds} " +
                "lastSample=${stats?.debugSummary(now) ?: "none"}",
        )
        viewModelScope.launch(Dispatchers.IO) {
            try {
                sessionRepository.probeStreamLoss(
                    auth.tokens.idToken ?: auth.tokens.accessToken, session, base, settings, trigger,
                )
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                recordDebugEvent("recovery", "Stream loss GET failed session=${session.shortDebugId()} trigger=$trigger error=${error.debugMessage()}")
            }
        }
    }

    fun recoverStreamSession(request: StreamSessionRecoveryRequest) {
        if (state.value.streamStatus == "stopping") return
        val reason = request.reason
        if (launchJob?.isActive == true) {
            recordDebugEvent("recovery", "Ignored stream recovery while launch job is active reason=${reason.take(DEBUG_EVENT_MESSAGE_LIMIT)}")
            return
        }
        val initial = state.value
        val auth = initial.authSession ?: run {
            recordDebugEvent("recovery", "Recovery missing auth reason=${reason.take(DEBUG_EVENT_MESSAGE_LIMIT)}")
            markStreamError(reason)
            return
        }
        val initialSession = initial.streamSession ?: run {
            recordDebugEvent("recovery", "Recovery missing stream session reason=${reason.take(DEBUG_EVENT_MESSAGE_LIMIT)}")
            markStreamError(reason)
            return
        }
        val currentSettings = initial.activeStreamSettings ?: effectiveStreamSettings()
        val resumeNvstAttachment = request.mode == StreamSessionRecoveryMode.ResumeNvstAttachment
        if (resumeNvstAttachment && !nvstAttachmentResumeGate.tryAcquire(initialSession.sessionId)) {
            recordDebugEvent("recovery", "NVST attachment resume budget exhausted session=${initialSession.shortDebugId()}")
            markStreamError("$reason. NVST resume was rejected again. Your cloud session is retained; retry when ready.")
            return
        }
        val recoveryAttempt = streamSessionRecoveryTracker.nextAttempt(initialSession.sessionId)
        recordDebugEvent(
            "recovery",
            "Recovery requested attempt=$recoveryAttempt mode=${request.mode} reason=${reason.take(DEBUG_EVENT_MESSAGE_LIMIT)} " +
                "session=${initialSession.debugSummary()} settings=${currentSettings.debugSummary()}",
        )
        launchJob = viewModelScope.launch {
            val token = auth.tokens.idToken ?: auth.tokens.accessToken
            val snapshot = state.value
            val previousSession = snapshot.streamSession ?: initialSession
            val active = snapshot.activeSession
            val game = snapshot.streamGame
            val baseUrl = listOfNotNull(
                previousSession.streamingBaseUrl,
                active?.streamingBaseUrl,
                effectiveStreamingBaseUrl(auth),
            ).firstOrNull { !it.isLikelyDirectServerUrl() } ?: effectiveStreamingBaseUrl(auth)
            val returnPage = snapshot.streamReturnPage ?: snapshot.page.takeUnless { it == AppPage.Stream } ?: AppPage.Home

            _state.update {
                it.copy(
                    streamSession = null,
                    recoveringSession = previousSession,
                    activeStreamSettings = currentSettings,
                    streamStatus = "connecting",
                    launchPhase = "Recovering stream",
                    page = AppPage.Stream,
                    streamReturnPage = returnPage,
                    streamLaunchMinimized = false,
                    error = null,
                    queuePosition = null,
                    queueAdActiveId = null,
                )
            }

            runCatching {
                val probedPreviousSession = runCatching {
                    sessionRepository.pollSession(
                        token = token,
                        streamingBaseUrl = previousSession.streamingBaseUrl ?: baseUrl,
                        serverIp = previousSession.serverIp,
                        zone = previousSession.zone,
                        sessionId = previousSession.sessionId,
                        clientId = previousSession.clientId,
                        deviceId = previousSession.deviceId,
                        settings = currentSettings,
                        diagnosticOperation = "session.recovery.probe",
                    ).also { checked ->
                        check(checked.sessionId == previousSession.sessionId) { "Recovery returned a different session" }
                    }
                }.onSuccess { probed ->
                    recordDebugEvent(
                        "recovery",
                        "Old session GET completed session=${probed.shortDebugId()} status=${probed.status}",
                    )
                }.onFailure { error ->
                    if (error is CancellationException) throw error
                    recordDebugEvent(
                        "recovery",
                        "Old session GET failed session=${previousSession.shortDebugId()} error=${error.debugMessage()}",
                    )
                }.getOrNull()
                when (
                    streamSessionRecoveryDisposition(
                        recoveryAttempt = recoveryAttempt,
                        probedStatus = probedPreviousSession?.status,
                    )
                ) {
                    StreamSessionRecoveryDisposition.ReportEndedSession -> {
                        val ended = checkNotNull(probedPreviousSession)
                        recordDebugEvent(
                            "recovery",
                            "Provider ended allocated session status=${ended.status}; automatic replacement disabled",
                        )
                        throw TerminalSessionStatusException(ended.status, ended)
                    }
                    StreamSessionRecoveryDisposition.ReportRecoveryExhausted -> {
                        recordDebugEvent("recovery", "Automatic stream recovery exhausted; retaining the cloud session")
                        error(getApplication<Application>().getString(R.string.stream_recovery_exhausted))
                    }
                    StreamSessionRecoveryDisposition.ReclaimAllocatedSession -> {
                        if (recoveryAttempt > 1) {
                            recordDebugEvent(
                                "recovery",
                                "Repeated recovery remains pinned to allocated session=${previousSession.shortDebugId()} attempt=$recoveryAttempt",
                            )
                        }
                    }
                }
                val resolvedAppId = runCatching {
                    resolveFallbackLaunchAppId(
                        token = token,
                        game = game,
                        active = active,
                        baseUrl = baseUrl,
                    )
                }.onFailure { if (it is CancellationException) throw it }.getOrNull()
                val cachedCurrentSession = active?.takeIf {
                    it.sessionId == previousSession.sessionId && it.matchesStreamGeometry(currentSettings)
                }
                val probedCandidate = probedPreviousSession?.let { probed ->
                    knownSessionRecoveryCandidate(
                        session = probed,
                        appId = resolvedAppId?.toIntOrNull() ?: active?.appId ?: 0,
                        fallbackActive = cachedCurrentSession,
                        settings = currentSettings,
                    )
                }
                if (probedPreviousSession != null && probedCandidate != null &&
                    canReuseWebRtcPeerProbe(request.mode, recoveryAttempt, previousSession.sessionId, probedPreviousSession, currentSettings)
                ) {
                    recordDebugEvent("recovery", "Refreshing removed peer from confirmed session ${probedPreviousSession.shortDebugId()}")
                    return@runCatching probedPreviousSession to probedCandidate
                }
                val resumeWebRtc = request.mode == StreamSessionRecoveryMode.ResumeWebRtcAttachment
                val readyCandidate = if (resumeWebRtc && probedCandidate != null) {
                    probedCandidate
                } else {
                    val activeSessions = sessionRepository.getActiveSessions(token, baseUrl, currentSettings)
                    recordDebugEvent("recovery", "Recovery active sessions count=${activeSessions.size} base=${hostForDebug(baseUrl)}")
                    activeSessionRecoveryCandidate(
                        sessions = activeSessions,
                        previousSessionId = previousSession.sessionId,
                        launchAppId = resolvedAppId?.toIntOrNull(),
                        settings = currentSettings,
                    )?.takeIf { request.mode == StreamSessionRecoveryMode.RefreshSession || it.sessionId == previousSession.sessionId }
                }
                if (readyCandidate?.sessionId == previousSession.sessionId && !readyCandidate.matchesStreamSettings(currentSettings)) {
                    recordDebugEvent(
                        "recovery",
                        "Reclaiming current session after local profile fallback active=${readyCandidate.debugSummary()} settings=${currentSettings.debugSummary()}",
                    )
                }
                val fallbackCandidate = readyCandidate
                    ?: probedCandidate
                    ?: knownSessionRecoveryCandidate(
                        session = previousSession,
                        appId = resolvedAppId?.toIntOrNull() ?: active?.appId ?: 0,
                        fallbackActive = cachedCurrentSession,
                        settings = currentSettings,
                    )?.takeIf { it.matchesStreamGeometry(currentSettings) }
                    ?: error("The running session could not be found anymore, so recovery was not possible.")
                recordDebugEvent("recovery", "Claiming recovery candidate ${fallbackCandidate.debugSummary()}")
                val readySession = claimActiveSessionOrContinuePolling(
                    auth = auth,
                    active = fallbackCandidate,
                    settings = currentSettings,
                    // A ready allocation can still have a dead media attachment.
                    recoveryMode = !request.mode.requiresResume,
                )
                if (resumeWebRtc) {
                    check(readySession.sessionId == previousSession.sessionId) { "Resume returned a different session" }
                    readySession.copy(signalingReconnect = true) to fallbackCandidate
                } else {
                    readySession to fallbackCandidate
                }
            }.onSuccess { (readySession, claimedSession) ->
                val anchoredSession = readySession.withSessionTimerAnchor()
                val recoveredSettings = currentSettings.forReadySession(anchoredSession)
                recordDebugEvent("recovery", "Recovery ready ${anchoredSession.debugSummary()}")
                _state.update {
                    it.copy(
                        streamSession = anchoredSession,
                        recoveringSession = null,
                        streamRecoveryGeneration = it.streamRecoveryGeneration + 1,
                        activeSession = anchoredSession.toActiveRecoverySession(claimedSession, recoveredSettings),
                        activeStreamSettings = recoveredSettings,
                        streamStatus = "connecting",
                        launchPhase = "Reconnecting stream",
                        streamLaunchMinimized = false,
                        queuePosition = null,
                        queueAdActiveId = null,
                        page = AppPage.Stream,
                    )
                }
            }.onFailure { error ->
                if (error is CancellationException) return@onFailure
                recordDebugEvent("recovery", "Recovery failed error=${error.debugMessage()}")
                val normalizedError = normalizeLaunchError(error, game?.title)
                val forgetActiveSession = shouldForgetActiveSessionAfterResumeFailure(error)
                _state.update {
                    it.copy(
                        error = normalizedError,
                        pendingGfnMembershipActivation = isMissingGfnPlanError(error),
                        streamStatus = "idle",
                        recoveringSession = null,
                        activeSession = it.activeSession?.takeUnless {
                            forgetActiveSession && it.sessionId == previousSession.sessionId
                        },
                        activeStreamSettings = null,
                        streamReturnPage = null,
                        launchPhase = "",
                        streamLaunchMinimized = false,
                        queuePosition = null,
                        queueAdActiveId = null,
                        page = returnPage,
                    )
                }
            }
        }
    }

    private fun SessionInfo.withSessionTimerAnchor(): SessionInfo =
        copy(
            timerStartedAtMs = sessionTimerAnchorStore.startedAtMsFor(
                sessionId = sessionId,
                preferredStartedAtMs = timerStartedAtMs,
            ),
        )

    internal fun launchFromGameHomeShortcut(shortcut: GameHomeShortcut) {
        val snapshot = state.value
        if (snapshot.streamStatus != "idle") {
            val current = snapshot.streamGame
            if (current != null && gameTrackingKey(current) == shortcut.gameKey &&
                current.variants.getOrNull(current.selectedVariantIndex)?.id == shortcut.variantId
            ) {
                if (snapshot.streamLaunchMinimized) restoreStreamLaunch()
                return
            }
        }

        val context = localizedAndroidContext(getApplication())
        if (!canSwitchCloudAccount() || snapshot.pendingGfnMembershipActivation) {
            Toast.makeText(context, R.string.game_shortcut_launch_busy, Toast.LENGTH_LONG).show()
            return
        }

        // The shortcut always starts a GFN game, including when another provider was last open.
        partner?.switchAway()
        if (snapshot.authSession == null || shouldShowSetupFlow(snapshot.settings)) {
            val message = if (snapshot.authSession == null) R.string.game_shortcut_sign_in
                else R.string.game_shortcut_finish_setup
            Toast.makeText(context, message, Toast.LENGTH_LONG).show()
            return
        }

        val catalog = sequenceOf(snapshot.libraryGames, snapshot.games, snapshot.catalogResult.games)
            .flatMap { it.asSequence() }
        val game = shortcut.launchGame(catalog)
        clearSelectedGame()
        if (game.requiresMembershipUpgrade()) {
            Toast.makeText(context, R.string.catalog_membership_upgrade_required, Toast.LENGTH_LONG).show()
            return
        }
        play(game, skipStoreChoice = true)
    }

    private val _controllerLink = MutableStateFlow<ControllerLink?>(null)
    internal val controllerLink = _controllerLink.asStateFlow()

    internal fun closeControllerLink() {
        _controllerLink.value = null
    }

    fun handleExternalLaunchIntent(intent: Intent?) {
        if (intent == null) return
        val uri = intent.data
        if (uri?.scheme == "opennow" && uri.host == "controller") {
            // This namespace never falls through to game launching, even for a malformed id.
            if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0) {
                _controllerLink.value = controllerLinkFrom(uri)
            }
            return
        }
        if (localTvConnector.isPairUri(uri)) {
            if (state.value.androidTvProfile) {
                _state.update { it.copy(error = "Pairing links must be opened on the Android phone") }
            } else if (uri != null) {
                localTvConnector.pairPhone(uri)
            }
            return
        }
        if (authRepository.handleOAuthRedirect(uri)) {
            _state.update { it.copy(launchPhase = LOGIN_PHASE_GETTING_TOKENS, error = null) }
            return
        }
        if (uri?.scheme == "content") {
            viewModelScope.launch {
                val id = withContext(Dispatchers.IO) { FrontendGameFiles.launchId(getApplication(), uri) } ?: return@launch
                // The file is always a GFN game, including when another provider was last open.
                if (partner != null && !canSwitchCloudAccount()) {
                    val context = localizedAndroidContext(getApplication())
                    Toast.makeText(context, R.string.game_shortcut_launch_busy, Toast.LENGTH_LONG).show()
                    return@launch
                }
                partner?.switchAway()
                val title = uri.lastPathSegment.orEmpty().substringAfterLast('/').removeSuffix(FrontendGameFiles.EXTENSION)
                handleExternalLaunchIntent(Intent().putExtra("id", id).putExtra("title", title))
            }
            return
        }
        val id = extractExternalLaunchId(intent)
        if (id.isNullOrBlank()) return
        val allGames = state.value.games + state.value.libraryGames
        val game = allGames.firstOrNull { game ->
            game.id == id || game.uuid == id || game.launchAppId == id || game.variants.any { it.id == id }
        } ?: GameInfo(
            id = id,
            uuid = id,
            launchAppId = id.takeIf { it.all(Char::isDigit) },
            title = intent.getStringExtra("title") ?: "Game $id",
            selectedVariantIndex = 0,
            variants = listOf(GameVariant(id = id, store = "Unknown")),
        )
        // Each store version has its own ID, so that one leaves nothing to ask.
        val storeChosen = game.variants.any { it.id == id }
        // Optional one-session video settings from the launcher (see ExternalLaunchSettings).
        // They pass the same membership checks as saved settings, so they never exceed the plan.
        val sessionSettings = ExternalLaunchSettings.fromIntent(intent, state.value.settings.stream)?.let { requested ->
            val snapshot = state.value
            requested.eligibleForAndroidLaunch(
                subscriptionInfo = snapshot.subscriptionInfo,
                fallbackMembershipTier = snapshot.authSession?.user?.membershipTier,
                androidTvProfile = androidTvProfile,
            )
        }
        play(game.withSelectedVariant(id), skipStoreChoice = storeChosen, streamSettingsOverride = sessionSettings)
    }

    private fun extractExternalLaunchId(intent: Intent): String? {
        val uri = intent.data
        return externalLaunchIdFromParts(
            extras = listOf(
                intent.getStringExtra("id"),
                intent.getStringExtra("appId"),
                intent.getStringExtra("launchAppId"),
            ),
            scheme = uri?.scheme,
            host = uri?.host,
            pathSegments = uri?.pathSegments.orEmpty(),
            schemeSpecificPart = uri?.schemeSpecificPart,
            queryParameters = mapOf(
                "id" to uri?.let { runCatching { it.getQueryParameter("id") }.getOrNull() },
                "appId" to uri?.let { runCatching { it.getQueryParameter("appId") }.getOrNull() },
                "launchAppId" to uri?.let { runCatching { it.getQueryParameter("launchAppId") }.getOrNull() },
            ),
        )
    }

    private fun GameInfo.withSelectedVariant(variantId: String): GameInfo {
        val selectedIndex = variants.indexOfFirst { it.id == variantId }
        return if (selectedIndex >= 0) copy(selectedVariantIndex = selectedIndex) else this
    }

    private fun currentDebugLogText(readableOnly: Boolean = false, forHistory: Boolean = false): String {
        val snapshot = screenState.value
        val account = snapshot.activeCloudAccount
        val provider = snapshot.authSession?.provider?.code ?: account?.providerCode
        val tier = snapshot.subscriptionInfo?.membershipTier ?: account?.membershipTier
        val partnerFailure = latestPartnerFailure.value ?: retainedPartnerFailure
        val session = snapshot.streamSession
        val codecReport = snapshot.codecReport
        val now = System.currentTimeMillis()
        val anchor = DiagnosticTimeAnchor(now, SystemClock.elapsedRealtime())
        val device = AndroidDeviceDiagnostics.snapshot(getApplication())
        val runtime = AndroidRuntimeDiagnostics.snapshot(getApplication())
        val events = debugEventSnapshot()
        val apiSnapshot = OpenNowHttpDiagnostics.snapshot()
        val api = apiSnapshot.entries
        val streamHistory = diagnosticStreamHistory.capture()
        val lastStream = (lastCompletedStreamDiagnostics?.value ?: diagnosticHistoryStore.lastStreamSnapshot())
            ?.takeUnless { retained ->
                streamHistory.samples.lastOrNull()?.capturedAtEpochMs?.let { currentLastSample ->
                    retained["lastSampleCapturedAtEpochMs"]?.jsonPrimitive?.contentOrNull == currentLastSample.toString()
                } == true
            }
        val input = NativeInputDiagnostics.capture()
        val cpu = ProcessCpuDiagnostics.capture()
        val latest = latestStreamRuntimeStats
        val activeTouchLayout = snapshot.settings.gameTouchLayouts[snapshot.streamGame?.touchLayoutKey()]?.selected
        val touch = snapshot.settings.touchSettingsFor(activeTouchLayout)
        val storage = snapshot.subscriptionInfo?.storageAddon
        val reportAccumulator = streamSessionReportAccumulator
        val scoreReport = reportAccumulator?.finish(now) ?: lastDiagnosticSessionReport
        val exitHistory = AndroidProcessExitDiagnostics.snapshot(getApplication())
        val streamConnections = StreamConnectionDiagnostics.snapshot()
        val previousJavaCrash = openNowApplication.javaCrashDiagnostics.previousCrash()
        val assessment = diagnosticFailureAssessment(api, snapshot.error, scoreReport, exitHistory.records, streamConnections)
        fun parserData() = buildJsonObject {
            put("schemaVersion", 2)
            put("retention", buildJsonObject {
                put("api", apiSnapshot.retentionJson())
                put("stream", buildJsonObject {
                    put("sampleLimit", streamHistory.capacity)
                    put("totalSamples", streamHistory.totalSamples)
                    put("retainedSamples", streamHistory.samples.size)
                    put("evictedSamples", streamHistory.evictedSamples)
                })
            })
            put("sessionScore", diagnosticSessionScore(
                scoreReport, if (reportAccumulator != null) "active" else "completed", snapshot.settings.showSessionReportAfterStream,
            ))
            put("failureAssessment", assessment)
            put("streamConnections", streamConnections)
            put("adDelivery", AdDeliveryDiagnostics.snapshot())
            put("processExitHistory", OpenNowJson.encodeToJsonElement(exitHistory))
            previousJavaCrash?.let { put("previousJavaCrash", it) }
            partnerFailure?.let { failure ->
                put("lastPartnerFailure", buildJsonObject {
                    put("timestamp", diagnosticTimestamp(failure.capturedAtEpochMs))
                    put("summary", failure.text)
                })
            }
            put("capturedAt", diagnosticTimestamp(now))
            put("capturedAtEpochMs", now)
            put("uptimeMs", anchor.elapsedMs)
            put("timezone", "UTC")
            put("app", buildJsonObject {
                put("version", snapshot.androidUpdate.currentVersionName)
                put("build", snapshot.androidUpdate.currentVersionCode)
                put("debug", BuildConfig.DEBUG)
                put("distribution", snapshot.androidUpdate.installSource.distributionKind)
                put("provider", provider)
                put("membershipTier", tier)
            })
            put("device", OpenNowJson.encodeToJsonElement(device))
            put("deviceRuntime", OpenNowJson.encodeToJsonElement(runtime))
            put("stream", buildJsonObject {
                put("state", snapshot.streamStatus)
                (session ?: lastDiagnosticSession)?.let { put("session", OpenNowJson.encodeToJsonElement(it)) }
                put("samples", OpenNowJson.encodeToJsonElement(streamHistory.samples))
                put("game", snapshot.streamGame?.title)
                put("launchPhase", snapshot.launchPhase)
                put("queuePosition", snapshot.queuePosition)
                put("error", snapshot.error)
                put("providerDefaultUrl", snapshot.authSession?.provider?.streamingServiceUrl)
                put("sessionBaseUrl", session?.streamingBaseUrl)
                put("settings", OpenNowJson.encodeToJsonElement(snapshot.settings.stream))
                if (snapshot.settings.dlssOverrides != DlssOverrides()) {
                    put("dlssOverrides", OpenNowJson.encodeToJsonElement(snapshot.settings.dlssOverrides))
                }
                snapshot.activeStreamSettings?.let { put("activeSettings", OpenNowJson.encodeToJsonElement(it)) }
                storage?.let { put("storage", OpenNowJson.encodeToJsonElement(it)) }
                latest?.let {
                    put("latestStatsCapturedAt", diagnosticTimestamp(it.capturedAtMs))
                    put("latestStats", OpenNowJson.encodeToJsonElement(it.stats.finiteDiagnosticValues()))
                }
            })
            lastStream?.let { put("lastCompletedStream", it) }
            put("inputSettings", buildJsonObject {
                put("mouseLock", snapshot.settings.externalMousePointerLock)
                put("touch", OpenNowJson.encodeToJsonElement(touch.copy(
                    buttonAppearances = touch.buttonAppearances.mapValues { (_, appearance) ->
                        appearance.copy(customIcon = null)
                    },
                )))
            })
            codecReport?.let { put("codecs", OpenNowJson.encodeToJsonElement(it)) }
            put("cpuBuckets", OpenNowJson.encodeToJsonElement(cpuDiagnosticBuckets(cpu)))
            put("cpuSamples", OpenNowJson.encodeToJsonElement(cpu))
            put("input", input.toJson(anchor))
            put("events", JsonArray(events.map { event -> buildJsonObject {
                put("timestamp", diagnosticTimestamp(event.timestampMs))
                put("category", event.category)
                put("message", event.message)
            } }))
        }
        val human = buildString {
            appendLine("OpenNOW Android diagnostics | format=2")
            appendLine("Captured: ${diagnosticTimestamp(now)} | timezone=UTC | uptimeMs=${anchor.elapsedMs}")
            appendLine("Input/CPU wall times are anchored at export; uptime preserves event ordering.")
            appendLine()
            appendLine("[Overview]")
            appendLine(snapshot.androidUpdate.debugHeaderLine())
            appendLine("Game: ${snapshot.streamGame?.title ?: "none"} | state=${snapshot.streamStatus} | page=${snapshot.page}")
            appendLine("Provider: ${provider.orEmpty()} | tier=${tier.orEmpty()}")
            partnerFailure?.let {
                appendLine("Last partner failure (historical): ${diagnosticTimestamp(it.capturedAtEpochMs)} ${it.text}")
            }
            snapshot.error?.let { appendLine("ERROR: $it") }
            if (snapshot.launchPhase.isNotBlank()) appendLine("Launch: ${snapshot.launchPhase} | queue=${snapshot.queuePosition ?: "none"}")
            exitHistory.records.firstOrNull()?.let {
                appendLine("Latest prior app exit: ${it.timestamp} | reason=${it.reasonCode} | status=${it.status}")
            }
            appendLine()
            appendLine("[Device]")
            appendLine(device.debugSummary())
            appendLine(runtime.debugSummary())
            appendLine()
            appendLine("[Stream & routing]")
            appendLine("Provider default: ${snapshot.authSession?.provider?.streamingServiceUrl.orEmpty()}")
            appendLine("Configured server: ${snapshot.settings.stream.region.ifBlank { "Automatic" }}")
            storage?.let { appendLine("Storage: region=${it.regionName} metro=${it.regionCode} status=${it.status} usedGb=${it.usedGb} totalGb=${it.sizeGb}") }
            appendLine("Selected: ${snapshot.settings.stream.debugSummary()}")
            snapshot.activeStreamSettings?.let { appendLine("Active: ${it.debugSummary()}") }
            session?.let {
                appendLine("Session: ${it.debugSummary()}")
                appendLine("Negotiated: ${it.negotiatedStreamProfile?.debugSummary().orEmpty()} monitors=${it.monitorSnapshot?.debugSummary().orEmpty()}")
                appendLine("Features: requested=${it.requestedStreamingFeatures?.debugSummary().orEmpty()} finalized=${it.finalizedStreamingFeatures?.debugSummary().orEmpty()}")
            }
            appendLine("Input: keyboard=${snapshot.settings.stream.keyboardLayout} mouseLock=${snapshot.settings.externalMousePointerLock} touchEnabled=${touch.enabled} mousePad=${touch.mousePad} nativeTouch=${touch.nativeTouchMode} aim=${touch.aimMode} gyro=${touch.gyroscopeEnabled}")
            val appearances = touch.buttonAppearances.values
            appendLine("Touch layout: source=${if (activeTouchLayout == null) "default" else "game"} " +
                "customIcons=${appearances.count { it.customIcon != null }} " +
                "fullSizeIcons=${appearances.count { it.customIcon != null && it.fullSizeIcon }} " +
                "builtInIcons=${appearances.count { it.icon != null && it.customIcon == null }}")
            appendLine()
            appendLine("[Runtime & CPU — 10-second buckets]")
            appendLine("Latest: ${latest?.debugSummary(now) ?: "No stream samples recorded"}")
            appendLine(formatCpuProfile(cpu, anchor))
            codecReport?.capabilities?.forEach { cap ->
                appendLine("${cap.codec}: decoder=${cap.webRtcDecoderName ?: cap.decoderName ?: "none"} hardware=${cap.hardwareDecoder} available=${cap.webRtcDecoderAvailable}")
            }
            appendLine(DisplayRefreshDiagnostics.snapshot())
            appendLine()
            appendLine("[Session score]")
            if (scoreReport == null) appendLine("Unavailable — no measured stream samples.") else {
                appendLine("${scoreReport.score}/100 ${scoreReport.rating.label} | phase=${if (reportAccumulator != null) "active" else "completed"} | samples=${scoreReport.sampleCount} | limitedData=${scoreReport.limitedData}")
                scoreReport.recommendations.forEach { appendLine("${it.reasonCode}: ${it.title} — ${it.detail}") }
            }
            appendLine()
            lastStream?.let { retained ->
                appendLine("[Last completed stream]")
                appendLine(
                    "Game: ${retained["game"]?.jsonPrimitive?.contentOrNull ?: "unknown"} | " +
                        "captured: ${retained["capturedAt"]?.jsonPrimitive?.contentOrNull ?: "unknown"} | " +
                        "samples=${retained["samples"]?.jsonArray?.size ?: 0} | " +
                        "input evidence in parser.lastCompletedStream.input",
                )
                appendLine()
            }
            appendLine("[Failure clues — not a confirmed crash diagnosis]")
            assessment["findings"]?.jsonArray?.filter { it.jsonObject["category"]?.jsonPrimitive?.content != "session_quality" }?.forEach { finding ->
                val fields = finding.jsonObject
                appendLine("${fields["reasonCode"]?.jsonPrimitive?.content}: ${fields["possibleReason"]?.jsonPrimitive?.content} | evidence=${fields["evidencePaths"]}")
            }
            appendLine()
            previousJavaCrash?.let { crash ->
                appendLine("[Retained Java crash — previous process]")
                appendLine("timestamp=${crash["timestamp"]} version=${crash["version"]} build=${crash["build"]} thread=${crash["thread"]}")
                appendLine(crash["streamContext"]?.jsonPrimitive?.contentOrNull)
                appendLine(crash["stackTrace"]?.jsonPrimitive?.contentOrNull)
                appendLine()
            }
            appendLine("[Input state & events]")
            appendLine(input.format(anchor::formatElapsed))
            appendLine()
            appendLine("[Stream connection attempts — retained after stop]")
            appendLine("sendQueued means accepted into the local WebSocket queue, not acknowledged by the server. Historical failures may precede a successful retry; compare incident timestamps.")
            appendLine(formatStreamConnectionDiagnostics(streamConnections))
            appendLine()
            appendLine("[Timeline — ${events.size} events]")
            events.forEach { appendLine("${diagnosticTimestamp(it.timestampMs)} [${it.category}] ${it.message}") }
            appendLine()
            val apiDetail = if (forHistory) "periodic request summaries" else "full payloads in parser block"
            appendLine("[API — ${api.size} records; $apiDetail]")
            appendLine("Retention: evicted=${apiSnapshot.evictedRecords} oversizedBodies=${api.sumOf { it.truncatedBodies }} streamSamples=${streamHistory.samples.size} streamEvicted=${streamHistory.evictedSamples}")
            api.forEachIndexed { index, entry -> appendLine("api.${index + 1} ${entry.summary()}") }
            appendLine()
            appendLine("[Machine-readable JSON — schema 2]")
        }
        if (readableOnly) return boundDiagnosticPlainText(diagnosticReadableReport(human), DIAGNOSTIC_CURRENT_EXPORT_BYTES)
        return renderDiagnosticReport(human, parserData(), api, forHistory = forHistory)
    }

    private suspend fun debugLogText(readableOnly: Boolean = false): String {
        openNowApplication.awaitDiagnosticsReady()
        val current = currentDebugLogText(readableOnly)
        val checkpoint = runCatching { streamDiagnosticCheckpointStore.previousCheckpoint() }
            .getOrNull()
        val previous = diagnosticHistoryStore.previousSnapshot()?.let {
            val text = if (readableOnly) diagnosticReadableReport(it.text)
                else sanitizeDiagnosticExport(it.text)
            it.copy(text = boundDiagnosticSnapshot(text, DIAGNOSTIC_HISTORY_TEXT_BYTES))
        }
        return assembleDiagnosticExport(current, checkpoint, previous)
    }

    suspend fun sanitizedDebugLogText(): String = withContext(Dispatchers.IO) { debugLogText() }

    suspend fun readableDebugLogText(): String = withContext(Dispatchers.IO) { debugLogText(readableOnly = true) }

    suspend fun saveReadableDebugLog(uri: Uri) = withContext(Dispatchers.IO) {
        // The system file picker can recreate the caller; generate the text after it returns.
        val text = debugLogText(readableOnly = true)
        check(text.isNotBlank()) { "No diagnostics to save" }
        val resolver = getApplication<Application>().contentResolver
        resolver.openOutputStream(uri, "wt")?.bufferedWriter(Charsets.UTF_8)?.use { it.write(text) }
            ?: error("Could not open log file")
    }

    private suspend fun bugReportLogAttachment(): AndroidBugReportAttachment = withContext(Dispatchers.IO) {
        AndroidBugReportAttachment(
            fileName = debugLogFileName(),
            contentType = "text/plain; charset=utf-8",
            bytes = sanitizedDebugLogText().toByteArray(Charsets.UTF_8),
        )
    }

    fun debugLogFileName(): String {
        val timestamp = SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date())
        return "opennow-android-logs-$timestamp.txt"
    }

    private companion object {
        const val TV_INITIAL_CATALOG_GAME_LIMIT = 120
        const val TV_LAYOUT_PROFILE_VERSION = 1
    }

    private fun refreshSubscription(session: AuthSession): Job {
        val token = session.tokens.idToken ?: session.tokens.accessToken
        return viewModelScope.launch {
            val sub = withContext(Dispatchers.IO) {
                runCatching {
                    val vpcId = catalogRepository.getVpcId(token, session.provider.streamingServiceUrl)
                    subscriptionRepository.fetchSubscription(token, session.user.userId, vpcId)
                }.getOrNull()
            }
            persistSubscriptionTier(session, sub)
            _state.update { current ->
                if (!current.authSession.isSameAuthAccount(session)) return@update current
                current.copy(
                    authSession = current.authSession?.withSubscriptionTier(sub),
                    savedAccounts = savedAccountsSnapshot(),
                    subscriptionInfo = sub ?: current.subscriptionInfo ?: SubscriptionInfo(membershipTier = ""),
                )
            }
        }.also { activeSubscriptionJob = it }
    }

    private suspend fun refreshAfterAuth(session: AuthSession, keepRefreshVisibleWithCache: Boolean = false) {
        catalogLoadAttempted = true
        catalogLoadFailed = false
        _state.update { it.copy(loadingGames = true, error = null) }
        val baseUrl = effectiveStreamingBaseUrl(session)
        val token = session.tokens.idToken ?: session.tokens.accessToken
        val libraryScopeIsCurrent = {
            state.value.authSession?.let { current ->
                current.user.userId == session.user.userId && current.provider == session.provider &&
                    effectiveStreamingBaseUrl(current) == baseUrl
            } == true
        }
        val initialCatalogSearch = state.value.catalogSearch
        val initialCatalogSortId = state.value.catalogSortId
        val initialCatalogFilterIds = state.value.catalogFilterIds
        val cacheKey = CatalogCacheKey.of(
            userId = session.user.userId,
            baseUrl = baseUrl,
            searchQuery = initialCatalogSearch,
            sortId = initialCatalogSortId,
            filterIds = initialCatalogFilterIds,
        )
        // One-shot: startup already parsed these, and after this the network result is authoritative.
        val primed = primedCatalogCache?.takeIf { it.key == cacheKey }
        primedCatalogCache = null
        val (cachedMain, cachedLibrary, unboundedCachedCatalog) = primed?.let {
            Triple(it.main, it.library, it.catalog)
        } ?: withContext(Dispatchers.IO) {
            Triple(
                catalogCacheStore.loadMainGames(session.user.userId, baseUrl),
                catalogCacheStore.loadLibraryGames(session.user.userId, baseUrl),
                catalogCacheStore.loadCatalog(
                    userId = session.user.userId,
                    providerStreamingBaseUrl = baseUrl,
                    searchQuery = initialCatalogSearch,
                    sortId = initialCatalogSortId,
                    filterIds = initialCatalogFilterIds,
                ),
            )
        }
        val cachedGfnThursdayGames = gfnThursdayCatalogGames(cachedMain.orEmpty())
        val cachedNewlyAddedQuery = isNewlyAddedCatalogQuery(
            searchQuery = initialCatalogSearch,
            sortId = initialCatalogSortId,
            filterIds = initialCatalogFilterIds,
        )
        val officialCachedCatalog = if (cachedNewlyAddedQuery && cachedGfnThursdayGames.isNotEmpty()) {
            catalogResultWithGfnThursdayGames(
                fallback = unboundedCachedCatalog ?: CatalogBrowseResult(
                    games = emptyList(),
                    selectedSortId = NEWLY_ADDED_CATALOG_SORT_ID,
                ),
                games = cachedGfnThursdayGames,
            )
        } else {
            unboundedCachedCatalog
        }
        val cachedCatalog = if (androidTvProfile) {
            officialCachedCatalog?.copy(games = officialCachedCatalog.games.take(TV_INITIAL_CATALOG_GAME_LIMIT))
        } else {
            officialCachedCatalog
        }
        val cachedNewlyAdded = primed?.newlyAdded ?: withContext(Dispatchers.IO) {
            catalogCacheStore.loadCatalog(
                userId = session.user.userId,
                providerStreamingBaseUrl = baseUrl,
                searchQuery = "",
                sortId = NEWLY_ADDED_CATALOG_SORT_ID,
                filterIds = emptyList(),
            )
        }
        val hasScopedCatalogQuery =
            isScopedCatalogQuery(initialCatalogSearch, initialCatalogSortId, initialCatalogFilterIds)
        if (cachedMain != null || cachedLibrary != null || cachedCatalog != null || cachedNewlyAdded != null) {
            _state.update {
                val nextGames = cachedCatalog?.games ?: if (hasScopedCatalogQuery) {
                    emptyList()
                } else {
                    it.games.ifEmpty { cachedMain.orEmpty() }
                }
                val nextCatalogResult = cachedCatalog ?: if (hasScopedCatalogQuery) {
                    it.catalogResult.copy(games = emptyList())
                } else {
                    it.catalogResult
                }
                // The Store grid renders from these two and nothing else, so a warm library cache
                // is not a reason to tell the reader the load has finished.
                val hasGamesToShow = nextGames.isNotEmpty() || nextCatalogResult.games.isNotEmpty()
                it.copy(
                    games = nextGames,
                    newlyAddedGames = cachedGfnThursdayGames.ifEmpty {
                        cachedNewlyAdded?.games?.ifEmpty { it.newlyAddedGames } ?: it.newlyAddedGames
                    },
                    libraryGames = cachedLibrary ?: it.libraryGames,
                    catalogResult = nextCatalogResult,
                    loadingGames = catalogStillLoadingAfterCache(hasGamesToShow, keepRefreshVisibleWithCache),
                    catalogQueryLoading = !hasGamesToShow,
                    error = null,
                )
            }
        }
        val subscriptionJob = refreshSubscription(session)
        val accountConnectorsJob = viewModelScope.launch {
            _state.update { it.copy(loadingAccountConnectors = true) }
            val connectors = withContext(Dispatchers.IO) {
                runCatching { accountConnectorRepository.fetchConnectors(token) }.getOrDefault(emptyList())
            }
            _state.update { it.copy(accountConnectors = connectors, loadingAccountConnectors = false) }
        }
        val regionsJob = viewModelScope.launch {
            val regions = withContext(Dispatchers.IO) {
                serverInfoRepository.regions(token, session.provider.streamingServiceUrl)
            }
            _state.update { it.copy(regions = regions) }
        }
        gamesJob?.cancel()
        gamesJob = viewModelScope.launch {
            runCatching {
                coroutineScope {
                    val includeSupplementalPublicVariants = !androidTvProfile
                    val initialNewlyAddedQuery = isNewlyAddedCatalogQuery(
                        searchQuery = initialCatalogSearch,
                        sortId = initialCatalogSortId,
                        filterIds = initialCatalogFilterIds,
                    )
                    fun publishStoreCatalog(catalog: CatalogBrowseResult, onlyWhenEmpty: Boolean = false) {
                        if (catalog.games.isEmpty()) return
                        _state.update { current ->
                            if (
                                libraryScopeIsCurrent() &&
                                current.catalogSearch == initialCatalogSearch &&
                                current.catalogSortId == initialCatalogSortId &&
                                current.catalogFilterIds == initialCatalogFilterIds &&
                                (!onlyWhenEmpty || (current.games.isEmpty() && current.catalogResult.games.isEmpty()))
                            ) {
                                current.copy(games = catalog.games, catalogResult = catalog, catalogQueryLoading = false)
                            } else {
                                current
                            }
                        }
                    }
                    val previewFirstPage = !initialNewlyAddedQuery && !androidTvProfile &&
                        state.value.let { it.games.isEmpty() && it.catalogResult.games.isEmpty() }
                    val catalogDeferred = async(Dispatchers.IO) {
                        withGfnCatalogAuth(session) { token ->
                            catalogRepository.browseCatalog(
                                token = token,
                                providerStreamingBaseUrl = baseUrl,
                                searchQuery = initialCatalogSearch,
                                sortId = initialCatalogSortId,
                                filterIds = initialCatalogFilterIds,
                                maxPages = catalogPageLimit(
                                    androidTvProfile = androidTvProfile,
                                    filterIds = initialCatalogFilterIds,
                                    searchQuery = initialCatalogSearch,
                                ),
                                includeSupplementalPublicVariants = includeSupplementalPublicVariants,
                                onFirstPage = if (previewFirstPage) {
                                    { firstPage -> if (isActive) publishStoreCatalog(firstPage, onlyWhenEmpty = true) }
                                } else {
                                    null
                                },
                            )
                        }.also { catalog ->
                            if (isActive && !initialNewlyAddedQuery) publishStoreCatalog(catalog)
                        }
                    }
                    // MainV2 is a ~600KB personalized panel response. Keep the normal TV path
                    // bounded, but fetch it for an explicit Latest Added query because its
                    // GFN Thursday section is NVIDIA's authoritative weekly content.
                    val mainDeferred: Deferred<Result<List<GameInfo>>>? = if (androidTvProfile && !initialNewlyAddedQuery) {
                        null
                    } else {
                        async(Dispatchers.IO) {
                            try {
                                Result.success(
                                    withGfnCatalogAuth(session) { token ->
                                        catalogRepository.fetchMainGames(token, baseUrl, includeSupplementalPublicVariants)
                                    },
                                )
                            } catch (error: CancellationException) {
                                throw error
                            } catch (error: Exception) {
                                Result.failure(error)
                            }
                        }
                    }
                    val libraryDeferred = async(Dispatchers.IO) {
                        withGfnCatalogAuth(session) { token ->
                            catalogRepository.fetchLibraryGames(token, baseUrl, libraryScopeIsCurrent)
                        }
                            .also { library ->
                                _state.update { current ->
                                    if (libraryScopeIsCurrent()) {
                                        current.copy(libraryGames = library)
                                    } else {
                                        current
                                    }
                                }
                                if (libraryScopeIsCurrent()) accountLibrary.value = session to library
                            }
                    }
                    val providerCatalog = catalogDeferred.await()
                    val main = mainDeferred?.await()?.getOrElse { error ->
                        recordDebugEvent("catalog", "Main panel refresh failed; using catalog fallback error=${error.debugMessage()}")
                        providerCatalog.games
                    } ?: providerCatalog.games
                    val gfnThursdayGames = gfnThursdayCatalogGames(main)
                    val newlyAddedCatalog = when {
                        gfnThursdayGames.isNotEmpty() ->
                            catalogResultWithGfnThursdayGames(providerCatalog, gfnThursdayGames)
                        initialNewlyAddedQuery -> providerCatalog
                        else -> try {
                            withContext(Dispatchers.IO) {
                                withGfnCatalogAuth(session) { token ->
                                    catalogRepository.browseCatalog(
                                        token = token,
                                        providerStreamingBaseUrl = baseUrl,
                                        searchQuery = "",
                                        sortId = NEWLY_ADDED_CATALOG_SORT_ID,
                                        filterIds = emptyList(),
                                        maxPages = 1,
                                        includeSupplementalPublicVariants = false,
                                    )
                                }
                            }
                        } catch (error: CancellationException) {
                            throw error
                        } catch (error: Exception) {
                            recordDebugEvent("catalog", "Newly added hero refresh failed error=${error.debugMessage()}")
                            cachedNewlyAdded
                        }
                    }
                    val catalog = if (initialNewlyAddedQuery) {
                        newlyAddedCatalog ?: providerCatalog
                    } else {
                        providerCatalog
                    }
                    if (initialNewlyAddedQuery) publishStoreCatalog(catalog)
                    newlyAddedCatalog?.let { newest ->
                        _state.update { current ->
                            if (current.authSession?.user?.userId == session.user.userId) {
                                current.copy(newlyAddedGames = newest.games)
                            } else {
                                current
                            }
                        }
                    }
                    val library = libraryDeferred.await()
                    // Account-library pages own membership; Home and Store are separate views.
                    val mergedLibrary = library
                    recordDebugEvent(
                        "catalog",
                        "Library counts raw=${library.size} main=${main.size} mainOwned=${main.count(::isGameInLibrary)} " +
                            "catalog=${catalog.games.size} catalogOwned=${catalog.games.count(::isGameInLibrary)} " +
                            "gfnThursday=${gfnThursdayGames.size} merged=${mergedLibrary.size} " +
                            "activeFilters=${state.value.libraryFilterIds.sorted().joinToString(",").ifBlank { "none" }}",
                    )
                    check(libraryScopeIsCurrent()) { "The catalog changed. Restart the library refresh." }
                    withContext(Dispatchers.IO) {
                        catalogCacheStore.saveMainGames(session.user.userId, baseUrl, main)
                        catalogCacheStore.saveLibraryGames(session.user.userId, baseUrl, mergedLibrary)
                        catalogCacheStore.saveCatalog(
                            userId = session.user.userId,
                            providerStreamingBaseUrl = baseUrl,
                            searchQuery = initialCatalogSearch,
                            sortId = initialCatalogSortId,
                            filterIds = initialCatalogFilterIds,
                            result = catalog,
                        )
                        newlyAddedCatalog?.let { newest ->
                            catalogCacheStore.saveCatalog(
                                userId = session.user.userId,
                                providerStreamingBaseUrl = baseUrl,
                                searchQuery = "",
                                sortId = NEWLY_ADDED_CATALOG_SORT_ID,
                                filterIds = emptyList(),
                                result = newest,
                            )
                        }
                    }
                    Triple(mergedLibrary, catalog, newlyAddedCatalog)
                }
            }.onSuccess { (library, catalog, newlyAddedCatalog) ->
                _state.update { current ->
                    if (
                        libraryScopeIsCurrent() &&
                        current.catalogSearch == initialCatalogSearch &&
                        current.catalogSortId == initialCatalogSortId &&
                        current.catalogFilterIds == initialCatalogFilterIds
                    ) {
                        current.copy(
                            // The browse result owns catalogue order and filtering. MainV2 is
                            // supplemental metadata and must never replace a user-sorted page.
                            games = catalog.games,
                            newlyAddedGames = newlyAddedCatalog?.games ?: current.newlyAddedGames,
                            libraryGames = library,
                            catalogResult = catalog,
                            loadingGames = false,
                            catalogQueryLoading = false,
                            error = null,
                        )
                    } else {
                        current
                    }
                }
                catalogRetryJob?.cancel()
                catalogRetryAttempt = 0
                catalogLoadFailed = false
                refreshActiveSession()
            }.onFailure { error ->
                if (error is CancellationException) return@onFailure
                catalogLoadFailed = true
                _state.update { current ->
                    val hasUsableGames =
                        !cachedMain.isNullOrEmpty() ||
                        !cachedLibrary.isNullOrEmpty() ||
                        !cachedCatalog?.games.isNullOrEmpty() ||
                        current.games.isNotEmpty() ||
                        current.libraryGames.isNotEmpty() ||
                        current.catalogResult.games.isNotEmpty()
                    current.copy(
                        loadingGames = false,
                        catalogQueryLoading = false,
                        error = if (hasUsableGames) null else catalogLoadErrorMessage(error, "Failed to load games"),
                    )
                }
                recordDebugEvent("catalog", "Catalog load failed error=${error.debugMessage()}")
                if (shouldScheduleCatalogRetry(error, catalogRetryAttempt)) {
                    scheduleCatalogRetry()
                } else {
                    catalogRetryJob?.cancel()
                    // CloudMatch can still return a queue or running game when the catalog is blocked.
                    if (libraryScopeIsCurrent()) refreshActiveSession()
                }
            }
        }
        subscriptionJob.join()
        accountConnectorsJob.join()
        regionsJob.join()
    }

    private fun refreshCatalogDebounced(debounceSearch: Boolean = false) {
        gamesJob?.cancel()
        gamesJob = viewModelScope.launch {
            val auth = state.value.authSession ?: return@launch
            val baseUrl = effectiveStreamingBaseUrl(auth)
            val searchQuery = state.value.catalogSearch
            val sortId = state.value.catalogSortId
            val filterIds = state.value.catalogFilterIds
            val newlyAddedQuery = isNewlyAddedCatalogQuery(searchQuery, sortId, filterIds)
            val unboundedCachedCatalog = withContext(Dispatchers.IO) {
                catalogCacheStore.loadCatalog(
                    userId = auth.user.userId,
                    providerStreamingBaseUrl = baseUrl,
                    searchQuery = searchQuery,
                    sortId = sortId,
                    filterIds = filterIds,
                )
            }
            val cachedCatalog = if (androidTvProfile) {
                unboundedCachedCatalog?.copy(games = unboundedCachedCatalog.games.take(TV_INITIAL_CATALOG_GAME_LIMIT))
            } else {
                unboundedCachedCatalog
            }
            fun matchesQuery(current: OpenNowUiState): Boolean =
                current.authSession?.let { session ->
                    session.user.userId == auth.user.userId && session.provider == auth.provider &&
                        effectiveStreamingBaseUrl(session) == baseUrl
                } == true && current.catalogSearch == searchQuery &&
                    current.catalogSortId == sortId && current.catalogFilterIds == filterIds

            _state.update { current ->
                if (matchesQuery(current)) {
                    // A cached result that exists but holds no games still leaves the grid blank.
                    val hasGamesToShow = cachedCatalog?.games?.isNotEmpty() == true
                    current.copy(
                        loadingGames = catalogStillLoadingAfterCache(hasGamesToShow, keepRefreshVisible = false),
                        catalogQueryLoading = !hasGamesToShow,
                        catalogResult = cachedCatalog ?: current.catalogResult.copy(games = emptyList()),
                        games = cachedCatalog?.games ?: emptyList(),
                        error = null,
                    )
                } else {
                    current
                }
            }
            // Cache hits remain immediate. Wait for typing to pause before starting provider work.
            if (debounceSearch && searchQuery.isNotBlank()) delay(CATALOG_SEARCH_DEBOUNCE_MS)
            val previewFirstPage = cachedCatalog?.games.isNullOrEmpty() && !newlyAddedQuery &&
                CATALOG_FILTER_TOUCHSCREEN !in filterIds
            runCatching {
                withContext(Dispatchers.IO) {
                    coroutineScope {
                        val providerCatalogDeferred = async {
                            withGfnCatalogAuth(auth) { token ->
                                catalogRepository.browseCatalog(
                                    token = token,
                                    providerStreamingBaseUrl = baseUrl,
                                    searchQuery = searchQuery,
                                    sortId = sortId,
                                    filterIds = filterIds,
                                    maxPages = catalogPageLimit(
                                        androidTvProfile = androidTvProfile,
                                        filterIds = filterIds,
                                        searchQuery = searchQuery,
                                    ),
                                    includeSupplementalPublicVariants = !androidTvProfile,
                                    onFirstPage = if (previewFirstPage) {
                                        { firstPage ->
                                            if (isActive) _state.update { current ->
                                                if (matchesQuery(current) && current.games.isEmpty()) {
                                                    current.copy(
                                                        catalogResult = firstPage,
                                                        catalogQueryLoading = false,
                                                        games = firstPage.games,
                                                    )
                                                } else current
                                            }
                                        }
                                    } else {
                                        null
                                    },
                                )
                            }
                        }
                        val gfnThursdayDeferred: Deferred<Result<List<GameInfo>>>? = if (newlyAddedQuery) {
                            async {
                                try {
                                    Result.success(
                                        withGfnCatalogAuth(auth) { token ->
                                            catalogRepository.fetchGfnThursdayGames(
                                                token = token,
                                                providerStreamingBaseUrl = baseUrl,
                                                includeSupplementalPublicVariants = !androidTvProfile,
                                            )
                                        },
                                    )
                                } catch (error: CancellationException) {
                                    throw error
                                } catch (error: Exception) {
                                    Result.failure(error)
                                }
                            }
                        } else {
                            null
                        }
                        val providerCatalog = providerCatalogDeferred.await()
                        val gfnThursdayGames = gfnThursdayDeferred?.await()?.getOrElse { error ->
                            recordDebugEvent("catalog", "GFN Thursday refresh failed; using provider sort error=${error.debugMessage()}")
                            emptyList()
                        }.orEmpty()
                        catalogResultWithGfnThursdayGames(providerCatalog, gfnThursdayGames)
                    }
                }
            }.onSuccess { result ->
                _state.update {
                    if (matchesQuery(it)) {
                        it.copy(
                            catalogResult = result,
                            newlyAddedGames = if (newlyAddedQuery) result.games else it.newlyAddedGames,
                            loadingGames = false,
                            catalogQueryLoading = false,
                            games = result.games,
                        )
                    } else {
                        it
                    }
                }
                withContext(Dispatchers.IO) {
                    catalogCacheStore.saveCatalog(
                        userId = auth.user.userId,
                        providerStreamingBaseUrl = baseUrl,
                        searchQuery = searchQuery,
                        sortId = sortId,
                        filterIds = filterIds,
                        result = result,
                    )
                    if (newlyAddedQuery && sortId != NEWLY_ADDED_CATALOG_SORT_ID) {
                        catalogCacheStore.saveCatalog(
                            userId = auth.user.userId,
                            providerStreamingBaseUrl = baseUrl,
                            searchQuery = "",
                            sortId = NEWLY_ADDED_CATALOG_SORT_ID,
                            filterIds = emptyList(),
                            result = result,
                        )
                    }
                }
            }.onFailure { error ->
                if (error is CancellationException) return@onFailure
                _state.update { current ->
                    if (matchesQuery(current)) {
                        current.copy(
                            error = if (cachedCatalog?.games?.isNotEmpty() == true) null
                                else catalogLoadErrorMessage(error, "Catalog refresh failed"),
                            loadingGames = false,
                            catalogQueryLoading = false,
                        )
                    } else {
                        current
                    }
                }
            }
        }
    }

    private suspend fun <T> withGfnCatalogAuth(
        session: AuthSession,
        request: suspend (String) -> T,
    ): T {
        val current = state.value.authSession?.takeIf { it.isSameAuthAccount(session) }
            ?: throw CancellationException("The signed-in account changed")
        return retryGfnCatalogUnauthorized(current, refresh = { rejected ->
            val refreshed = try {
                authRepository.restore(removeExpiredSessionOnFailure = false, rejectedSession = rejected)
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                recordDebugEvent("auth", "Catalog sign-in refresh failed error=${error.debugMessage()}")
                throw error
            }
            if (refreshed != null) {
                _state.update { currentState ->
                    val active = authStore.activeSession()
                    if (currentState.authSession.isSameAuthAccount(rejected) && active.isSameAuthAccount(rejected)) {
                        currentState.copy(authSession = active, savedAccounts = savedAccountsSnapshot())
                    } else currentState
                }
            }
            val active = authStore.activeSession()
            if (!state.value.authSession.isSameAuthAccount(rejected) || !active.isSameAuthAccount(rejected)) {
                throw CancellationException("The signed-in account changed")
            }
            active.takeIf { refreshed != null }
        }, request = request)
    }

    private fun catalogLoadErrorMessage(error: Throwable, fallback: String): String =
        when (error) {
            is GfnGraphQlUnauthorizedException -> getApplication<Application>().getString(R.string.catalog_sign_in_rejected)
            is GfnGraphQlBlockedException -> getApplication<Application>().getString(R.string.catalog_request_blocked)
            else -> error.message ?: fallback
        }

    private fun showPrintedWasteSelector(game: GameInfo) {
        recordDebugEvent("queue", "Loading PrintedWaste selector game=${game.title}")
        _state.update {
            it.copy(
                pendingStoreChoiceGame = null,
                pendingPrintedWasteGame = game,
                printedWasteLoading = true,
                printedWasteQueue = null,
                printedWasteMapping = emptyMap(),
                printedWastePings = emptyMap(),
            )
        }
        startPrintedWasteQueueLoad(game)
    }

    private fun startPrintedWasteQueueLoad(game: GameInfo) {
        printedWasteLoadJob?.cancel()
        val auth = state.value.authSession ?: run {
            dismissPrintedWasteSelector()
            return
        }
        val cachedRegions = state.value.regions
        _state.update { it.copy(printedWasteLoading = true) }
        printedWasteLoadJob = viewModelScope.launch {
            val token = auth.tokens.idToken ?: auth.tokens.accessToken
            val queueRequest = async { fetchPrintedWasteSelectorData("queue", printedWasteRepository::fetchQueue) }
            val mappingRequest = async { fetchPrintedWasteSelectorData("mapping", printedWasteRepository::fetchServerMapping) }
            val regionsRequest = async {
                fetchPrintedWasteSelectorData("regional routes") {
                    serverInfoRepository.regions(token, auth.provider.streamingServiceUrl)
                }
            }

            val queue = queueRequest.await()
            val mapping = mappingRequest.await().orEmpty()
            val regions = regionsRequest.await().orEmpty().ifEmpty { cachedRegions }
            val routes = printedWasteZoneOptions(queue, mapping, regions, emptyMap(), queue?.nowEpochMs() ?: 0L)
                .flatMap { it.routingCandidates }.distinct()
            val pings = printedWasteRepository.pingRegions(routes.map { StreamRegion(name = it, url = it) })
                .associate { it.url to it.pingMs }

            currentCoroutineContext().ensureActive()
            val current = state.value
            if (current.pendingPrintedWasteGame !== game) return@launch
            if (current.authSession?.user?.userId != auth.user.userId || current.authSession.provider != auth.provider) {
                dismissPrintedWasteSelector()
                return@launch
            }

            val options = printedWasteZoneOptions(queue, mapping, regions, pings, queue?.nowEpochMs() ?: 0L)
            if (options.none { it.routingUrl != null }) {
                useDefaultForPrintedWasteMaintenance()
            } else {
                recordDebugEvent("queue", "PrintedWaste queue loaded zones=${options.size} usable=${options.count { it.routingUrl != null }}")
                _state.update {
                    it.copy(
                        printedWasteQueue = queue,
                        printedWasteMapping = mapping,
                        printedWastePings = pings,
                        regions = regions,
                        printedWasteLoading = false,
                    )
                }
            }
        }
    }

    private suspend fun <T : Any> fetchPrintedWasteSelectorData(source: String, fetch: suspend () -> T): T? = try {
        withTimeoutOrNull(7_000L) { fetch() }.also {
            if (it == null) recordDebugEvent("queue", "PrintedWaste $source request timed out")
        }
    } catch (error: CancellationException) {
        throw error
    } catch (error: Exception) {
        recordDebugEvent("queue", "PrintedWaste $source request failed: ${error.debugMessage()}")
        null
    }

    private suspend fun refreshActiveSession() {
        val auth = state.value.authSession ?: return
        val settings = effectiveStreamSettings()
        val token = auth.tokens.idToken ?: auth.tokens.accessToken
        if (state.value.streamStatus != "idle") return
        val baseUrl = effectiveStreamingBaseUrl(auth)
        val lookup = runCatching {
            val sessions = sessionRepository.getActiveSessions(token, baseUrl, settings)
            activeSessionLaunchConflict(sessions, launchAppId = null, settings = settings)
        }.onFailure { error ->
            if (error is CancellationException) throw error
            recordDebugEvent("queue", "Active session refresh failed error=${error.debugMessage()}")
        }
        _state.update { current ->
            if (current.authSession.isSameAuthAccount(auth) && effectiveStreamingBaseUrl(auth) == baseUrl) {
                current.withActiveSessionLookup(lookup)
            } else current
        }
    }

    private suspend fun resumeKnownActiveSession(
        auth: AuthSession,
        active: ActiveSessionInfo,
        settings: StreamSettings,
        baseUrl: String,
    ): SessionInfo {
        if (!active.matchesStreamSettings(settings)) {
            recordDebugEvent(
                "queue",
                "Explicit resume is using active session settings active=${active.debugSummary()} requested=${settings.debugSummary()}",
            )
        }
        if (active.isReadyForClaim()) {
            recordDebugEvent("queue", "Active session already ready for claim ${active.debugSummary()}")
            _state.update { it.copy(launchPhase = "Resuming session") }
            return claimActiveSessionOrContinuePolling(auth, active, settings)
        }

        val pending = active.toPendingSession(zone = "prod")
        recordDebugEvent("queue", "Hydrating active session before resume ${pending.debugSummary()}")
        val hydrated = runCatching {
            sessionRepository.pollSession(
                token = auth.gfnRequestToken(),
                streamingBaseUrl = active.streamingBaseUrl ?: baseUrl,
                serverIp = active.serverIp,
                zone = "prod",
                sessionId = active.sessionId,
                clientId = null,
                deviceId = null,
                settings = settings,
            )
        }.getOrElse { error ->
            recordDebugEvent("queue", "Resume hydrate failed session=${pending.shortDebugId()} error=${error.debugMessage()}")
            pending
        }
        val latest = mergeQueueSessionState(pending, hydrated)
        recordDebugEvent("queue", "Resume hydrate result ${latest.debugSummary()}")
        _state.update {
            it.copy(
                streamSession = latest,
                launchPhase = loadingPhaseFor(latest),
                queuePosition = stableQueueDisplayPosition(it, latest),
                queueAdActiveId = chooseQueueAdActiveId(it.queueAdActiveId, latest),
            )
        }
        if (latest.isReadyForStream()) {
            val hydratedActive = active.copy(
                status = latest.status,
                queuePosition = latest.queuePosition,
                seatSetupStep = latest.seatSetupStep,
                streamingBaseUrl = latest.streamingBaseUrl ?: active.streamingBaseUrl,
                serverIp = latest.serverIp,
                signalingUrl = latest.signalingUrl,
            )
            recordDebugEvent("queue", "Resume session became ready ${latest.debugSummary()}")
            _state.update { it.copy(launchPhase = "Resuming session") }
            return claimActiveSessionOrContinuePolling(auth, hydratedActive, settings)
        }
        return pollUntilReady(auth, latest, settings)
    }

    /**
     * The host builds its virtual input devices from this when the session is created, and never
     * revisits it. It must therefore agree with what [shouldUseNativeTouch] decides at stream time:
     * a session created as GAMEPAD_FRIENDLY has no touchscreen, and will silently drop perfectly
     * well-formed touch packets.
     */
    private suspend fun appLaunchModeFor(game: GameInfo?, settings: StreamSettings): Int {
        return resolveStreamInputModeAtLaunch(game, settings).appLaunchMode()
    }

    private fun StreamInputMode.appLaunchMode(): Int =
        if (this == StreamInputMode.NativeTouch) GfnAppLaunchMode.TOUCH_FRIENDLY else GfnAppLaunchMode.GAMEPAD_FRIENDLY

    fun chooseLaunchInputMode(mode: StreamInputMode, rememberForGame: Boolean = false) {
        launchInputModeChoice?.complete(LaunchInputModeChoice(mode, rememberForGame))
    }

    fun cancelLaunchInputModeChoice() {
        val choice = launchInputModeChoice ?: return
        if (choice.isCompleted) return
        choice.cancel()
        _state.update { current ->
            current.copy(
                awaitingLaunchInputModeChoice = false,
                streamStatus = "idle",
                streamInputModeAtLaunch = null,
                activeStreamSettings = null,
                streamSession = null,
                streamGame = null,
                launchPhase = "",
                queuePosition = null,
                queueAdActiveId = null,
                streamLaunchMinimized = false,
                page = current.streamReturnPage ?: AppPage.Home,
                streamReturnPage = null,
            )
        }
    }

    /** Resolve a new host's input before creating it; resuming an existing host cannot add touch. */
    private suspend fun prepareNewSessionInput(game: GameInfo?, settings: StreamSettings): StreamSettings {
        val mode = resolveStreamInputModeAtLaunch(game, settings, allowWebsiteClientOverride = true)
        val resolvedSettings = settings.forStreamInputMode(mode)
        // Keep user's settings intact on native touch launch
        _state.update { it.copy(activeStreamSettings = resolvedSettings) }
        return resolvedSettings
    }

    private suspend fun resolveStreamInputModeAtLaunch(
        game: GameInfo?,
        settings: StreamSettings,
        allowWebsiteClientOverride: Boolean = false,
    ): StreamInputMode {
        _state.value.streamInputModeAtLaunch?.let { return it }
        val providerSettings = settings.forProviderInput(_state.value.authSession?.provider?.code)
        val nativeTouchAvailable = !androidTvProfile && shouldUseNativeTouch(
            _state.value.settings.androidTouch.effectiveNativeTouchMode(),
            game,
            if (allowWebsiteClientOverride) providerSettings.forStreamInputMode(StreamInputMode.NativeTouch)
            else providerSettings,
        )
        val connection = connectedPhysicalKeyboardMouse()
        val mode = chooseStreamInputModeAtStart(
            nativeTouchAvailable = nativeTouchAvailable,
            keyboardMouseConnected = connection.connected,
            rememberedMode = gameInputModeStore.load(game?.id),
            promptForChoice = shouldPromptForLaunchInputMode(
                nativeTouchAvailable = nativeTouchAvailable,
                catalogTouchSupported = game?.let(::catalogClaimsTouchSupport) == true,
                keyboardMouseConnected = connection.connected,
                websiteClientMode = allowWebsiteClientOverride && providerSettings.browserClientMode,
            ),
        ) {
            val choice = CompletableDeferred<LaunchInputModeChoice>()
            launchInputModeChoice = choice
            _state.update { it.copy(awaitingLaunchInputModeChoice = true) }
            try {
                val selected = choice.await()
                if (selected.rememberForGame) gameInputModeStore.save(game?.id, selected.mode)
                selected.mode
            } finally {
                if (launchInputModeChoice === choice) {
                    launchInputModeChoice = null
                    _state.update { it.copy(awaitingLaunchInputModeChoice = false) }
                }
                choice.cancel()
            }
        }
        recordDebugEvent("input", "Launch input mode=$mode mouse=${connection.mouseConnected} keyboard=${connection.keyboardConnected} nativeTouchAvailable=$nativeTouchAvailable")
        _state.update { current -> current.copy(streamInputModeAtLaunch = mode) }
        return mode
    }

    private suspend fun claimActiveSessionOrContinuePolling(
        auth: AuthSession,
        active: ActiveSessionInfo,
        settings: StreamSettings,
        recoveryMode: Boolean = false,
    ): SessionInfo {
        return try {
            // Claiming re-sends the session request body, so repeating the mode the session was
            // created with keeps it from being downgraded mid-flight.
            val mode = resolveStreamInputModeAtLaunch(_state.value.streamGame, settings)
            sessionRepository.claimSession(
                token = auth.gfnRequestToken(),
                active = active,
                settings = settings.forStreamInputMode(mode),
                appLaunchMode = mode.appLaunchMode(),
                recoveryMode = recoveryMode,
            )
        } catch (error: SessionClaimNotReadyException) {
            val fallback = active.toPendingSession(zone = "prod")
            val latest = error.latestSession?.let { mergeQueueSessionState(fallback, it) } ?: fallback
            if (isTerminalSessionStatus(latest.status)) {
                throw TerminalSessionStatusException(latest.status, latest)
            }
            recordDebugEvent("queue", "Claim stayed pending; continuing queue polling ${latest.debugSummary()}")
            _state.update {
                it.copy(
                    streamSession = latest,
                    activeStreamSettings = settings,
                    launchPhase = loadingPhaseFor(latest),
                    queuePosition = stableQueueDisplayPosition(it, latest),
                    queueAdActiveId = chooseQueueAdActiveId(it.queueAdActiveId, latest),
                )
            }
            pollUntilReady(auth, latest, settings)
        }
    }

    private suspend fun pollUntilReady(auth: AuthSession, created: SessionInfo, settings: StreamSettings): SessionInfo {
        val pollAuth = GfnQueuePollAuth(
            account = auth,
            active = authStore::activeSession,
            elapsedMs = SystemClock::elapsedRealtime,
            refresh = { rejected ->
                authRepository.restore(removeExpiredSessionOnFailure = false, rejectedSession = rejected)
            },
        )
        var latest = created
        var pollCount = 0
        val queueTrend = QueueTrendEstimator(created.sessionId)
        fun updateWaitEstimate(session: SessionInfo) {
            val position = queueDisplayPosition(session)
                .takeUnless { session.isReadyForStream() || session.adState?.isQueuePaused == true }
            _queueWait.value = queueTrend.observe(position, SystemClock.elapsedRealtime())
        }
        val launchBase = created.streamingBaseUrl ?: effectiveStreamingBaseUrl()
        var assignedPollBase = created.sessionControlPollBaseUrl()
        if (isTerminalSessionStatus(latest.status)) {
            throw TerminalSessionStatusException(latest.status, latest)
        }
        recordDebugEvent("queue", "Begin polling ${latest.debugSummary()}")
        recordDebugEvent("queue", "Queue poll target=${hostForDebug(assignedPollBase ?: launchBase)}")
        updateWaitEstimate(latest)
        _state.update {
            it.copy(
                streamSession = latest,
                launchPhase = loadingPhaseFor(latest),
                queuePosition = stableQueueDisplayPosition(it, latest),
                queueAdActiveId = chooseQueueAdActiveId(it.queueAdActiveId, latest),
            )
        }
        while (!latest.isReadyForStream()) {
            val waitMs = if (shouldWaitForQueueAdPlayback(latest.adState)) 30_000L else 2_000L
            if (waitMs > 2_000L) {
                recordDebugEvent(
                    "queue",
                    "Waiting for queue ad playback session=${latest.shortDebugId()} ads=${sessionAdItems(latest.adState).size} paused=${latest.adState?.isQueuePaused} message=${latest.adState?.message.orEmpty()}",
                )
            }
            if (waitMs > 2_000L) {
                var elapsedMs = 0L
                while (elapsedMs < waitMs) {
                    kotlinx.coroutines.delay(500L)
                    elapsedMs += 500L
                    state.value.streamSession
                        ?.takeIf { it.sessionId == latest.sessionId }
                        ?.let { latest = mergeQueueSessionState(latest, it) }
                    if (!shouldWaitForQueueAdPlayback(latest.adState) || latest.isReadyForStream()) {
                        break
                    }
                }
            } else {
                kotlinx.coroutines.delay(waitMs)
            }
            if (latest.isReadyForStream()) {
                break
            }
            pollCount += 1
            val pollTarget = assignedPollBase ?: launchBase
            val polled = try {
                pollAuth.poll { token ->
                    sessionRepository.pollSession(
                        token = token,
                        streamingBaseUrl = pollTarget,
                        serverIp = null,
                        zone = latest.zone,
                        sessionId = latest.sessionId,
                        clientId = latest.clientId,
                        deviceId = latest.deviceId,
                        settings = settings,
                    )
                }
            } catch (e: Exception) {
                if (e is CancellationException) throw e
                if (shouldStopGfnQueuePolling(e)) {
                    recordDebugEvent("queue", "Poll #$pollCount stopped after provider rejection: ${e.debugMessage()}")
                    throw e
                }
                recordDebugEvent("queue", "Poll #$pollCount failed on ${hostForDebug(pollTarget)}: ${e.message}. Retrying the same host in 2 seconds...")
                kotlinx.coroutines.delay(2_000L)
                continue
            }
            polled.sessionControlPollBaseUrl()?.let { nextPollBase ->
                if (nextPollBase != assignedPollBase) {
                    recordDebugEvent("queue", "Next queue poll target=${hostForDebug(nextPollBase)} from sessionControlInfo.ip")
                }
                assignedPollBase = nextPollBase
            }
            latest = mergeQueueSessionState(latest, polled)
            recordDebugEvent("queue", "Poll #$pollCount target=${hostForDebug(pollTarget)} result ${latest.debugSummary()}")
            if (isTerminalSessionStatus(latest.status)) {
                recordDebugEvent("queue", "Polling stopped at terminal session status=${latest.status} ${latest.shortDebugId()}")
                _queueWait.value = null
                throw TerminalSessionStatusException(latest.status, latest)
            }
            updateWaitEstimate(latest)
            val activeAuth = authStore.activeSession()?.takeIf { it.isSameAuthAccount(auth) }
                ?: throw CancellationException("The signed-in account changed")
            _state.update {
                if (!it.authSession.isSameAuthAccount(auth)) return@update it
                it.copy(
                    authSession = it.authSession?.copy(tokens = activeAuth.tokens),
                    streamSession = latest,
                    launchPhase = loadingPhaseFor(latest),
                    queuePosition = stableQueueDisplayPosition(it, latest),
                    queueAdActiveId = chooseQueueAdActiveId(it.queueAdActiveId, latest),
                )
            }
        }
        _queueWait.value = null
        recordDebugEvent("queue", "Polling complete after $pollCount polls ${latest.debugSummary()}")
        return latest
    }

    private fun effectiveStreamingBaseUrl(sessionOverride: AuthSession? = null): String {
        val snapshot = state.value
        val provider = sessionOverride?.provider ?: snapshot.authSession?.provider ?: snapshot.selectedProvider
        return provider.streamingBaseForLaunch(snapshot.settings.stream.region)
    }

    private fun shouldUsePrintedWasteQueue(auth: AuthSession): Boolean {
        val tier = state.value.subscriptionInfo?.membershipTier ?: state.value.authSession?.user?.membershipTier
        return shouldUsePrintedWasteQueue(
            hideServerSelector = state.value.settings.hideServerSelector,
            providerCode = auth.provider.code,
            providerStreamingServiceUrl = auth.provider.streamingServiceUrl,
            effectiveStreamingBaseUrl = effectiveStreamingBaseUrl(auth),
            membershipTier = tier,
        )
    }

    private fun chooseQueueAdActiveId(currentId: String?, session: SessionInfo?): String? {
        val ads = sessionAdItems(session?.adState)
        if (!isSessionAdsRequired(session?.adState) || ads.isEmpty()) return null
        return ads.firstOrNull { it.adId == currentId }?.adId ?: ads.first().adId
    }

    private fun loadingPhaseFor(session: SessionInfo): String =
        when {
            queueDisplayPosition(session) != null || session.seatSetupStep == 1 -> "Queue"
            session.seatSetupStep in 3..4 -> "Setting up rig"
            session.seatSetupStep == 5 -> "Connecting stream"
            session.status == 0 || session.status == 1 -> "Checking queue"
            else -> "Setting up rig"
        }

    private fun ActiveSessionInfo.toPendingSession(zone: String): SessionInfo {
        val host = serverIp.orEmpty()
        val signalingServer = when {
            host.isBlank() -> ""
            host.contains(":") -> host
            else -> "$host:443"
        }
        return SessionInfo(
            sessionId = sessionId,
            status = status,
            queuePosition = queuePosition,
            seatSetupStep = seatSetupStep,
            zone = zone,
            streamingBaseUrl = streamingBaseUrl,
            serverIp = host,
            signalingServer = signalingServer,
            signalingUrl = signalingUrl ?: host.takeIf { it.isNotBlank() }?.let { "wss://$it:443/nvst/" }.orEmpty(),
            gpuType = gpuType,
            deviceId = authStore.stableDeviceId(),
        )
    }

    private fun SessionInfo.toActiveRecoverySession(
        fallbackActive: ActiveSessionInfo?,
        settings: StreamSettings,
    ): ActiveSessionInfo? {
        val appId = fallbackActive?.takeIf { it.sessionId == sessionId }?.appId ?: fallbackActive?.appId ?: return null
        return knownSessionRecoveryCandidate(
            session = this,
            appId = appId,
            fallbackActive = fallbackActive,
            settings = settings,
        )
    }

    private fun shouldSendAccountLinked(game: GameInfo, variant: GameVariant?): Boolean {
        return shouldLaunchWithAccountLinked(game, variant)
    }

    private fun normalizeLaunchError(error: Throwable, gameTitle: String? = null): String =
        gfnQueueUnavailableMessage(error)?.let { getApplication<Application>().getString(it) }
            ?: normalizeLaunchErrorMessage(error, gameTitle)

    private fun AuthSession.toSavedAccount(): SavedAccount =
        SavedAccount(
            userId = user.userId,
            displayName = user.displayName,
            email = user.email,
            avatarUrl = user.avatarUrl,
            membershipTier = user.membershipTier,
            providerCode = provider.code,
        )

    private fun AuthSession.withSubscriptionTier(subscription: SubscriptionInfo?): AuthSession {
        val tier = subscription?.membershipTier?.takeIf { it.isNotBlank() } ?: return this
        return if (user.membershipTier == tier) this else copy(user = user.copy(membershipTier = tier))
    }

    private fun persistSubscriptionTier(session: AuthSession, subscription: SubscriptionInfo?) {
        val saved = authStore.activeSession()?.takeIf { it.isSameAuthAccount(session) } ?: return
        val enriched = saved.withSubscriptionTier(subscription)
        if (enriched != saved) authStore.updateSessionIfUnchanged(saved, enriched)
    }

    private fun savedAccountsSnapshot(): List<SavedAccount> =
        authStore.state.value.sessions.map { session -> session.toSavedAccount() }
}

internal fun externalLaunchIdFromParts(
    extras: List<String?>,
    scheme: String?,
    host: String?,
    pathSegments: List<String>,
    schemeSpecificPart: String?,
    queryParameters: Map<String, String?>,
): String? {
    val normalizedScheme = scheme.orEmpty().lowercase(Locale.US)
    val uriCandidates = if (normalizedScheme == "opennow") {
        buildList {
            add(queryParameters["id"])
            add(queryParameters["appId"])
            add(queryParameters["launchAppId"])
            val routeHost = host.orEmpty()
            if (routeHost.equals("launch", ignoreCase = true)) {
                add(pathSegments.firstOrNull())
            } else if (routeHost.isNotBlank()) {
                add(routeHost)
            }
            if (pathSegments.firstOrNull()?.equals("launch", ignoreCase = true) == true) {
                add(pathSegments.getOrNull(1))
            }
            add(pathSegments.lastOrNull())
            add(schemeSpecificPart)
        }
    } else {
        emptyList()
    }
    return (extras + uriCandidates).firstNotNullOfOrNull { it.normalizedExternalLaunchId() }
}

private fun String?.normalizedExternalLaunchId(): String? {
    val trimmed = this?.trim()?.trim('/', '?', '#') ?: return null
    if (trimmed.isBlank() || trimmed.equals("launch", ignoreCase = true)) return null
    val cleaned = trimmed
        .removePrefix("//")
        .substringBefore('#')
        .substringBefore('?')
        .trim('/')
    if (cleaned.isBlank() || cleaned.equals("launch", ignoreCase = true)) return null
    return cleaned.split('/').lastOrNull { it.isNotBlank() && !it.equals("launch", ignoreCase = true) }
}

private fun shortDebugId(value: String?): String {
    val text = value.orEmpty()
    if (text.length <= 12) return text
    return "${text.take(6)}...${text.takeLast(4)}"
}

private fun hostForDebug(url: String?): String =
    runCatching { Uri.parse(url.orEmpty()).host.orEmpty() }
        .getOrDefault("")
        .ifBlank { url.orEmpty().take(80) }

private fun Throwable.debugMessage(): String {
    val type = javaClass.simpleName.ifBlank { "Throwable" }
    val text = message.orEmpty()
        .lineSequence()
        .joinToString(" ") { it.trim() }
        .take(DEBUG_EVENT_MESSAGE_LIMIT)
    return if (text.isBlank()) type else "$type: $text"
}

private fun StreamSettings.debugSummary(): String =
    "res=$resolution aspect=$aspectRatio fps=$fps bitrate=$maxBitrateMbps codec=$codec color=${colorQuality.name} hdr=$hdrEnabled l4s=$enableL4S nvst=$experimentalNvst browser=$browserClientMode sharp=$streamSharpeningEnabled"

private fun StreamRuntimeStats.hasDebugValues(): Boolean =
    bitrateKbps != null ||
        availableIncomingBitrateKbps != null ||
        pingMs != null ||
        fps != null ||
        receivedFps != null ||
        decodedFps != null ||
        processCpuPercent != null ||
        !resolution.isNullOrBlank() ||
        !codec.isNullOrBlank()

private fun StreamRuntimeStats.debugSummary(): String =
    "bitrateKbps=${bitrateKbps ?: 0} availableIncomingBitrateKbps=${availableIncomingBitrateKbps ?: -1} " +
        "pingMs=${pingMs ?: -1} fps=${fps ?: 0} receivedFps=${receivedFps ?: 0} decodedFps=${decodedFps ?: 0} " +
        "decodeMs=${decodeMs.diagnosticMetric()} jitterMs=${jitterMs.diagnosticMetric()} packetLossPct=${packetLossPct.diagnosticMetric()} " +
        "packetsLostDelta=${packetsLostDelta ?: -1} packetsReceivedDelta=${packetsReceivedDelta ?: -1} " +
        "processCpuPct=${processCpuPercent.diagnosticMetric()} deviceCpuCapacityPct=${deviceCpuCapacityPercent.diagnosticMetric()} cpuCores=${cpuLogicalCoreCount ?: 0} " +
        "resolution=${resolution.orEmpty()} codec=${codec.orEmpty()}"

private fun TimedStreamRuntimeStats.debugSummary(nowMs: Long): String {
    val ageMs = (nowMs - capturedAtMs).coerceAtLeast(0L)
    return "capturedAt=${diagnosticTimestamp(capturedAtMs)} ageMs=$ageMs session=${shortDebugId(sessionId)} ${stats.debugSummary()}"
}

private fun SessionInfo.shortDebugId(): String = shortDebugId(sessionId)

private fun SessionInfo.debugSummary(): String =
    "id=${shortDebugId()} status=$status ready=${isReadyForStream()} queue=${queuePosition ?: "-"} seat=${seatSetupStep ?: "-"} adsRequired=${isSessionAdsRequired(adState)} ads=${sessionAdItems(adState).size} paused=${adState?.isQueuePaused} base=${hostForDebug(streamingBaseUrl)} server=${serverIp.take(80)}"

private fun ActiveSessionInfo.shortDebugId(): String = shortDebugId(sessionId)

private fun ActiveSessionInfo.debugSummary(): String =
    "id=${shortDebugId()} app=$appId status=$status queue=${queuePosition ?: "-"} seat=${seatSetupStep ?: "-"} base=${hostForDebug(streamingBaseUrl)} server=${serverIp.orEmpty().take(80)} res=${resolution.orEmpty()} fps=${fps ?: 0}"

private fun NegotiatedStreamProfile.debugSummary(): String =
    "res=${resolution.orEmpty()} fps=${fps ?: 0} codec=${codec?.name.orEmpty()} color=${colorQuality?.name.orEmpty()} l4s=$enableL4S reflex=$enableReflex"

private fun SessionMonitorSnapshot.debugSummary(): String =
    "requested=${requestedResolution.orEmpty()}@${requestedFps ?: 0} " +
        "returned=${returnedResolution.orEmpty()}@${returnedFps ?: 0} final=${finalSelectedResolution.orEmpty()}"

private fun StreamingFeatures.debugSummary(): String =
    "reflex=$reflex bitDepth=$bitDepth chroma=$chromaFormat l4s=$enabledL4S hdr=$trueHdr"

private fun Double?.diagnosticMetric(): String =
    this?.takeIf(Double::isFinite)?.let { (kotlin.math.round(it * 10.0) / 10.0).toString() } ?: "unknown"
