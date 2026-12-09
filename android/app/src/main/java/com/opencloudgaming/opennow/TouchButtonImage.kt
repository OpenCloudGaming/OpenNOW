package com.opencloudgaming.opennow

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.Base64
import androidx.activity.result.contract.ActivityResultContracts
import java.io.ByteArrayOutputStream
import kotlin.math.roundToInt

private const val MAX_SOURCE_BYTES = 8 * 1024 * 1024
private const val MAX_SOURCE_DIMENSION = 16_384
private const val MAX_ICON_DIMENSION = 64
private const val MAX_ENCODED_ICON_LENGTH = 4_096

internal object TouchButtonImagePicker : ActivityResultContracts.OpenDocument() {
    override fun createIntent(context: Context, input: Array<String>): Intent =
        super.createIntent(context, input)
            .setType("image/*")
            .addCategory(Intent.CATEGORY_OPENABLE)
            // Opening the editor's file picker should not trigger automatic stream PiP.
            .addFlags(Intent.FLAG_ACTIVITY_NO_USER_ACTION)
}

internal fun String.normalizedTouchButtonImage(): String? =
    takeIf { it.length in 24..MAX_ENCODED_ICON_LENGTH && it.startsWith("iVBORw0KGgo") }

/** Store a small PNG with the layout so it survives the original document moving or being deleted. */
internal fun importTouchButtonImage(resolver: ContentResolver, uri: Uri): String? = runCatching {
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
    encodeTouchButtonImage(bytes)
}.getOrNull()

private fun encodeTouchButtonImage(bytes: ByteArray): String? {
    val bounds = imageBounds(bytes)
    if (bounds.outWidth !in 1..MAX_SOURCE_DIMENSION || bounds.outHeight !in 1..MAX_SOURCE_DIMENSION) return null
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / sample >= MAX_ICON_DIMENSION * 2) sample *= 2
    val original = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply {
        inSampleSize = sample
    }) ?: return null
    return try {
        for (extent in listOf(MAX_ICON_DIMENSION, 48, 32, 24)) {
            val scale = (extent.toFloat() / maxOf(original.width, original.height)).coerceAtMost(1f)
            val width = (original.width * scale).roundToInt().coerceAtLeast(1)
            val height = (original.height * scale).roundToInt().coerceAtLeast(1)
            val scaled = Bitmap.createScaledBitmap(original, width, height, true)
            val output = ByteArrayOutputStream()
            try {
                if (!scaled.compress(Bitmap.CompressFormat.PNG, 100, output)) return null
            } finally {
                if (scaled !== original) scaled.recycle()
            }
            if (output.size() <= MAX_ENCODED_ICON_LENGTH * 3 / 4) {
                return Base64.encodeToString(output.toByteArray(), Base64.NO_WRAP)
            }
        }
        null
    } finally {
        original.recycle()
    }
}

internal fun decodeTouchButtonImage(image: String): Bitmap? {
    if (image.normalizedTouchButtonImage() == null) return null
    val bytes = try {
        Base64.decode(image, Base64.DEFAULT)
    } catch (_: IllegalArgumentException) {
        return null
    }
    val bounds = imageBounds(bytes)
    if (bounds.outMimeType != "image/png" ||
        bounds.outWidth !in 1..MAX_ICON_DIMENSION || bounds.outHeight !in 1..MAX_ICON_DIMENSION
    ) return null
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
}

private fun imageBounds(bytes: ByteArray): BitmapFactory.Options =
    BitmapFactory.Options().apply {
        inJustDecodeBounds = true
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, this)
    }
