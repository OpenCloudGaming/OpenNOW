package com.opencloudgaming.opennow

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.os.Handler
import android.os.Looper
import android.view.ViewConfiguration
import androidx.compose.ui.geometry.Offset
import kotlinx.coroutines.cancel
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Locale
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlin.math.sqrt

private const val LINUX_ESCAPE_SCAN_CODE = 1

internal enum class DirectClickMode { Off, FingersOnly, FingersAndMouse }

// A locked mouse sends relative deltas. Only fingers still have absolute screen positions.
internal fun directClickModeForStream(enabled: Boolean, lockExternalMouse: Boolean): DirectClickMode = when {
    !enabled -> DirectClickMode.Off
    lockExternalMouse -> DirectClickMode.FingersOnly
    else -> DirectClickMode.FingersAndMouse
}

internal fun touchMouseEnabledForStream(
    touch: AndroidTouchSettings,
    streamReady: Boolean,
    touchInputEnabled: Boolean,
    nativeTouchActive: Boolean,
    virtualGamepadVisible: Boolean,
): Boolean = streamReady && touchInputEnabled && touch.mousePad && !nativeTouchActive &&
    (!virtualGamepadVisible || touch.mouseWithTouchController)

internal class NativeUiTouchRoutingState {
    @Volatile
    private var streamChromeBounds: TouchPassthroughBounds? = null
    @Volatile
    private var streamPanelBounds: TouchPassthroughBounds? = null
    @Volatile
    private var overlayBounds: Map<String, TouchPassthroughBounds> = emptyMap()
    @Volatile
    private var touchControllerBounds: Map<String, TouchPassthroughBounds> = emptyMap()
    @Volatile
    private var touchControllerVisible = false

    private val trackedPointerIds = mutableSetOf<Int>()
    private val ownedPointerIds = mutableSetOf<Int>()

    @Volatile
    var passthroughActive: Boolean = false
        private set

    fun setStreamChromeBounds(left: Int, top: Int, right: Int, bottom: Int) {
        streamChromeBounds = TouchPassthroughBounds(left, top, right, bottom)
    }

    fun clearStreamChromeBounds() {
        streamChromeBounds = null
    }

    fun setOverlayBound(id: String, left: Int, top: Int, right: Int, bottom: Int) {
        overlayBounds = overlayBounds.toMutableMap().also {
            it[id] = TouchPassthroughBounds(left, top, right, bottom)
        }
    }

    fun clearOverlayBound(id: String) {
        if (id !in overlayBounds) return
        overlayBounds = overlayBounds.toMutableMap().also { it.remove(id) }
    }

    fun setStreamPanelBounds(left: Int, top: Int, right: Int, bottom: Int) {
        streamPanelBounds = TouchPassthroughBounds(left, top, right, bottom)
    }

    fun clearStreamPanelBounds() {
        streamPanelBounds = null
    }

    fun setTouchControllerBounds(left: Int, top: Int, right: Int, bottom: Int) {
        touchControllerBounds = mapOf("default" to TouchPassthroughBounds(left, top, right, bottom))
    }

    fun setTouchControllerBound(id: String, left: Int, top: Int, right: Int, bottom: Int) {
        touchControllerBounds = touchControllerBounds.toMutableMap().also {
            it[id] = TouchPassthroughBounds(left, top, right, bottom)
        }
    }

    fun clearTouchControllerBound(id: String) {
        if (id !in touchControllerBounds) return
        touchControllerBounds = touchControllerBounds.toMutableMap().also { it.remove(id) }
    }

    fun setTouchControllerVisible(visible: Boolean) {
        touchControllerVisible = visible
        if (!visible) touchControllerBounds = emptyMap()
    }

    fun clearTouchControllerBounds() {
        // A layout can be replaced while StreamScreen keeps the controller enabled.
        touchControllerBounds = emptyMap()
    }

    fun isTouchControllerVisible(): Boolean = touchControllerVisible

    fun touchesRegisteredUi(x: Float, y: Float, width: Int, height: Int): Boolean {
        if (streamChromeBounds?.contains(x, y) == true) return true
        if (streamPanelBounds?.contains(x, y) == true) return true
        if (overlayBounds.values.any { it.contains(x, y) }) return true
        if (touchControllerBounds.values.any { it.contains(x, y) }) return true
        // Before Compose has measured the controller there are no precise bounds to protect, so
        // retain the lower-screen fallback for that short startup window. Once even one control
        // has registered, use the measured bounds exclusively. Keeping the fallback active after
        // layout makes the entire lower half unavailable to Finger Mouse even in empty space.
        return touchControllerVisible &&
            touchControllerBounds.isEmpty() &&
            width > 0 &&
            height > 0 &&
            y >= height * TOUCH_CONTROLLER_FALLBACK_TOP_RATIO
    }

    fun beginPointerGesture(pointerId: Int, touchesUi: Boolean) {
        trackedPointerIds.clear()
        ownedPointerIds.clear()
        trackedPointerIds += pointerId
        if (touchesUi) ownedPointerIds += pointerId
        syncPassthroughActive()
    }

    fun addPointer(pointerId: Int, touchesUi: Boolean) {
        trackedPointerIds += pointerId
        if (touchesUi) ownedPointerIds += pointerId
        syncPassthroughActive()
    }

    fun ownsPointer(pointerId: Int): Boolean = pointerId in ownedPointerIds

    fun classifiesPointerAsUi(pointerId: Int, touchesUiNow: Boolean): Boolean =
        if (pointerId in trackedPointerIds) ownsPointer(pointerId) else touchesUiNow

    fun hasOwnedPointer(): Boolean = ownedPointerIds.isNotEmpty()

    fun ownedPointers(): Set<Int> = ownedPointerIds

    fun releasePointer(pointerId: Int) {
        trackedPointerIds.remove(pointerId)
        ownedPointerIds.remove(pointerId)
        syncPassthroughActive()
    }

    fun endPointerGesture() {
        trackedPointerIds.clear()
        ownedPointerIds.clear()
        syncPassthroughActive()
    }

    fun setLegacyPassthroughActive(active: Boolean) {
        passthroughActive = active
    }

    private fun syncPassthroughActive() {
        passthroughActive = ownedPointerIds.isNotEmpty()
    }

    private data class TouchPassthroughBounds(
        val left: Int,
        val top: Int,
        val right: Int,
        val bottom: Int,
    ) {
        fun contains(x: Float, y: Float): Boolean =
            x >= left - EDGE_SLOP_PX &&
                x <= right + EDGE_SLOP_PX &&
                y >= top - EDGE_SLOP_PX &&
                y <= bottom + EDGE_SLOP_PX

        companion object {
            private const val EDGE_SLOP_PX = 24
        }
    }

    private companion object {
        const val TOUCH_CONTROLLER_FALLBACK_TOP_RATIO = 0.52f
    }
}

internal fun shouldConsumeNativeUiTransitionTouch(
    streamUiActive: Boolean,
    hasOwnedPointer: Boolean,
): Boolean = streamUiActive && hasOwnedPointer

internal fun hasExternalMouseSource(eventSource: Int, deviceSources: Int): Boolean {
    val combinedSources = eventSource or deviceSources
    return (combinedSources and InputDevice.SOURCE_MOUSE) == InputDevice.SOURCE_MOUSE ||
        (combinedSources and InputDevice.SOURCE_MOUSE_RELATIVE) == InputDevice.SOURCE_MOUSE_RELATIVE ||
        (combinedSources and InputDevice.SOURCE_TOUCHPAD) == InputDevice.SOURCE_TOUCHPAD
}

object NativeStreamInputRouter {
    /**
     * Some Android mouse drivers report a secondary click as KEYCODE_BUTTON_B. A controller key
     * code is not sufficient evidence by itself; the source device must also be a controller.
     */
    internal fun shouldRouteKeyAsGamepad(controllerInputDevice: Boolean, keyCode: Int): Boolean =
        controllerInputDevice &&
            (GamepadButtonMapping.maskForKeyCode(keyCode, controllerActivation = true) != null ||
                AndroidControllerInput.isPrimaryActivationKey(keyCode) ||
                keyCode == KeyEvent.KEYCODE_BUTTON_L2 ||
                keyCode == KeyEvent.KEYCODE_BUTTON_R2 ||
                GamepadButtonMapping.isControllerButtonKeyCode(keyCode))

    // Android falls back to DPAD_CENTER for unhandled numbered buttons. These codes do not
    // identify a standard gamepad control, and forwarding the fallback presses A instead.
    internal fun shouldConsumeUnmappedGamepadButton(controllerInputDevice: Boolean, keyCode: Int): Boolean =
        controllerInputDevice && keyCode in KeyEvent.KEYCODE_BUTTON_1..KeyEvent.KEYCODE_BUTTON_16

    /**
     * Cheap Android TV mouse drivers can expose the secondary button as a key instead of a
     * MotionEvent. Keep source identity authoritative: the same codes remain Back/B on remotes
     * and controllers, while a mouse receives a protocol mouse-button edge. Known controllers
     * retain precedence when an integrated touchpad also advertises pointer capability.
     */
    internal fun shouldRouteKeyAsExternalMouseSecondary(
        keyCode: Int,
        externalMouseInputDevice: Boolean,
        controllerInputDevice: Boolean,
    ): Boolean =
        externalMouseInputDevice &&
            !controllerInputDevice &&
            (keyCode == KeyEvent.KEYCODE_BACK || keyCode == KeyEvent.KEYCODE_BUTTON_B)

    @Volatile
    private var client: NativeStreamClient? = null
    private var inputLayout: StreamInputLayout? = null
    @Volatile
    private var androidTvProfile = false
    fun setAndroidTvProfile(enabled: Boolean) {
        androidTvProfile = enabled
    }
    @Volatile
    private var streamMenuShortcut = DEFAULT_ANDROID_STREAM_MENU_SHORTCUT

