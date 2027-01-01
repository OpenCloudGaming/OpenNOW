package com.opencloudgaming.opennow

import kotlinx.serialization.Required
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.longOrNull
import org.snakeyaml.engine.v2.api.Dump
import org.snakeyaml.engine.v2.api.DumpSettings
import org.snakeyaml.engine.v2.api.Load
import org.snakeyaml.engine.v2.api.LoadSettings
import org.snakeyaml.engine.v2.api.lowlevel.Parse
import org.snakeyaml.engine.v2.events.AliasEvent
import org.snakeyaml.engine.v2.events.CollectionEndEvent
import org.snakeyaml.engine.v2.events.CollectionStartEvent
import org.snakeyaml.engine.v2.events.NodeEvent
import org.snakeyaml.engine.v2.events.ScalarEvent
import org.snakeyaml.engine.v2.common.FlowStyle
import org.snakeyaml.engine.v2.schema.JsonSchema
import kotlinx.serialization.json.Json
import java.util.UUID
import okio.ByteString.Companion.decodeBase64

internal const val MAX_TOUCH_PRESETS = 40
internal const val MAX_TOUCH_PRESET_CODE = 384 * 1024
// Files can carry an icon for every gamepad and keyboard button without going through Binder.
internal const val MAX_TOUCH_PRESET_FILE = 4 * 1024 * 1024

@Serializable
data class TouchControlPreset(
    val id: String,
    val name: String,
    val controls: AndroidTouchSettings,
    val genre: TouchPresetGenre = TouchPresetGenre.Custom,
    val description: String = "",
)

@Serializable
private data class SharedTouchPreset(
    @Required val format: String = "opennow-touch",
    @Required val version: Int = 1,
    val name: String,
    val genre: TouchPresetGenre = TouchPresetGenre.Custom,
    val description: String = "",
    val controls: AndroidTouchSettings,
)

private val touchPresetJson = Json { encodeDefaults = true }
private val presetLoadSettings = LoadSettings.builder()
        .setLabel("OpenNOW touch preset")
        .setSchema(JsonSchema())
        .setAllowDuplicateKeys(false)
        .setAllowRecursiveKeys(false)
        .setAllowNonScalarKeys(false)
        .setMaxAliasesForCollections(0)
        .setCodePointLimit(MAX_TOUCH_PRESET_FILE)
        .build()
private val touchPresetDumpSettings =
    DumpSettings.builder()
        .setSchema(JsonSchema())
        .setDefaultFlowStyle(FlowStyle.BLOCK)
        .setIndent(2)
        .setIndicatorIndent(2)
        .setIndentWithIndicator(true)
        .setSplitLines(false)
        .setWidth(120)
        .build()

internal fun AndroidTouchSettings.normalizedPresetControls(): AndroidTouchSettings =
    normalizedTouchControls()

internal fun newTouchPreset(
    name: String,
    controls: AndroidTouchSettings,
    genre: TouchPresetGenre = TouchPresetGenre.Custom,
    description: String = "",
): TouchControlPreset = TouchControlPreset(
    id = UUID.randomUUID().toString(),
    name = name.filterNot(Char::isISOControl).trim().take(64),
    controls = controls.normalizedPresetControls(),
    genre = genre,
    description = description.filterNot(Char::isISOControl).trim().take(240),
)

/** Only the saved mode identifies a KB preset. Gamepad presets also contain keyboard buttons. */
internal fun AndroidTouchSettings.applyingTouchPreset(preset: TouchControlPreset): AndroidTouchSettings =
    preset.controls.normalizedPresetControls().withInputPreferencesFrom(
        this,
        keyboardModeEnabled = keyboardModeEnabled || preset.controls.keyboardModeEnabled,
    )

/** Save confirmed imports and activate KB layouts in the same settings update. */
internal fun AppSettings.importingTouchPreset(
    preset: TouchControlPreset,
    gameKey: String? = null,
    gamepadOnly: Boolean = false,
): AppSettings {
    if (touchControlPresets.size >= MAX_TOUCH_PRESETS) return this
    val saved = copy(touchControlPresets = touchControlPresets + preset)
    if (gamepadOnly || !preset.controls.keyboardModeEnabled) return saved
    val layoutId = gameTouchLayouts[gameKey]?.selectedId
    return saved.updateTouchLayout(gameKey, layoutId) { it.applyingTouchPreset(preset) }
}

