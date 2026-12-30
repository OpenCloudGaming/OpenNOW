package com.opencloudgaming.opennow

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.encodeToString
import kotlinx.serialization.serializer
import java.security.MessageDigest
import java.util.UUID
import android.util.Xml
import org.xmlpull.v1.XmlPullParser
import java.io.File
import java.io.FileInputStream
import java.util.zip.GZIPInputStream
import java.util.zip.GZIPOutputStream
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch

private const val STORE_NAME = "opennow_native"
private const val CATALOG_CACHE_STORE_NAME = "opennow_catalog_cache"
private const val SECURE_STORE_NAME = "opennow_auth_secure"
private const val KEY_SETTINGS = "settings"
private const val KEY_SPACE_UI_ENABLE_CONFIRMED = "space_ui_enable_confirmed"
private const val KEY_AUTH = "auth"
private const val KEY_DEVICE_ID = "gfn_device_id"
private const val KEY_CATALOG_CACHE_PREFIX = "catalog_cache_"
private const val PARTNER_CACHE_PREFIX = "partner_catalog_"
private const val KEY_ANDROID_UPDATE_DISMISSED_NOTICE = "android_update_dismissed_notice"
private const val KEY_QUEUED_GAME_KEYS = "queued_game_keys"
private const val KEY_CONTINUE_PLAYING_DISMISSALS = "continue_playing_dismissals"
private const val KEY_GAME_INPUT_MODE_PREFIX = "game_input_mode_"
private const val CATALOG_CACHE_TTL_MS = 12L * 60L * 60L * 1000L
// Partner snapshots are always refreshed on launch. Keep the last successful list across outages.
private const val PARTNER_CACHE_TTL_MS = 7L * 24L * 60L * 60L * 1000L

/**
 * Largest compressed catalogue entry worth retaining on disk.
 *
 * This is both a storage bound and a decompression-memory guard. See `CatalogCacheStore.save`.
 */
private const val MAX_COMPRESSED_CATALOG_CACHE_BYTES = 768 * 1024
private const val MAX_CATALOG_CACHE_FILES = 32
private const val CATALOG_CACHE_DIRECTORY_NAME = "catalog-cache-v2"

/**
 * Games kept in a cached list or browse result.
 *
 * A cache entry exists to put something on screen instantly at launch, not to mirror the whole
 * catalogue — the live fetch replaces it within seconds regardless. Bounding it up front means the
 * oversized case never reaches the encoder at all, rather than being detected by
 * [MAX_COMPRESSED_CATALOG_CACHE_BYTES] after compression. Android TV already
 * bounded what it restored (`TV_INITIAL_CATALOG_GAME_LIMIT`); this applies the same idea to what
 * gets written, on every profile.
 */
private const val MAX_CACHED_CATALOG_GAMES = 400
private const val QUEUED_GAME_LIMIT = 24
private const val CONTINUE_PLAYING_DISMISSAL_LIMIT = 48
// Keys that must never be written to the external (potentially world-readable) file.
private val SENSITIVE_KEYS = setOf(KEY_AUTH, KEY_DEVICE_ID)
private val AUTH_STORE_LOCK = Any()

class ExternalPrefs private constructor(context: Context, val name: String) {
    private val primaryFile: File
    private val fallbackFile: File
    private val data = mutableMapOf<String, String>()
    private val lock = Any()
    // Single-thread dispatcher: apply() writes are serialized in submission order
    // (last-write-wins) without blocking the caller.
    private val writeScope = CoroutineScope(Dispatchers.IO.limitedParallelism(1))

    init {
        val extDir = runCatching { context.getExternalFilesDir(null) }.getOrNull()
        primaryFile = File(extDir ?: context.filesDir, "$name.xml")
        fallbackFile = File(context.filesDir, "$name.xml")
        synchronized(lock) {
            migrateFromInternal(context, name)
            load()
        }
    }

    companion object {
        private val instances = mutableMapOf<String, ExternalPrefs>()
        private val globalLock = Any()

        fun get(context: Context, name: String): ExternalPrefs {
            return synchronized(globalLock) {
                instances.getOrPut(name) {
                    ExternalPrefs(context.applicationContext, name)
                }
            }
        }
    }

    private fun migrateFromInternal(context: Context, name: String) {
        if (primaryFile.exists() || fallbackFile.exists()) return
        val internalPrefs = context.applicationContext.getSharedPreferences(name, Context.MODE_PRIVATE)
        val allInternal = internalPrefs.all
        if (allInternal.isNotEmpty()) {
            // Sensitive keys must not land in the external (world-readable) file.
            // Migrate them directly into the secure internal store instead,
            // skipping any key that is already present there.
            val securePrefs = context.applicationContext
                .getSharedPreferences(SECURE_STORE_NAME, Context.MODE_PRIVATE)
            val secureEdit = securePrefs.edit()
            var hasSensitive = false
            allInternal.forEach { (k, v) ->
                if (v is String && k in SENSITIVE_KEYS && !securePrefs.contains(k)) {
                    secureEdit.putString(k, v)
                    hasSensitive = true
                }
            }
            if (hasSensitive) secureEdit.commit()

            // Migrate non-sensitive keys to the external file
            allInternal.forEach { (k, v) ->
                if (v is String && k !in SENSITIVE_KEYS) data[k] = v
            }
            val primarySuccess = writeToFile(primaryFile, data.toMap())
            val fallbackSuccess = if (!primarySuccess) writeToFile(fallbackFile, data.toMap()) else true
            if (primarySuccess || fallbackSuccess) {
                internalPrefs.edit().clear().commit()
            }
        }
    }

