package com.opencloudgaming.opennow

import android.os.Build
import java.nio.ByteBuffer

/** Keep the borrowed source's position and limit intact, including on a failed copy. */
internal fun ByteBuffer.copySurfaceInput(source: ByteBuffer) {
    clear()
    val size = source.remaining()
    when {
        Build.VERSION.SDK_INT >= 35 -> put(0, source, source.position(), size)
        source.hasArray() -> put(source.array(), source.arrayOffset() + source.position(), size)
        else -> put(source.duplicate())
    }
    position(0)
    limit(size)
}

/** WebRTC's Java EncodedImage may borrow native memory valid only during decode(). */
internal class SurfaceEncodedBufferPool {
    private val available = ArrayList<ByteBuffer>(MAX_BUFFERS)
    private var availableBytes = 0

    fun copy(source: ByteBuffer): ByteBuffer {
        val size = source.remaining()
        // Leave larger buffers available for keyframes during a burst.
        var best = -1
        for (index in available.indices) {
            val capacity = available[index].capacity()
            if (capacity >= size && (best < 0 || capacity < available[best].capacity())) {
                best = index
                if (capacity == size) break
            }
        }
        val buffer = if (best < 0) ByteBuffer.allocate(size) else remove(best)
        buffer.copySurfaceInput(source)
        return buffer
    }

    fun recycle(buffer: ByteBuffer) {
        val capacity = buffer.capacity()
        if (capacity > MAX_BYTES) return
        if (available.size == MAX_BUFFERS || availableBytes + capacity > MAX_BYTES) {
            // A pool filled by small delta frames would otherwise allocate every
            // larger picture forever. Upgrade one slot without exceeding either cap.
            var smallest = -1
            for (index in available.indices) {
                val candidate = available[index].capacity()
                if (candidate < capacity && availableBytes - candidate + capacity <= MAX_BYTES &&
                    (smallest < 0 || candidate < available[smallest].capacity())
                ) smallest = index
            }
            if (smallest < 0) return
            remove(smallest)
        }
        available.add(buffer)
        availableBytes += capacity
    }

    private fun remove(index: Int): ByteBuffer = available.removeAt(index).also { availableBytes -= it.capacity() }

    fun clear() { available.clear(); availableBytes = 0 }

    private companion object {
        const val MAX_BUFFERS = 8
        const val MAX_BYTES = 4 * 1024 * 1024
    }
}