    fun setStreamMenuShortcut(shortcut: String) {
        streamMenuShortcut = shortcut
    }
    @Volatile
    private var backAsEscape = false

    fun setBackAsEscape(enabled: Boolean) {
        backAsEscape = enabled
    }
    @Volatile
    private var touchMouseEnabled = false
    @Volatile
    private var directClickMode = DirectClickMode.Off
    private val externalMouseDirectClick get() = directClickMode == DirectClickMode.FingersAndMouse
    @Volatile
    private var experimentalSlideDirectClick = false
    @Volatile
    private var touchMouseButtonsEnabled = true
    @Volatile
    private var decodedStreamResolution = 0 to 0
    @Volatile
    private var captureAllTouch = false
    @Volatile
    private var systemMenuHandler: (() -> Unit)? = null
    @Volatile
    private var controllerKeyboardHandler: (() -> Unit)? = null
    private val controllerKeyboardShortcut = ControllerKeyboardShortcut()
    private val controllerMenuHoldHandler by lazy { Handler(Looper.getMainLooper()) }
    private var toggleControllerMouse: (() -> Unit)? = null
    private val controllerMouseShortcut = ControllerMouseShortcut(
        schedule = { controllerMenuHoldHandler.postDelayed(it, ViewConfiguration.getLongPressTimeout().toLong()) },
        cancel = { controllerMenuHoldHandler.removeCallbacks(it) },
    )

    fun setControllerMouseShortcut(toggle: (() -> Unit)?) {
        controllerMouseShortcut.reset()
        toggleControllerMouse = toggle
    }

    private var controllerMenuHold: Runnable? = null
    private var controllerMenuHoldDownEvent: KeyEvent? = null
    private var controllerMenuHoldDeviceId: Int? = null
    private var consumedControllerMenuHoldDeviceId: Int? = null

    private fun cancelControllerMenuHold(releaseForwardedStart: Boolean = false) {
        controllerMenuHold?.let(controllerMenuHoldHandler::removeCallbacks)
        if (releaseForwardedStart) {
            controllerMenuHoldDownEvent?.let { down ->
                client?.dispatchKey(KeyEvent.changeAction(down, KeyEvent.ACTION_UP))
                consumedControllerMenuHoldDeviceId = down.deviceId
            }
        }
        controllerMenuHold = null
        controllerMenuHoldDownEvent = null
        controllerMenuHoldDeviceId = null
    }

    @Volatile
    private var systemBackHandler: (() -> Unit)? = null
    @Volatile
    private var streamUiActive = false
    private val nativeUiTouchRouting = NativeUiTouchRoutingState()
    private val touchMouseState = TouchMouseState()
    @Volatile
    private var touchMouseOutput: TouchMouseOutput? = null

    /**
     * When set, fingers are forwarded to the host as real touch instead of being turned into a
     * cursor. Mutually exclusive with the touch-mouse and direct-click paths by construction:
     * [dispatchTouch] takes this branch first and returns.
     */
    @Volatile
    private var nativeTouchEnabled = false
    private val touchSlots = TouchSlotAllocator()

    internal fun attach(
        next: NativeStreamClient,
        layout: StreamInputLayout,
        mouseOutput: TouchMouseOutput = NativeTouchMouseOutput(next),
    ) {
        if (client !== next) {
            controllerMouseShortcut.reset()
            touchMouseState.reset(touchMouseOutput)
        }
        client = next
        inputLayout = layout
        touchMouseOutput = mouseOutput
        decodedStreamResolution = 0 to 0
    }

    fun detach(next: NativeStreamClient) {
        if (client === next) {
            releaseInputForLifecycle("stream-detached")
            consumedControllerMenuHoldDeviceId = null
            controllerKeyboardShortcut.reset()
            client = null
            inputLayout = null
            touchMouseOutput = null
            decodedStreamResolution = 0 to 0
        }
    }

    /** Releases held touch, mouse, and keyboard input when focus or lifecycle changes. */
    fun releaseInputForLifecycle(reason: String) {
        cancelControllerMenuHold(releaseForwardedStart = true)
        controllerMouseShortcut.reset()
        client?.releasePhysicalInputForLifecycle(reason)
        touchMouseState.reset(touchMouseOutput)
        releaseAllNativeTouches()
        nativeUiTouchRouting.endPointerGesture()
    }

    fun setTouchMouseEnabled(enabled: Boolean) {
        touchMouseEnabled = enabled
        if (!enabled) {
            touchMouseState.reset(touchMouseOutput)
        }
    }

    internal fun setMouseDirectClick(mode: DirectClickMode, experimentalSlideDirectClick: Boolean = false) {
        directClickMode = mode
        this.experimentalSlideDirectClick = experimentalSlideDirectClick
        touchMouseState.reset(touchMouseOutput)
    }

    /** K&M overlay buttons own clicks; background fingers only position the cursor. */
    fun setTouchMouseButtonsEnabled(enabled: Boolean) {
        if (touchMouseButtonsEnabled == enabled) return
        touchMouseState.reset(touchMouseOutput)
        touchMouseButtonsEnabled = enabled
    }

    fun setNativeTouchEnabled(enabled: Boolean) {
        if (nativeTouchEnabled == enabled) return
        nativeTouchEnabled = enabled
        // Leaving the mode mid-gesture would otherwise strand whatever fingers are down.
        releaseAllNativeTouches()
        nativeUiTouchRouting.endPointerGesture()
        touchMouseState.reset(touchMouseOutput)
    }

    fun setDecodedStreamResolution(width: Int, height: Int) {
        if (width > 0 && height > 0) {
            val next = width to height
            if (decodedStreamResolution != next) {
                // End held gestures before the host starts accepting input in the new resolution.
                touchMouseState.reset(touchMouseOutput)
                releaseAllNativeTouches()
            }
            decodedStreamResolution = next
        }
    }

    fun setCaptureAllTouch(enabled: Boolean) {
        captureAllTouch = enabled
    }

    fun setSystemMenuHandler(handler: (() -> Unit)?) {
        if (handler == null) {
            cancelControllerMenuHold(releaseForwardedStart = true)
            consumedControllerMenuHoldDeviceId = null
        }
        systemMenuHandler = handler
    }

    fun setControllerKeyboardHandler(handler: (() -> Unit)?) {
        controllerKeyboardHandler = handler
    }

    fun setSystemBackHandler(handler: (() -> Unit)?) {
        systemBackHandler = handler
    }

    private fun dispatchLocalBack(): Boolean {
        val handler = systemBackHandler ?: return false
        handler()
        return true
    }


    fun setStreamUiActive(active: Boolean) {
        if (active && !streamUiActive) {
            cancelControllerMenuHold(releaseForwardedStart = true)
            controllerMouseShortcut.reset()
            // A system/menu action can open app UI while a native game touch is still held. The
            // host will not receive that finger's eventual UP once UI routing takes over, so cancel
            // it at the transition instead of leaving a stuck press in the game.
            releaseAllNativeTouches()
            touchMouseState.reset(touchMouseOutput)
            client?.releasePhysicalInputForLifecycle("stream-ui-opened")
        }
        streamUiActive = active
    }

    fun normalizedStreamUiKeyCode(event: KeyEvent): Int? {
        if (!streamUiActive) return null
        return when (event.keyCode) {
            KeyEvent.KEYCODE_BUTTON_A -> KeyEvent.KEYCODE_DPAD_CENTER
            KeyEvent.KEYCODE_BUTTON_B ->
                KeyEvent.KEYCODE_BACK.takeIf { event.isControllerInputDevice() }
            KeyEvent.KEYCODE_BUTTON_SELECT -> KeyEvent.KEYCODE_BACK
            else -> null
        }
    }

    fun normalizedAppUiKeyCode(event: KeyEvent): Int? {
        return normalizedAppUiKeyCode(event.keyCode, streamUiActive)
    }

    fun normalizedAppUiKeyCode(keyCode: Int, streamUiActive: Boolean): Int? {
        if (streamUiActive) return null
        return when (keyCode) {
            KeyEvent.KEYCODE_BUTTON_A -> KeyEvent.KEYCODE_DPAD_CENTER
            else -> null
        }
    }

    fun isControllerAppBackKey(event: KeyEvent): Boolean =
        isControllerAppBackKey(
            keyCode = event.keyCode,
            controllerSource = event.isControllerInputDevice(),
            streamUiActive = streamUiActive,
        )

    fun isControllerAppBackKey(keyCode: Int, controllerSource: Boolean, streamUiActive: Boolean): Boolean =
        !streamUiActive &&
            ((keyCode == KeyEvent.KEYCODE_BUTTON_B && controllerSource) ||
                (keyCode == KeyEvent.KEYCODE_BACK && controllerSource))

    fun setUiTouchPassthroughBounds(left: Int, top: Int, right: Int, bottom: Int) {
        nativeUiTouchRouting.setStreamChromeBounds(left, top, right, bottom)
    }

    fun clearUiTouchPassthroughBounds() {
        nativeUiTouchRouting.clearStreamChromeBounds()
    }

    fun setOverlayTouchPassthroughBound(id: String, left: Int, top: Int, right: Int, bottom: Int) {
        nativeUiTouchRouting.setOverlayBound(id, left, top, right, bottom)
    }

    fun clearOverlayTouchPassthroughBound(id: String) {
        nativeUiTouchRouting.clearOverlayBound(id)
    }

    fun setStreamPanelTouchPassthroughBounds(left: Int, top: Int, right: Int, bottom: Int) {
        nativeUiTouchRouting.setStreamPanelBounds(left, top, right, bottom)
    }