    private fun load() {
        val hasPrimary = primaryFile.exists()
        val hasFallback = fallbackFile.exists()
        val targetFile = when {
            hasPrimary && hasFallback -> {
                if (primaryFile.lastModified() >= fallbackFile.lastModified()) {
                    primaryFile
                } else {
                    fallbackFile
                }
            }
            hasPrimary -> primaryFile
            hasFallback -> fallbackFile
            else -> return
        }
        // Snapshot existing data so we can restore it if parsing fails mid-way
        val existing = data.toMap()
        runCatching {
            val parser = Xml.newPullParser()
            FileInputStream(targetFile).use { fis ->
                parser.setInput(fis, "UTF-8")
                var event = parser.eventType
                while (event != XmlPullParser.END_DOCUMENT) {
                    if (event == XmlPullParser.START_TAG && parser.name == "string") {
                        val name = parser.getAttributeValue(null, "name")
                        val value = parser.nextText()
                        if (name != null) {
                            data[name] = value
                        }
                    }
                    event = parser.next()
                }
            }
        }.onFailure {
            it.printStackTrace()
            // Restore pre-parse snapshot to avoid leaving data in a partial state
            data.clear()
            data.putAll(existing)
            val alternativeFile = if (targetFile == primaryFile) fallbackFile else primaryFile
            if (alternativeFile.exists()) {
                val existingBeforeAlt = data.toMap()
                runCatching {
                    val parser = Xml.newPullParser()
                    FileInputStream(alternativeFile).use { fis ->
                        parser.setInput(fis, "UTF-8")
                        var event = parser.eventType
                        while (event != XmlPullParser.END_DOCUMENT) {
                            if (event == XmlPullParser.START_TAG && parser.name == "string") {
                                val name = parser.getAttributeValue(null, "name")
                                val value = parser.nextText()
                                if (name != null) {
                                    data[name] = value
                                }
                            }
                            event = parser.next()
                        }
                    }
                }.onFailure { e ->
                    e.printStackTrace()
                    // Restore again if the alternative file also failed mid-parse
                    data.clear()
                    data.putAll(existingBeforeAlt)
                }
            }
        }
    }

    private fun save(mapSnapshot: Map<String, String>) {
        synchronized(lock) {
            val success = writeToFile(primaryFile, mapSnapshot)
            if (!success) {
                writeToFile(fallbackFile, mapSnapshot)
            }
        }
    }

    private fun writeToFile(file: File, mapSnapshot: Map<String, String>): Boolean {
        return runCatching {
            val parent = file.parentFile ?: return false
            parent.mkdirs()
            val tmpFile = File(parent, "${file.name}.tmp")
            tmpFile.bufferedWriter().use { writer ->
                writer.write("<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n")
                writer.write("<map>\n")
                for ((k, v) in mapSnapshot) {
                    writer.write("    <string name=\"")
                    writer.write(escapeXmlAttribute(k))
                    writer.write("\">")
                    writer.write(escapeXmlText(v))
                    writer.write("</string>\n")
                }
                writer.write("</map>\n")
            }
            if (tmpFile.exists()) {
                if (tmpFile.renameTo(file)) {
                    true
                } else {
                    tmpFile.copyTo(file, overwrite = true)
                    tmpFile.delete()
                    true
                }
            } else {
                false
            }
        }.getOrElse {
            it.printStackTrace()
            false
        }
    }

    private fun escapeXmlAttribute(str: String): String =
        str.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
            .replace("\"", "&quot;").replace("'", "&apos;")

    private fun escapeXmlText(str: String): String =
        str.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")

    fun getString(key: String, defValue: String?): String? = synchronized(lock) { data[key] ?: defValue }

    val all: Map<String, Any?> get() = synchronized(lock) { data.toMap() }

    fun edit(): Editor = Editor()

    inner class Editor {
        private val actions = mutableListOf<() -> Unit>()

        fun putString(key: String, value: String?): Editor {
            actions.add {
                if (value == null) data.remove(key) else data[key] = value
            }
            return this
        }

        fun remove(key: String): Editor {
            actions.add { data.remove(key) }
            return this
        }

        // Captures snapshot synchronously under the lock then dispatches the write
        // on a single-thread background scope, so:
        //   - The caller is never blocked by IO
        //   - Writes are still dispatched in submission order (last-write-wins guaranteed)
        fun apply() {
            val snapshot = synchronized(lock) {
                actions.forEach { it() }
                actions.clear()
                data.toMap()
            }
            writeScope.launch { save(snapshot) }
        }

        // Single synchronized block keeps action application, snapshot capture, and file
        // write atomic — eliminating the interleaving window where a concurrent commit()
        // could write a newer snapshot between our two previously-separate lock sections.
        fun commit(): Boolean = synchronized(lock) {
            actions.forEach { it() }
            actions.clear()
            val snapshot = data.toMap()
            val success = writeToFile(primaryFile, snapshot)
            if (!success) writeToFile(fallbackFile, snapshot) else true
        }

        /** Waits behind pending apply() writes so a restored backup is durable before success is shown. */
        suspend fun commitOrdered(): Boolean {
            val result = CompletableDeferred<Boolean>()
            writeScope.launch { result.complete(commit()) }
            return result.await()
        }
    }
}

private fun Float.finiteIn(minimum: Float, maximum: Float, fallback: Float): Float =
    if (isFinite()) coerceIn(minimum, maximum) else fallback

