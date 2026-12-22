package com.opencloudgaming.opennow.xbox.input

import android.os.SystemClock
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs

/**
 * Translates Android KeyEvent & MotionEvent from the UHID Xbox controller into an atomic GamepadFrame.
 * Also detects the View + Menu (Select + Start) chord to open the native in-stream menu.
 */
class GamepadInputHandler(
    private val stickDeadzone: Float = 0.06f,
    private val onMenuChord: () -> Unit,
) {
    private val stateRef = AtomicReference(GamepadFrame())
    /** On-screen controls; merged over the physical pad so both can be used at once. */
    private val virtualRef = AtomicReference(GamepadFrame())
    @Volatile
    private var chordTriggered = false
    @Volatile
    private var onStateChanged: ((GamepadFrame, Boolean) -> Unit)? = null

    fun setStateChangeListener(listener: ((frame: GamepadFrame, immediate: Boolean) -> Unit)?) {
        onStateChanged = listener
    }

    fun reset() {
        stateRef.set(GamepadFrame())
        chordTriggered = false
        clearVirtualState()
    }

    fun snapshot(): GamepadFrame = merge(stateRef.get(), virtualRef.get())

    fun setVirtualState(frame: GamepadFrame, immediate: Boolean = true) {
        if (virtualRef.getAndSet(frame) == frame) return
        onStateChanged?.invoke(snapshot(), immediate)
    }

    fun clearVirtualState() {
        virtualRef.set(GamepadFrame())
        onStateChanged?.invoke(snapshot(), true)
    }

    private fun merge(physical: GamepadFrame, virtual: GamepadFrame): GamepadFrame = GamepadFrame(
        gamepadIndex = physical.gamepadIndex,
        nexus = physical.nexus || virtual.nexus,
        menu = physical.menu || virtual.menu,
        view = physical.view || virtual.view,
        a = physical.a || virtual.a,
        b = physical.b || virtual.b,
        x = physical.x || virtual.x,
        y = physical.y || virtual.y,
        dpadUp = physical.dpadUp || virtual.dpadUp,
        dpadDown = physical.dpadDown || virtual.dpadDown,
        dpadLeft = physical.dpadLeft || virtual.dpadLeft,
        dpadRight = physical.dpadRight || virtual.dpadRight,
        leftShoulder = physical.leftShoulder || virtual.leftShoulder,
        rightShoulder = physical.rightShoulder || virtual.rightShoulder,
        leftThumb = physical.leftThumb || virtual.leftThumb,
        rightThumb = physical.rightThumb || virtual.rightThumb,
        leftThumbX = if (virtual.leftThumbX != 0f) virtual.leftThumbX else physical.leftThumbX,
        leftThumbY = if (virtual.leftThumbY != 0f) virtual.leftThumbY else physical.leftThumbY,
        rightThumbX = if (virtual.rightThumbX != 0f) virtual.rightThumbX else physical.rightThumbX,
        rightThumbY = if (virtual.rightThumbY != 0f) virtual.rightThumbY else physical.rightThumbY,
        leftTrigger = maxOf(physical.leftTrigger, virtual.leftTrigger),
        rightTrigger = maxOf(physical.rightTrigger, virtual.rightTrigger),
    )

    fun isGamepadSource(source: Int): Boolean {
        return (source and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
            (source and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
    }

    fun onKeyEvent(event: KeyEvent): Boolean {
        val down = event.action == KeyEvent.ACTION_DOWN
        if (event.action != KeyEvent.ACTION_DOWN && event.action != KeyEvent.ACTION_UP) return false

        val handled = updateState { cur ->
            when (event.keyCode) {
                KeyEvent.KEYCODE_BUTTON_A -> cur.copy(a = down)
                KeyEvent.KEYCODE_BUTTON_B -> cur.copy(b = down)
                KeyEvent.KEYCODE_BUTTON_X -> cur.copy(x = down)
                KeyEvent.KEYCODE_BUTTON_Y -> cur.copy(y = down)
                KeyEvent.KEYCODE_BUTTON_L1 -> cur.copy(leftShoulder = down)
                KeyEvent.KEYCODE_BUTTON_R1 -> cur.copy(rightShoulder = down)
                KeyEvent.KEYCODE_BUTTON_THUMBL -> cur.copy(leftThumb = down)
                KeyEvent.KEYCODE_BUTTON_THUMBR -> cur.copy(rightThumb = down)
                KeyEvent.KEYCODE_BUTTON_START -> cur.copy(menu = down)
                KeyEvent.KEYCODE_BUTTON_SELECT -> cur.copy(view = down)
                KeyEvent.KEYCODE_BUTTON_MODE -> cur.copy(nexus = down)
                KeyEvent.KEYCODE_DPAD_UP -> cur.copy(dpadUp = down)
                KeyEvent.KEYCODE_DPAD_DOWN -> cur.copy(dpadDown = down)
                KeyEvent.KEYCODE_DPAD_LEFT -> cur.copy(dpadLeft = down)
                KeyEvent.KEYCODE_DPAD_RIGHT -> cur.copy(dpadRight = down)
                KeyEvent.KEYCODE_BUTTON_L2 -> cur.copy(leftTrigger = if (down) 1f else 0f)
                KeyEvent.KEYCODE_BUTTON_R2 -> cur.copy(rightTrigger = if (down) 1f else 0f)
                else -> return false
            }
        }

        val current = snapshot()
        if (handled) {
            onStateChanged?.invoke(current, true)
        }
        if (current.view && current.menu) {
            if (!chordTriggered) {
                chordTriggered = true
                onMenuChord()
            }
        } else {
            chordTriggered = false
        }
        return handled
    }

    fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (event.action != MotionEvent.ACTION_MOVE) return false
        if ((event.source and InputDevice.SOURCE_JOYSTICK) != InputDevice.SOURCE_JOYSTICK &&
            (event.source and InputDevice.SOURCE_GAMEPAD) != InputDevice.SOURCE_GAMEPAD
        ) {
            return false
        }

        val lx = applyDeadzone(event.getAxisValue(MotionEvent.AXIS_X))
        val ly = applyDeadzone(event.getAxisValue(MotionEvent.AXIS_Y))
        val rx = applyDeadzone(event.getAxisValue(MotionEvent.AXIS_Z))
        val ry = applyDeadzone(event.getAxisValue(MotionEvent.AXIS_RZ))

        val lt = maxOf(
            event.getAxisValue(MotionEvent.AXIS_LTRIGGER),
            event.getAxisValue(MotionEvent.AXIS_BRAKE),
        ).coerceIn(0f, 1f)
        val rt = maxOf(
            event.getAxisValue(MotionEvent.AXIS_RTRIGGER),
            event.getAxisValue(MotionEvent.AXIS_GAS),
        ).coerceIn(0f, 1f)

        val hatX = event.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hatY = event.getAxisValue(MotionEvent.AXIS_HAT_Y)

        val changed = updateState { cur ->
            cur.copy(
                leftThumbX = lx,
                leftThumbY = ly,
                rightThumbX = rx,
                rightThumbY = ry,
                leftTrigger = lt,
                rightTrigger = rt,
                dpadLeft = hatX < -0.5f,
                dpadRight = hatX > 0.5f,
                dpadUp = hatY < -0.5f,
                dpadDown = hatY > 0.5f,
            )
        }
        if (changed) {
            onStateChanged?.invoke(snapshot(), false)
        }
        return true
    }

    fun uptimeMs(): Double = SystemClock.elapsedRealtime().toDouble()

    private fun applyDeadzone(v: Float): Float = if (abs(v) < stickDeadzone) 0f else v

    private inline fun updateState(transform: (GamepadFrame) -> GamepadFrame): Boolean {
        while (true) {
            val prev = stateRef.get()
            val next = transform(prev)
            if (prev == next) return false
            if (stateRef.compareAndSet(prev, next)) return true
        }
    }
}