    fun clearStreamPanelTouchPassthroughBounds() {
        nativeUiTouchRouting.clearStreamPanelBounds()
    }

    fun setTouchControllerPassthroughBounds(left: Int, top: Int, right: Int, bottom: Int) {
        nativeUiTouchRouting.setTouchControllerBounds(left, top, right, bottom)
    }

    fun setTouchControllerPassthroughBound(id: String, left: Int, top: Int, right: Int, bottom: Int) {
        nativeUiTouchRouting.setTouchControllerBound(id, left, top, right, bottom)
    }

    fun clearTouchControllerPassthroughBound(id: String) {
        nativeUiTouchRouting.clearTouchControllerBound(id)
    }

    fun setTouchControllerVisible(visible: Boolean) {
        nativeUiTouchRouting.setTouchControllerVisible(visible)
    }

    fun clearTouchControllerPassthroughBounds() {
        nativeUiTouchRouting.clearTouchControllerBounds()
    }

    fun cancelTouchMouse() {
        touchMouseState.reset(touchMouseOutput)
    }

    fun isNativeUiTouchGestureActive(): Boolean =
        nativeUiTouchRouting.hasOwnedPointer()

    /**
     * If app UI was opened on DOWN, consume the remainder of that launcher gesture before Android
     * can retarget its UP to a control at the same coordinates in the newly mounted panel.
     */
    fun shouldConsumeUiTransitionTouchBeforeViews(event: MotionEvent): Boolean =
        event.isFingerTouchEvent() &&
            shouldConsumeNativeUiTransitionTouch(
                streamUiActive = streamUiActive,
                hasOwnedPointer = nativeUiTouchRouting.hasOwnedPointer(),
            )

    fun shouldForwardTouchBeforeViews(event: MotionEvent, width: Int, height: Int): Boolean {
        val isDirectClick = externalMouseDirectClick && event.isExternalMousePointerEvent()
        val isNativeTouch = nativeTouchEnabled && event.isFingerTouchEvent()
        if (
            client == null ||
            streamUiActive ||
            !(touchMouseEnabled || isDirectClick || isNativeTouch) ||
            !captureAllTouch ||
            width <= 0 ||
            height <= 0 ||
            !(event.isFingerTouchEvent() || isDirectClick)
        ) {
            return false
        }
        updateNativeUiTouchPointers(event, width, height)
        // Compose and AndroidView can receive different subsets of a multi-touch gesture.
        // Route Finger Mouse from the original event while views still receive HUD presses.
        if (sendsFingerMouseAlongsideViews(event)) return true
        if (!eventHasStreamTouchPointer(event, width, height)) return false
        // The single-pointer restriction below belongs to the cursor paths, where only one finger
        // can drive the pointer. Native touch forwards every finger by definition, so a two-finger
        // gesture reaching this point is the normal case rather than something to hand to the views.
        if (isNativeTouch) return true
        return event.pointerCount == 1 || nativeUiTouchRouting.hasOwnedPointer()
    }

    private fun sendsFingerMouseAlongsideViews(event: MotionEvent): Boolean =
        touchMouseEnabled && !nativeTouchEnabled && event.isFingerTouchEvent() &&
            nativeUiTouchRouting.isTouchControllerVisible()

    // Called after shouldForwardTouchBeforeViews has classified the event's pointers.
    fun shouldCaptureForwardedTouch(event: MotionEvent): Boolean =
        !sendsFingerMouseAlongsideViews(event) && !nativeUiTouchRouting.hasOwnedPointer()

    fun dispatchTouch(event: MotionEvent, width: Int, height: Int, eventOriginInRoot: Offset? = null): Boolean {
        val current = client ?: return false
        if (streamUiActive) return false
        val isFinger = event.isFingerTouchEvent()
        val isDirectClick = if (isFinger) directClickMode != DirectClickMode.Off
            else externalMouseDirectClick && event.isExternalMousePointerEvent()
        if (!isFinger && !isDirectClick) return false
        if (eventOriginInRoot != null && sendsFingerMouseAlongsideViews(event)) return false
        updateNativeUiTouchPointers(event, width, height, eventOriginInRoot)
        if (nativeTouchEnabled && isFinger) {
            val videoBounds = inputLayout?.videoBounds(eventOriginInRoot)
            if (videoBounds == null) {
                releaseAllNativeTouches()
                return false
            }
            return dispatchNativeTouch(event, current, videoBounds)
        }
        // Direct click must respect the finger-mouse gate too. External mouse/touchpad input
        // remains independent, including when background fingers are blocked by the controller.
        if (isFinger && !touchMouseEnabled) {
            touchMouseState.reset(touchMouseOutput)
            return false
        }
        val decodedResolution = decodedStreamResolution
        val videoBounds = if (isDirectClick) inputLayout?.videoBounds(eventOriginInRoot) else null
        return touchMouseState.handle(
            event = event,
            enabled = if (isDirectClick) videoBounds != null else touchMouseEnabled && width > 0 && height > 0,
            client = touchMouseOutput ?: return false,
            ignoredPointerIds = nativeUiTouchRouting.ownedPointers(),
            directClick = isDirectClick,
            experimentalSlideDirectClick = experimentalSlideDirectClick && isFinger,
            buttonsEnabled = touchMouseButtonsEnabled || !isFinger,
            width = width,
            height = height,
            videoBounds = videoBounds,
            decodedStreamWidth = decodedResolution.first,
            decodedStreamHeight = decodedResolution.second,
        )
    }

    /**
     * Forwards every finger as native touch, so the host presents a digitizer and touch-aware games
     * switch to their own mobile UI. Unlike the cursor paths this keeps no per-gesture state of its
     * own — the only thing carried across events is the pointer-id to slot mapping.
     */
    private fun dispatchNativeTouch(
        event: MotionEvent,
        client: NativeStreamClient,
        videoBounds: StreamVideoBounds,
    ): Boolean {
        val phase = when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> TouchPhase.DOWN
            MotionEvent.ACTION_MOVE -> TouchPhase.MOVE
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> TouchPhase.UP
            MotionEvent.ACTION_CANCEL -> TouchPhase.CANCEL
            else -> return false
        }

        // Android reports which pointer changed only for the down/up actions; a MOVE carries fresh
        // positions for every finger at once, and all of them belong in the batch.
        val indices = if (phase == TouchPhase.MOVE || event.actionMasked == MotionEvent.ACTION_CANCEL) {
            0 until event.pointerCount
        } else {
            val index = if (event.actionMasked == MotionEvent.ACTION_DOWN) 0 else event.actionIndex
            index..index
        }

        fun recordsAt(historyIndex: Int?): Pair<Boolean, List<TouchRecord>> {
            var hasGameTouchPointer = false
            val pointers = indices.mapNotNull { index ->
                if (index !in 0 until event.pointerCount) return@mapNotNull null
                val pointerId = event.getPointerId(index)
                // Fingers on our own chrome belong to the overlay, not the game.
                if (nativeUiTouchRouting.ownsPointer(pointerId)) return@mapNotNull null
                hasGameTouchPointer = true

                TouchPointerSample(
                    pointerId = pointerId,
                    x = historyIndex?.let { event.getHistoricalX(index, it) } ?: event.getX(index),
                    y = historyIndex?.let { event.getHistoricalY(index, it) } ?: event.getY(index),
                    radiusX = (historyIndex?.let { event.getHistoricalTouchMajor(index, it) }
                        ?: event.getTouchMajor(index)) / 2f,
                    radiusY = (historyIndex?.let { event.getHistoricalTouchMinor(index, it) }
                        ?: event.getTouchMinor(index)) / 2f,
                )
            }
            if (pointers.isEmpty()) return hasGameTouchPointer to emptyList()
            return hasGameTouchPointer to buildTouchBatch(
                allocator = touchSlots,
                phase = phase,
                pointers = pointers,
                videoBounds = videoBounds,
            )
        }