internal fun AppSettings.normalizedForAndroid(): AppSettings {
    val streamDefaults = StreamSettings()
    val confirmedHdr = nerdMode && hdrWarningConfirmed && stream.hdrEnabled
    val compatibleStream = (if (stream.hdrEnabled && !confirmedHdr) stream.selectingHdr(false) else stream)
        .withAndroidSettingsAvailability()
    val lowPowerSafe = compatibleStream.copy(
        codec = compatibleStream.codec,
        sessionProxyUrl = stream.sessionProxyUrl.trim(),
        maxBitrateMbps = compatibleStream.maxBitrateMbps.coerceIn(1, 150),
        experimentalDynamicMinimumBitrateMbps = compatibleStream.experimentalDynamicMinimumBitrateMbps.coerceIn(1, 150),
        fps = compatibleStream.fps.coerceIn(30, 360),
        mouseSensitivity = compatibleStream.mouseSensitivity.finiteIn(0.25f, 3f, streamDefaults.mouseSensitivity),
        touchMouseSensitivity = compatibleStream.touchMouseSensitivity
            ?.takeIf { it.isFinite() }?.coerceIn(MIN_TOUCH_MOUSE_SENSITIVITY, MAX_TOUCH_MOUSE_SENSITIVITY),
        mouseAcceleration = compatibleStream.mouseAcceleration.coerceIn(1, 150),
        mouseScrollSensitivity = compatibleStream.mouseScrollSensitivity.coerceIn(10, 100),
        streamSharpeningAmount = compatibleStream.streamSharpeningAmount.finiteIn(
            0f,
            1f,
            streamDefaults.streamSharpeningAmount,
        ),
        recordingBitrateMbps = when {
            compatibleStream.recordingBitrateMbps <= 0 -> 0
            else -> compatibleStream.recordingBitrateMbps.coerceIn(2, 50)
        },
        recordingFps = compatibleStream.recordingFps.takeIf { it in setOf(0, 24, 30, 60) } ?: 0,
        recordingSharpeningAmount = compatibleStream.recordingSharpeningAmount.finiteIn(
            0f,
            1f,
            streamDefaults.recordingSharpeningAmount,
        ),
    )
    val normalizedCatalogSortId = catalogSortId.trim().ifBlank { DEFAULT_CATALOG_SORT_ID }
    val migratedCatalogSortId = if (
        catalogSortDefaultVersion < CATALOG_SORT_DEFAULT_VERSION &&
        normalizedCatalogSortId == "relevance"
    ) {
        DEFAULT_CATALOG_SORT_ID
    } else {
        normalizedCatalogSortId
    }
    return copy(
        recordingDirectoryUri = recordingDirectoryUri?.takeIf { it.isNotBlank() },
        uiAccent = if (uiAccent == UiAccent.LegacyOrange) UiAccent.Violet else uiAccent,
        selectionEffectColors = selectionEffectColors?.normalized(),
        stream = lowPowerSafe,
        hdrWarningConfirmed = lowPowerSafe.hdrEnabled,
        dlssOverrides = dlssOverrides.normalized(),
        posterSizeScale = posterSizeScale.finiteIn(MIN_GAME_CARD_SCALE, MAX_GAME_CARD_SCALE, 1f),
        navigationRailBackgroundOpacity = navigationRailBackgroundOpacity?.finiteIn(0f, 1f, 0.75f),
        uselessMascotDelaySeconds = normalizeMascotDelaySeconds(uselessMascotDelaySeconds),
        liveSelectedOutlines =
            if (gameBordersDefaultVersion < GAME_BORDERS_DEFAULT_VERSION) false
            else liveSelectedOutlines,
        gameBordersDefaultVersion = GAME_BORDERS_DEFAULT_VERSION,
        streamMenuShortcut = androidKeyboardShortcutDisplay(streamMenuShortcut),
        streamKeyboardButtonPosition = streamKeyboardButtonPosition.normalized(),
        overlay = overlay.normalized(),
        streamStatsBackgroundOpacity = streamStatsBackgroundOpacity.finiteIn(
            0f, 1f, DEFAULT_STREAM_STATS_BACKGROUND_OPACITY,
        ),
        streamStatsCustomX = streamStatsCustomX?.takeIf { it.isFinite() }?.coerceIn(0f, 1f),
        streamStatsCustomY = streamStatsCustomY?.takeIf { it.isFinite() }?.coerceIn(0f, 1f),
        physicalInput = physicalInput.normalized(),
        touchControlPresets = touchControlPresets.take(MAX_TOUCH_PRESETS)
            .distinctBy { it.id }
            .map {
                it.copy(
                    name = it.name.filterNot(Char::isISOControl).trim().take(64),
                    description = it.description.filterNot(Char::isISOControl).trim().take(240),
                    controls = it.controls.normalizedPresetControls(),
                )
            }
            .filter { it.id.isNotBlank() && it.name.isNotBlank() },
        androidTouch = androidTouch.copy(
            joystickDeadZone = if (touchJoystickDefaultVersion == 0 && androidTouch.joystickDeadZone == 0f) {
                DEFAULT_TOUCH_JOYSTICK_DEAD_ZONE
            } else {
                androidTouch.joystickDeadZone
            },
        ).normalizedTouchControls(),
        touchJoystickDefaultVersion = 1,
        streamIntroMusic = streamIntroMusic,
        queueReadyMusic = queueReadyMusic,
        legacyCropStreamToFill = false,
        stretchStreamToFit = stretchStreamToFit,
        streamPresentationProfileVersion = streamPresentationProfileVersion.coerceAtLeast(STREAM_PRESENTATION_PROFILE_VERSION),
        showSessionReportAfterStream =
            if (sessionReportDefaultVersion < SESSION_REPORT_DEFAULT_VERSION) true
            else showSessionReportAfterStream,
        sessionReportDefaultVersion = SESSION_REPORT_DEFAULT_VERSION,
        nerdCatalogBackground = nerdCatalogBackground && !systemWallpaperBackground,
        ambientBackgroundEnabled = ambientBackgroundEnabled && !systemWallpaperBackground,
        nerdCatalogBackgroundUri = nerdCatalogBackgroundUri?.trim()?.takeIf { it.isNotBlank() },
        localAppPackageNames = normalizeLocalAppPackageNames(localAppPackageNames),
        absoluteCinemaEverywhere = absoluteCinemaEffects && absoluteCinemaEverywhere,
        catalogSortId = migratedCatalogSortId,
        catalogSortDefaultVersion = CATALOG_SORT_DEFAULT_VERSION,
        catalogFilterIds = catalogFilterIds.map(String::trim).filter(String::isNotBlank).distinct(),
        librarySortId = librarySortId.takeIf {
            it in setOf(LIBRARY_SORT_DEFAULT, LIBRARY_SORT_RECENT, LIBRARY_SORT_TITLE)
        } ?: LIBRARY_SORT_DEFAULT,
        libraryFilterIds = libraryFilterIds.map(String::trim).filter(String::isNotBlank).distinct(),
        tvSafeAreaPaddingDp = tvSafeAreaPaddingDp.finiteIn(0f, 120f, 16f),
        tvLayoutProfileVersion = tvLayoutProfileVersion.coerceAtLeast(0),
        controllerUiSounds = controllerUiSounds,
        autoFullScreen = true,
    )
}

