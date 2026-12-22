package com.opencloudgaming.opennow

import android.view.KeyEvent
import kotlin.math.PI
import kotlin.math.atan2
import kotlin.math.roundToInt

// Store the binding in the existing actionId so presets and per-game layouts travel together.
// Only leaf catalog IDs are legal. A wheel's slots run clockwise from up.
internal const val MAX_WHEEL_SIZE = 12
internal const val MAX_CHORD_SIZE = 12

internal fun keyboardProgramId(wheel: Boolean, ids: List<String>): String =
    ids.joinToString(",", prefix = if (wheel) "wheel:" else "chord:")

internal fun keyboardProgram(id: String): KeyboardButtonOption? {
    if (id.length > 320) return null
    val wheel = when (id.substringBefore(':')) {
        "wheel" -> true
        "chord" -> false
        else -> return null
    }
    val ids = id.substringAfter(':').split(',')
    if (wheel) {
        if (ids.size !in 4..MAX_WHEEL_SIZE) return null
    } else if (ids.size !in 2..MAX_CHORD_SIZE || ids.distinct().size != ids.size) return null
    val parts = ids.map { keyboardButtonCatalogById[it] ?: return null }
    if (wheel && parts.any { it.keyCode == null }) return null
    if (!wheel && parts.count { it.wheelDelta != null } > 1) return null
    val label = parts.joinToString(if (wheel) " · " else " + ") { it.capLabel }
    val cap = parts.joinToString("+") {
        when (it.id) {
            "shift_left" -> "⇧"
            "mouse_wheel_up" -> "↑"
            "mouse_wheel_down" -> "↓"
            else -> it.capLabel
        }
    }
    return KeyboardButtonOption(id, if (wheel) "✥ $label" else label,
        if (wheel) "✥" else if (cap.length <= 8) cap else "⌨×${parts.size}",
        parts.first().category, parts = parts, wheel = wheel)
}

internal fun wheelSlot(x: Float, y: Float, radius: Float, count: Int = 4): Int? = when {
    radius <= 0f || x * x + y * y < radius * radius * 0.09f -> null
    else -> (atan2(x, -y) * count / (2 * PI)).roundToInt().mod(count)
}

internal class KeyboardPress(option: KeyboardButtonOption) {
    private val parts = option.parts.ifEmpty { listOf(option) }
    private val keys = buildSet {
        if (parts.any { it.shift }) add(KeyEvent.KEYCODE_SHIFT_LEFT)
        parts.filter { it.category == KeyboardButtonCategory.Modifiers }.mapNotNullTo(this) { it.keyCode }
        parts.mapNotNullTo(this) { it.keyCode }
    }.toList()
    private val buttons = parts.mapNotNull { it.mouseButton }
    private val delta = parts.firstNotNullOfOrNull { it.wheelDelta }

    fun send(client: TouchOverlayInput, source: String, down: Boolean, scroll: (Int) -> Unit) {
        if (down) {
            keys.forEach { client.setVirtualKeyboardKeyFromSource(it, source, true) }
            buttons.forEach { client.setVirtualMouseButtonFromSource(it, source, true) }
            delta?.let(scroll)
        } else {
            buttons.asReversed().forEach { client.setVirtualMouseButtonFromSource(it, source, false) }
            keys.asReversed().forEach { client.setVirtualKeyboardKeyFromSource(it, source, false) }
        }
    }
}