        // Android batches several digitizer samples into one MOVE under load. Jumping directly to
        // the current coordinate makes a fast drag freeze at DOWN and then teleport, while a slow
        // drag looks fine. Feed the history oldest-first; the client's latest-state limiter sends
        // the leading position immediately and retains only the newest trailing position.
        val historyIndices: List<Int?> = if (phase == TouchPhase.MOVE) {
            (0 until event.historySize).map<Int, Int?> { it } + null
        } else {
            listOf(null)
        }
        var handled = false
        var sent = false
        historyIndices.forEach { historyIndex ->
            val (hasGameTouchPointer, records) = recordsAt(historyIndex)
            handled = handled || hasGameTouchPointer
            if (records.isNotEmpty()) sent = client.sendNativeTouch(records) || sent
        }
        return sent || handled
    }

    /**
     * Lifts every finger the host still believes is down. Called when touch is turned off or the
     * session is interrupted, because in neither case will the platform deliver the missing UP.
     */
    private fun releaseAllNativeTouches() {
        val current = client
        val pointerIds = touchSlots.activePointerIds()
        if (current != null && pointerIds.isNotEmpty()) {
            val records = pointerIds.mapNotNull { pointerId ->
                touchSlots.release(pointerId)?.let { slot ->
                    TouchRecord(slot = slot, phase = TouchPhase.CANCEL, x = 0, y = 0)
                }
            }
            if (records.isNotEmpty()) current.sendNativeTouch(records)
        }
        touchSlots.clear()
    }

    fun dispatchExternalMouseTouch(event: MotionEvent, width: Int, height: Int): Boolean {
        if (streamUiActive) return false
        if (!event.isExternalMousePointerEvent()) return false
        if (externalMouseDirectClick) return false // Handled in dispatchTouch instead
        if (shouldPassTouchToNativeUi(event, width, height)) return false
        return client?.dispatchMotion(event) == true
    }

    fun dispatchKey(event: KeyEvent): Boolean {
        val controllerInputDevice = event.isControllerInputDevice()
        val toggleMouse = toggleControllerMouse
        if (controllerInputDevice && !streamUiActive && client != null && toggleMouse != null &&
            (event.keyCode == KeyEvent.KEYCODE_BUTTON_SELECT || event.keyCode == KeyEvent.KEYCODE_BUTTON_START)
        ) {
            val deviceId = event.deviceId
            val down = KeyEvent(event)
            val consumed = controllerMouseShortcut.route(
                event.keyCode, deviceId, event.action, event.repeatCount, event.isCanceled,
                toggle = { if (InputDevice.getDevice(deviceId) != null) toggleMouse() },
                forwardDown = { client?.dispatchKey(down) },
            )
            if (consumed) return true
        }
        val keyboardHandler = controllerKeyboardHandler
        when (controllerKeyboardShortcut.route(
            keyCode = event.keyCode,
            action = event.action,
            repeatCount = event.repeatCount,
            deviceId = event.deviceId,
            controllerInputDevice = controllerInputDevice,
            enabled = client != null && keyboardHandler != null,
            streamUiActive = streamUiActive,
        )) {
            ControllerKeyboardShortcut.Route.OpenKeyboard -> {
                NativeInputDiagnostics.addRetained("stream.keyboard.open", "stream keyboard open origin=controller-y")
                setStreamUiActive(true)
                keyboardHandler?.invoke()
                return true
            }
            ControllerKeyboardShortcut.Route.Consume -> return true
            ControllerKeyboardShortcut.Route.Pass -> Unit
        }
        if (event.keyCode == KeyEvent.KEYCODE_BUTTON_START && controllerInputDevice) {
            when (event.action) {
                KeyEvent.ACTION_DOWN -> if (event.repeatCount == 0 &&
                    shouldTrackControllerStartHold(event.keyCode, controllerInputDevice, streamUiActive)
                ) {
                    consumedControllerMenuHoldDeviceId = null
                    cancelControllerMenuHold()
                    if (!streamUiActive && systemMenuHandler != null) {
                        val deviceId = event.deviceId
                        val hold = Runnable {
                            controllerMenuHold = null
                            controllerMenuHoldDownEvent = null
                            controllerMenuHoldDeviceId = null
                            val openMenu = systemMenuHandler
                            if (!streamUiActive && openMenu != null) {
                                consumedControllerMenuHoldDeviceId = deviceId
                                recordStreamMenuKey(event, "controller-start-hold")
                                // The short press already reached the game. End it before local
                                // controls take input ownership; the physical UP is consumed below.
                                client?.dispatchKey(KeyEvent.changeAction(event, KeyEvent.ACTION_UP))
                                setStreamUiActive(true)
                                openMenu()
                            }
                        }
                        controllerMenuHold = hold
                        controllerMenuHoldDownEvent = event
                        controllerMenuHoldDeviceId = deviceId
                        controllerMenuHoldHandler.postDelayed(hold, ViewConfiguration.getLongPressTimeout().toLong())
                    }
                }
                KeyEvent.ACTION_UP -> {
                    if (controllerMenuHoldDeviceId == event.deviceId) cancelControllerMenuHold()
                    if (consumedControllerMenuHoldDeviceId == event.deviceId) {
                        consumedControllerMenuHoldDeviceId = null
                        return true
                    }
                }
            }
            if (consumedControllerMenuHoldDeviceId == event.deviceId) return true
        }
        if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0 && event.isStreamSystemMenuKey()) {
            recordStreamMenuKey(
                event,
                if (androidTvProfile && event.keyCode == KeyEvent.KEYCODE_BUTTON_MODE) "tv-guide" else "configured-shortcut",
            )
            systemMenuHandler?.invoke()
            return systemMenuHandler != null
        }
        if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0 && event.isStreamControlsShortcutKey()) {
            recordStreamMenuKey(event, "tv-remote-activation")
            systemMenuHandler?.invoke()
            return systemMenuHandler != null
        }
        val externalMouseInputDevice = event.isExternalMouseInputDevice()
        val externalMouseSecondary = shouldRouteKeyAsExternalMouseSecondary(
            keyCode = event.keyCode,
            externalMouseInputDevice = externalMouseInputDevice,
            controllerInputDevice = controllerInputDevice,
        )
        if (externalMouseSecondary) {
            if (streamUiActive) return true
            val current = client ?: return false
            current.dispatchExternalMouseSecondaryKey(event)
            // Never let a mouse's secondary-button alias escape to Android as Back, including
            // the short interval before the stream input channel becomes ready.
            return true
        }
        val streamExitShortcut = event.isStreamExitShortcutKey(externalMouseInputDevice)
        val backKeyDevice = if (backAsEscape && event.keyCode == KeyEvent.KEYCODE_BACK) {
            event.device?.takeUnless { it.isVirtual }
        } else {
            null
        }
        val sendBackAsEscape = shouldSendBackAsEscape(
            enabled = backAsEscape,
            streamUiActive = streamUiActive,
            clientAttached = client != null,
            keyCode = event.keyCode,
            physicalKeyboardType = backKeyDevice?.keyboardType,
            physicalKeyboardScanCode = event.scanCode.takeIf {
                backKeyDevice != null && event.isFromSource(InputDevice.SOURCE_KEYBOARD)
            },
            controllerInputDevice = controllerInputDevice,
            externalMouseInputDevice = externalMouseInputDevice,
        )
        if (event.repeatCount == 0 &&
            (event.keyCode == KeyEvent.KEYCODE_ESCAPE ||
                (event.keyCode == KeyEvent.KEYCODE_BACK && event.isHardwareKeyboardSource())) &&
            (event.action == KeyEvent.ACTION_DOWN || event.action == KeyEvent.ACTION_UP)
        ) {
            NativeInputDiagnostics.retainCounted(key = "keyboard.escape.route.${event.action}") {
                "keyboard Escape/Back route key=${event.keyCode} action=${event.action} rawScan=${event.scanCode} " +
                    "source=${event.source} device=${event.deviceId} keyboard=${event.isHardwareKeyboardSource()} " +
                    "controller=$controllerInputDevice streamUi=$streamUiActive back=$streamExitShortcut escape=$sendBackAsEscape"
            }
        }
        if (
            androidTvProfile &&
            event.action == KeyEvent.ACTION_DOWN &&
            event.repeatCount == 0 &&
            (event.keyCode == KeyEvent.KEYCODE_BACK || event.keyCode == KeyEvent.KEYCODE_BUTTON_B)
        ) {
            NativeInputDiagnostics.add(
                "tv back key key=${event.keyCode} source=${event.source} device=${event.deviceId}:${event.device?.name.orEmpty()} " +
                    "controller=$controllerInputDevice mouse=$externalMouseInputDevice dpad=${event.isDpadSource()} " +
                    "route=${if (streamExitShortcut && !sendBackAsEscape) "stream_overlay" else "cloud_input"}",
            )
        }
        if (sendBackAsEscape &&
            (event.action == KeyEvent.ACTION_DOWN || event.action == KeyEvent.ACTION_UP)
        ) {
            // Preserve the physical DOWN/UP pair and modifiers, but discard the Back scan code.
            // Consume even during reconnect so Android cannot turn it into local navigation.
            client?.dispatchKey(KeyEvent(
                event.downTime, event.eventTime, event.action, KeyEvent.KEYCODE_ESCAPE,
                event.repeatCount, event.metaState, event.deviceId, 0, event.flags,
                InputDevice.SOURCE_KEYBOARD,
            ))
            return true
        }
        if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0 && streamExitShortcut) {
            recordStreamMenuKey(event, "back")
            // Remote BUTTON_B aliases remain local navigation, even when Back sends Escape.
            return dispatchLocalBack()
        }
        if (event.action == KeyEvent.ACTION_UP && streamExitShortcut) {
            return systemBackHandler != null
        }
        if (streamUiActive) return false
        val current = client ?: return false
        if (event.keyCode == KeyEvent.KEYCODE_ESCAPE &&
            (event.action == KeyEvent.ACTION_DOWN || event.action == KeyEvent.ACTION_UP)
        ) {
            // Keep Escape owned by the game while a stream is attached. If input is briefly
            // unavailable during reconnect, letting the event fall through invokes Android's
            // Back/Home handling on some devices.
            current.dispatchKey(event)
            return true
        }
        if (event.shouldConsumeAsStreamKeyboard()) {
            return current.dispatchKey(event)
        }
        return current.dispatchKey(event)
    }

    internal fun shouldTrackControllerStartHold(
        keyCode: Int,
        controllerInputDevice: Boolean,
        streamUiActive: Boolean,
    ): Boolean = keyCode == KeyEvent.KEYCODE_BUTTON_START && controllerInputDevice && !streamUiActive

    internal fun shouldSendBackAsEscape(
        enabled: Boolean,
        streamUiActive: Boolean,
        clientAttached: Boolean,
        keyCode: Int,
        physicalKeyboardType: Int?,
        physicalKeyboardScanCode: Int? = null,
        controllerInputDevice: Boolean = false,
        externalMouseInputDevice: Boolean = false,
    ): Boolean = enabled && clientAttached && !streamUiActive &&
        keyCode == KeyEvent.KEYCODE_BACK && !controllerInputDevice && !externalMouseInputDevice &&
        // Dedicated Android/remote Back buttons can also report SOURCE_KEYBOARD. Require
        // an alphabetic keyboard or the Linux KEY_ESC scan code from a physical keyboard source.
        (physicalKeyboardType == InputDevice.KEYBOARD_TYPE_ALPHABETIC ||
            physicalKeyboardScanCode == LINUX_ESCAPE_SCAN_CODE)

    fun dispatchMotion(event: MotionEvent): Boolean {
        if (streamUiActive && event.isExternalMousePointerEvent()) {
            return false
        }
        if (streamUiActive && event.isNativeUiNavigationMotion()) {
            return false
        }
        return client?.dispatchMotion(event) == true
    }

    private fun KeyEvent.isStreamSystemMenuKey(): Boolean =
        shouldOpenStreamSystemMenuKey(
            keyCode = keyCode,
            controllerInputDevice = isControllerInputDevice(),
            androidTvProfile = androidTvProfile,
            configuredShortcut = streamMenuShortcut,
            ctrlPressed = isCtrlPressed,
            altPressed = isAltPressed,
            shiftPressed = isShiftPressed,
            metaPressed = isMetaPressed,
        )

    private fun recordStreamMenuKey(event: KeyEvent, route: String) {
        NativeInputDiagnostics.addRetained(
            key = "stream.controls.key",
            message = "stream controls key route=$route key=${event.keyCode} source=${event.source} " +
                "device=${event.deviceId} meta=${event.metaState} shortcut=$streamMenuShortcut " +
                "tv=$androidTvProfile mouse=${event.isExternalMouseInputDevice()} " +
                "keyboard=${event.isHardwareKeyboardSource()} controller=${event.isControllerInputDevice()}",
        )
    }

    private fun KeyEvent.isStreamControlsShortcutKey(): Boolean =
        shouldOpenStreamControlsShortcutKey(
            keyCode = keyCode,
            streamUiActive = streamUiActive,
            androidTvProfile = androidTvProfile,
            controllerInputDevice = isControllerInputDevice(),
            hardwareKeyboardSource = isHardwareKeyboardSource(),
            externalMouseInputDevice = isExternalMouseInputDevice(),
            dpadSource = isDpadSource(),
            knownTvRemote = androidTvProfile && isDpadSource() &&
                AndroidControllerInput.isKnownTvRemoteName(device?.name),
        )

    internal fun shouldOpenStreamControlsShortcutKey(
        keyCode: Int,
        streamUiActive: Boolean,
        androidTvProfile: Boolean,
        controllerInputDevice: Boolean,
        hardwareKeyboardSource: Boolean,
        externalMouseInputDevice: Boolean,
        dpadSource: Boolean,
        knownTvRemote: Boolean = false,
    ): Boolean =
        // This fallback is for a TV remote's OK button only. Dock/receiver devices can also
        // advertise DPAD and deliver mouse activation as Enter/Center; they must not bypass
        // the configured keyboard shortcut, including when that shortcut is disabled.
        androidTvProfile &&
            !streamUiActive &&
            !controllerInputDevice &&
            (!hardwareKeyboardSource || knownTvRemote) &&
            !externalMouseInputDevice &&
            dpadSource &&
            (keyCode == KeyEvent.KEYCODE_ENTER ||
                keyCode == KeyEvent.KEYCODE_NUMPAD_ENTER ||
                keyCode == KeyEvent.KEYCODE_DPAD_CENTER)

    private fun KeyEvent.isStreamExitShortcutKey(externalMouseInputDevice: Boolean): Boolean =
        shouldHandleStreamExitKey(
            keyCode = keyCode,
            controllerInputDevice = isControllerInputDevice(),
            androidTvProfile = androidTvProfile,
            dpadSource = isDpadSource(),
            externalMouseInputDevice = externalMouseInputDevice,
        )

    fun shouldOpenStreamSystemMenuKey(
        keyCode: Int,
        controllerInputDevice: Boolean,
        androidTvProfile: Boolean = false,
        configuredShortcut: String = DEFAULT_ANDROID_STREAM_MENU_SHORTCUT,
        ctrlPressed: Boolean = false,
        altPressed: Boolean = false,
        shiftPressed: Boolean = false,
        metaPressed: Boolean = false,
    ): Boolean =
        (!controllerInputDevice && matchesAndroidKeyboardShortcut(
            keyCode = keyCode,
            ctrlPressed = ctrlPressed,
            altPressed = altPressed,
            shiftPressed = shiftPressed,
            metaPressed = metaPressed,
            configuredShortcut = configuredShortcut,
        )) ||
            // Android TV remotes usually have no MENU key and many are reported as controller
            // devices; the Guide button is the only dedicated "open menu" affordance there.
            (androidTvProfile && keyCode == KeyEvent.KEYCODE_BUTTON_MODE)

    fun shouldHandleStreamExitKey(
        keyCode: Int,
        controllerInputDevice: Boolean,
        androidTvProfile: Boolean = false,
        dpadSource: Boolean = false,
        externalMouseInputDevice: Boolean = false,
    ): Boolean =
        (keyCode == KeyEvent.KEYCODE_BACK && !controllerInputDevice && !externalMouseInputDevice) ||
            (androidTvProfile &&
                dpadSource &&
                keyCode == KeyEvent.KEYCODE_BUTTON_B &&
                !controllerInputDevice &&
                !externalMouseInputDevice)

    private fun KeyEvent.isControllerInputDevice(): Boolean =
        AndroidControllerInput.isControllerEvent(source, deviceId)

    private fun KeyEvent.isDpadSource(): Boolean =
        (source and InputDevice.SOURCE_DPAD) == InputDevice.SOURCE_DPAD

    private fun KeyEvent.isHardwareKeyboardSource(): Boolean =
        !isControllerInputDevice() &&
            ((source and InputDevice.SOURCE_KEYBOARD) == InputDevice.SOURCE_KEYBOARD ||
                InputDevice.getDevice(deviceId)?.keyboardType == InputDevice.KEYBOARD_TYPE_ALPHABETIC)

    private fun KeyEvent.isExternalMouseInputDevice(): Boolean {
        // Detect pointer capability independently from controller identity. The route decision
        // gives a known controller precedence, while unknown Android TV receivers with stray
        // GAMEPAD/JOYSTICK bits can still deliver their right-click aliases as mouse buttons.
        return hasExternalMouseSource(
            eventSource = source,
            deviceSources = InputDevice.getDevice(deviceId)?.sources ?: 0,
        )
    }

    private fun KeyEvent.shouldConsumeAsStreamKeyboard(): Boolean =
        (action == KeyEvent.ACTION_DOWN || action == KeyEvent.ACTION_UP) &&
            !isControllerInputDevice() &&
            !isAndroidSystemKey() &&
            (isHardwareKeyboardSource() || keyCode.isTextEntryKeyCode())

    private fun KeyEvent.isAndroidSystemKey(): Boolean =
        keyCode == KeyEvent.KEYCODE_VOLUME_UP ||
            keyCode == KeyEvent.KEYCODE_VOLUME_DOWN ||
            keyCode == KeyEvent.KEYCODE_VOLUME_MUTE ||
            keyCode == KeyEvent.KEYCODE_POWER ||
            keyCode == KeyEvent.KEYCODE_HOME

    private fun Int.isKeyboardLikeKeyCode(): Boolean =
        this == KeyEvent.KEYCODE_ENTER ||
            this == KeyEvent.KEYCODE_NUMPAD_ENTER ||
            this == KeyEvent.KEYCODE_ESCAPE ||
            this == KeyEvent.KEYCODE_DEL ||
            this == KeyEvent.KEYCODE_TAB ||
            this == KeyEvent.KEYCODE_SPACE ||
            this == KeyEvent.KEYCODE_DPAD_LEFT ||
            this == KeyEvent.KEYCODE_DPAD_UP ||
            this == KeyEvent.KEYCODE_DPAD_RIGHT ||
            this == KeyEvent.KEYCODE_DPAD_DOWN ||
            this == KeyEvent.KEYCODE_PAGE_UP ||
            this == KeyEvent.KEYCODE_PAGE_DOWN ||
            this == KeyEvent.KEYCODE_FORWARD_DEL ||
            this == KeyEvent.KEYCODE_INSERT ||
            this == KeyEvent.KEYCODE_MOVE_HOME ||
            this == KeyEvent.KEYCODE_MOVE_END ||
            this == KeyEvent.KEYCODE_SHIFT_LEFT ||
            this == KeyEvent.KEYCODE_SHIFT_RIGHT ||
            this == KeyEvent.KEYCODE_CTRL_LEFT ||
            this == KeyEvent.KEYCODE_CTRL_RIGHT ||
            this == KeyEvent.KEYCODE_ALT_LEFT ||
            this == KeyEvent.KEYCODE_ALT_RIGHT ||
            this == KeyEvent.KEYCODE_CAPS_LOCK ||
            this == KeyEvent.KEYCODE_NUM_LOCK ||
            this == KeyEvent.KEYCODE_SCROLL_LOCK ||
            this == KeyEvent.KEYCODE_MINUS ||
            this == KeyEvent.KEYCODE_EQUALS ||
            this == KeyEvent.KEYCODE_LEFT_BRACKET ||
            this == KeyEvent.KEYCODE_RIGHT_BRACKET ||
            this == KeyEvent.KEYCODE_BACKSLASH ||
            this == KeyEvent.KEYCODE_SEMICOLON ||
            this == KeyEvent.KEYCODE_APOSTROPHE ||
            this == KeyEvent.KEYCODE_COMMA ||
            this == KeyEvent.KEYCODE_PERIOD ||
            this == KeyEvent.KEYCODE_SLASH ||
            this == KeyEvent.KEYCODE_GRAVE ||
            this in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z ||
            this in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 ||
            this in KeyEvent.KEYCODE_NUMPAD_0..KeyEvent.KEYCODE_NUMPAD_9 ||
            this in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12

    private fun Int.isTextEntryKeyCode(): Boolean =
        this == KeyEvent.KEYCODE_ENTER ||
            this == KeyEvent.KEYCODE_NUMPAD_ENTER ||
            this == KeyEvent.KEYCODE_ESCAPE ||
            this == KeyEvent.KEYCODE_DEL ||
            this == KeyEvent.KEYCODE_TAB ||
            this == KeyEvent.KEYCODE_SPACE ||
            this == KeyEvent.KEYCODE_FORWARD_DEL ||
            this == KeyEvent.KEYCODE_SHIFT_LEFT ||
            this == KeyEvent.KEYCODE_SHIFT_RIGHT ||
            this == KeyEvent.KEYCODE_CTRL_LEFT ||
            this == KeyEvent.KEYCODE_CTRL_RIGHT ||
            this == KeyEvent.KEYCODE_ALT_LEFT ||
            this == KeyEvent.KEYCODE_ALT_RIGHT ||
            this == KeyEvent.KEYCODE_CAPS_LOCK ||
            this == KeyEvent.KEYCODE_MINUS ||
            this == KeyEvent.KEYCODE_EQUALS ||
            this == KeyEvent.KEYCODE_LEFT_BRACKET ||
            this == KeyEvent.KEYCODE_RIGHT_BRACKET ||
            this == KeyEvent.KEYCODE_BACKSLASH ||
            this == KeyEvent.KEYCODE_SEMICOLON ||
            this == KeyEvent.KEYCODE_APOSTROPHE ||
            this == KeyEvent.KEYCODE_COMMA ||
            this == KeyEvent.KEYCODE_PERIOD ||
            this == KeyEvent.KEYCODE_SLASH ||
            this == KeyEvent.KEYCODE_GRAVE ||
            this in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z ||
            this in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 ||
            this in KeyEvent.KEYCODE_NUMPAD_0..KeyEvent.KEYCODE_NUMPAD_9 ||
            this in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12

    private fun MotionEvent.isNativeUiNavigationMotion(): Boolean =
        isFromSource(InputDevice.SOURCE_JOYSTICK) ||
            isFromSource(InputDevice.SOURCE_GAMEPAD) ||
            AndroidControllerInput.isControllerEvent(source, deviceId)

    private fun MotionEvent.isFromSource(source: Int): Boolean = (this.source and source) == source

    private fun MotionEvent.isFingerTouchEvent(): Boolean =
        isFromSource(InputDevice.SOURCE_TOUCHSCREEN) &&
            !isFromSource(InputDevice.SOURCE_MOUSE) &&
            !isFromSource(InputDevice.SOURCE_MOUSE_RELATIVE)

    private fun MotionEvent.isExternalMousePointerEvent(): Boolean {
        val controllerSource = isFromSource(InputDevice.SOURCE_JOYSTICK) || isFromSource(InputDevice.SOURCE_GAMEPAD)
        return isFromSource(InputDevice.SOURCE_MOUSE) ||
            isFromSource(InputDevice.SOURCE_MOUSE_RELATIVE) ||
            (isFromSource(InputDevice.SOURCE_TOUCHPAD) && !controllerSource)
    }

    private fun shouldPassTouchToNativeUi(event: MotionEvent, width: Int, height: Int): Boolean {
        if (event.isFingerTouchEvent()) {
            updateNativeUiTouchPointers(event, width, height)
            return eventHasNativeUiTouchPointer(event, width, height) &&
                !eventHasStreamTouchPointer(event, width, height)
        }
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                nativeUiTouchRouting.setLegacyPassthroughActive(
                    pointerTouchesNativeUi(event, 0, width, height),
                )
                return nativeUiTouchRouting.passthroughActive
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                val wasActive = nativeUiTouchRouting.passthroughActive
                nativeUiTouchRouting.setLegacyPassthroughActive(false)
                return wasActive
            }
            else -> if (nativeUiTouchRouting.passthroughActive) {
                return true
            }
        }
        return false
    }

    private fun updateNativeUiTouchPointers(
        event: MotionEvent,
        width: Int,
        height: Int,
        eventOriginInRoot: Offset? = null,
    ) {
        if (!event.isFingerTouchEvent()) return
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                nativeUiTouchRouting.beginPointerGesture(
                    pointerId = event.getPointerId(0),
                    touchesUi = pointerTouchesNativeUi(event, 0, width, height, eventOriginInRoot),
                )
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                val index = event.actionIndex
                if (index in 0 until event.pointerCount) {
                    nativeUiTouchRouting.addPointer(
                        pointerId = event.getPointerId(index),
                        touchesUi = pointerTouchesNativeUi(event, index, width, height, eventOriginInRoot),
                    )
                }
            }
        }
    }

    fun postDispatchTouch(event: MotionEvent) {
        if (!event.isFingerTouchEvent()) return
        when (event.actionMasked) {
            MotionEvent.ACTION_POINTER_UP -> {
                val index = event.actionIndex
                if (index in 0 until event.pointerCount) {
                    nativeUiTouchRouting.releasePointer(event.getPointerId(index))
                }
            }
            MotionEvent.ACTION_UP,
            MotionEvent.ACTION_CANCEL -> {
                nativeUiTouchRouting.endPointerGesture()
            }
        }
    }

    private fun eventHasNativeUiTouchPointer(event: MotionEvent, width: Int, height: Int): Boolean =
        (0 until event.pointerCount).any { index ->
            isNativeUiTouchPointer(event, index, width, height)
        }

    private fun eventHasStreamTouchPointer(event: MotionEvent, width: Int, height: Int): Boolean =
        (0 until event.pointerCount).any { index ->
            !isNativeUiTouchPointer(event, index, width, height)
        }

    private fun isNativeUiTouchPointer(event: MotionEvent, index: Int, width: Int, height: Int): Boolean =
        nativeUiTouchRouting.classifiesPointerAsUi(
            pointerId = event.getPointerId(index),
            touchesUiNow = pointerTouchesNativeUi(event, index, width, height),
        )

    private fun pointerTouchesNativeUi(
        event: MotionEvent,
        index: Int,
        width: Int,
        height: Int,
        eventOriginInRoot: Offset? = null,
    ): Boolean {
        if (index !in 0 until event.pointerCount) return false
        val origin = eventOriginInRoot ?: inputLayout?.windowOriginInRoot() ?: Offset.Zero
        val x = event.getX(index) + origin.x
        val y = event.getY(index) + origin.y
        val rootSize = inputLayout?.rootSize()
        val rootWidth = rootSize?.width ?: width
        val rootHeight = rootSize?.height ?: height

        // Narrow edge exclusion zone: 12dp is enough to capture system back-swipe gestures while
        // still allowing game UI elements placed near the screen edges to be reached.
        val density = android.content.res.Resources.getSystem().displayMetrics.density
        val edgeWidthPx = 12f * density
        val isNearEdge = !androidTvProfile && rootWidth > 0 && (x < edgeWidthPx || x > rootWidth - edgeWidthPx)
        if (isNearEdge) return true

        return nativeUiTouchRouting.touchesRegisteredUi(x, y, rootWidth, rootHeight)
    }
}

