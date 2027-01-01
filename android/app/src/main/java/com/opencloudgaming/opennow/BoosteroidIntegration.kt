package com.opencloudgaming.opennow

import android.app.Application
import android.view.KeyEvent
import android.view.MotionEvent
import androidx.compose.runtime.Composable
import com.opencloudgaming.opennow.xbox.XboxController
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.Flow

internal fun createPartners(
    application: Application,
    scope: CoroutineScope,
    record: PartnerDiagnosticSink,
): List<PartnerIntegration> = listOfNotNull(
    createBoosteroidPartner(application, scope, record),
    XboxController(application, scope, PartnerDiagnostics(XBOX_PROVIDER_CODE, record)),
)

internal const val XBOX_PROVIDER_CODE = "XBOX"
internal const val XBOX_GAME_PREFIX = "xbox:"
internal val xboxLoginProvider = LoginProvider("xbox", XBOX_PROVIDER_CODE, "Xbox Cloud Gaming", "")
internal val XBOX_RESOLUTIONS = setOf("1280x720", "1920x1080")
internal val GameInfo.partnerCode: String?
    get() = when {
        isBoosteroidGame -> BOOSTEROID_PROVIDER_CODE
        id.startsWith(XBOX_GAME_PREFIX) -> XBOX_PROVIDER_CODE
        else -> null
    }
internal val GameInfo.needsXboxGame get() = partnerCode == XBOX_PROVIDER_CODE && !xboxOwned
internal val GameInfo.isPartnerGame get() = partnerCode != null
internal val OpenNowUiState.xboxActive get() = partner.active && partner.account?.providerCode == XBOX_PROVIDER_CODE

internal const val BOOSTEROID_PROVIDER_CODE = "BOOSTEROID"
internal const val BOOSTEROID_GAME_PREFIX = "boosteroid:"
internal val BOOSTEROID_RESOLUTIONS = setOf("1280x720", "1920x1080", "2560x1440", "3840x2160")

internal val boosteroidLoginProvider = LoginProvider(
    idpId = "boosteroid",
    code = BOOSTEROID_PROVIDER_CODE,
    displayName = "Boosteroid",
    streamingServiceUrl = "",
)

enum class PartnerLaunchStage { Starting, Preparing, Waiting, Connecting }

data class PartnerLaunch(
    val game: GameInfo,
    val stage: PartnerLaunchStage = PartnerLaunchStage.Starting,
    val position: Int? = null,
    val estimatedWaitSeconds: Int? = null,
    val waitingSinceMs: Long? = null,
    val minimized: Boolean = false,
    // A local launch key lets the shared queue track retries without exposing provider session paths.
    val launchId: String = java.util.UUID.randomUUID().toString(),
)

data class PartnerPresentation(
    val active: Boolean = false,
    val account: SavedAccount? = null,
    val loginPrompt: DeviceLoginPrompt? = null,
    val signingIn: Boolean = false,
    val signInProgress: Int? = null,
    val xboxRouting: XboxRouting = XboxRouting(),
    val cloudPlaytime: CloudPlaytime? = null,
    val error: Int? = null,
    val store: List<GameInfo> = emptyList(),
    val newlyAddedGames: List<GameInfo> = emptyList(),
    val library: List<GameInfo> = emptyList(),
    val search: String = "",
    val loading: Boolean = false,
    val selectedGame: GameInfo? = null,
    val resumable: ActiveSessionInfo? = null,
    val streamStatus: String = "idle",
    val launch: PartnerLaunch? = null,
    val streamSettings: StreamSettings? = null,
    val configuredStreamSettings: StreamSettings? = null,
)

internal typealias PartnerDiagnosticSink = (provider: String, message: String, failed: Boolean) -> Unit

internal interface PartnerIntegration {
    val providerCode: String
    val presentation: Flow<PartnerPresentation>
    val active: Boolean
    val busy: Boolean

    fun selectXboxRouting(routing: XboxRouting) = Unit
    fun signInOrSwitch()
    fun cancelSignIn()
    fun switchAway()
    fun signOut()
    fun refresh()
    fun retryFailedCatalog() = Unit
    fun search(query: String)
    fun updateStreamSettings(settings: StreamSettings)
    fun selectGame(game: GameInfo?)
    fun setInstalled(game: GameInfo, installed: Boolean)
    fun syncLibrary(platform: String)
    fun play(game: GameInfo, settings: StreamSettings)
    fun resume(settings: StreamSettings)
    fun setLaunchMinimized(minimized: Boolean) = Unit
    fun stop()
    fun dismissError()
    fun dispatchKey(event: KeyEvent): Boolean
    fun dispatchMotion(event: MotionEvent): Boolean
    fun releaseInput()

