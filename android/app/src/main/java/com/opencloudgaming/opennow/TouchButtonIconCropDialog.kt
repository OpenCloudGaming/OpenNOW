package com.opencloudgaming.opennow

import android.graphics.Bitmap
import android.graphics.Paint
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.log2
import kotlin.math.pow
import kotlin.math.roundToInt

private fun Bitmap.fittedIconCrop() = IconCrop(width, height, zoom = minOf(width, height).toFloat() / maxOf(width, height))

internal data class IconCropDraft(
    val source: Bitmap,
    val crop: IconCrop = source.fittedIconCrop(),
)

@Composable
internal fun TouchButtonIconCropDialog(
    draft: IconCropDraft,
    form: TouchSkinForm,
    shape: TouchButtonShape,
    onDismiss: () -> Unit,
    onApply: (IconCropDraft, String) -> Unit,
) {
    var crop by remember(draft) { mutableStateOf(draft.crop) }
    var saving by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val paint = remember { Paint(Paint.FILTER_BITMAP_FLAG) }
    val previewLabel = stringResource(R.string.touch_icon_crop_preview)
    val zoomLabel = stringResource(R.string.touch_icon_zoom)
    val preview: @Composable (Modifier) -> Unit = { modifier ->
        Canvas(
            modifier.clipToBounds().background(Color.DarkGray)
                .semantics { contentDescription = previewLabel }
                .pointerInput(draft, saving) {
                    if (saving) return@pointerInput
                    detectTransformGestures { centroid, pan, zoom, _ ->
                        val side = size.width.toFloat()
                        crop = crop.transform(
                            crop.zoom * zoom, pan.x / side, pan.y / side,
                            centroid.x / side - 0.5f, centroid.y / side - 0.5f,
                        )
                    }
                },
        ) {
            drawContext.canvas.nativeCanvas.drawIconCrop(draft.source, crop, size.width, paint)
            // Keep the corners in storage so changing the button shape later remains possible.
            val mask = iconMask(size, form, shape)
            clipPath(mask, clipOp = ClipOp.Difference) { drawRect(Color.Black.copy(alpha = 0.65f)) }
            drawPath(mask, Color.White, style = Stroke(2.dp.toPx()))
        }
    }
    val controls: @Composable () -> Unit = {
        Text(stringResource(R.string.touch_icon_crop_hint))
        val percent = "${(crop.zoom * 100).roundToInt()}%"
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("$zoomLabel $percent", Modifier.weight(1f))
            TextButton(enabled = !saving, onClick = { crop = draft.source.fittedIconCrop() }) {
                Text(stringResource(R.string.touch_icon_crop_reset))
            }
        }
        // Give the useful 1x–2x range the same slider travel as 8x–16x.
        val slider = remember(draft) {
            SliderState(log2(crop.zoom), trackRange = log2(crop.minZoom)..log2(IconCrop.MAX_ZOOM))
        }
        slider.value = log2(crop.zoom)
        Slider(
            state = slider,
            onValueChange = { crop = crop.transform(2f.pow(it)) },
            enabled = !saving,
            onValueChangeFinished = {},
            modifier = Modifier.semantics {
                contentDescription = zoomLabel
                stateDescription = percent
            },
        )
        if (failed) Text(stringResource(R.string.touch_icon_import_error), color = MaterialTheme.colorScheme.error)
    }
    TouchEditorDialog(
        title = stringResource(R.string.touch_icon_crop),
        onDismiss = onDismiss,
        wideLayout = true,
        actions = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.touch_editor_cancel)) }
            Button(enabled = !saving, onClick = {
                saving = true
                val selection = draft.copy(crop = crop)
                scope.launch {
                    val image = withContext(Dispatchers.Default) {
                        encodeTouchButtonImage(selection.source, selection.crop)
                    }
                    saving = false
                    if (image == null) failed = true else onApply(selection, image)
                }
            }) { Text(stringResource(R.string.touch_icon_crop_apply)) }
        },
    ) {
        if (maxWidth >= 440.dp && maxWidth > maxHeight) {
            val side = minOf(maxHeight, maxWidth * 0.5f, 360.dp)
            Row(horizontalArrangement = Arrangement.spacedBy(20.dp), verticalAlignment = Alignment.CenterVertically) {
                preview(Modifier.size(side))
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) { controls() }
            }
        } else {
            val side = minOf(maxWidth, maxHeight * 0.6f, 360.dp)
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                preview(Modifier.size(side))
                Spacer(Modifier.height(12.dp))
                Column(Modifier.verticalScroll(rememberScrollState())) { controls() }
            }
        }
    }
}
