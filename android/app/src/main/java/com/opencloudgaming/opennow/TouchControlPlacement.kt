package com.opencloudgaming.opennow

import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.IntOffset
import kotlin.math.roundToInt

/** Shared drag behavior for touch controls and the editor panel; taps remain available to children. */
@Composable
internal fun Modifier.draggableTouchOverlay(
    enabled: Boolean,
    offsetX: Dp,
    offsetY: Dp,
    onOffsetChange: (Float, Float) -> Unit,
    onMoveFinished: (() -> Unit)? = null,
): Modifier {
    val density = LocalDensity.current
    val preview = LocalTouchPreview.current
    val cutout = if (preview != null) WindowInsets(0) else WindowInsets.displayCutout
    val direction = LocalLayoutDirection.current
    val safeLeft = cutout.getLeft(density, direction)
    val safeTop = cutout.getTop(density)
    val safeRight = cutout.getRight(density, direction)
    val safeBottom = cutout.getBottom(density)
    // Older files have only dp offsets. Resolve any overflow against the actual
    // measured bounds, without writing this device's correction into the preset.
    var correction by remember(offsetX, offsetY, density) { mutableStateOf(IntOffset.Zero) }
    val currentOffsetX by rememberUpdatedState(offsetX + with(density) { correction.x.toDp() })
    val currentOffsetY by rememberUpdatedState(offsetY + with(density) { correction.y.toDp() })
    val finishMove by rememberUpdatedState(onMoveFinished)
    val currentOnOffsetChange by rememberUpdatedState(onOffsetChange)
    var controlBounds by remember { mutableStateOf(Rect.Zero) }
    var viewportSize by remember { mutableStateOf(IntSize.Zero) }
    return absoluteOffset { IntOffset(offsetX.roundToPx(), offsetY.roundToPx()) + correction }
        .pointerInput(enabled, density, safeLeft, safeTop, safeRight, safeBottom) {
            if (!enabled) return@pointerInput
            var start = TouchOffset()
            var bounds = Rect.Zero
            var viewport = IntSize.Zero
            var travel = Offset.Zero
            detectDragGestures(
                onDragEnd = { finishMove?.invoke() },
                onDragCancel = { finishMove?.invoke() },
                onDragStart = {
                    start = TouchOffset(currentOffsetX.value, currentOffsetY.value)
                    bounds = controlBounds
                    viewport = viewportSize
                    travel = Offset.Zero
                },
            ) { change, dragAmount ->
                change.consume()
                travel += dragAmount
                with(density) {
                    currentOnOffsetChange(
                        draggedTouchOffset(start.x, travel.x.toDp().value,
                            (bounds.left - safeLeft).toDp().value, bounds.right.toDp().value, (viewport.width - safeRight).toDp().value),
                        draggedTouchOffset(start.y, travel.y.toDp().value,
                            (bounds.top - safeTop).toDp().value, bounds.bottom.toDp().value, (viewport.height - safeBottom).toDp().value),
                    )
                }
            }
        }
        .onGloballyPositioned { coordinates ->
            val frame = preview?.coordinates?.takeIf { it.isAttached } ?: coordinates.findRootCoordinates()
            controlBounds = Rect(frame.localPositionOf(coordinates, Offset.Zero), Size(
                coordinates.size.width.toFloat(), coordinates.size.height.toFloat(),
            ))
            viewportSize = frame.size
            val left = controlBounds.left.roundToInt() - correction.x
            val top = controlBounds.top.roundToInt() - correction.y
            correction = IntOffset(
                left.coerceIn(safeLeft, (viewportSize.width - coordinates.size.width - safeRight).coerceAtLeast(safeLeft)) - left,
                top.coerceIn(safeTop, (viewportSize.height - coordinates.size.height - safeBottom).coerceAtLeast(safeTop)) - top,
            )
        }
}

/** Clamp against the actual viewport, independent of the control's original side. */
internal fun draggedTouchOffset(start: Float, delta: Float, leading: Float, trailing: Float, viewport: Float): Float {
    val minimum = -leading
    val maximum = viewport - trailing
    return start + if (minimum <= maximum) delta.coerceIn(minimum, maximum) else minimum
}

/** Saved translations are relative to their original anchor, independently per orientation. */
internal fun TouchOffset.forViewport(target: TouchViewport): TouchOffset {
    val source = viewport ?: return this
    if (source == target || source.width <= 0 || source.height <= 0) return this
    return TouchOffset(x * target.width / source.width, y * target.height / source.height)
}