internal fun loadAndroidSettings(
    raw: String?,
    playStoreRelease: Boolean,
    androidTvProfile: Boolean = false,
    gamingHandheld: Boolean = false,
    persistInitialOrMigration: (AppSettings) -> Unit = {},
): AppSettings {
    if (raw == null) {
        val initial = firstInstallSettings(playStoreRelease, androidTvProfile, gamingHandheld)
            .withCurrentStreamPresentationDefaults()
            .normalizedForAndroid()
        persistInitialOrMigration(initial)
        return initial
    }
    return loadSettingsWithNvstDefault(raw, persistInitialOrMigration)
        .withCurrentStreamPresentationDefaults()
        .normalizedForAndroid()
        .normalizingGameTouchLayouts()
}

class SettingsStore(context: Context) {
    private val androidTvProfile = isAndroidTvProfile(context)
    private val gamingHandheld = isGamingHandheldDevice()
    private val prefs = ExternalPrefs.get(context, STORE_NAME)
    private val _settings = MutableStateFlow(load())
    val settings: StateFlow<AppSettings> = _settings

    internal fun hasConfirmedSpaceUiEnable(): Boolean =
        prefs.getString(KEY_SPACE_UI_ENABLE_CONFIRMED, null) == "true"

    internal fun confirmSpaceUiEnable() {
        prefs.edit().putString(KEY_SPACE_UI_ENABLE_CONFIRMED, "true").apply()
    }

    /**
     * Serializing [AppSettings] used to happen on whichever thread called [update] — in practice the
     * main thread, on every favourite tap, every toggle and every frame of a slider drag. The object
     * carries the full favourite list, the local-app list, the per-game variant map and the touch
     * layout offsets, so that encode is not cheap.
     *
     * The store is last-write-wins, so persistence conflates: [collectLatest] cancels an in-flight
     * encode the moment a newer value arrives, and a drag that produces fifty values writes once.
     * Reads stay synchronous off [_settings], so nothing observable is deferred — only the disk.
     */
    private val persistScope = CoroutineScope(Dispatchers.IO.limitedParallelism(1))

    init {
        persistScope.launch {
            // drop(1): the initial value came off disk; rewriting it verbatim on every launch would
            // burn a startup write for nothing.
            _settings.drop(1).collectLatest { snapshot ->
                runCatching {
                    prefs.edit().putString(KEY_SETTINGS, OpenNowJson.encodeToString(snapshot)).apply()
                }
            }
        }
    }

    private fun load(): AppSettings {
        val raw = prefs.getString(KEY_SETTINGS, null)
        // Persist the selected first-install profile or an existing-settings migration. The
        // regular writer skips the initial StateFlow value, so it cannot save these for us.
        return loadAndroidSettings(raw, BuildConfig.PLAY_STORE_RELEASE, androidTvProfile, gamingHandheld) { initialOrMigrated ->
            prefs.edit().putString(KEY_SETTINGS, OpenNowJson.encodeToString(initialOrMigrated)).apply()
        }
    }

    fun update(transform: (AppSettings) -> AppSettings) {
        _settings.value = transform(_settings.value)
            .withCurrentStreamPresentationDefaults()
            .normalizedForAndroid()
    }

    fun replace(next: AppSettings) {
        _settings.value = next
            .withCurrentStreamPresentationDefaults()
            .normalizedForAndroid()
    }

    suspend fun restore(next: AppSettings): Boolean {
        val normalized = next.withCurrentStreamPresentationDefaults().normalizedForAndroid()
        val encoded = OpenNowJson.encodeToString(normalized)
        if (!prefs.edit().putString(KEY_SETTINGS, encoded).commitOrdered()) return false
        _settings.value = normalized
        return true
    }

    fun reset() {
        replace(firstInstallSettings(BuildConfig.PLAY_STORE_RELEASE, androidTvProfile, gamingHandheld))
    }
}

class AuthStore(context: Context) {
    private val sharedPrefs = context.applicationContext.getSharedPreferences(SECURE_STORE_NAME, Context.MODE_PRIVATE)
    private val _state = MutableStateFlow(loadAndMigrate(context))
    val state: StateFlow<PersistedAuthState> = _state

    private fun loadAndMigrate(context: Context): PersistedAuthState {
        val legacyPrefs = ExternalPrefs.get(context, STORE_NAME)

        // Migrate auth credentials if not yet in secure storage
        val hasSecureAuth = sharedPrefs.contains(KEY_AUTH)
        var migratedState: PersistedAuthState? = null
        if (!hasSecureAuth) {
            val legacyRaw = legacyPrefs.getString(KEY_AUTH, null)
            if (!legacyRaw.isNullOrBlank()) {
                val parsed = runCatching { OpenNowJson.decodeFromString<PersistedAuthState>(legacyRaw) }.getOrNull()
                if (parsed != null) {
                    val secureCommitSuccess = sharedPrefs.edit().putString(KEY_AUTH, legacyRaw).commit()
                    if (secureCommitSuccess) {
                        migratedState = parsed
                        legacyPrefs.edit().remove(KEY_AUTH).commit()
                    }
                }
            }
        }

        // Migrate device ID independently — always run even if auth was already migrated,
        // since hasSecureAuth being true does not guarantee KEY_DEVICE_ID is in secure storage.
        if (!sharedPrefs.contains(KEY_DEVICE_ID)) {
            val legacyDeviceId = legacyPrefs.getString(KEY_DEVICE_ID, null)
            if (!legacyDeviceId.isNullOrBlank()) {
                val secureCommitSuccess = sharedPrefs.edit().putString(KEY_DEVICE_ID, legacyDeviceId).commit()
                if (secureCommitSuccess) {
                    legacyPrefs.edit().remove(KEY_DEVICE_ID).commit()
                }
            }
        }

        if (migratedState != null) {
            return migratedState
        }
        return load()
    }

    private fun load(): PersistedAuthState {
        val raw = sharedPrefs.getString(KEY_AUTH, null) ?: return PersistedAuthState()
        return runCatching { OpenNowJson.decodeFromString<PersistedAuthState>(raw) }.getOrElse { PersistedAuthState() }
    }

    fun reload(): PersistedAuthState = synchronized(AUTH_STORE_LOCK) {
        load().also { latest -> _state.value = latest }
    }

    fun save(next: PersistedAuthState) = synchronized(AUTH_STORE_LOCK) {
        sharedPrefs.edit().putString(KEY_AUTH, OpenNowJson.encodeToString(next)).commit()
        _state.value = next
    }

