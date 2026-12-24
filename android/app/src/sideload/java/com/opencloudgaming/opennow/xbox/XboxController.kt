package com.opencloudgaming.opennow.xbox

import android.app.Application
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import androidx.compose.runtime.*
import com.opencloudgaming.opennow.*
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.xbox.api.CloudTitle
import com.opencloudgaming.opennow.xbox.api.XCloudApiClient
import com.opencloudgaming.opennow.xbox.api.withXboxQueue
import com.opencloudgaming.opennow.xbox.auth.AuthRepository
import com.opencloudgaming.opennow.xbox.auth.XboxAuthAttempt
import com.opencloudgaming.opennow.xbox.auth.XboxRegionUnavailable
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update

internal fun CloudTitle.asGame(inLibrary: Boolean): GameInfo {
    val key = XBOX_GAME_PREFIX + productId
    return GameInfo(
        id = key, uuid = key, launchAppId = titleId, title = name,
        imageUrl = imageUrl.ifBlank { null }, genres = genres, tvBannerUrl = banner,
        publisherName = publisher, playType = "PLAY", playabilityState = "AVAILABLE",
        partnerPremiumMarker = premium,
        searchText = "$name $publisher Xbox".lowercase(),
        availableStores = listOf("XBOX"), isInLibrary = inLibrary,
        variants = listOf(GameVariant(key, "XBOX", librarySelected = inLibrary,
            libraryStatus = if (inLibrary) "IN_LIBRARY" else null)),
    )
}

internal fun xboxSettings(settings: StreamSettings) = StreamSettings(
    resolution = settings.resolution.takeIf { it in XBOX_RESOLUTIONS } ?: "1920x1080",
    maxBitrateMbps = settings.maxBitrateMbps.coerceIn(1, 150),
    colorQuality = ColorQuality.EightBit420,
)