enum class InputDataChannelRole {
    Reliable,
    PartiallyReliable,
    Other,
}

object InputDataChannelLabels {
    fun classify(label: String): InputDataChannelRole =
        when (label.lowercase(Locale.US)) {
            "input_channel_v1",
            "input_channel",
            -> InputDataChannelRole.Reliable
            "input_channel_partially_reliable",
            "input_channel_pr",
            -> InputDataChannelRole.PartiallyReliable
            else -> InputDataChannelRole.Other
        }
}

internal enum class AndroidControllerFamily {
    Google,
    Xbox,
    PlayStation,
    Nintendo,
    Generic,
}

internal fun androidGamepadConnectionBitmap(
    controllerId: Int,
    connected: Boolean,
    physicalControllerFamily: AndroidControllerFamily?,
    playStationRumbleCompatibility: Boolean = false,
): Int {
    if (!connected) return 0
    val id = controllerId.coerceIn(0, 3)
    val connectedBit = 1 shl id
    // The host protocol uses bit (slot + 8) to distinguish an Xbox/XInput-style pad from the
    // PlayStation-style identity used by its native controller mapping. Unknown controllers and
    // OpenNOW's virtual pad retain the established XInput fallback for compatibility.
    val xinputStyleBit = if (
        physicalControllerFamily == AndroidControllerFamily.PlayStation &&
        !playStationRumbleCompatibility
    ) {
        0
    } else {
        1 shl (id + 8)
    }
    return connectedBit or xinputStyleBit
}