    fun activeSession(): AuthSession? = synchronized(AUTH_STORE_LOCK) {
        val state = _state.value
        state.sessions.firstOrNull { it.user.userId == state.activeUserId } ?: state.sessions.firstOrNull()
    }

    fun setActiveSession(userId: String) = synchronized(AUTH_STORE_LOCK) {
        val current = _state.value
        val session = current.sessions.firstOrNull { it.user.userId == userId } ?: return@synchronized
        save(current.copy(activeUserId = session.user.userId, selectedProvider = session.provider))
    }

    fun upsertSession(session: AuthSession) = synchronized(AUTH_STORE_LOCK) {
        val current = _state.value
        val sessions = buildList {
            add(session)
            addAll(current.sessions.filterNot { it.user.userId == session.user.userId })
        }
        save(
            current.copy(
                sessions = sessions,
                activeUserId = session.user.userId,
                selectedProvider = session.provider,
            ),
        )
    }

    fun updateSessionIfUnchanged(expected: AuthSession, updated: AuthSession): Boolean = synchronized(AUTH_STORE_LOCK) {
        val current = _state.value
        val existing = current.sessions.firstOrNull { it.user.userId == expected.user.userId }
        if (existing != expected) return@synchronized false
        val sessions = current.sessions.map { session ->
            if (session.user.userId == expected.user.userId) updated else session
        }
        save(current.copy(sessions = sessions))
        true
    }

    /** Do not remove credentials replaced by a concurrent sign-in or background refresh. */
    fun removeSessionIfUnchanged(expected: AuthSession): Boolean = synchronized(AUTH_STORE_LOCK) {
        if (_state.value.sessions.firstOrNull { it.user.userId == expected.user.userId } != expected) {
            return@synchronized false
        }
        removeSession(expected.user.userId)
        true
    }

    fun removeSession(userId: String) = synchronized(AUTH_STORE_LOCK) {
        val current = _state.value
        val sessions = current.sessions.filterNot { it.user.userId == userId }
        save(current.copy(sessions = sessions, activeUserId = sessions.firstOrNull()?.user?.userId))
    }

    fun clear() = synchronized(AUTH_STORE_LOCK) {
        save(PersistedAuthState())
    }

    internal fun existingDeviceId(): String? = sharedPrefs.getString(KEY_DEVICE_ID, null)?.takeIf(String::isNotBlank)

    fun stableDeviceId(): String {
        existingDeviceId()?.let { return it }
        val next = UUID.randomUUID().toString()
        sharedPrefs.edit().putString(KEY_DEVICE_ID, next).commit()
        return next
    }
}

private fun List<GameInfo>.boundedForCache(): List<GameInfo> =
    if (size <= MAX_CACHED_CATALOG_GAMES) this else take(MAX_CACHED_CATALOG_GAMES)

/**
 * The on-disk shape of a cache entry. Named rather than hand-built so reads and writes cannot
 * drift, and so decoding never has to go through an intermediate `JsonElement` tree.
 */
@kotlinx.serialization.Serializable
private data class CachedCatalogEntry<T>(val expiresAt: Long, val data: T)

private fun clearLegacyCatalogCache(context: Context) {
    // Older builds stored all catalogue entries in XML maps. Besides dropping oversized entries,
    // changing one result rewrote the entire cache file. Remove those disposable formats once.
    val legacyPrefs = ExternalPrefs.get(context, STORE_NAME)
    val legacyKeys = legacyPrefs.all.keys.filter { it.startsWith(KEY_CATALOG_CACHE_PREFIX) }
    if (legacyKeys.isNotEmpty()) {
        legacyPrefs.edit().apply {
            legacyKeys.forEach(::remove)
        }.apply()
    }
    listOfNotNull(
        context.getExternalFilesDir(null)?.let { File(it, "$CATALOG_CACHE_STORE_NAME.xml") },
        File(context.filesDir, "$CATALOG_CACHE_STORE_NAME.xml"),
    ).distinct().forEach(File::delete)
}