/** Built-in gamepad starters keep the existing keyboard mappings and their saved edits. */
internal fun AndroidTouchSettings.applyingGamepadStarter(preset: TouchControlPreset): AndroidTouchSettings =
    applyingTouchPreset(preset.copy(controls = preset.controls.copy(
        keyboardButtons = keyboardButtons,
        keyboardSprintLock = keyboardSprintLock,
        offsets = preset.controls.offsets + offsets.filterKeys { it.startsWith("keyboard_") },
        buttonAppearances = preset.controls.buttonAppearances + buttonAppearances.filterKeys { it.startsWith("keyboard_") },
    )))

internal fun exportTouchPreset(preset: TouchControlPreset): String {
    val shared = SharedTouchPreset(
        name = preset.name,
        genre = preset.genre,
        description = preset.description,
        controls = preset.controls.normalizedPresetControls(),
    )
    val yamlValue = touchPresetJson.encodeToJsonElement(shared).toYamlValue()
    return Dump(touchPresetDumpSettings).dumpToString(yamlValue)
}

internal fun exportTouchPresetJson(preset: TouchControlPreset): String = touchPresetJson.encodeToString(
    SharedTouchPreset(
        name = preset.name,
        genre = preset.genre,
        description = preset.description,
        controls = preset.controls.normalizedPresetControls(),
    ),
)

internal data class TouchShareCode(val text: String, val omittedImages: Boolean)

internal fun TouchControlPreset.shareText(): TouchShareCode {
    val imageChars = controls.buttonAppearances.values.sumOf { it.customIcon?.length ?: 0 }
    if (imageChars <= MAX_TOUCH_PRESET_CODE) {
        val code = exportTouchPresetJson(this)
        if (code.length <= MAX_TOUCH_PRESET_CODE || imageChars == 0) return TouchShareCode(code, false)
    }
    return TouchShareCode(publicTouchPresetJson(this), true)
}

// The gallery converts JSON to block YAML before enforcing its size limit again.
// Omit default styling and custom artwork while retaining explicit coordinates and metadata.
internal fun publicTouchPresetJson(preset: TouchControlPreset): String {
    val controls = preset.controls.copy(
        buttonAppearances = preset.controls.buttonAppearances.mapValues { it.value.copy(customIcon = null) },
    ).normalizedPresetControls()
    val shared = SharedTouchPreset(name = preset.name, genre = preset.genre, description = preset.description, controls = controls)
    val document = touchPresetJson.encodeToJsonElement(shared) as JsonObject
    val fields = document.getValue("controls") as JsonObject
    val compact = fields + ("buttonAppearances" to Json.encodeToJsonElement(controls.buttonAppearances))
    return JsonObject(document + ("controls" to JsonObject(compact))).toString()
}

private val unsafePresetText = Regex("[\\p{Cc}\\u061c\\u200b\\u200e\\u200f\\ufeff\\u202a-\\u202e\\u2066-\\u2069]")
internal fun String.isSafePresetText(limit: Int): Boolean = length <= limit && !unsafePresetText.containsMatchIn(this)

// Inspect the event stream before constructing objects. Both JSON and exported YAML are
// plain data trees. Neither format needs tags, aliases, anchors or recursive references.
private fun readPresetDocument(text: String): SharedTouchPreset {
    var depth = 0
    var count = 0
    for (event in Parse(presetLoadSettings).parseString(text)) {
        require(++count <= 24_000)
        if (event is NodeEvent) require(!event.anchor.isPresent)
        when (event) {
            is AliasEvent -> error("Aliases are not supported")
            is CollectionStartEvent -> require(!event.tag.isPresent && ++depth <= 12)
            is CollectionEndEvent -> depth--
            is ScalarEvent -> require(!event.tag.isPresent && event.value.length <= MAX_ENCODED_ICON_LENGTH)
            else -> Unit
        }
    }
    val value = Load(presetLoadSettings).loadFromString(text)
    return touchPresetJson.decodeFromJsonElement<SharedTouchPreset>(value.toJsonElement())
}