    @Composable
    fun LaunchDialogs() = Unit

    @Composable
    fun Stream(state: OpenNowUiState, viewModel: OpenNowViewModel)
}

/** The shared UI can show provider data without putting it into NVIDIA's auth or session state. */
internal fun OpenNowUiState.withPartnerPresentation(partner: PartnerPresentation): OpenNowUiState {
    if (!partner.active) {
        return copy(
            partner = partner,
            savedAccounts = savedAccounts + listOfNotNull(partner.account),
        )
    }

    val xbox = partner.account?.providerCode == XBOX_PROVIDER_CODE
    val streaming = partner.streamStatus != "idle"
    val minimized = partner.streamStatus == "queue" && partner.launch?.minimized == true
    return copy(
        partner = partner,
        authSession = null,
        savedAccounts = savedAccounts + listOfNotNull(partner.account),
        page = if (streaming && !minimized) AppPage.Stream else page,
        settings = partner.configuredStreamSettings?.let { configured ->
            val stream = if (xbox) {
                configured.withRecordingOptionsFrom(settings.stream)
            } else configured
            settings.copy(stream = stream, streamPreset = StreamPreset.Custom)
        } ?: settings,
        subscriptionInfo = null,
        accountConnectors = emptyList(),
        loadingAccountConnectors = false,
        connectorActionStore = null,
        regions = emptyList(),
        games = partner.store,
        newlyAddedGames = partner.newlyAddedGames,
        libraryGames = partner.library,
        // A saved launcher filter (e.g. Steam) can otherwise hide every Xbox game.
        libraryFilterIds = if (xbox) xboxLibraryFilterIds else libraryFilterIds,
        librarySearch = if (xbox) xboxLibrarySearch else librarySearch,
        queuedGameKeys = emptyList(),
        dismissedContinuePlaying = emptyMap(),
        catalogResult = CatalogBrowseResult(partner.store, searchQuery = partner.search),
        catalogSearch = partner.search,
        catalogSortId = CATALOG_SORT_DEFAULT,
        catalogFilterIds = emptyList(),
        loadingGames = partner.loading,
        catalogQueryLoading = partner.loading && partner.search.isNotBlank(),
        selectedGame = partner.selectedGame,
        selectedGameRail = null,
        removingLibraryGameId = null,
        activeSession = partner.resumable,
        activeSessionDecision = null,
        streamSession = null,
        streamGame = partner.launch?.game,
        activeStreamSettings = partner.streamSettings,
        streamStatus = partner.streamStatus,
        launchPhase = "",
        error = null,
        pendingStoreChoiceGame = null,
        pendingMembershipNotice = null,
        pendingGfnMembershipActivation = false,
        pendingBatteryOptimizationLaunch = null,
        pendingLaunchRecovery = null,
        pendingPrintedWasteGame = null,
        deviceLoginPrompt = null,
        queuePosition = partner.launch?.position,
        localTvConnector = LocalTvConnectorState(),
        streamLaunchMinimized = minimized,
        sessionReport = null,
    )
}

internal val GameInfo.isBoosteroidGame: Boolean
    get() = id.startsWith(BOOSTEROID_GAME_PREFIX)

internal val OpenNowUiState.activeCloudAccount: SavedAccount?
    get() = if (partner.active) partner.account else authSession?.let { session ->
        SavedAccount(
            userId = session.user.userId,
            displayName = session.user.displayName,
            email = session.user.email,
            avatarUrl = session.user.avatarUrl,
            membershipTier = session.user.membershipTier,
            providerCode = session.provider.code,
        )
    }

internal val OpenNowUiState.hasCloudAccount: Boolean
    get() = if (partner.active) partner.account != null else authSession != null

internal fun OpenNowUiState.withPartners(services: Array<PartnerPresentation>): OpenNowUiState {
    val current = services.firstOrNull { it.active } ?: PartnerPresentation()
    val signingIn = services.firstOrNull { it.signingIn }
    return withPartnerPresentation(current.copy(
        signingIn = signingIn != null,
        loginPrompt = signingIn?.loginPrompt,
        signInProgress = signingIn?.signInProgress,
        xboxRouting = services.firstOrNull { it.error != null }?.xboxRouting ?: current.xboxRouting,
        error = services.firstNotNullOfOrNull { it.error },
    )).copy(savedAccounts = savedAccounts + services.mapNotNull { it.account })
}