class CatalogCacheStore private constructor(
    private val cacheDirectory: File,
    clearLegacyCache: () -> Unit,
    private val now: () -> Long = System::currentTimeMillis,
) {
    constructor(context: Context) : this(
        cacheDirectory = File(context.applicationContext.cacheDir, CATALOG_CACHE_DIRECTORY_NAME),
        clearLegacyCache = { clearLegacyCatalogCache(context.applicationContext) },
    )

    internal constructor(cacheDirectory: File, now: () -> Long = System::currentTimeMillis) :
        this(cacheDirectory, {}, now)

    init {
        clearLegacyCache()
    }

    @Synchronized
    internal fun <T> loadPartnerCatalog(scope: String, serializer: kotlinx.serialization.KSerializer<T>): T? {
        val key = key("partner", scope)
        // Older APKs kept the snapshot among the short-lived GFN queries.
        return load(key, serializer, PARTNER_CACHE_PREFIX) ?: load(key, serializer)
    }

    internal fun <T> savePartnerCatalog(scope: String, catalog: T, serializer: kotlinx.serialization.KSerializer<T>) {
        save(key("partner", scope), catalog, serializer, partner = true)
    }

    @Synchronized
    internal fun removePartnerCatalog(scope: String) {
        for (prefix in listOf(PARTNER_CACHE_PREFIX, KEY_CATALOG_CACHE_PREFIX)) {
            val file = cacheFile(key("partner", scope), prefix)
            recoverInterruptedReplacement(file)
            file.delete()
        }
    }

    fun loadMainGames(userId: String, providerStreamingBaseUrl: String): List<GameInfo>? =
        loadGameList(key("main", userId, providerStreamingBaseUrl))

    fun saveMainGames(userId: String, providerStreamingBaseUrl: String, games: List<GameInfo>) {
        saveGameList(key("main", userId, providerStreamingBaseUrl), games)
    }

    fun loadLibraryGames(userId: String, providerStreamingBaseUrl: String): List<GameInfo>? =
        loadGameList(key("library", userId, providerStreamingBaseUrl))

    fun saveLibraryGames(userId: String, providerStreamingBaseUrl: String, games: List<GameInfo>) {
        saveGameList(key("library", userId, providerStreamingBaseUrl), games)
    }

    fun loadCatalog(
        userId: String,
        providerStreamingBaseUrl: String,
        searchQuery: String,
        sortId: String,
        filterIds: List<String>,
    ): CatalogBrowseResult? =
        load(key("catalog", userId, providerStreamingBaseUrl, searchQuery, sortId, filterIds.sorted().joinToString(",")))

    fun saveCatalog(
        userId: String,
        providerStreamingBaseUrl: String,
        searchQuery: String,
        sortId: String,
        filterIds: List<String>,
        result: CatalogBrowseResult,
    ) {
        save(
            key("catalog", userId, providerStreamingBaseUrl, searchQuery, sortId, filterIds.sorted().joinToString(",")),
            result.copy(games = result.games.boundedForCache()),
        )
    }

    @Synchronized
    fun clear(includePartners: Boolean = true): Int {
        val files = cacheDirectory.listFiles()?.filter {
            it.isFile && (includePartners || !it.name.startsWith(PARTNER_CACHE_PREFIX))
        }.orEmpty()
        files.forEach(File::delete)
        return files.size
    }

    private fun loadGameList(key: String): List<GameInfo>? =
        load(key, ListSerializer(GameInfo.serializer()))

    private fun saveGameList(key: String, games: List<GameInfo>) {
        save(key, games.boundedForCache(), ListSerializer(GameInfo.serializer()))
    }

    private inline fun <reified T> load(key: String): T? =
        load(key, OpenNowJson.serializersModule.serializer())

    /**
     * Streams straight from the stored string into [T].
     *
     * The previous version parsed the whole entry into a `JsonElement` tree first and only then
     * decoded it, so reading a large catalogue held the string, the tree, and the result at once.
     */
    @Synchronized
    private fun <T> load(
        key: String,
        serializer: kotlinx.serialization.KSerializer<T>,
        prefix: String = KEY_CATALOG_CACHE_PREFIX,
    ): T? {
        val file = cacheFile(key, prefix)
        recoverInterruptedReplacement(file)
        if (!file.isFile || file.length() <= 0L) return null
        return runCatching {
            val raw = GZIPInputStream(file.inputStream().buffered()).bufferedReader(Charsets.UTF_8).use { reader ->
                reader.readText()
            }
            val entry = OpenNowJson.decodeFromString(CachedCatalogEntry.serializer(serializer), raw)
            if (now() > entry.expiresAt) {
                file.delete()
                null
            } else {
                entry.data
            }
        }.getOrElse {
            file.delete()
            null
        }
    }

    private inline fun <reified T> save(key: String, data: T) {
        save(key, data, OpenNowJson.serializersModule.serializer())
    }

    /**
     * Writes an entry to its own compressed file, or drops it when the compressed result is too big.
     *
     * Two things changed here, both about peak memory rather than disk. Encoding goes straight to a
     * string instead of building a `JsonElement` tree and then calling `toString()` on it, which
     * used to mean three copies of a multi-megabyte catalogue alive at the same time. And a result
     * over [MAX_COMPRESSED_CATALOG_CACHE_BYTES] is now simply not cached.
     *
     * The size guard is what makes the touch-controls filter safe. `catalogPageLimit` lifts mobile
     * from three pages to [MAX_CATALOG_REQUEST_PAGES] when that filter is on, because the
     * capability is evaluated locally and every page has to be inspected — so applying it produced
     * by far the largest payload the app ever writes, and writing it exhausted the heap on
     * low-memory devices. That is why the crash looked like it belonged to filtering. Skipping the
     * cache costs one refetch on the next launch; the alternative was an OutOfMemoryError.
     *
     * The stale entry is removed rather than left in place so a smaller, older result cannot go on
     * being served for a query that now returns much more.
     */
    @Synchronized
    private fun <T> save(
        key: String,
        data: T,
        serializer: kotlinx.serialization.KSerializer<T>,
        partner: Boolean = false,
    ) {
        cacheDirectory.mkdirs()
        val prefix = if (partner) PARTNER_CACHE_PREFIX else KEY_CATALOG_CACHE_PREFIX
        val ttl = if (partner) PARTNER_CACHE_TTL_MS else CATALOG_CACHE_TTL_MS
        val target = cacheFile(key, prefix)
        recoverInterruptedReplacement(target)
        val staged = File(cacheDirectory, "${target.name}.stage")
        staged.delete()
        val entry = CachedCatalogEntry(now() + ttl, data)
        val payload = runCatching {
            OpenNowJson.encodeToString(CachedCatalogEntry.serializer(serializer), entry)
        }.getOrNull()
        if (payload == null) {
            if (!partner) target.delete()
            return
        }
        val wrote = runCatching {
            GZIPOutputStream(staged.outputStream().buffered()).bufferedWriter(Charsets.UTF_8).use { writer ->
                writer.write(payload)
            }
        }.isSuccess
        if (!wrote || staged.length() > MAX_COMPRESSED_CATALOG_CACHE_BYTES) {
            staged.delete()
            if (!partner) target.delete()
            return
        }
        replaceCacheFile(staged, target)
        if (target.isFile) pruneCacheFiles(target, prefix, ttl, if (partner) 2 else MAX_CATALOG_CACHE_FILES)
    }

    private fun pruneCacheFiles(keep: File, prefix: String, ttl: Long, limit: Int) {
        val cacheFiles = cacheDirectory.listFiles()
            ?.filter { it.isFile && it.name.startsWith(prefix) && it.name.endsWith(".json.gz") }
            .orEmpty()
        val oldestUsefulWrite = now() - ttl
        cacheFiles.filter { it != keep && it.lastModified() < oldestUsefulWrite }.forEach(File::delete)
        cacheFiles.asSequence()
            .filter { it.isFile && it != keep }
            .sortedByDescending(File::lastModified)
            .drop(limit - 1)
            .forEach(File::delete)
    }

    private fun key(vararg parts: String): String =
        parts.joinToString("|") { it.trim() }

    private fun cacheFile(key: String, prefix: String): File = File(cacheDirectory, "$prefix${storageKey(key)}.json.gz")

    private fun storageKey(key: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(key.toByteArray())
        return digest.joinToString("") { "%02x".format(it) }
    }

    private fun recoverInterruptedReplacement(target: File) {
        val backup = File(cacheDirectory, "${target.name}.backup")
        if (!target.exists() && backup.isFile) {
            backup.renameTo(target)
        } else if (target.exists()) {
            backup.delete()
        }
        File(cacheDirectory, "${target.name}.stage").takeIf { it.isFile }?.delete()
    }

    private fun replaceCacheFile(staged: File, target: File) {
        val backup = File(cacheDirectory, "${target.name}.backup")
        backup.delete()
        val hadTarget = target.isFile
        if (hadTarget && !target.renameTo(backup)) {
            staged.delete()
            return
        }
        if (!staged.renameTo(target)) {
            if (hadTarget) backup.renameTo(target)
            staged.delete()
            return
        }
        backup.delete()
    }
}

