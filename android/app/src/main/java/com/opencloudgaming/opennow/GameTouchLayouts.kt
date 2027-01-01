package com.opencloudgaming.opennow

import kotlinx.serialization.Serializable
import java.util.UUID

@Serializable
data class GameTouchLayout(
    val id: String,
    val name: String,
    val controls: AndroidTouchSettings,
)

@Serializable
data class GameTouchLayouts(
    val layouts: List<GameTouchLayout> = emptyList(),
    val selectedId: String? = null,
) {
    internal val selected: GameTouchLayout? get() = layouts.firstOrNull { it.id == selectedId }
}

internal fun GameInfo.touchLayoutKey(): String? =
    if (id.startsWith(XBOX_GAME_PREFIX)) id else gameTrackingKey(this).takeIf(String::isNotBlank)?.let { "gfn:$it" }

/** Use the player's input preferences unless a preset explicitly selects the keyboard. */
internal fun AndroidTouchSettings.withInputPreferencesFrom(
    input: AndroidTouchSettings,
    keyboardModeEnabled: Boolean = input.keyboardModeEnabled,
): AndroidTouchSettings =
    copy(
        enabled = input.enabled,
        mousePad = input.mousePad,
        mouseWithTouchController = input.mouseWithTouchController,
        keyboardModeEnabled = keyboardModeEnabled,
        mouseTapToClick = input.mouseTapToClick,
        mouseDirectClick = input.mouseDirectClick,
        mouseButtonDragEnabled = input.mouseButtonDragEnabled,
        experimentalSlideDirectClick = input.experimentalSlideDirectClick,
        nativeTouchMode = input.nativeTouchMode,
        nativeTouchOptedIn = input.nativeTouchOptedIn,
    )

internal fun AppSettings.touchSettingsFor(layout: GameTouchLayout?): AndroidTouchSettings =
    layout?.controls?.withInputPreferencesFrom(androidTouch) ?: androidTouch

internal fun AppSettings.createGameTouchLayout(gameKey: String, name: String): AppSettings {
    val profile = gameTouchLayouts[gameKey] ?: GameTouchLayouts()
    return addGameTouchLayout(gameKey, name, touchSettingsFor(profile.selected))
}

internal fun GameTouchLayout.shareCode(): TouchShareCode {
    val shared = controls.withInputPreferencesFrom(AndroidTouchSettings(), keyboardModeEnabled = controls.keyboardModeEnabled)
    return TouchControlPreset(id, name, shared).shareText()
}

internal fun AppSettings.addGameTouchLayout(gameKey: String, name: String, controls: AndroidTouchSettings): AppSettings {
    val cleanName = cleanLayoutName(name)
    if (gameKey.isBlank() || cleanName.isEmpty()) return this
    val profile = gameTouchLayouts[gameKey] ?: GameTouchLayouts()
    val layout = GameTouchLayout(UUID.randomUUID().toString(), cleanName, controls.normalizedTouchControls())
    return withSelectedGameTouchLayout(gameKey, GameTouchLayouts(profile.layouts + layout, layout.id))
}

private fun AppSettings.withSelectedGameTouchLayout(gameKey: String, profile: GameTouchLayouts): AppSettings {
    val updated = withGameTouchLayouts(gameKey, profile)
    if (gameKey.startsWith(XBOX_GAME_PREFIX) || profile.selected?.controls?.keyboardModeEnabled != true) return updated
    return updated.copy(androidTouch = androidTouch.copy(keyboardModeEnabled = true))
}

internal fun AppSettings.selectGameTouchLayout(gameKey: String, layoutId: String?): AppSettings {
    val profile = gameTouchLayouts[gameKey] ?: return this
    if (layoutId != null && profile.layouts.none { it.id == layoutId }) return this
    return withSelectedGameTouchLayout(gameKey, profile.copy(selectedId = layoutId))
}

internal fun AppSettings.deleteGameTouchLayout(gameKey: String, layoutId: String): AppSettings {
    val profile = gameTouchLayouts[gameKey] ?: return this
    return withGameTouchLayouts(gameKey, profile.copy(
        layouts = profile.layouts.filterNot { it.id == layoutId },
        selectedId = profile.selectedId.takeUnless { it == layoutId },
    ))
}

internal fun AppSettings.updateTouchLayout(
    gameKey: String?,
    layoutId: String?,
    transform: (AndroidTouchSettings) -> AndroidTouchSettings,
): AppSettings {
    if (layoutId == null) return copy(androidTouch = transform(androidTouch))
    if (gameKey == null) return this
    val profile = gameTouchLayouts[gameKey] ?: return this
    val layout = profile.layouts.firstOrNull { it.id == layoutId } ?: return this
    val next = transform(touchSettingsFor(layout)).normalizedTouchControls()
    val updated = profile.copy(layouts = profile.layouts.map {
        if (it.id == layoutId) it.copy(controls = next) else it
    })
    return withGameTouchLayouts(gameKey, updated).copy(androidTouch = androidTouch.withInputPreferencesFrom(next))
}

/** Validate saved snapshots once on disk load or backup import. */
internal fun AppSettings.normalizingGameTouchLayouts(): AppSettings = copy(
    gameTouchLayouts = gameTouchLayouts.mapValues { (_, profile) ->
        val layouts = profile.layouts.asSequence()
            .filter { it.id.isNotBlank() }
            .map { it.copy(name = cleanLayoutName(it.name)) }
            .filter { it.name.isNotEmpty() }
            .distinctBy { it.id }
            .map { it.copy(controls = it.controls.normalizedTouchControls()) }
            .toList()
        GameTouchLayouts(layouts, profile.selectedId?.takeIf { id -> layouts.any { it.id == id } })
    }.filter { (gameKey, profile) -> gameKey.isNotBlank() && profile.layouts.isNotEmpty() },
)

private fun AppSettings.withGameTouchLayouts(gameKey: String, profile: GameTouchLayouts): AppSettings =
    copy(gameTouchLayouts = if (profile.layouts.isEmpty()) gameTouchLayouts - gameKey else gameTouchLayouts + (gameKey to profile))

internal const val MAX_GAME_TOUCH_LAYOUT_NAME_LENGTH = 64

internal fun cleanLayoutName(name: String): String =
    name.filterNot(Char::isISOControl).trim().take(MAX_GAME_TOUCH_LAYOUT_NAME_LENGTH)