internal fun importTouchPreset(code: String, fromFile: Boolean = false): TouchControlPreset? =
    parsePreset(code, community = false, fromFile = fromFile)

// Run on a worker before exposing local files or pasted layouts to the preview.
internal fun importLocalPreset(code: String, fromFile: Boolean = false): TouchControlPreset? {
    val preset = importTouchPreset(code, fromFile) ?: return null
    for (appearance in preset.controls.buttonAppearances.values) {
        val image = appearance.customIcon ?: continue
        val bitmap = runCatching { decodeTouchButtonImage(image) }.getOrNull() ?: return null
        bitmap.recycle()
    }
    return preset
}

internal fun importCommunityPreset(code: String): TouchControlPreset? = parsePreset(code, community = true)

private fun parsePreset(code: String, community: Boolean, fromFile: Boolean = false): TouchControlPreset? {
    val limit = when {
        community -> 65536
        fromFile -> MAX_TOUCH_PRESET_FILE
        else -> MAX_TOUCH_PRESET_CODE
    }
    if (code.length > limit) return null
    return runCatching {
        val shared = readPresetDocument(code.trim())
        require(shared.format == "opennow-touch" && shared.version == 1)
        require(shared.name.isNotBlank() && shared.name.isSafePresetText(64) && shared.description.isSafePresetText(240))
        val controls = shared.controls
        val buttons = normalizeKeyboardOverlayButtons(controls.keyboardButtons)
        require(buttons.size == controls.keyboardButtons.size)
        require(controls.hiddenButtons.all { it in individualGamepadButtons })
        require(controls.extraButtonActions.size <= TOUCH_EXTRA_BUTTON_COUNT)
        require(controls.extraButtonCombos.all { (key, combo) ->
            (0 until TOUCH_EXTRA_BUTTON_COUNT).any { key == extraButtonComboKey(it) } &&
                combo.actions.size <= MAX_TOUCH_EXTRA_BUTTON_COMBO_ACTIONS
        })
        require(controls.offsets.size <= 100 + buttons.size * 2)
        require(controls.offsets.all { (key, offset) ->
            key.isSafePresetText(128) && offset.x in -100000f..100000f && offset.y in -100000f..100000f &&
                (offset.viewport == null || (offset.viewport.width in 1f..10000f && offset.viewport.height in 1f..10000f))
        })
        val allowedKeys = controls.touchButtonAppearanceKeys().toSet()
        require(controls.buttonAppearances.keys.all { it in allowedKeys })
        var imageCharacters = 0
        for (appearance in controls.buttonAppearances.values) {
            require(appearance.label.isSafePresetText(TOUCH_BUTTON_LABEL_LIMIT))
            require(appearance.icon == null || TouchButtonIcon.entries.any { it.name == appearance.icon })
            appearance.customIcon?.let { image ->
                require(!community && image.normalizedTouchButtonImage() != null)
                require(image.decodeBase64()?.base64() == image)
                imageCharacters += image.length
            }
        }
        // Only validated image data can use the larger file allowance.
        require(code.length - imageCharacters <= MAX_TOUCH_PRESET_CODE)
        newTouchPreset(shared.name, controls, shared.genre, shared.description)
    }.getOrNull()
}

private fun JsonElement.toYamlValue(): Any? = when (this) {
    JsonNull -> null
    is JsonObject -> entries.associateTo(linkedMapOf()) { (key, value) -> key to value.toYamlValue() }
    is JsonArray -> map(JsonElement::toYamlValue)
    is JsonPrimitive -> when {
        isString -> content
        booleanOrNull != null -> booleanOrNull
        longOrNull != null -> longOrNull
        doubleOrNull != null -> doubleOrNull
        else -> contentOrNull
    }
}

