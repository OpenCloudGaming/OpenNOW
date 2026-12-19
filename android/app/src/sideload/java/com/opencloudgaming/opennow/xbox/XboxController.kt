package com.opencloudgaming.opennow.xbox

import android.app.Application
import android.view.KeyEvent
import android.view.MotionEvent
import androidx.compose.runtime.*
import com.opencloudgaming.opennow.*
import com.opencloudgaming.opennow.R
import com.opencloudgaming.opennow.xbox.api.CloudTitle
import com.opencloudgaming.opennow.xbox.api.XCloudApiClient
import com.opencloudgaming.opennow.xbox.auth.AuthRepository
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update

internal fun CloudTitle.asGame(inLibrary: Boolean): GameInfo {
    val key = XBOX_GAME_PREFIX + productId
    return GameInfo(
        id = key, uuid = key, launchAppId = titleId, title = name,
        imageUrl = imageUrl.ifBlank { null }, tvBannerUrl = imageUrl.ifBlank { null },
        publisherName = publisher, playType = "PLAY", playabilityState = "AVAILABLE",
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

internal class XboxController(application: Application, private val scope: CoroutineScope) : PartnerIntegration {
    override val providerCode = XBOX_PROVIDER_CODE
    override val presentation = MutableStateFlow(PartnerPresentation())
    override val active get() = presentation.value.active
    override val busy get() = clearing?.isActive == true || presentation.value.signingIn || presentation.value.streamStatus != "idle"
    private val auth = AuthRepository(application)
    private val prefs = application.getSharedPreferences("opennow_xbox_library", 0)
    private val api by lazy { XCloudApiClient() }
    private var loginJob: Job? = null
    private var libraryJob: Job? = null
    private var streamJob: Job? = null
    private var clearing: Job? = null
    private var games = emptyList<GameInfo>()
    private var host: String? = null
    private var input: XboxInput? = null
    private var queueSeconds by mutableIntStateOf(0)
    private var launch by mutableStateOf<XboxLaunch?>(null)

    init {
        if (auth.hasSavedRefreshToken()) {
            restore(auth.active)
            if (active) refresh()
        }
    }

    private fun restore(selected: Boolean) {
        val tag = auth.gamertag() ?: "Xbox"
        val settings = StreamSettings(
            resolution = prefs.getString("resolution", null) ?: "1920x1080",
            maxBitrateMbps = prefs.getInt("bitrate", 75),
        )
        presentation.value = PartnerPresentation(
            active = selected, account = SavedAccount("xbox:$tag", tag, membershipTier = "Cloud Gaming", providerCode = providerCode),
            configuredStreamSettings = xboxSettings(settings),
        )
    }

    override fun signInOrSwitch() {
        if (busy) return
        presentation.update { it.copy(signingIn = true, error = null) }
        loginJob = scope.launch {
            try {
                if (!auth.hasSavedRefreshToken()) {
                    val code = auth.startDeviceCodeAuth()
                    val prompt = DeviceLoginPrompt(code.userCode, code.verificationUri,
                        expiresAt = System.currentTimeMillis() + code.expiresIn * 1000L)
                    presentation.update { it.copy(loginPrompt = prompt) }
                    auth.login(code)
                }
                auth.active = true
                restore(true)
                refresh()
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                presentation.update { it.copy(signingIn = false, loginPrompt = null, error = R.string.boosteroid_sign_in_failed) }
            }
        }
    }

    override fun cancelSignIn() {
        loginJob?.cancel()
        presentation.update { it.copy(signingIn = false, loginPrompt = null) }
    }

    override fun switchAway() {
        if (streamJob != null) return
        cancelSignIn()
        libraryJob?.cancel()
        auth.active = false
        presentation.update { it.copy(active = false, selectedGame = null, loading = false, error = null) }
    }

    override fun signOut() {
        if (streamJob != null) return
        switchAway()
        games = emptyList()
        host = null
        prefs.edit().clear().apply()
        presentation.value = PartnerPresentation()
        clearing = scope.launch { auth.clearAuth() }
    }

    override fun refresh() {
        if (!active || busy) return
        libraryJob?.cancel()
        presentation.update { it.copy(loading = true, error = null) }
        libraryJob = scope.launch {
            try {
                val session = auth.credentials()
                val catalog = api.fetchTitles(session.host, session.gsToken)
                host = catalog.host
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
            } catch (_: Exception) {
                if (!auth.hasSavedRefreshToken()) {
                    signOut()
                    presentation.update { it.copy(error = R.string.boosteroid_sign_in_expired) }
                } else presentation.update { it.copy(loading = false, error = R.string.boosteroid_catalog_failed) }
            }
        }
    }

    private fun publish() {
        presentation.update { state ->
            state.copy(store = filtered(state.search), library = games.filter { it.isInLibrary }, loading = false,
                selectedGame = state.selectedGame?.let { old -> games.find { it.id == old.id } })
        }
    }

    private fun filtered(query: String) = if (query.isBlank()) games else games.filter {
        it.searchText.orEmpty().contains(query.trim(), ignoreCase = true)
    }

    override fun search(query: String) {
        presentation.update { it.copy(search = query, store = filtered(query)) }
    }

    override fun selectGame(game: GameInfo?) {
        presentation.update { it.copy(selectedGame = games.find { item -> item.id == game?.id }) }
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
        libraryJob?.cancel()
        presentation.update { it.copy(selectedGame = null, loading = false, streamStatus = "queue", streamSettings = config) }
        queueSeconds = 0
        streamJob = scope.launch {
            var failure: Int? = null
            try {
                val session = auth.credentials()
                val server = host ?: session.host
                val token = session.gsToken
                withXboxSession(
                    start = { api.startCloudSession(server, token, titleId, width, height).sessionPath },
                    stop = { path ->
                        launch = null
                        presentation.update { it.copy(streamStatus = "stopping") }
                        if (!api.stopSession(server, token, path)) failure = R.string.xbox_stop_failed
                    },
                ) { path ->
                    api.waitForProvisioned(server, token, path, auth::getMsalTransferToken) { queueSeconds = it }
                    presentation.update { it.copy(streamStatus = "connecting") }
                    launch = XboxLaunch(title, config, server, token, path)
                    awaitCancellation()
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                failure = failure ?: R.string.boosteroid_launch_failed
            } finally {
                streamJob = null
                presentation.update { it.copy(streamStatus = "idle", streamSettings = null, error = failure ?: it.error) }
                if (!auth.hasSavedRefreshToken()) {
                    signOut()
                    presentation.update { it.copy(error = R.string.boosteroid_sign_in_expired) }
                }
            }
        }
    }

    override fun resume(settings: StreamSettings) = Unit
    override fun stop() {
        if (streamJob == null) return
        presentation.update { it.copy(streamStatus = "stopping") }
        streamJob?.cancel()
    }
    override fun dispatchKey(event: KeyEvent) = input?.pad?.run { isGamepadSource(event.source) && onKeyEvent(event) } == true
    override fun dispatchMotion(event: MotionEvent) = input?.pad?.onGenericMotionEvent(event) == true
    override fun releaseInput() { input?.reset() }

    @Composable
    override fun Stream(state: OpenNowUiState, viewModel: OpenNowViewModel) {
        XboxStreamScreen(launch, queueSeconds, api, state, viewModel, ::stop, { input = it }, { current ->
            if (launch === current) {
                presentation.update { it.copy(streamStatus = "streaming") }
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