internal fun androidGamepadConnectionBitmapForSlots(
    connectedSlots: Set<Int>,
    controllerFamilies: Map<Int, AndroidControllerFamily>,
    playStationRumbleCompatibility: Boolean = false,
): Int = connectedSlots.fold(0) { bitmap, slot ->
    bitmap or androidGamepadConnectionBitmap(
        controllerId = slot,
        connected = true,
        physicalControllerFamily = controllerFamilies[slot],
        playStationRumbleCompatibility = playStationRumbleCompatibility,
    )
}

/**
 * Gamepad state is a complete snapshot, so preserve the ordered reliable framing used by Android
 * 1.7.5. NVST performs its own native low-latency routing after it decodes that wrapper; selecting
 * the Java partial wrapper here changed the provider-facing framing on Odin after 1.7.5.
 * The negotiated mask remains useful protocol diagnostics, but must not change Android's outer
 * packet framing.
 */
internal fun shouldUsePartiallyReliableGamepadTransport(
    @Suppress("UNUSED_PARAMETER") controllerId: Int,
    @Suppress("UNUSED_PARAMETER") negotiatedMask: Int,
    @Suppress("UNUSED_PARAMETER") partiallyReliableAvailable: Boolean,
): Boolean = false

internal object AndroidControllerInput {
    fun hasControllerSource(source: Int): Boolean =
        source.hasSource(InputDevice.SOURCE_GAMEPAD) ||
            source.hasSource(InputDevice.SOURCE_JOYSTICK)