private fun Any?.toJsonElement(): JsonElement = when (this) {
    null -> JsonNull
    is String -> JsonPrimitive(this)
    is Boolean -> JsonPrimitive(this)
    is Number -> JsonPrimitive(this)
    is List<*> -> JsonArray(map(Any?::toJsonElement))
    is Map<*, *> -> JsonObject(entries.associate { (key, value) ->
        require(key is String) { "Preset keys must be text" }
        key to value.toJsonElement()
    })
    else -> error("Unsupported YAML value: ${this::class.simpleName}")
}

internal fun builtinTouchPresets(): List<TouchControlPreset> {
    val xbox = AndroidTouchSettings()
    val playstation = xbox.copy(buttonAppearances = mapOf(
        "A" to TouchButtonAppearance("×"), "B" to TouchButtonAppearance("○"),
        "X" to TouchButtonAppearance("□"), "Y" to TouchButtonAppearance("△"),
        "LB" to TouchButtonAppearance("L1"), "RB" to TouchButtonAppearance("R1"),
        "LT" to TouchButtonAppearance("L2"), "RT" to TouchButtonAppearance("R2"),
        "LS" to TouchButtonAppearance("L3"), "RS" to TouchButtonAppearance("R3"),
    ))
    val racing = xbox.copy(
        touchControllerStyle = TouchControllerStyle.Neon,
        touchSkinTint = ControllerThemeRgb(255, 178, 48),
        extraButtonActions = listOf(
            TouchExtraButtonAction.LeftStickLeft,
            TouchExtraButtonAction.LeftStickRight,
            TouchExtraButtonAction.RightTrigger,
            TouchExtraButtonAction.LeftTrigger,
            TouchExtraButtonAction.A,
            TouchExtraButtonAction.B,
            TouchExtraButtonAction.X,
            TouchExtraButtonAction.Y,
        ),
        buttonAppearances = mapOf(
            "RT" to TouchButtonAppearance("Gas", "Accelerate", TouchButtonShape.Trigger),
            "LT" to TouchButtonAppearance("Brake", "Brake", TouchButtonShape.Trigger),
            "A" to TouchButtonAppearance("E-brake", "Handbrake"),
            "B" to TouchButtonAppearance("Shift +", "ShiftUp"),
            "X" to TouchButtonAppearance("Shift -", "ShiftDown"),
            "Y" to TouchButtonAppearance("Rewind", "Reload"),
            "RB" to TouchButtonAppearance("Camera", "Photo"),
            "LB" to TouchButtonAppearance("Clutch", "Vehicle"),
            "extra1" to TouchButtonAppearance("Left · A", "SteerLeft", TouchButtonShape.Circle),
            "extra2" to TouchButtonAppearance("Right · D", "SteerRight", TouchButtonShape.Circle),
            "extra3" to TouchButtonAppearance("Gas", "Accelerate", TouchButtonShape.Trigger),
            "extra4" to TouchButtonAppearance("Brake", "Brake", TouchButtonShape.Trigger),
            "extra5" to TouchButtonAppearance("E-brake", "Handbrake", TouchButtonShape.Circle),
            "extra6" to TouchButtonAppearance("Shift +", "ShiftUp", TouchButtonShape.Circle),
            "extra7" to TouchButtonAppearance("Shift -", "ShiftDown", TouchButtonShape.Circle),
            "extra8" to TouchButtonAppearance("Rewind", "Reload", TouchButtonShape.Circle),
        ),
    )
    val horror = playstation.copy(
        touchControllerStyle = TouchControllerStyle.Frost,
        touchSkinTint = ControllerThemeRgb(124, 178, 142),
        extraButtonActions = listOf(
            TouchExtraButtonAction.LeftTrigger,
            TouchExtraButtonAction.RightTrigger,
            TouchExtraButtonAction.A,
            TouchExtraButtonAction.X,
            TouchExtraButtonAction.B,
            TouchExtraButtonAction.LeftBumper,
            TouchExtraButtonAction.Y,
            TouchExtraButtonAction.RightBumper,
        ),
        buttonAppearances = playstation.buttonAppearances + mapOf(
            "LT" to TouchButtonAppearance("Aim", "Aim", TouchButtonShape.Trigger),
            "RT" to TouchButtonAppearance("Fire", "Shoot", TouchButtonShape.Trigger),
            "A" to TouchButtonAppearance("Use", "Interact"),
            "X" to TouchButtonAppearance("Reload", "Reload"),
            "B" to TouchButtonAppearance("Dodge", "Dodge"),
            "Y" to TouchButtonAppearance("Inventory", "Inventory"),
            "LB" to TouchButtonAppearance("Knife", "Knife"),
            "RB" to TouchButtonAppearance("Heal", "Heal"),
            "extra1" to TouchButtonAppearance("Aim", "Aim", TouchButtonShape.Circle),
            "extra2" to TouchButtonAppearance("Fire", "Shoot", TouchButtonShape.Circle),
            "extra3" to TouchButtonAppearance("Use", "Interact", TouchButtonShape.Circle),
            "extra4" to TouchButtonAppearance("Reload", "Reload", TouchButtonShape.Circle),
            "extra5" to TouchButtonAppearance("Dodge", "Dodge", TouchButtonShape.Diamond),
            "extra6" to TouchButtonAppearance("Knife", "Knife", TouchButtonShape.Circle),
            "extra7" to TouchButtonAppearance("Inventory", "Inventory", TouchButtonShape.Square),
            "extra8" to TouchButtonAppearance("Heal", "Heal", TouchButtonShape.Circle),
        ),
    )
    val survival = xbox.copy(
        touchControllerStyle = TouchControllerStyle.Frost,
        touchSkinTint = ControllerThemeRgb(105, 153, 92),
        extraButtonActions = listOf(
            TouchExtraButtonAction.A,
            TouchExtraButtonAction.B,
            TouchExtraButtonAction.X,
            TouchExtraButtonAction.Y,
            TouchExtraButtonAction.LeftBumper,
            TouchExtraButtonAction.RightBumper,
            TouchExtraButtonAction.LeftTrigger,
            TouchExtraButtonAction.RightTrigger,
        ),
        buttonAppearances = mapOf(
            "extra1" to TouchButtonAppearance("Jump", "Jump"),
            "extra2" to TouchButtonAppearance("Crouch", "Crouch"),
            "extra3" to TouchButtonAppearance("Interact", "Interact"),
            "extra4" to TouchButtonAppearance("Inventory", "Inventory", TouchButtonShape.Square),
            "extra5" to TouchButtonAppearance("Build", "Build"),
            "extra6" to TouchButtonAppearance("Tool", "Melee"),
            "extra7" to TouchButtonAppearance("Aim", "Aim", TouchButtonShape.Trigger),
            "extra8" to TouchButtonAppearance("Use", "Shoot", TouchButtonShape.Trigger),
        ),
    )
    val action = xbox.copy(
        touchControllerStyle = TouchControllerStyle.Arcade,
        extraButtonActions = listOf(
            TouchExtraButtonAction.A,
            TouchExtraButtonAction.B,
            TouchExtraButtonAction.X,
            TouchExtraButtonAction.Y,
            TouchExtraButtonAction.LeftBumper,
            TouchExtraButtonAction.RightBumper,
            TouchExtraButtonAction.LeftTrigger,
            TouchExtraButtonAction.RightTrigger,
        ),
        buttonAppearances = mapOf(
            "extra1" to TouchButtonAppearance("Jump", "Jump"),
            "extra2" to TouchButtonAppearance("Dodge", "Dodge"),
            "extra3" to TouchButtonAppearance("Attack", "Melee"),
            "extra4" to TouchButtonAppearance("Interact", "Interact"),
            "extra5" to TouchButtonAppearance("Guard", "Shield"),
            "extra6" to TouchButtonAppearance("Ability", "Sprint"),
            "extra7" to TouchButtonAppearance("Aim", "Aim"),
            "extra8" to TouchButtonAppearance("Use", "Interact"),
        ),
    )
    return listOf(
        TouchControlPreset("xbox", "Xbox", xbox, description = "Neutral Xbox-style layout"),
        TouchControlPreset("playstation", "PlayStation", playstation, description = "Neutral PlayStation-style labels"),
        TouchControlPreset(
            "racing", "Racing", racing, TouchPresetGenre.Racing,
            "Steering buttons, throttle, brake, handbrake, shifting and rewind",
        ),
        TouchControlPreset(
            "survival", "Survival", survival, TouchPresetGenre.Survival,
            "Movement, interaction, inventory, building, tools and aiming",
        ),
        TouchControlPreset(
            "horror", "Horror", horror, TouchPresetGenre.Horror,
            "Aim, fire, interact, reload, evade, inventory and healing",
        ),
        TouchControlPreset(
            "action", "Action", action, TouchPresetGenre.Action,
            "Jump, dodge, attack, interact, guard and abilities",
        ),
    )
}

