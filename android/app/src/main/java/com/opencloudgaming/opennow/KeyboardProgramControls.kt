package com.opencloudgaming.opennow

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import androidx.compose.ui.draw.alpha

private val directions = listOf("↑", "→", "↓", "←")

@Composable
internal fun KeyboardProgramEditor(
    wheel: Boolean,
    initial: List<KeyboardButtonOption>,
    dismiss: () -> Unit,
    save: (String) -> Unit,
) {
    var ids by rememberSaveable { mutableStateOf(initial.map { it.id }.ifEmpty {
        List(if (wheel) 4 else 2) { "" }
    }) }
    var picking by rememberSaveable { mutableIntStateOf(-1) }
    val id = keyboardProgramId(wheel, ids)
    val valid = keyboardProgram(id) != null
    if (picking >= 0) {
        KeyboardButtonPickerDialog(
            leafOnly = true, keysOnly = wheel,
            onDismiss = { picking = -1 },
            onSelect = { choice ->
                ids = ids.toMutableList().apply { set(picking, choice) }
                picking = -1
            },
        )
        return
    }
    TouchEditorDialog(
        title = stringResource(if (wheel) R.string.keyboard_wheel else R.string.keyboard_combo),
        onDismiss = dismiss,
        actions = {
            TextButton(onClick = dismiss) { Text(stringResource(R.string.touch_editor_cancel)) }
            TextButton(enabled = valid, onClick = { save(id) }) { Text(stringResource(R.string.touch_editor_save)) }
        },
    ) {
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Text(stringResource(if (wheel) R.string.keyboard_wheel_hint else R.string.keyboard_combo_hint))
            if (wheel) Text(stringResource(R.string.keyboard_wheel_order))
            ids.forEachIndexed { index, action ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(if (wheel && ids.size == 4) directions[index] else (index + 1).toString(), Modifier.width(32.dp))
                    OutlinedButton(onClick = { picking = index }, Modifier.weight(1f)) {
                        Text(keyboardButtonCatalogById[action]?.label ?: stringResource(R.string.keyboard_choose))
                    }
                    if (ids.size > (if (wheel) 4 else 2)) TextButton(onClick = {
                        ids = ids.toMutableList().apply { removeAt(index) }
                    }) { Text(stringResource(R.string.keyboard_overlay_remove_button)) }
                }
            }
            if (ids.size < (if (wheel) MAX_WHEEL_SIZE else MAX_CHORD_SIZE)) TextButton(onClick = { ids = ids + "" }) {
                Text(stringResource(R.string.keyboard_overlay_add_button))
            }
            if (!valid && "" !in ids) Text(stringResource(R.string.keyboard_combo_invalid), color = MaterialTheme.colorScheme.error)
        }
    }
}

@Composable
internal fun KeyboardWheel(
    button: KeyboardOverlayButton,
    option: KeyboardButtonOption,
    client: TouchOverlayInput,
    diameter: Dp,
    enabled: Boolean,
    onTone: () -> Unit,
) {
    val id = button.id
    val appearanceKey = button.appearanceKey()
    val appearance = LocalTouchButtonAppearances.current[appearanceKey]
    val count = option.parts.size
    var active by remember { mutableStateOf(false) }
    val tone by rememberUpdatedState(onTone)
    var knob by remember { mutableStateOf(Offset.Zero) }
    var selected by remember { mutableStateOf<Int?>(null) }
    val presses = remember(option) { option.parts.map(::KeyboardPress) }
    Box(Modifier.size(diameter).semantics { contentDescription = option.label }
        .pointerInput(client, id, option, enabled) {
            if (!enabled) return@pointerInput
            val radius = size.width / 2f
            if (radius <= 0f) return@pointerInput
            var sequence = 0L
            try {
                coroutineScope {
                    awaitEachGesture {
                        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                        down.consume()
                        active = true
                        while (true) {
                            val event = awaitPointerEvent(PointerEventPass.Initial)
                            val change = event.changes.firstOrNull { it.id == down.id } ?: break
                            if (change.isConsumed) break
                            change.consume()
                            val delta = change.position - Offset(radius, radius)
                            knob = delta / maxOf(radius, delta.getDistance())
                            selected = wheelSlot(delta.x, delta.y, radius, count)
                            if (!change.pressed) {
                                val press = selected?.let(presses::get) ?: break
                                val source = "wheel-$id-${sequence++}"
                                tone()
                                launch {
                                    try {
                                        press.send(client, source, true) {}
                                        delay(65)
                                    } finally {
                                        press.send(client, source, false) {}
                                    }
                                }
                                break
                            }
                        }
                        active = false
                        knob = Offset.Zero
                        selected = null
                    }
                }
            } finally {
                active = false
                knob = Offset.Zero
                selected = null
            }
        }, contentAlignment = Alignment.Center,
    ) {
        if (!active && (diameter < 72.dp || appearance?.icon != null ||
                appearance?.customIcon != null || !appearance?.label.isNullOrBlank())) {
            TouchCapFace("✥", false, diameter, appearanceKey = appearanceKey, sizeScale = 1f)
        } else {
            val extent = if (active) maxOf(diameter, (96 + count * 7).dp) else diameter
            WheelFace(option.parts, extent, selected, { knob }, appearance?.opacity ?: 1f)
        }
    }
}

@Composable
private fun WheelFace(
    parts: List<KeyboardButtonOption>,
    diameter: Dp,
    selected: Int?,
    knob: () -> Offset,
    opacity: Float,
) {
    val colors = LocalTouchSkin.current
    val sweep = 360f / parts.size
    val start = -90f - sweep / 2f
    val vectors = remember(parts.size) {
        List(parts.size) { i ->
            val angle = 2 * PI * i / parts.size
            Offset(sin(angle).toFloat(), -cos(angle).toFloat())
        }
    }
    Box(Modifier.requiredSize(diameter).alpha(opacity), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val r = size.minDimension / 2f
            drawCircle(colors.stickTrack)
            selected?.let { drawArc(colors.pressedFill, start + it * sweep, sweep, true) }
            vectors.forEachIndexed { i, vector ->
                val mid = vector + vectors[(i + 1) % vectors.size]
                drawLine(colors.border, center, center + mid * (r / mid.getDistance()), 1.dp.toPx())
            }
            drawCircle(colors.pressedBorder, r - 1.dp.toPx(), style = Stroke(2.dp.toPx()))
            val position = center + knob() * (r * 0.83f)
            drawCircle(colors.stickKnob, r * 0.16f, position)
            drawCircle(colors.pressedBorder, r * 0.16f, position, style = Stroke(1.dp.toPx()))
        }
        parts.forEachIndexed { i, key ->
            val distance = diameter * 0.33f
            val width = diameter.value * minOf(0.29f, 1.8f / parts.size)
            Text(key.capLabel, Modifier.absoluteOffset(distance * vectors[i].x, distance * vectors[i].y),
                color = if (selected == i) colors.pressedGlyph else colors.glyph,
                fontSize = minOf(diameter.value / 10f, width * 1.4f / key.capLabel.length).coerceIn(6f, 22f).sp,
                maxLines = 1)
        }
    }
}