    fun isControllerDevice(device: InputDevice?): Boolean =
        device != null && isControllerDevice(device.sources, device.name)

    fun isControllerDevice(source: Int, deviceName: String?): Boolean {
        val knownController = isKnownControllerName(deviceName)
        // Some OEM inputs and Bluetooth/USB receivers expose stray GAMEPAD or JOYSTICK source
        // bits. Advertising those idle interfaces as an XInput pad makes games switch away from
        // mouse/keyboard even though no controller exists.
        if (!knownController && isClearlyNotController(deviceName)) return false
        // Android TV mouse/keyboard receivers often have an idle GAMEPAD collection alongside
        // their real pointer interface. A mouse-capable unknown device is not a controller merely
        // because that unused collection exists. Known controller families keep precedence for
        // devices such as DualSense, whose touch surface can expose pointer-like capabilities.
        if (!knownController && hasExternalMouseSource(eventSource = source, deviceSources = 0)) return false
        return hasControllerSource(source) ||
            (source.hasSource(InputDevice.SOURCE_DPAD) && knownController)
    }

    fun isControllerEvent(source: Int, deviceId: Int): Boolean {
        val device = InputDevice.getDevice(deviceId)
        return if (device != null) {
            isControllerEvent(source, device.sources, device.name)
        } else {
            hasControllerSource(source)
        }
    }

    internal fun isControllerEvent(source: Int, deviceSources: Int, deviceName: String?): Boolean {
        // A composite pad can advertise a touchpad or mouse interface. Its actual gamepad
        // event is stronger evidence than the device-wide source mask, which includes every
        // interface. Keep mouse/keyboard events from unknown receivers on their own route.
        if (hasControllerSource(source) &&
            !hasExternalMouseSource(eventSource = source, deviceSources = 0) &&
            (isKnownControllerName(deviceName) || !isClearlyNotController(deviceName))
        ) return true
        return isControllerDevice(deviceSources or source, deviceName)
    }

    fun isKnownControllerName(name: String?): Boolean {
        val normalized = name.orEmpty().lowercase(Locale.US)
        return normalized.contains("stadia controller") ||
            normalized == "stadia" ||
            normalized.contains("google stadia") ||
            normalized.contains("dualsense") ||
            normalized.contains("dualshock") ||
            normalized.contains("wireless controller") ||
            normalized.contains("xbox") ||
            normalized.contains("x-input") ||
            normalized.contains("xinput") ||
            normalized.contains("8bitdo") ||
            normalized.contains("gamesir") ||
            normalized.contains("backbone") ||
            normalized.contains("razer kishi") ||
            normalized.contains("switch pro") ||
            normalized.contains("gamepad")
    }

    private fun isClearlyNotController(name: String?): Boolean {
        val normalized = name.orEmpty().lowercase(Locale.US)
        return normalized.contains("keyboard") ||
            normalized.contains("mouse") ||
            normalized.contains("touchpad") ||
            normalized.contains("trackpad") ||
            normalized == "logitech usb receiver" ||
            normalized.contains("uinput-goodix") ||
            normalized.contains("fingerprint") ||
            normalized.contains("uinput-fpc") ||
            normalized == "uinput-silead" ||
            normalized == "virtual-search" ||
            normalized == "virtual-remote" ||
            isKnownTvRemoteName(name)
    }

    // These receivers advertise gamepad sources alongside their TV navigation keys.
    fun isKnownTvRemoteName(name: String?): Boolean =
        name.equals("MStar Smart TV IR Receiver", ignoreCase = true) ||
            name.equals("Smart BLE Remote Consumer Control", ignoreCase = true)

    fun controllerFamily(device: InputDevice?): AndroidControllerFamily? =
        device
            ?.takeIf(::isControllerDevice)
            ?.let { controllerFamily(it.name, it.vendorId) }

    internal fun controllerFamily(name: String?, vendorId: Int = 0): AndroidControllerFamily {
        val normalized = name.orEmpty().lowercase(Locale.US)
        return when {
            vendorId == SONY_VENDOR_ID -> AndroidControllerFamily.PlayStation
            normalized.contains("stadia") ||
                normalized.contains("google") ||
                normalized.contains("chromecast") -> AndroidControllerFamily.Google
            normalized.contains("xbox") ||
                normalized.contains("x-input") ||
                normalized.contains("xinput") -> AndroidControllerFamily.Xbox
            normalized.contains("dualsense") ||
                normalized.contains("dualshock") ||
                normalized.contains("playstation") ||
                normalized.contains("wireless controller") -> AndroidControllerFamily.PlayStation
            normalized.contains("switch") || normalized.contains("nintendo") -> AndroidControllerFamily.Nintendo
            else -> AndroidControllerFamily.Generic
        }
    }

    fun isPrimaryActivationKey(keyCode: Int): Boolean =
        keyCode == KeyEvent.KEYCODE_DPAD_CENTER ||
            keyCode == KeyEvent.KEYCODE_ENTER ||
            keyCode == KeyEvent.KEYCODE_NUMPAD_ENTER

    private fun Int.hasSource(source: Int): Boolean = (this and source) == source

    private const val SONY_VENDOR_ID = 0x054c
}

internal data class AndroidControllerSlotAssignment(
    val slot: Int,
    val removedDevices: Map<Int, Int>,
)

internal object AndroidControllerSlotRegistry {
    fun retainConnected(
        controllerSlots: MutableMap<Int, Int>,
        connectedDeviceIds: Set<Int>,
    ): Map<Int, Int> {
        val removedDevices = controllerSlots.filterKeys { it !in connectedDeviceIds }
        removedDevices.keys.forEach(controllerSlots::remove)
        return removedDevices
    }

    fun assign(
        controllerSlots: MutableMap<Int, Int>,
        deviceId: Int,
        connectedDeviceIds: Set<Int>,
        maxControllers: Int,
    ): AndroidControllerSlotAssignment {
        // Some Android controller stacks deliver synthetic events with deviceId=-1 even though
        // the real InputDevice remains connected. Bind those events to a live controller ID so
        // the periodic connection scan does not delete the synthetic slot every second.
        val stableDeviceId = when {
            deviceId >= 0 -> deviceId
            else -> controllerSlots.entries
                .filter { it.key in connectedDeviceIds }
                .minByOrNull { it.value }
                ?.key
                ?: connectedDeviceIds.minOrNull()
                ?: deviceId
        }
        val removedDevices = retainConnected(
            controllerSlots = controllerSlots,
            connectedDeviceIds = connectedDeviceIds + stableDeviceId,
        )
        val existingSlot = controllerSlots[stableDeviceId]
        if (existingSlot != null) {
            return AndroidControllerSlotAssignment(existingSlot, removedDevices)
        }
        val usedSlots = controllerSlots.values.toSet()
        val slot = (0 until maxControllers).firstOrNull { it !in usedSlots } ?: 0
        controllerSlots[stableDeviceId] = slot
        return AndroidControllerSlotAssignment(slot, removedDevices)
    }
}

internal data class ControllerMouseDelta(
    val dx: Int,
    val dy: Int,
)

internal fun shouldSendGamepadKeepalive(
    hasControllerState: Boolean,
    hasActiveControllerInput: Boolean,
    touchMouseEnabled: Boolean,
): Boolean = hasControllerState && (!touchMouseEnabled || hasActiveControllerInput)

internal object AndroidControllerMouseAssist {
    fun mouseDelta(stickX: Float, stickY: Float): ControllerMouseDelta? {
        if (!stickX.isFinite() || !stickY.isFinite()) return null
        val x = stickX.coerceIn(-1f, 1f)
        val y = stickY.coerceIn(-1f, 1f)
        val magnitude = sqrt(x * x + y * y).coerceIn(0f, 1f)
        if (magnitude < 0.001f) return null
        val speed = CONTROLLER_MOUSE_BASE_DELTA_PX + CONTROLLER_MOUSE_ACCEL_DELTA_PX * magnitude * magnitude
        val dx = (x * speed).roundToInt()
        val dy = (y * speed).roundToInt()
        return if (dx != 0 || dy != 0) ControllerMouseDelta(dx, dy) else null
    }

    fun scrollNotches(stickY: Float, scrollSensitivity: Int, accumulator: Float): Pair<Int, Float> {
        if (!stickY.isFinite() || !accumulator.isFinite()) return Pair(0, 0f)
        val y = stickY.coerceIn(-1f, 1f)
        if (abs(y) < 0.1f) return Pair(0, accumulator)

        val sensitivity = scrollSensitivity.toFloat().coerceIn(10f, 100f)
        val factor = 6.0f / sensitivity
        val nextAccumulator = accumulator + -y * factor
        val notches = nextAccumulator.toInt()
        return Pair(notches, nextAccumulator - notches)
    }

    fun mouseButtonForGamepad(buttonMask: Int): Int? =
        when (buttonMask) {
            GamepadButtonMapping.A -> 1
            GamepadButtonMapping.B -> 3
            else -> null
        }

    fun mouseButtonForTrigger(left: Boolean): Int? = null

    private const val CONTROLLER_MOUSE_BASE_DELTA_PX = 7f
    private const val CONTROLLER_MOUSE_ACCEL_DELTA_PX = 34f
}

internal data class AndroidGamepadRawAxes(
    val x: Float = 0f,
    val y: Float = 0f,
    val z: Float = 0f,
    val rz: Float = 0f,
    val rx: Float = 0f,
    val ry: Float = 0f,
    val hatX: Float = 0f,
    val hatY: Float = 0f,
)

internal data class AndroidGamepadAxisAvailability(
    val x: Boolean = true,
    val y: Boolean = true,
    val z: Boolean = true,
    val rz: Boolean = true,
    val rx: Boolean = true,
    val ry: Boolean = true,
    val hatX: Boolean = true,
    val hatY: Boolean = true,
) {
    fun hasLeftStickPair(): Boolean = x && y
    fun hasHatPair(): Boolean = hatX && hatY
}