/** Curated combinations; shared presets can carry any existing style, tint and button shapes. */
internal enum class TouchTheme(val titleRes: Int, val style: TouchControllerStyle, val tint: ControllerThemeRgb) {
    Aurora(R.string.touch_theme_aurora, TouchControllerStyle.Neon, ControllerThemeRgb(72, 235, 197)),
    Midnight(R.string.touch_theme_midnight, TouchControllerStyle.Frost, ControllerThemeRgb(128, 157, 255)),
    Contrast(R.string.controls_contrast, TouchControllerStyle.Contrast, ControllerThemeRgb(255, 255, 255)),
    Rose(R.string.touch_theme_rose, TouchControllerStyle.Arcade, ControllerThemeRgb(255, 142, 196));

    fun apply(touch: AndroidTouchSettings): AndroidTouchSettings = touch.copy(touchControllerStyle = style, touchSkinTint = tint)
}

/** Backfill old shared positions once. Newly edited positions already know their viewport. */
internal fun TouchControlPreset.withSourceViewport(window: TouchViewport): TouchControlPreset {
    val defaults = AndroidTouchSettings().offsets
    val long = maxOf(window.width, window.height)
    val short = minOf(window.width, window.height)
    val positions = controls.offsets.mapValues { (key, offset) ->
        if (offset.viewport != null || defaults[key] == offset) return@mapValues offset
        val landscape = key.endsWith("_landscape")
        val width = (if (landscape) long else short) - 2 * controls.edgePaddingDp
        val height = (if (landscape) short else long) - 10f - controls.bottomPaddingDp
        if (width > 0f && height > 0f) offset.copy(viewport = TouchViewport(width, height)) else offset
    }
    return copy(controls = controls.copy(offsets = positions))
}

