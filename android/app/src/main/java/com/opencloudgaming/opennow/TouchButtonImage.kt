package com.opencloudgaming.opennow

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.net.Uri
import android.util.Base64
import androidx.activity.result.contract.ActivityResultContracts
import com.caverock.androidsvg.SVG
import java.io.ByteArrayOutputStream
import kotlin.math.roundToInt

private const val MAX_SOURCE_BYTES = 8 * 1024 * 1024
private const val MAX_SOURCE_DIMENSION = 16_384
private const val MAX_PREVIEW_DIMENSION = 2048
private const val MAX_ICON_DIMENSION = 384
internal const val MAX_ENCODED_ICON_LENGTH = 24_576

internal object TouchButtonImagePicker : ActivityResultContracts.OpenDocument() {
    override fun createIntent(context: Context, input: Array<String>): Intent =
        super.createIntent(context, input)
            .setType("image/*")
            .addCategory(Intent.CATEGORY_OPENABLE)
            // Opening the editor's file picker should not trigger automatic stream PiP.
            .addFlags(Intent.FLAG_ACTIVITY_NO_USER_ACTION)
}

internal fun String.normalizedTouchButtonImage(): String? =
    takeIf { it.length in 24..MAX_ENCODED_ICON_LENGTH && (it.startsWith("iVBORw0KGgo") || it.startsWith("UklGR")) }

internal fun loadTouchButtonImage(resolver: ContentResolver, uri: Uri): Bitmap? = runCatching {
    val bytes = resolver.openInputStream(uri)?.use { input ->
        val output = ByteArrayOutputStream()
        val buffer = ByteArray(8192)
        while (true) {
            val count = input.read(buffer)
            if (count < 0) break
            if (output.size() + count > MAX_SOURCE_BYTES) return@runCatching null
            output.write(buffer, 0, count)
        }
        output.toByteArray()
    } ?: return@runCatching null
    val bounds = imageBounds(bytes)
    if (bounds.outMimeType == null) return@runCatching renderSvgIcon(bytes)
    if (bounds.outWidth !in 1..MAX_SOURCE_DIMENSION || bounds.outHeight !in 1..MAX_SOURCE_DIMENSION) {
        return@runCatching null
    }
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) > MAX_PREVIEW_DIMENSION * sample) sample *= 2
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply {
        inSampleSize = sample
    })
}.getOrNull()

/** Rasterize only at import. Shared layouts never contain executable markup or file references. */
private fun renderSvgIcon(bytes: ByteArray): Bitmap? {
    if (bytes.size > 512 * 1024) return null
    val xml = bytes.decodeToString(throwOnInvalidSequence = true).removePrefix("\uFEFF")
    if (!xml.trimStart().startsWith('<') || "<!DOCTYPE" in xml || "<!ENTITY" in xml) return null
    // Bound recursive rendering and reject embedded bitmaps before decoding them.
    val parser = android.util.Xml.newPullParser()
    parser.setInput(xml.reader())
    val unsupported = setOf("image", "script", "foreignObject", "pattern", "use")
    var elements = 0
    while (parser.next() != org.xmlpull.v1.XmlPullParser.END_DOCUMENT) {
        if (parser.eventType != org.xmlpull.v1.XmlPullParser.START_TAG) continue
        if (++elements > 4096 || parser.depth > 48) return null
        if (elements == 1 && parser.name != "svg") return null
        if (parser.name in unsupported) return null
    }
    val svg = SVG.getFromString(xml)
    val ratio = svg.documentAspectRatio.takeIf { it.isFinite() && it > 0f } ?: 1f
    if (svg.documentViewBox == null && svg.documentWidth > 0f && svg.documentHeight > 0f) {
        svg.setDocumentViewBox(0f, 0f, svg.documentWidth, svg.documentHeight)
    }
    val width = (MAX_PREVIEW_DIMENSION * minOf(1f, ratio)).roundToInt().coerceAtLeast(1)
    val height = (MAX_PREVIEW_DIMENSION / maxOf(1f, ratio)).roundToInt().coerceAtLeast(1)
    svg.documentWidth = width.toFloat()
    svg.documentHeight = height.toFloat()
    return Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888).also {
        svg.renderToCanvas(Canvas(it))
    }
}

/** Use identical source coordinates for the interactive preview and the saved square. */
internal fun Canvas.drawIconCrop(source: Bitmap, crop: IconCrop, side: Float, paint: Paint) {
    val scale = side / crop.extent
    val left = side / 2f - crop.centerX * scale
    val top = side / 2f - crop.centerY * scale
    drawBitmap(source, null, RectF(left, top, left + source.width * scale, top + source.height * scale), paint)
}

/** Keep simple art lossless. For detailed screenshots try WebP before reducing resolution. */
@Suppress("DEPRECATION") // WEBP supports API 24 and uses lossy encoding below quality 100.
internal fun encodeTouchButtonImage(source: Bitmap, crop: IconCrop): String? = runCatching {
    val paint = Paint(Paint.FILTER_BITMAP_FLAG)
    val output = ByteArrayOutputStream()
    for (extent in listOf(MAX_ICON_DIMENSION, 256, 192, 128, 96, 64, 48, 32, 24)) {
        val scaled = Bitmap.createBitmap(extent, extent, Bitmap.Config.ARGB_8888)
        try {
            Canvas(scaled).drawIconCrop(source, crop, extent.toFloat(), paint)
            for (format in listOf(Bitmap.CompressFormat.PNG, Bitmap.CompressFormat.WEBP)) {
                output.reset()
                if (scaled.compress(format, 90, output) && output.size() <= MAX_ENCODED_ICON_LENGTH * 3 / 4) {
                    return@runCatching Base64.encodeToString(output.toByteArray(), Base64.NO_WRAP)
                }
            }
        } finally {
            scaled.recycle()
        }
    }
    null
}.getOrNull()

internal fun decodeTouchButtonImage(image: String): Bitmap? {
    if (image.normalizedTouchButtonImage() == null) return null
    val bytes = try {
        Base64.decode(image, Base64.DEFAULT)
    } catch (_: IllegalArgumentException) {
        return null
    }
    val bounds = imageBounds(bytes)
    if ((bounds.outMimeType != "image/png" && bounds.outMimeType != "image/webp") ||
        bounds.outWidth !in 1..MAX_ICON_DIMENSION || bounds.outHeight !in 1..MAX_ICON_DIMENSION
    ) return null
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
}

private fun imageBounds(bytes: ByteArray): BitmapFactory.Options =
    BitmapFactory.Options().apply {
        inJustDecodeBounds = true
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, this)
    }
