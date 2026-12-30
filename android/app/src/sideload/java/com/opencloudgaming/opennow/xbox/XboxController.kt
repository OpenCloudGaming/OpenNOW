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
import com.opencloudgaming.opennow.xbox.api.fetchFreeXboxOffer
import com.opencloudgaming.opennow.xbox.api.fetchOwnedXboxGames
import com.opencloudgaming.opennow.xbox.api.fetchXboxPlaytime
import com.opencloudgaming.opennow.xbox.auth.XCloudSessionAuth
import com.opencloudgaming.opennow.xbox.auth.AuthRepository
import com.opencloudgaming.opennow.xbox.auth.XboxAuthAttempt
import com.opencloudgaming.opennow.xbox.auth.XboxRegionUnavailable
import java.io.IOException
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.update

internal fun CloudTitle.asGame(added: Set<String> = emptySet(), removed: Set<String> = emptySet()): GameInfo {
    val key = XBOX_GAME_PREFIX + productId
    val inLibrary = key in added || (owned && key !in removed)
    return GameInfo(
        id = key, uuid = key, launchAppId = titleId, title = name,
        imageUrl = imageUrl.ifBlank { null }, genres = genres, tvBannerUrl = banner,
        publisherName = publisher, playType = "PLAY", playabilityState = "AVAILABLE",
        partnerPremiumMarker = premium,
        searchText = "$name $publisher Xbox".lowercase(),
        availableStores = listOf("XBOX"), isInLibrary = inLibrary,
        variants = listOf(GameVariant(key, "XBOX", librarySelected = inLibrary,
            supportedControls = buildList {
                if ("nativetouch" in inputTypes) add(SUPPORTED_CONTROL_TOUCHSCREEN)
                if ("mkb" in inputTypes) add("MKB")
            },
            libraryStatus = if (inLibrary) "IN_LIBRARY" else null)),
    )
}

internal fun xboxSettings(settings: StreamSettings) = StreamSettings(
    resolution = settings.resolution.takeIf { it in XBOX_RESOLUTIONS } ?: "1920x1080",
    maxBitrateMbps = settings.maxBitrateMbps.coerceIn(1, 150),
    colorQuality = ColorQuality.EightBit420,
)

@kotlinx.serialization.Serializable
internal data class XboxCatalogSnapshot(
    val titles: List<CloudTitle>,
    val region: String,
    val country: String,
) {
    fun matches(routing: XboxRouting) = region == routing.region.code && country == routing.country.code
}

private fun regionError(error: Exception): Int? = when {
    error is XboxHttpFailure && error.invalidCountry -> R.string.xbox_invalid_country
    error is XboxRegionUnavailable -> R.string.xbox_region_failed
    else -> null
}