/** Thumb layouts pull the triggers down and in. Claw layouts move each index pair to the upper edge. */
internal fun clawControls(fingers: Int): AndroidTouchSettings {
    require(fingers in 2..4)
    val base = AndroidTouchSettings(
        scale = .85f,
        buttonScale = 1f,
        hiddenButtons = setOf("LS", "RS"),
        extraButtonActions = List(TOUCH_EXTRA_BUTTON_COUNT) { TouchExtraButtonAction.None },
    )
    val offsets = base.offsets.toMutableMap()
    // Leave room for the face buttons' 48 dp minimum hit targets next to the right stick.
    for (key in listOf("lstick", "dpad", "face")) offsets["${key}_landscape"] = TouchOffset()
    offsets["rstick_landscape"] = TouchOffset(-52f, 0f)
    fun shoulders(side: String, direction: Float, index: Boolean) {
        val inset = if (index) 8f else 74f
        val drop = if (index) -34f else 42f
        offsets["${side}t_landscape"] = TouchOffset(direction * inset, drop)
        offsets["${side}b_landscape"] = TouchOffset(direction * (inset + 74f), drop - 54f)
        val portrait = TouchViewport(360f, 760f)
        val y = if (index) 0f else 360f
        offsets["${side}t_portrait"] = TouchOffset(-direction * 24f, y, portrait)
        offsets["${side}b_portrait"] = TouchOffset(direction * 50f, y - 54f, portrait)
    }
    shoulders("l", 1f, fingers >= 3)
    shoulders("r", -1f, fingers == 4)
    return base.copy(offsets = offsets)
}