internal class GameInputModeStore(context: Context) {
    private val prefs = ExternalPrefs.get(context, STORE_NAME)

    fun load(gameId: String?): StreamInputMode? {
        if (gameId.isNullOrBlank()) return null
        val saved = prefs.getString(KEY_GAME_INPUT_MODE_PREFIX + gameId, null)
        return StreamInputMode.entries.firstOrNull { it.name == saved }
    }

    fun save(gameId: String?, mode: StreamInputMode) {
        if (gameId.isNullOrBlank()) return
        prefs.edit().putString(KEY_GAME_INPUT_MODE_PREFIX + gameId, mode.name).apply()
    }
}

class QueuedGameStore(context: Context) {
    private val prefs = ExternalPrefs.get(context, STORE_NAME)

    fun load(): List<String> {
        val raw = prefs.getString(KEY_QUEUED_GAME_KEYS, null) ?: return emptyList()
        return runCatching { OpenNowJson.decodeFromString<List<String>>(raw) }
            .getOrElse { emptyList() }
            .map { it.trim() }
            .filter { it.isNotBlank() }
            .distinct()
            .take(QUEUED_GAME_LIMIT)
    }

    fun record(gameKey: String): List<String> {
        val normalized = gameKey.trim()
        if (normalized.isBlank()) return load()
        val next = (listOf(normalized) + load().filterNot { it == normalized })
            .take(QUEUED_GAME_LIMIT)
        prefs.edit().putString(KEY_QUEUED_GAME_KEYS, OpenNowJson.encodeToString(next)).apply()
        return next
    }

    fun remove(gameKey: String): List<String> {
        val normalized = gameKey.trim()
        if (normalized.isBlank()) return load()
        val next = load().filterNot { it == normalized }
        prefs.edit().putString(KEY_QUEUED_GAME_KEYS, OpenNowJson.encodeToString(next)).apply()
        return next
    }

    fun removeAll(gameKeys: Collection<String>): List<String> {
        val normalized = gameKeys.asSequence()
            .map { it.trim() }
            .filter { it.isNotBlank() }
            .toSet()
        if (normalized.isEmpty()) return load()
        val next = load().filterNot { it in normalized }
        prefs.edit().putString(KEY_QUEUED_GAME_KEYS, OpenNowJson.encodeToString(next)).apply()
        return next
    }
}

/**
 * Remembers which exact provider play record the player dismissed from Continue playing.
 *
 * The timestamp is intentional: when GFN reports a newer play for the same game, the old dismissal
 * no longer matches and the game naturally returns to the rail. This is presentation state only;
 * it never mutates the user's GFN library or provider history.
 */
class ContinuePlayingDismissalStore(context: Context) {
    private val prefs = ExternalPrefs.get(context, STORE_NAME)

    fun load(): Map<String, String> {
        val raw = prefs.getString(KEY_CONTINUE_PLAYING_DISMISSALS, null) ?: return emptyMap()
        return runCatching { OpenNowJson.decodeFromString<Map<String, String>>(raw) }
            .getOrElse { emptyMap() }
            .asSequence()
            .map { (gameKey, lastPlayed) -> gameKey.trim() to lastPlayed.trim() }
            .filter { (gameKey, lastPlayed) -> gameKey.isNotBlank() && lastPlayed.isNotBlank() }
            .distinctBy { (gameKey, _) -> gameKey }
            .take(CONTINUE_PLAYING_DISMISSAL_LIMIT)
            .toMap(LinkedHashMap())
    }

    fun dismiss(gameKey: String, lastPlayed: String): Map<String, String> {
        val normalizedKey = gameKey.trim()
        val normalizedLastPlayed = lastPlayed.trim()
        if (normalizedKey.isBlank() || normalizedLastPlayed.isBlank()) return load()
        val next = linkedMapOf(normalizedKey to normalizedLastPlayed).apply {
            load().forEach { (savedKey, savedLastPlayed) ->
                if (savedKey != normalizedKey && size < CONTINUE_PLAYING_DISMISSAL_LIMIT) {
                    put(savedKey, savedLastPlayed)
                }
            }
        }
        prefs.edit().putString(KEY_CONTINUE_PLAYING_DISMISSALS, OpenNowJson.encodeToString(next)).apply()
        return next
    }

    fun dismissAll(records: Collection<Pair<String, String>>): Map<String, String> {
        val normalized = linkedMapOf<String, String>()
        records.forEach { (gameKey, lastPlayed) ->
            val normalizedKey = gameKey.trim()
            val normalizedLastPlayed = lastPlayed.trim()
            if (normalizedKey.isNotBlank() && normalizedLastPlayed.isNotBlank()) {
                normalized[normalizedKey] = normalizedLastPlayed
            }
        }
        if (normalized.isEmpty()) return load()
        load().forEach { (savedKey, savedLastPlayed) ->
            if (savedKey !in normalized && normalized.size < CONTINUE_PLAYING_DISMISSAL_LIMIT) {
                normalized[savedKey] = savedLastPlayed
            }
        }
        val next = normalized.entries
            .take(CONTINUE_PLAYING_DISMISSAL_LIMIT)
            .associateTo(LinkedHashMap()) { it.key to it.value }
        prefs.edit().putString(KEY_CONTINUE_PLAYING_DISMISSALS, OpenNowJson.encodeToString(next)).apply()
        return next
    }

    fun restore(gameKey: String): Map<String, String> {
        val normalized = gameKey.trim()
        if (normalized.isBlank()) return load()
        val current = load()
        if (normalized !in current) return current
        val next = current.filterKeys { it != normalized }
        prefs.edit().putString(KEY_CONTINUE_PLAYING_DISMISSALS, OpenNowJson.encodeToString(next)).apply()
        return next
    }
}