internal fun xboxCatalogError(error: Exception, hasGames: Boolean): Int? =
    regionError(error) ?: when {
        error is XboxHttpFailure && error.status == 403 -> R.string.xbox_access_denied
        hasGames && error is IOException && isTransientXboxFailure(error) -> null
        else -> R.string.boosteroid_catalog_failed
    }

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
    private val catalogCache = (application as OpenNowApplication).catalogCacheStore
    private val offline = (application as OpenNowApplication).catalogConnectivity.offline
    private var catalogRetryPending = false
    private var catalogScope: String? = null
    private var heroIndices = emptyList<Int>()
    private var loginJob: Job? = null
    private var libraryJob: Job? = null
    private var playtimeJob: Job? = null
    private var detailsJob: Job? = null
    private val details = android.util.LruCache<String, XCloudApiClient.ProductMeta>(32)
    private var streamJob: Job? = null
    private var clearing: Job? = null
    private var games = emptyList<GameInfo>()
    // Manual library pins and removals never establish or revoke a license.
    private var ownedIds = emptySet<String>()
    private var freeOfferId: String? = null
    private var claim by mutableStateOf<XboxGameClaim?>(null)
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
        playtimeJob?.cancel()
        host = null
        if (this.routing != routing) {
            detailsJob?.cancel()
            freeOfferId = null
            ownedIds = emptySet()
            claim = null
            games = emptyList()
            heroIndices = emptyList()
            presentation.update {
                it.copy(store = emptyList(), library = emptyList(), newlyAddedGames = emptyList(),
                    selectedGame = null, cloudPlaytime = null)
            }
        }
        this.routing = routing
        if (active) saveRouting(routing)
        presentation.update { it.copy(xboxRouting = routing) }
    }
    private var input: XboxInput? = null
    private var launch by mutableStateOf<XboxLaunch?>(null)

    init {
        scope.launch {
            offline.drop(1).collect { disconnected ->
                if (!disconnected) retryFailedCatalog()
            }
        }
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
        catalogRetryPending = false
        cancelSignIn()
        detailsJob?.cancel()
        libraryJob?.cancel()
        playtimeJob?.cancel()
        freeOfferId = null
        claim = null
        auth.active = false
        presentation.update { it.copy(active = false, selectedGame = null, loading = false, error = null) }
    }

    override fun signOut() {
        if (streamJob != null) return
        switchAway()
        ownedIds = emptySet()
        games = emptyList()
        heroIndices = emptyList()
        val previousScope = catalogScope ?: auth.catalogScope()
        catalogScope = null
        host = null
        routing = XboxRouting()
        prefs.edit().clear().apply()
        presentation.value = PartnerPresentation()
        clearing = scope.launch {
            auth.clearAuth()
            if (previousScope != null) withContext(Dispatchers.IO) { catalogCache.removePartnerCatalog(previousScope) }
        }
    }

    override fun retryFailedCatalog() {
        if (!catalogRetryPending || !active || busy || libraryJob?.isActive == true || offline.value) return
        diagnostics.event("retrying failed catalog")
        refresh()
    }

    override fun refresh() {
        if (!active || busy) return
        catalogRetryPending = false
        libraryJob?.cancel()
        playtimeJob?.cancel()
        presentation.update { it.copy(loading = true, error = null) }
        libraryJob = scope.launch {
            var authorized = false
            try {
                val cacheKey = auth.catalogScope()
                catalogScope = cacheKey
                val route = routing
                if (games.isEmpty() && cacheKey != null) {
                    val cached = withContext(Dispatchers.IO) {
                        catalogCache.loadPartnerCatalog(cacheKey, XboxCatalogSnapshot.serializer())
                    }
                    if (cached != null && cached.matches(route)) {
                        publishTitles(cached.titles, pendingCollection = true)
                        diagnostics.event("catalog restored titles=${games.size}")
                    }
                } else if (games.isNotEmpty()) {
                    publish(pendingCollection = true)
                }
                val session = auth.credentials(route)
                authorized = true
                presentation.update { it.copy(account = account()) }
                refreshPlaytime(session)
                val owned = async {
                    optionalAccountData("collections") { fetchOwnedXboxGames(session) }
                }
                val pinned = prefs.getStringSet("added", emptySet()).orEmpty()
                    .mapTo(mutableSetOf()) { it.removePrefix(XBOX_GAME_PREFIX) }
                val coldStart = games.isEmpty()
                val catalog = api.fetchTitles(session.host, session.gsToken, pinned, allowPublicFallback = coldStart)
                host = catalog.host.takeIf { session.routing.region == XboxRegion.Auto }
                suspend fun saveSnapshot(titles: List<CloudTitle>) {
                    if (cacheKey == null) return
                    withContext(Dispatchers.IO) {
                        val snapshot = XboxCatalogSnapshot(titles, route.region.code, route.country.code)
                        catalogCache.savePartnerCatalog(cacheKey, snapshot, XboxCatalogSnapshot.serializer())
                    }
                }
                // Publish the Store without waiting for a large collection to finish paging.
                val published = !owned.isCompleted && coldStart
                if (published) {
                    publishTitles(catalog.titles, pendingCollection = true)
                    // The user may start a game (and cancel this job) before ownership arrives.
                    saveSnapshot(catalog.titles)
                }
                val ids = owned.await()
                if (!coldStart && ids == null && games.any { it.isInLibrary }) {
                    // A failed collection request is not evidence that the library was emptied.
                    catalogRetryPending = true
                    presentation.update { it.copy(loading = false) }
                    return@launch
                }
                val titles = api.withOwnedGames(catalog.titles, ids.orEmpty())
                if (published && titles === catalog.titles) {
                    presentation.update { it.copy(loading = false) }
                } else {
                    publishTitles(titles)
                }
                // Do not replace a complete snapshot with an incomplete collection on transient failure.
                if ((!published || titles !== catalog.titles) && (coldStart || ids != null)) saveSnapshot(titles)
                diagnostics.event("catalog refreshed titles=${titles.size}")
            } catch (e: CancellationException) {
                throw e
            } catch (error: Exception) {
                currentCoroutineContext().ensureActive()
                if (authorized) diagnostics.failure("catalog", error)
                if (!auth.hasSavedRefreshToken()) {
                    signOut()
                    presentation.update { it.copy(error = R.string.boosteroid_sign_in_expired) }
                } else {
                    catalogRetryPending = error is IOException && isTransientXboxFailure(error)
                    val message = xboxCatalogError(error, games.isNotEmpty())
                    presentation.update { it.copy(loading = false, error = message ?: it.error) }
                }
            }
        }
    }

    private suspend fun publishTitles(titles: List<CloudTitle>, pendingCollection: Boolean = false) {
        val added = prefs.getStringSet("added", emptySet()).orEmpty()
        val removed = prefs.getStringSet("removed", emptySet()).orEmpty()
        val (mapped, featured, owned) = withContext(Dispatchers.Default) {
            val indices = titles.indices.filter { titles[it].newlyAddedRank != null }
                .sortedBy { titles[it].newlyAddedRank }
            val ownedProducts = titles.mapNotNullTo(hashSetOf()) { if (it.owned) it.productId else null }
            Triple(titles.map { it.asGame(added, removed) }, indices, ownedProducts)
        }
        ownedIds = owned
        games = mapped
        heroIndices = featured
        publish(pendingCollection)
    }

    private suspend fun <T> optionalAccountData(step: String, load: suspend () -> T): T? = try {
        load()
    } catch (e: CancellationException) {
        throw e
    } catch (error: Exception) {
        currentCoroutineContext().ensureActive()
        diagnostics.failure(step, error)
        null
    }

    private fun refreshPlaytime(session: XCloudSessionAuth? = null) {
        playtimeJob?.cancel()
        playtimeJob = scope.launch {
            val balance = optionalAccountData("playtime") { fetchXboxPlaytime(session ?: auth.credentials(routing)) }
            ensureActive()
            presentation.update { it.copy(cloudPlaytime = balance) }
        }
    }

    private fun publish(pendingCollection: Boolean = false) {
        presentation.update { state ->
            state.copy(store = filtered(state.search), library = games.filter { it.isInLibrary }, loading = pendingCollection,
                newlyAddedGames = heroIndices.map(games::get),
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
        val offer = id == freeOfferId && id.removePrefix(XBOX_GAME_PREFIX) !in ownedIds
        val meta = details[id] ?: return copy(xboxFreeOffer = offer)
        return copy(
            xboxFreeOffer = offer,
            description = meta.description, longDescription = meta.longDescription,
            tvBannerUrl = meta.banner ?: tvBannerUrl ?: meta.screenshots.firstOrNull(), screenshotUrls = meta.screenshots,
            contentRatings = listOfNotNull(meta.rating),
        )
    }

    override fun selectGame(game: GameInfo?) {
        detailsJob?.cancel()
        freeOfferId = null
        val selected = game?.let { requested -> games.find { it.id == requested.id } }
        presentation.update { it.copy(selectedGame = selected?.withDetails()) }
        if (selected == null) return
        val productId = selected.id.removePrefix(XBOX_GAME_PREFIX)
        fun updateDetails() = presentation.update { screen ->
            if (screen.selectedGame?.id != selected.id) screen
            else screen.copy(selectedGame = screen.selectedGame.withDetails())
        }
        detailsJob = scope.launch {
            if (productId !in ownedIds) launch {
                if (optionalAccountData("store_offer") { fetchFreeXboxOffer(productId) } == true) {
                    ensureActive()
                    freeOfferId = selected.id
                    updateDetails()
                }
            }
            if (details[selected.id] == null) {
                val meta = api.details(productId) ?: return@launch
                ensureActive()
                details.put(selected.id, meta)
                updateDetails()
            }
        }
    }

    override fun setInstalled(game: GameInfo, installed: Boolean) {
        if (games.none { it.id == game.id }) return
        val add = if (installed) "added" else "removed"
        val remove = if (installed) "removed" else "added"
        prefs.edit().putStringSet(add, prefs.getStringSet(add, emptySet()).orEmpty() + game.id)
            .putStringSet(remove, prefs.getStringSet(remove, emptySet()).orEmpty() - game.id).apply()
        updateLibraryGame(game.id, installed)
    }

    private fun updateLibraryGame(id: String, installed: Boolean) {
        games = games.map {
            if (it.id != id) it else it.copy(
                isInLibrary = installed,
                partnerPremiumMarker = it.partnerPremiumMarker && id.removePrefix(XBOX_GAME_PREFIX) !in ownedIds,
                variants = it.variants.map { variant ->
                    variant.copy(librarySelected = installed, libraryStatus = if (installed) "IN_LIBRARY" else null)
                },
            )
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
        if (!active || busy || claim != null) return
        val title = games.firstOrNull { it.id == game.id } ?: return
        val productId = title.id.removePrefix(XBOX_GAME_PREFIX)
        if (game.xboxFreeOffer && productId !in ownedIds) {
            claim = XboxGameClaim(title, productId, settings)
            return
        }
        startGame(title, settings, allowClaim = true)
    }

    @Composable
    override fun LaunchDialogs() {
        val pending = claim ?: return
        fun launchGame(verified: Boolean) {
            if (claim !== pending || !active || busy) return
            claim = null
            val id = pending.game.id
            if (verified) {
                // A catalog fetched before checkout must not replace this fresh result.
                libraryJob?.cancel()
                ownedIds = ownedIds + pending.productId
                updateLibraryGame(id, id !in prefs.getStringSet("removed", emptySet()).orEmpty())
            }
            val title = games.firstOrNull { it.id == id } ?: return
            startGame(title, pending.settings, allowClaim = false)
        }
        key(pending) {
            XboxGameClaimDialog(
                claim = pending,
                library = {
                    optionalAccountData("claim_ownership") {
                        fetchOwnedXboxGames(auth.credentials(routing), untilProductId = pending.productId)
                    }
                },
                onVerified = { launchGame(verified = true) },
                onPlayAnyway = { launchGame(verified = false) },
                onDismiss = { if (claim === pending) claim = null },
            )
        }
    }

    private fun startGame(title: GameInfo, settings: StreamSettings, allowClaim: Boolean) {
        val titleId = title.launchAppId ?: return
        val config = xboxSettings(settings)
        val (width, height) = streamResolutionPixels(config)
        detailsJob?.cancel()
        libraryJob?.cancel()
        playtimeJob?.cancel()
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
                ensureActive()
                // Quick play can skip details or beat the offer lookup. Only offer recovery
                // for a rejected launch, never for a region, transport or decoder failure.
                val productId = title.id.removePrefix(XBOX_GAME_PREFIX)
                if (allowClaim && productId !in ownedIds && shouldCheckXboxOffer(step, error) &&
                    optionalAccountData("store_offer") { fetchFreeXboxOffer(productId) } == true
                ) {
                    ensureActive()
                    claim = XboxGameClaim(title, productId, settings)
                } else {
                    failure = failure ?: regionError(error) ?: R.string.boosteroid_launch_failed
                }
            } finally {
                streamJob = null
                if (active && auth.hasSavedRefreshToken()) refreshPlaytime()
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