internal data class AndroidGamepadResolvedAxes(
    val leftX: Float,
    val leftY: Float,
    val rightX: Float,
    val rightY: Float,
    val leftSource: String,
    val rightSource: String,
    val hatUsedAsLeftStick: Boolean,
)

internal object AndroidGamepadAxisMapping {
    fun resolve(raw: AndroidGamepadRawAxes, available: AndroidGamepadAxisAvailability = AndroidGamepadAxisAvailability()): AndroidGamepadResolvedAxes {
        val rightUsesZRz = axisPairActive(raw.z, raw.rz) || !axisPairActive(raw.rx, raw.ry)
        val rightX = if (rightUsesZRz) raw.z else raw.rx
        val rightY = if (rightUsesZRz) raw.rz else raw.ry
        val rightSource = if (rightUsesZRz) "z/rz" else "rx/ry"

        val useHatForLeft =
            !available.hasLeftStickPair() &&
                available.hasHatPair() &&
                axisPairActive(raw.hatX, raw.hatY)
        val leftX = if (useHatForLeft) raw.hatX else raw.x
        val leftY = if (useHatForLeft) raw.hatY else raw.y
        return AndroidGamepadResolvedAxes(
            leftX = leftX,
            leftY = leftY,
            rightX = rightX,
            rightY = rightY,
            leftSource = if (useHatForLeft) "hat" else "x/y",
            rightSource = rightSource,
            hatUsedAsLeftStick = useHatForLeft,
        )
    }

    private fun axisPairActive(x: Float, y: Float): Boolean =
        abs(x) > AXIS_NOISE || abs(y) > AXIS_NOISE

    private const val AXIS_NOISE = 0.001f
}

internal data class GamepadRumbleCommand(
    val controllerId: Int,
    val weakMagnitude: Int,
    val strongMagnitude: Int,
)

internal object HapticsPacketParser {
    fun parse(bytes: ByteArray, controllerBase: Int = 6): GamepadRumbleCommand? {
        if (bytes.size < 2) return null
        val view = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        val firstWord = view.getShort(0).toInt() and 0xffff
        if (firstWord == LEGACY_HAPTIC_SUBMESSAGE_TYPE) {
            return parseLegacy(view, 2)
        }

        return when (firstWord and 0xff) {
            WRAPPER_SINGLE_EVENT -> parseSubMessage(view, 1, controllerBase)
            WRAPPER_BATCHED_EVENT,
            WRAPPER_LEGACY_INPUT,
            WRAPPER_TIMESTAMPED_SINGLE,
            WRAPPER_TIMESTAMPED_BATCHED,
            WRAPPER_RESERVED,
            -> null
            else -> parseLegacy(view, 0)
        }
    }

    private fun parseSubMessage(view: ByteBuffer, offset: Int, controllerBase: Int): GamepadRumbleCommand? {
        if (offset < 0 || offset + 4 > view.limit()) return null
        val type = view.getInt(offset)
        return when (type) {
            LEGACY_HAPTIC_SUBMESSAGE_TYPE -> parseLegacy(view, offset + 4)
            OC_HAPTIC_SUBMESSAGE_TYPE -> parseOc(view, offset + 4, controllerBase)
            else -> null
        }
    }

    private fun parseLegacy(view: ByteBuffer, offset: Int): GamepadRumbleCommand? {
        if (offset < 0 || offset + 10 > view.limit()) return null
        val kind = view.getShort(offset).toInt() and 0xffff
        if (kind != 1) return null
        val length = view.getShort(offset + 2).toInt() and 0xffff
        if (length < 6) return null
        return GamepadRumbleCommand(
            controllerId = view.getShort(offset + 4).toInt() and 0xffff,
            weakMagnitude = view.getShort(offset + 6).toInt() and 0xffff,
            strongMagnitude = view.getShort(offset + 8).toInt() and 0xffff,
        )
    }

    private fun parseOc(view: ByteBuffer, offset: Int, controllerBase: Int): GamepadRumbleCommand? {
        if (offset < 0 || offset + 9 > view.limit()) return null
        val controllerByte = view.get(offset).toInt() and 0xff
        if (controllerByte !in controllerBase until controllerBase + 4) return null
        val reportKind = view.get(offset + 3).toInt() and 0xff
        val flags = view.get(offset + 4).toInt() and 0xff
        if (reportKind != 5 || (flags and 0xfe) != 0) return null
        return GamepadRumbleCommand(
            controllerId = controllerByte - controllerBase,
            weakMagnitude = (view.get(offset + 7).toInt() and 0xff) shl 8,
            strongMagnitude = (view.get(offset + 8).toInt() and 0xff) shl 8,
        )
    }

    private const val LEGACY_HAPTIC_SUBMESSAGE_TYPE = 267
    private const val OC_HAPTIC_SUBMESSAGE_TYPE = 17
    private const val WRAPPER_BATCHED_EVENT = 32
    private const val WRAPPER_LEGACY_INPUT = 33
    private const val WRAPPER_SINGLE_EVENT = 34
    private const val WRAPPER_TIMESTAMPED_SINGLE = 35
    private const val WRAPPER_TIMESTAMPED_BATCHED = 36
    private const val WRAPPER_RESERVED = 255
}

internal object GamepadButtonMapping {
    const val DPAD_UP = 0x0001
    const val DPAD_DOWN = 0x0002
    const val DPAD_LEFT = 0x0004
    const val DPAD_RIGHT = 0x0008
    const val START = 0x0010
    const val BACK = 0x0020
    const val LEFT_THUMB = 0x0040
    const val RIGHT_THUMB = 0x0080
    const val LEFT_SHOULDER = 0x0100
    const val RIGHT_SHOULDER = 0x0200
    const val GUIDE = 0x0400
    const val A = 0x1000
    const val B = 0x2000
    const val X = 0x4000
    const val Y = 0x8000

    fun resolveKeyCode(keyCode: Int, scanCode: Int, controllerInputDevice: Boolean): Int {
        if (!controllerInputDevice || keyCode != KeyEvent.KEYCODE_UNKNOWN) return keyCode
        // Match Android's generic key layout when a device-specific layout omits the stick clicks.
        return when (scanCode) {
            317 -> KeyEvent.KEYCODE_BUTTON_THUMBL
            318 -> KeyEvent.KEYCODE_BUTTON_THUMBR
            else -> keyCode
        }
    }

    fun maskForKeyCode(keyCode: Int, controllerActivation: Boolean = false): Int? = when (keyCode) {
        KeyEvent.KEYCODE_MENU -> if (controllerActivation) START else null
        KeyEvent.KEYCODE_BACK -> if (controllerActivation) BACK else null
        KeyEvent.KEYCODE_DPAD_UP -> DPAD_UP
        KeyEvent.KEYCODE_DPAD_DOWN -> DPAD_DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> DPAD_LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> DPAD_RIGHT
        KeyEvent.KEYCODE_DPAD_CENTER,
        KeyEvent.KEYCODE_ENTER,
        KeyEvent.KEYCODE_NUMPAD_ENTER,
        -> if (controllerActivation) A else null
        KeyEvent.KEYCODE_BUTTON_START -> START
        KeyEvent.KEYCODE_BUTTON_SELECT -> BACK
        KeyEvent.KEYCODE_BUTTON_THUMBL -> LEFT_THUMB
        KeyEvent.KEYCODE_BUTTON_THUMBR -> RIGHT_THUMB
        KeyEvent.KEYCODE_BUTTON_L1 -> LEFT_SHOULDER
        KeyEvent.KEYCODE_BUTTON_R1 -> RIGHT_SHOULDER
        KeyEvent.KEYCODE_BUTTON_MODE -> GUIDE
        KeyEvent.KEYCODE_BUTTON_A -> A
        KeyEvent.KEYCODE_BUTTON_B -> B
        KeyEvent.KEYCODE_BUTTON_X -> X
        KeyEvent.KEYCODE_BUTTON_Y -> Y
        else -> null
    }

    fun isControllerButtonKeyCode(keyCode: Int): Boolean =
        keyCode == KeyEvent.KEYCODE_BUTTON_L2 ||
            keyCode == KeyEvent.KEYCODE_BUTTON_R2 ||
            keyCode in KeyEvent.KEYCODE_BUTTON_A..KeyEvent.KEYCODE_BUTTON_MODE
}

internal object SteamMenuChord {
    // Send only the Guide (Home) button. The GUIDE+A chord previously used caused unintended
    // A-button input during gameplay; a plain Guide press is sufficient to open Steam overlay.
    fun buttons(aPressed: Boolean): Int = GamepadButtonMapping.GUIDE
}

internal class SteamOverlayChordState {
    private var latched = false
    private var chordPressed = false

    fun update(rawButtons: Int): Boolean {
        val topButtons = rawButtons and TOP_BUTTONS
        val activated = !latched && topButtons == TOP_BUTTONS
        if (activated) {
            latched = true
            chordPressed = true
        } else if (latched && topButtons == 0) {
            latched = false
            chordPressed = false
        }
        return activated
    }

    fun effectiveButtons(rawButtons: Int): Int {
        val withoutTopButtons = if (latched) rawButtons and TOP_BUTTONS.inv() else rawButtons
        return if (chordPressed) withoutTopButtons or SteamMenuChord.buttons(aPressed = true) else withoutTopButtons
    }

    fun releaseChord(): Boolean {
        if (!chordPressed) return false
        chordPressed = false
        return true
    }

    fun reset() {
        latched = false
        chordPressed = false
    }

    private companion object {
        const val TOP_BUTTONS = 0x0030
    }
}