internal class XboxController(
    application: Application,
    private val scope: CoroutineScope,
    private val diagnostics: PartnerDiagnostics,
) : PartnerIntegration {
    override val providerCode = XBOX_PROVIDER_CODE
    override val presentation = MutableStateFlow(PartnerPresentation())
    override val active get() = presentation.value.active
    override val busy get() = clearing?.isActive == true || presentation.value.signingIn || presentation.value.streamStatus != "idle"
    private val auth = AuthRepository(application, diagnostics)
    private val prefs = application.getSharedPreferences("opennow_xbox_library", 0)
    private val api by lazy { XCloudApiClient() }
    private var loginJob: Job? = null
    private var libraryJob: Job? = null
    private var detailsJob: Job? = null
    private val details = android.util.LruCache<String, XCloudApiClient.ProductMeta>(32)
    private var streamJob: Job? = null
    private var clearing: Job? = null
    private var games = emptyList<GameInfo>()
    private var host: String? = null
    private var routing = savedRouting()

    private fun savedRouting() = XboxRouting(
        XboxRegion.from(prefs.getString("region", null)),
        XboxSignInCountry.from(prefs.getString("signInCountry", null)),
    )

    private fun saveRouting(value: XboxRouting) {
        prefs.edit().putString("region", value.region.code)
            .putString("signInCountry", value.country.code).apply()
    }

    override fun selectXboxRouting(routing: XboxRouting) {
        if (busy) return
        libraryJob?.cancel()
        host = null
        this.routing = routing
        if (active) saveRouting(routing)
        presentation.update { it.copy(xboxRouting = routing) }
    }
    private var input: XboxInput? = null
    private var launch by mutableStateOf<XboxLaunch?>(null)

    init {
        if (auth.hasSavedRefreshToken()) {
            restore(auth.active)
            if (active) refresh()
        }
    }

    private fun account() = SavedAccount(
        userId = "xbox:me",
        displayName = auth.gamertag() ?: xboxLoginProvider.displayName,
        avatarUrl = auth.gamerpic(),
        membershipTier = "Cloud Gaming",
        providerCode = providerCode,
    )

    private fun restore(selected: Boolean) {
        val settings = StreamSettings(
            resolution = prefs.getString("resolution", null) ?: "1920x1080",
            maxBitrateMbps = prefs.getInt("bitrate", 75),
        )
        presentation.value = PartnerPresentation(
            active = selected, account = account(), xboxRouting = routing,
            configuredStreamSettings = xboxSettings(settings),
        )
    }

    private fun regionError(error: Exception): Int? = when {
        error is XboxHttpFailure && error.invalidCountry -> R.string.xbox_invalid_country
        error is XboxRegionUnavailable -> R.string.xbox_region_failed
        else -> null
    }

    override fun signInOrSwitch() {
        if (busy) return
        presentation.update { it.copy(signingIn = true, error = null, xboxRouting = routing) }
        loginJob = scope.launch {
            try {
                val saved = auth.hasSavedRefreshToken()
                XboxAuthAttempt(diagnostics, if (saved) "switch" else "login", routing).run {
                    if (!saved) {
                        auth.login(this, onApproved = {
                            presentation.update {
                                it.copy(loginPrompt = null, signInProgress = R.string.xbox_checking_access)
                            }
                        }) { code ->
                            val prompt = DeviceLoginPrompt(
                                userCode = code.userCode,
                                verificationUri = code.verificationUri,
                                expiresAt = System.currentTimeMillis() + code.expiresIn * 1000L,
                                copyCodeOnOpen = true,
                            )
                            presentation.update { it.copy(loginPrompt = prompt) }
                        }
                    }
                    step = "activate_account"
                    saveRouting(routing)
                    auth.active = true
                    restore(true)
                    refresh()
                }
            } catch (e: CancellationException) {
                throw e
            } catch (error: Exception) {
                currentCoroutineContext().ensureActive()
                presentation.update {
                    val message = regionError(error) ?: when {
                        it.signInProgress == null -> R.string.boosteroid_sign_in_failed
                        error is XboxHttpFailure && error.status == 403 -> R.string.xbox_access_denied
                        else -> R.string.xbox_connection_failed
                    }
                    it.copy(signingIn = false, loginPrompt = null, signInProgress = null, error = message)
                }
            }
        }
    }

    override fun cancelSignIn() {
        loginJob?.cancel()
        if (!active) routing = savedRouting()
        presentation.update { it.copy(signingIn = false, loginPrompt = null, signInProgress = null) }
    }

    override fun switchAway() {
        if (streamJob != null) return
        cancelSignIn()
        detailsJob?.cancel()
        libraryJob?.cancel()
        auth.active = false
        presentation.update { it.copy(active = false, selectedGame = null, loading = false, error = null) }
    }

    override fun signOut() {
        if (streamJob != null) return
        switchAway()
        games = emptyList()
        host = null
        routing = XboxRouting()
        prefs.edit().clear().apply()
        presentation.value = PartnerPresentation()
        clearing = scope.launch { auth.clearAuth() }
    }

    override fun refresh() {
        if (!active || busy) return
        libraryJob?.cancel()
        presentation.update { it.copy(loading = true, error = null) }
        libraryJob = scope.launch {
            var authorized = false
            try {
                val session = auth.credentials(routing)
                authorized = true
                presentation.update { it.copy(account = account()) }
                val catalog = api.fetchTitles(session.host, session.gsToken)
                host = catalog.host.takeIf { session.routing.region == XboxRegion.Auto }
                val added = prefs.getStringSet("added", emptySet()).orEmpty()
                val removed = prefs.getStringSet("removed", emptySet()).orEmpty()
                games = withContext(Dispatchers.Default) {
                    catalog.titles.map {
                        val key = XBOX_GAME_PREFIX + it.productId
                        it.asGame(key in added || ((it.isRecent || it.entitled) && key !in removed))
                    }
                }
                publish()
            } catch (e: CancellationException) {
                throw e
            } catch (error: Exception) {
                currentCoroutineContext().ensureActive()
                if (authorized) diagnostics.failure("catalog", error)
                if (!auth.hasSavedRefreshToken()) {
                    signOut()
                    presentation.update { it.copy(error = R.string.boosteroid_sign_in_expired) }
                } else {
                    val message = regionError(error) ?: R.string.boosteroid_catalog_failed
                    presentation.update { it.copy(loading = false, error = message) }
                }
            }
        }
    }

    private fun publish() {
        presentation.update { state ->
            state.copy(store = filtered(state.search), library = games.filter { it.isInLibrary }, loading = false,
                selectedGame = state.selectedGame?.let { old -> games.find { it.id == old.id }?.withDetails() })
        }
    }

    private fun filtered(query: String) = if (query.isBlank()) games else games.filter {
        it.searchText.orEmpty().contains(query.trim(), ignoreCase = true)
    }

    override fun search(query: String) {
        presentation.update { it.copy(search = query, store = filtered(query)) }
    }

    private fun GameInfo.withDetails(): GameInfo {
        val meta = details[id] ?: return this
        return copy(
            description = meta.description, longDescription = meta.longDescription,
            tvBannerUrl = meta.banner ?: tvBannerUrl ?: meta.screenshots.firstOrNull(), screenshotUrls = meta.screenshots,
            contentRatings = listOfNotNull(meta.rating),
        )
    }

    override fun selectGame(game: GameInfo?) {
        detailsJob?.cancel()
        val selected = game?.let { requested -> games.find { it.id == requested.id } }
        presentation.update { it.copy(selectedGame = selected?.withDetails()) }
        if (selected == null || details[selected.id] != null) return
        detailsJob = scope.launch {
            val meta = api.details(selected.id.removePrefix(XBOX_GAME_PREFIX)) ?: return@launch
            details.put(selected.id, meta)
            presentation.update { screen ->
                if (screen.selectedGame?.id != selected.id) screen
                else screen.copy(selectedGame = screen.selectedGame.withDetails())
            }
        }
    }

    override fun setInstalled(game: GameInfo, installed: Boolean) {
        if (games.none { it.id == game.id }) return
        val add = if (installed) "added" else "removed"
        val remove = if (installed) "removed" else "added"
        prefs.edit().putStringSet(add, prefs.getStringSet(add, emptySet()).orEmpty() + game.id)
            .putStringSet(remove, prefs.getStringSet(remove, emptySet()).orEmpty() - game.id).apply()
        games = games.map {
            if (it.id != game.id) it else it.copy(isInLibrary = installed, variants = it.variants.map { v ->
                v.copy(librarySelected = installed, libraryStatus = if (installed) "IN_LIBRARY" else null)
            })
        }
        publish()
    }

    override fun syncLibrary(platform: String) = refresh()
    override fun dismissError() { presentation.update { it.copy(error = null) } }
    override fun updateStreamSettings(settings: StreamSettings) {
        val next = xboxSettings(settings)
        prefs.edit().putString("resolution", next.resolution).putInt("bitrate", next.maxBitrateMbps).apply()
        presentation.update { it.copy(configuredStreamSettings = next) }
    }

    override fun play(game: GameInfo, settings: StreamSettings) {
        if (!active || busy) return
        val title = games.firstOrNull { it.id == game.id } ?: return
        val titleId = title.launchAppId ?: return
        val config = xboxSettings(settings)
        val (width, height) = streamResolutionPixels(config)
        detailsJob?.cancel()
        libraryJob?.cancel()
        val gameLaunch = PartnerLaunch(title.withDetails())
        presentation.update {
            it.copy(selectedGame = null, loading = false, streamStatus = "queue", streamSettings = config, launch = gameLaunch)
        }
        streamJob = scope.launch {
            var failure: Int? = null
            var step: String? = null
            try {
                val session = auth.credentials(routing)
                presentation.update { it.copy(account = account()) }
                step = "start_session"
                diagnostics.event("session starting")
                val server = host ?: session.host
                val token = session.gsToken
                withXboxSession(
                    start = { api.startCloudSession(server, token, titleId, width, height).sessionPath },
                    stop = { path ->
                        launch = null
                        presentation.update { it.copy(streamStatus = "stopping", launch = null, selectedGame = null) }
                        if (!api.stopSession(server, token, path)) {
                            diagnostics.failure("stop_session")
                            failure = R.string.xbox_stop_failed
                        }
                    },
                ) { path ->
                    step = "provision"
                    var waiting = false
                    api.waitForProvisioned(server, token, path, {
                        step = "transfer"
                        auth.getMsalTransferToken().also { step = "connect" }
                    }) { queue ->
                        step = "provision"
                        if (waiting != (queue != null)) {
                            waiting = queue != null
                            diagnostics.event(if (waiting) "session queued" else "session provisioning")
                        }
                        presentation.update { screen ->
                            val current = screen.launch ?: return@update screen
                            screen.copy(launch = current.withXboxQueue(queue, SystemClock.elapsedRealtime()))
                        }
                    }
                    ensureActive()
                    presentation.update {
                        it.copy(streamStatus = "connecting", selectedGame = null,
                            launch = gameLaunch.copy(stage = PartnerLaunchStage.Connecting))
                    }
                    diagnostics.event("session provisioned")
                    launch = XboxLaunch(title, config, server, token, path)
                    awaitCancellation()
                }
            } catch (e: CancellationException) {
                throw e
            } catch (error: Exception) {
                step?.let { diagnostics.failure(it, error) }
                failure = failure ?: regionError(error) ?: R.string.boosteroid_launch_failed
            } finally {
                streamJob = null
                presentation.update { it.copy(streamStatus = "idle", launch = null, streamSettings = null, error = failure ?: it.error) }
                if (!auth.hasSavedRefreshToken()) {
                    signOut()
                    presentation.update { it.copy(error = R.string.boosteroid_sign_in_expired) }
                }
            }
        }
    }

    override fun setLaunchMinimized(minimized: Boolean) {
        presentation.update { screen ->
            if (screen.streamStatus != "queue") screen
            else screen.copy(launch = screen.launch?.copy(minimized = minimized), selectedGame = null)
        }
    }

    override fun resume(settings: StreamSettings) = Unit
    override fun stop() {
        if (streamJob == null) return
        presentation.update { it.copy(streamStatus = "stopping", launch = null, selectedGame = null) }
        streamJob?.cancel()
    }
    override fun dispatchKey(event: KeyEvent) = input?.pad?.run { isGamepadSource(event.source) && onKeyEvent(event) } == true
    override fun dispatchMotion(event: MotionEvent) = input?.pad?.onGenericMotionEvent(event) == true
    override fun releaseInput() { input?.reset() }

    @Composable
    override fun Stream(state: OpenNowUiState, viewModel: OpenNowViewModel) {
        XboxStreamScreen(launch, api, state, viewModel, diagnostics, ::stop, { input = it }, { current ->
            if (launch === current) {
                diagnostics.event("stream first_frame")
                presentation.update { it.copy(streamStatus = "streaming", launch = null) }
                setInstalled(current.game, true)
            }
        }, { current, failed ->
            if (launch === current) {
                if (failed) presentation.update { it.copy(error = R.string.boosteroid_session_failed) }
                stop()
            }
        })
    }
}
