package com.opencloudgaming.opennow

import kotlinx.serialization.Serializable

@Serializable
enum class TouchButtonShape { Theme, Circle, Square, Rounded, Hexagon, Diamond, Octagon, Trigger }

@Serializable
data class TouchButtonAppearance(
    val label: String = "",
    val icon: String? = null,
    val shape: TouchButtonShape = TouchButtonShape.Theme,
    val toggle: Boolean = false,
    val sizeScale: Float = 1f,
    val aimOnDrag: Boolean? = null,
    val customIcon: String? = null,
    val opacity: Float = 1f,
    val outlineOpacity: Float = 1f,
    // Before the size toggle, imported images always filled the button. The editor
    // saves an explicit choice for new imports, including compact icons.
    val fullSizeIcon: Boolean = customIcon != null,
)

internal fun TouchButtonAppearance?.aimsOnDrag(defaultEnabled: Boolean): Boolean =
    this?.aimOnDrag ?: defaultEnabled

internal val individualGamepadButtons = listOf("A", "B", "X", "Y", "LT", "RT", "LB", "RB", "LS", "RS", "◀", "▶")
internal val touchButtonKeys = individualGamepadButtons +
    (1..TOUCH_EXTRA_BUTTON_COUNT).map { "extra$it" }
internal fun AndroidTouchSettings.touchButtonAppearanceKeys(): List<String> =
    (touchButtonKeys.filterNot { it.startsWith("keyboard_") } + keyboardButtons.map(KeyboardOverlayButton::appearanceKey)).distinct()

internal const val TOUCH_BUTTON_LABEL_LIMIT = 12

internal const val WHEEL_MIN_SIZE_SCALE = 0.1f
internal const val TOUCH_BUTTON_MIN_SIZE_SCALE = 0.5f
internal const val TOUCH_BUTTON_MAX_SIZE_SCALE = 2f

internal fun TouchButtonAppearance.effectiveSizeScale(wheel: Boolean = false): Float =
    if (sizeScale.isFinite()) sizeScale.coerceIn(if (wheel) WHEEL_MIN_SIZE_SCALE else TOUCH_BUTTON_MIN_SIZE_SCALE, TOUCH_BUTTON_MAX_SIZE_SCALE) else 1f

internal fun TouchButtonAppearance.normalized(wheel: Boolean = false): TouchButtonAppearance {
    val image = customIcon?.normalizedTouchButtonImage()
    return copy(
        sizeScale = effectiveSizeScale(wheel),
        opacity = if (opacity.isFinite()) opacity.coerceIn(0f, 1f) else 1f,
        outlineOpacity = if (outlineOpacity.isFinite()) outlineOpacity.coerceIn(0f, 1f) else 1f,
        label = label.filterNot { it.isISOControl() }.trim().take(TOUCH_BUTTON_LABEL_LIMIT),
        icon = icon?.takeIf { id -> TouchButtonIcon.entries.any { it.name == id } },
        customIcon = image,
        fullSizeIcon = image != null && fullSizeIcon,
    )
}

internal fun AndroidTouchSettings.withButtonAppearance(key: String, appearance: TouchButtonAppearance): AndroidTouchSettings {
    if (key !in touchButtonAppearanceKeys()) return this
    val value = appearance.normalized(keyboardButtons.isWheelKey(key))
    return copy(buttonAppearances = if (value == TouchButtonAppearance()) buttonAppearances - key
        else buttonAppearances + (key to value))
}

internal fun List<KeyboardOverlayButton>.isWheelKey(key: String): Boolean =
    firstOrNull { it.appearanceKey() == key }?.actionId?.startsWith("wheel:") == true