class AndroidUpdateNoticeStore(context: Context) {
    private val prefs = ExternalPrefs.get(context, STORE_NAME)

    fun dismissedKey(): String? =
        prefs.getString(KEY_ANDROID_UPDATE_DISMISSED_NOTICE, null)?.takeIf { it.isNotBlank() }

    fun dismiss(key: String) {
        prefs.edit().putString(KEY_ANDROID_UPDATE_DISMISSED_NOTICE, key).apply()
    }
}

internal fun AndroidTouchSettings.normalizedTouchControls(): AndroidTouchSettings {
    val touchDefaults = AndroidTouchSettings()
    val normalizedKeyboardButtons = normalizeKeyboardOverlayButtons(keyboardButtons)
    val keyboardAppearanceKeys = normalizedKeyboardButtons.map(KeyboardOverlayButton::appearanceKey).toSet()
    val fixedAppearanceKeys = touchButtonKeys.filterNot { it.startsWith("keyboard_") }.toSet()
    val keyboardPositionKeys = normalizedKeyboardButtons.flatMap { button ->
        listOf("${button.positionKey()}_landscape", "${button.positionKey()}_portrait")
    }.toSet()
    return copy(
        touchSkinTint = touchSkinTint.withoutRemovedWarmTint(),
        keyboardButtons = normalizedKeyboardButtons,
        buttonAppearances = buttonAppearances
            .filterKeys { it in fixedAppearanceKeys || it in keyboardAppearanceKeys }
            .mapValues { (key, appearance) -> appearance.normalized(normalizedKeyboardButtons.isWheelKey(key)) }
            .filterValues { it != TouchButtonAppearance() },
        opacity = opacity.finiteIn(0f, 1f, touchDefaults.opacity),
        buttonBackgroundOpacity = buttonBackgroundOpacity.finiteIn(0f, 1f, touchDefaults.buttonBackgroundOpacity),
        scale = scale.finiteIn(0.6f, 1.4f, touchDefaults.scale),
        buttonScale = buttonScale.finiteIn(0.65f, 1.5f, touchDefaults.buttonScale),
        stickScale = stickScale.finiteIn(0.65f, 1.5f, touchDefaults.stickScale),
        faceButtonScale = faceButtonScale.finiteIn(0.6f, 1.5f, touchDefaults.faceButtonScale),
        dpadScale = dpadScale.finiteIn(0.6f, 1.5f, touchDefaults.dpadScale),
        shoulderButtonScale = shoulderButtonScale.finiteIn(0.6f, 1.5f, touchDefaults.shoulderButtonScale),
        centerButtonScale = centerButtonScale.finiteIn(0.6f, 1.5f, touchDefaults.centerButtonScale),
        leftStickScale = leftStickScale.finiteIn(0.6f, 1.5f, touchDefaults.leftStickScale),
        rightStickScale = rightStickScale.finiteIn(0.6f, 1.5f, touchDefaults.rightStickScale),
        stickKnobScale = stickKnobScale.finiteIn(0.28f, 0.72f, touchDefaults.stickKnobScale),
        extraButtonActions = List(TOUCH_EXTRA_BUTTON_COUNT) { index ->
            extraButtonAction(index)
        },
        extraButtonCombos = extraButtonCombos
            .filterKeys { key -> key.toIntOrNull() in 1..TOUCH_EXTRA_BUTTON_COUNT }
            .mapValues { (_, combo) -> TouchExtraButtonCombo(normalizeTouchExtraButtonCombo(combo.actions)) },
        extraButtonScale = extraButtonScale.finiteIn(0.6f, 1.6f, touchDefaults.extraButtonScale),
        aimZoneScale = aimZoneScale.finiteIn(0.5f, 1.5f, touchDefaults.aimZoneScale),
        aimZoneSensitivity = aimZoneSensitivity.finiteIn(
            0.25f,
            3f,
            touchDefaults.aimZoneSensitivity,
        ),
        cameraSensitivityX = cameraSensitivityX.finiteIn(0.25f, 3f, 1f),
        cameraSensitivityY = cameraSensitivityY.finiteIn(0.25f, 3f, 1f),
        hiddenButtons = hiddenButtons.intersect(individualGamepadButtons.toSet()),
        joystickDeadZone = joystickDeadZone.finiteIn(0f, 0.3f, touchDefaults.joystickDeadZone),
        gyroscopeSensitivity = gyroscopeSensitivity.finiteIn(0.25f, 3f, touchDefaults.gyroscopeSensitivity),
        gyroscopeDeadZone = gyroscopeDeadZone.finiteIn(0f, 0.2f, touchDefaults.gyroscopeDeadZone),
        gyroscopeSmoothing = gyroscopeSmoothing.finiteIn(0f, 0.9f, touchDefaults.gyroscopeSmoothing),
        edgePaddingDp = edgePaddingDp.finiteIn(0f, 72f, touchDefaults.edgePaddingDp),
        bottomPaddingDp = bottomPaddingDp.finiteIn(0f, 120f, touchDefaults.bottomPaddingDp),
        leftOffsetXDp = leftOffsetXDp.finiteIn(-220f, 220f, touchDefaults.leftOffsetXDp),
        leftOffsetYDp = leftOffsetYDp.finiteIn(-160f, 160f, touchDefaults.leftOffsetYDp),
        rightOffsetXDp = rightOffsetXDp.finiteIn(-220f, 220f, touchDefaults.rightOffsetXDp),
        rightOffsetYDp = rightOffsetYDp.finiteIn(-160f, 160f, touchDefaults.rightOffsetYDp),
        offsets = touchDefaults.offsets + offsets
            .filterKeys { !it.startsWith("keyboard_button_") || it in keyboardPositionKeys }
            .mapValues { (_, offset) ->
            TouchOffset(
                x = offset.x.takeIf { it.isFinite() } ?: 0f,
                y = offset.y.takeIf { it.isFinite() } ?: 0f,
                viewport = offset.viewport?.takeIf { it.width in 1f..10000f && it.height in 1f..10000f },
            )
        },
    )
}
