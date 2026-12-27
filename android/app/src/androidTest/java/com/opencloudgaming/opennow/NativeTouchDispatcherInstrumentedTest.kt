package com.opencloudgaming.opennow

import android.view.InputDevice
import android.view.MotionEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class NativeTouchDispatcherInstrumentedTest {
    private val bounds = StreamVideoBounds(0f, 0f, 1600f, 720f)
    private val sent = mutableListOf<TouchRecord>()
    private var accepting = true
    private val dispatcher = NativeTouchDispatcher {
        if (accepting) sent.addAll(it)
        accepting
    }
    private var time = 1000L
    private val stick = 7 to 200f
    private val button = 3 to 1400f

    private fun dispatch(
        action: Int,
        vararg fingers: Pair<Int, Float>,
        index: Int = 0,
        flags: Int = 0,
        ui: Set<Int> = emptySet(),
    ) {
        val properties = fingers.map { (id, _) ->
            MotionEvent.PointerProperties().apply { this.id = id; toolType = MotionEvent.TOOL_TYPE_FINGER }
        }.toTypedArray()
        val coordinates = fingers.map { (_, px) ->
            MotionEvent.PointerCoords().apply { x = px; y = 550f; pressure = 1f }
        }.toTypedArray()
        val event = MotionEvent.obtain(
            1000L, time++, action or (index shl MotionEvent.ACTION_POINTER_INDEX_SHIFT),
            fingers.size, properties, coordinates, 0, 0, 1f, 1f, 0, 0, InputDevice.SOURCE_TOUCHSCREEN, flags,
        )
        try {
            dispatcher.dispatch(event, bounds, ui)
        } finally {
            event.recycle()
        }
    }

    @Test
    fun rapidTapsAndCancelledButtonLeaveTheStickHeld() {
        dispatch(MotionEvent.ACTION_DOWN, stick)
        repeat(100) { tap ->
            dispatch(MotionEvent.ACTION_POINTER_DOWN, stick, button, index = 1)
            dispatch(MotionEvent.ACTION_MOVE, button, 7 to (210f + tap))
            dispatch(MotionEvent.ACTION_POINTER_UP, button, stick,
                flags = if (tap == 0) MotionEvent.FLAG_CANCELED else 0)
            dispatch(MotionEvent.ACTION_MOVE, 7 to (211f + tap))
        }
        dispatch(MotionEvent.ACTION_UP, stick)
        val movement = sent.filter { it.slot == 0 }
        assertEquals(TouchPhase.DOWN, movement.first().phase)
        assertEquals(202, movement.size)
        assertTrue(movement.drop(1).dropLast(1).all { it.phase == TouchPhase.MOVE && it.x < 32768 })
        assertEquals(TouchPhase.UP, movement.last().phase)
        val taps = sent.filter { it.slot == 1 }
        assertEquals(300, taps.size)
        taps.chunked(3).forEachIndexed { index, records ->
            val lift = if (index == 0) TouchPhase.CANCEL else TouchPhase.UP
            assertEquals(listOf(TouchPhase.DOWN, TouchPhase.MOVE, lift), records.map { it.phase })
            assertTrue(records.all { it.x > 32768 })
        }
    }

    @Test
    fun interruptedGestureClearsBothContactsEvenWithAnIncompleteCancel() {
        dispatch(MotionEvent.ACTION_DOWN, button)
        dispatch(MotionEvent.ACTION_POINTER_DOWN, button, stick, index = 1)
        dispatch(MotionEvent.ACTION_CANCEL, stick)
        dispatch(MotionEvent.ACTION_MOVE, stick, button)
        dispatch(MotionEvent.ACTION_DOWN, stick)
        dispatch(MotionEvent.ACTION_UP, stick)
        assertEquals(listOf(0, 1, 0, 1, 0, 0), sent.map { it.slot })
        assertEquals(
            listOf(TouchPhase.DOWN, TouchPhase.DOWN, TouchPhase.CANCEL, TouchPhase.CANCEL,
                TouchPhase.DOWN, TouchPhase.UP),
            sent.map { it.phase },
        )
    }

    @Test
    fun rejectedAndOverlayPressesDoNotGenerateGameMovesOrLifts() {
        accepting = false
        dispatch(MotionEvent.ACTION_DOWN, button)
        accepting = true
        dispatch(MotionEvent.ACTION_POINTER_DOWN, button, stick, index = 1)
        dispatch(MotionEvent.ACTION_MOVE, button, stick)
        dispatch(MotionEvent.ACTION_POINTER_UP, button, stick)
        dispatch(MotionEvent.ACTION_POINTER_DOWN, stick, button, index = 1, ui = setOf(3))
        dispatch(MotionEvent.ACTION_MOVE, stick, button, ui = setOf(3))
        dispatch(MotionEvent.ACTION_POINTER_UP, stick, button, index = 1, ui = setOf(3))
        dispatch(MotionEvent.ACTION_UP, stick)
        assertEquals(listOf(TouchPhase.DOWN, TouchPhase.MOVE, TouchPhase.MOVE, TouchPhase.UP), sent.map { it.phase })
        assertTrue(sent.all { it.slot == 0 && it.x < 32768 })
    }
}
