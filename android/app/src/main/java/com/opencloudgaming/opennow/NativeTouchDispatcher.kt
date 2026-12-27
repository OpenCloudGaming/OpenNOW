package com.opencloudgaming.opennow

import android.view.MotionEvent

/** Tracks game contacts across Android pointer index changes and gesture interruptions. */
internal class NativeTouchDispatcher(private val send: (List<TouchRecord>) -> Boolean) {
    private val slots = TouchSlotAllocator()

    fun dispatch(event: MotionEvent, videoBounds: StreamVideoBounds, uiPointers: Set<Int>): Boolean {
        val phase = when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> TouchPhase.DOWN
            MotionEvent.ACTION_MOVE -> TouchPhase.MOVE
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP ->
                if (event.flags and MotionEvent.FLAG_CANCELED != 0) TouchPhase.CANCEL else TouchPhase.UP
            // A system CANCEL ends the entire gesture even if its pointer list is incomplete.
            MotionEvent.ACTION_CANCEL -> return cancelAll()
            else -> return false
        }

        // Only the action pointer changes contact state. MOVE contains every held finger.
        val indices = if (phase == TouchPhase.MOVE) 0 until event.pointerCount
            else event.actionIndex..event.actionIndex
        var handled = false
        // Replay batched samples oldest first. The sender retains the latest trailing position.
        val historySize = if (phase == TouchPhase.MOVE) event.historySize else 0
        for (sample in 0..historySize) {
            val history = sample.takeIf { it < historySize }
            val pointers = indices.mapNotNull { index ->
                if (index !in 0 until event.pointerCount) return@mapNotNull null
                val id = event.getPointerId(index)
                if (id in uiPointers) return@mapNotNull null
                TouchPointerSample(
                    pointerId = id,
                    x = history?.let { event.getHistoricalX(index, it) } ?: event.getX(index),
                    y = history?.let { event.getHistoricalY(index, it) } ?: event.getY(index),
                    radiusX = (history?.let { event.getHistoricalTouchMajor(index, it) }
                        ?: event.getTouchMajor(index)) / 2f,
                    radiusY = (history?.let { event.getHistoricalTouchMinor(index, it) }
                        ?: event.getTouchMinor(index)) / 2f,
                )
            }
            if (pointers.isEmpty()) continue
            handled = true
            val records = buildTouchBatch(slots, phase, pointers, videoBounds)
            if (records.isNotEmpty() && !send(records) && phase == TouchPhase.DOWN) {
                // No press was queued. Do not forward its later moves or lift.
                slots.release(pointers.single().pointerId)
            }
        }
        return handled
    }

    fun cancelAll(): Boolean {
        if (slots.activeCount == 0) return false
        val releases = slots.activePointerIds().mapNotNull { id ->
            slots.release(id)?.let { TouchRecord(slot = it, phase = TouchPhase.CANCEL, x = 0, y = 0) }
        }
        send(releases)
        return true
    }
}
