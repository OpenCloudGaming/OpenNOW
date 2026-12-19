package com.opencloudgaming.opennow

/** Coordinates are source pixels. Panning and the pinch anchor use fractions of the crop window. */
internal data class IconCrop(
    val width: Int,
    val height: Int,
    val centerX: Float = width / 2f,
    val centerY: Float = height / 2f,
    val zoom: Float = 1f,
) {
    private val shortSide = minOf(width, height).toFloat()
    // Allow padding around square artwork as well as fitting a whole landscape or portrait image.
    val minZoom = minOf(0.5f, shortSide / maxOf(width, height))
    val extent = shortSide / zoom

    fun transform(
        newZoom: Float,
        panX: Float = 0f,
        panY: Float = 0f,
        anchorX: Float = 0f,
        anchorY: Float = 0f,
    ): IconCrop {
        val clamped = newZoom.coerceIn(minZoom, MAX_ZOOM)
        val next = shortSide / clamped
        fun center(current: Float, length: Int, pan: Float, anchor: Float): Float {
            if (next >= length) return length / 2f
            val value = current + anchor * (extent - next) - pan * next
            return value.coerceIn(next / 2f, length - next / 2f)
        }
        return copy(
            centerX = center(centerX, width, panX, anchorX),
            centerY = center(centerY, height, panY, anchorY),
            zoom = clamped,
        )
    }

    companion object {
        const val MAX_ZOOM = 16f
    }
}
