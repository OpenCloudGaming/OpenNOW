package com.opencloudgaming.opennow

/**
 * One producer (serialized by inputGate) and one recorder worker. A decoder texture
 * can stall playback until released, so never queue another during encoder submission.
 */
internal class RecordingVideoSlot<T : Any> {
    @Volatile private var ready = false
    @Volatile private var pending: T? = null

    fun requestFrame() {
        ready = true
    }

    inline fun offer(acquire: () -> T): Boolean {
        if (!ready) return false
        ready = false
        pending = acquire()
        return true
    }

    fun poll(): T? {
        val frame = pending ?: return null
        pending = null
        return frame
    }

    fun isEmpty() = pending == null
}
