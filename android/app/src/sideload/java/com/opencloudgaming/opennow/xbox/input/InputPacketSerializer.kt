package com.opencloudgaming.opennow.xbox.input

import com.opencloudgaming.opennow.InputEncoder
import com.opencloudgaming.opennow.TOUCH_COORDINATE_MAX
import com.opencloudgaming.opennow.TouchPhase
import com.opencloudgaming.opennow.TouchRecord
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.roundToInt

/**
 * Pure-Kotlin serializer for Xbox Cloud Gaming's little-endian binary WebRTC `input` DataChannel.
 * Matches the wire format verified against xbox-xcloud-player (`src/channel/input/packet.ts`).
 */
data class GamepadFrame(
    val gamepadIndex: Int = 0,
    val nexus: Boolean = false,
    val menu: Boolean = false,
    val view: Boolean = false,
    val a: Boolean = false,
    val b: Boolean = false,
    val x: Boolean = false,
    val y: Boolean = false,
    val dpadUp: Boolean = false,
    val dpadDown: Boolean = false,
    val dpadLeft: Boolean = false,
    val dpadRight: Boolean = false,
    val leftShoulder: Boolean = false,
    val rightShoulder: Boolean = false,
    val leftThumb: Boolean = false,
    val rightThumb: Boolean = false,
    val leftThumbX: Float = 0f,   // -1.0 .. 1.0
    val leftThumbY: Float = 0f,   // -1.0 .. 1.0 (Android: down=+1, inverted to xCloud up=+1)
    val rightThumbX: Float = 0f,  // -1.0 .. 1.0
    val rightThumbY: Float = 0f,  // -1.0 .. 1.0 (Android: down=+1, inverted to xCloud up=+1)
    val leftTrigger: Float = 0f,  // 0.0 .. 1.0
    val rightTrigger: Float = 0f, // 0.0 .. 1.0
)

data class VibrationFrame(
    val gamepadIndex: Int,
    val leftMotorPercent: Int,         // 0..100 (strong / low-freq motor)
    val rightMotorPercent: Int,        // 0..100 (weak / high-freq motor)
    val leftTriggerMotorPercent: Int,  // 0..100
    val rightTriggerMotorPercent: Int, // 0..100
    val durationMs: Int,
    val delayMs: Int,
    val repeat: Int,
)

object InputPacketSerializer {
    const val REPORT_NONE = 0
    const val REPORT_METADATA = 1
    const val REPORT_GAMEPAD = 2
    const val REPORT_POINTER = 4
    const val REPORT_KEYBOARD = 64
    const val REPORT_CLIENT_METADATA = 8
    const val REPORT_SERVER_METADATA = 16
    const val REPORT_VIBRATION = 128

    const val BTN_NEXUS = 2
    const val BTN_MENU = 4
    const val BTN_VIEW = 8
    const val BTN_A = 16
    const val BTN_B = 32
    const val BTN_X = 64
    const val BTN_Y = 128
    const val BTN_DPAD_UP = 256
    const val BTN_DPAD_DOWN = 512
    const val BTN_DPAD_LEFT = 1024
    const val BTN_DPAD_RIGHT = 2048
    const val BTN_LEFT_SHOULDER = 4096
    const val BTN_RIGHT_SHOULDER = 8192
    const val BTN_LEFT_THUMB = 16384
    const val BTN_RIGHT_THUMB = 32768

    // v8 outbound packets share a 14-byte header. The server only sends the report mask.
    private fun packet(type: Int, sequence: Int, timestampMs: Double, payloadBytes: Int): ByteBuffer =
        ByteBuffer.allocate(14 + payloadBytes).order(ByteOrder.LITTLE_ENDIAN)
            .putShort(type.toShort()).putInt(sequence).putDouble(timestampMs)

    internal fun parseServerDimensions(bytes: ByteArray): Pair<Int, Int>? {
        if (bytes.size < 10 || bytes[0].toInt() and REPORT_SERVER_METADATA == 0) return null
        val buf = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        val height = buf.getInt(2)
        val width = buf.getInt(6)
        if (width !in 1..65535 || height !in 1..65535) return null
        return width to height
    }

    internal fun buildPointerPacket(
        sequence: Int, timestampMs: Double, records: List<TouchRecord>, width: Int, height: Int,
        contacts: Array<TouchRecord?>? = null,
    ): ByteArray {
        val buf = packet(REPORT_POINTER, sequence, timestampMs, 2 + records.size * 20)
        buf.put(1) // one simultaneous sample
        buf.put(records.size.toByte())
        fun pixel(value: Int, size: Int) =
            (value * (size.toFloat() / TOUCH_COORDINATE_MAX)).roundToInt().coerceIn(0, size - 1)
        for (event in records) {
            // System cancellation has no position. Avoid dragging the finger to (0, 0) on release.
            val record = if (event.phase == TouchPhase.CANCEL) contacts?.get(event.slot) ?: event else event
            val action = when (event.phase) {
                TouchPhase.DOWN -> 1
                TouchPhase.MOVE -> 3
                else -> 2 // Xbox has no separate cancel. Always release the contact.
            }
            contacts?.set(event.slot, if (action == 2) null else record)
            buf.putShort((record.radiusY * 2).coerceIn(1, 65535).toShort())
            buf.putShort((record.radiusX * 2).coerceIn(1, 65535).toShort())
            buf.put(if (action == 2) 0 else 127) // default pointer pressure
            buf.putShort(0) // twist
            buf.putInt(record.slot + 1)
            buf.putInt(pixel(record.x, width))
            buf.putInt(pixel(record.y, height))
            buf.put(action.toByte())
        }
        return buf.array()
    }

    internal fun buildKeyboardPacket(
        sequence: Int, timestampMs: Double, keys: List<InputEncoder.TextKeySpec>,
    ): ByteArray {
        val count = 2 * (keys.size + keys.count { it.shift })
        require(count in 1..255)
        val buf = packet(REPORT_KEYBOARD, sequence, timestampMs, 1 + count * 3)
        buf.put(count.toByte())
        fun key(code: Int, pressed: Boolean) {
            buf.put(2) // VKey
            buf.put(if (pressed) 1 else 0)
            buf.put(code.toByte())
        }
        for (spec in keys) {
            if (spec.shift) key(0xa0, true)
            key(spec.keycode, true)
            key(spec.keycode, false)
            if (spec.shift) key(0xa0, false)
        }
        return buf.array()
    }

    /**
     * 15-byte ClientMetadata packet sent once when the `input` DataChannel opens.
     */
    fun buildClientMetadataPacket(
        sequence: Int,
        timestampMs: Double,
        maxTouchpoints: Int = 0,
    ): ByteArray {
        val buf = packet(REPORT_CLIENT_METADATA, sequence, timestampMs, 1)
        buf.put(maxTouchpoints.toByte())
        return buf.array()
    }

    /**
     * 38-byte single-gamepad input packet (14B header + 1B count + 23B gamepad frame).
     */
    fun buildGamepadPacket(
        sequence: Int,
        timestampMs: Double,
        frame: GamepadFrame,
    ): ByteArray {
        val buf = packet(REPORT_GAMEPAD, sequence, timestampMs, 1 + 23)

        // 1-byte gamepad frame count
        buf.put(1.toByte())

        // 23-byte gamepad frame
        buf.put(frame.gamepadIndex.toByte())
        buf.putShort(encodeButtons(frame).toShort())
        buf.putShort(normalizeAxis(frame.leftThumbX))
        buf.putShort(normalizeAxis(-frame.leftThumbY))
        buf.putShort(normalizeAxis(frame.rightThumbX))
        buf.putShort(normalizeAxis(-frame.rightThumbY))
        buf.putShort(normalizeTrigger(frame.leftTrigger))
        buf.putShort(normalizeTrigger(frame.rightTrigger))
        buf.putInt(1) // PhysicalPhysicality (LE)
        // VirtualPhysicality is written big-endian in xbox-xcloud-player (`setUint32(offset+18, 1, false)`)
        buf.order(ByteOrder.BIG_ENDIAN)
        buf.putInt(1)
        return buf.array()
    }

    fun encodeButtons(f: GamepadFrame): Int {
        var mask = 0
        if (f.nexus) mask = mask or BTN_NEXUS
        if (f.menu) mask = mask or BTN_MENU
        if (f.view) mask = mask or BTN_VIEW
        if (f.a) mask = mask or BTN_A
        if (f.b) mask = mask or BTN_B
        if (f.x) mask = mask or BTN_X
        if (f.y) mask = mask or BTN_Y
        if (f.dpadUp) mask = mask or BTN_DPAD_UP
        if (f.dpadDown) mask = mask or BTN_DPAD_DOWN
        if (f.dpadLeft) mask = mask or BTN_DPAD_LEFT
        if (f.dpadRight) mask = mask or BTN_DPAD_RIGHT
        if (f.leftShoulder) mask = mask or BTN_LEFT_SHOULDER
        if (f.rightShoulder) mask = mask or BTN_RIGHT_SHOULDER
        if (f.leftThumb) mask = mask or BTN_LEFT_THUMB
        if (f.rightThumb) mask = mask or BTN_RIGHT_THUMB
        return mask
    }

    fun normalizeAxis(value: Float): Short {
        val clamped = value.coerceIn(-1f, 1f)
        return (clamped * 32767f).roundToInt().coerceIn(-32767, 32767).toShort()
    }

    fun normalizeTrigger(value: Float): Short {
        val clamped = value.coerceIn(0f, 1f)
        return (clamped * 65535f).roundToInt().coerceIn(0, 65535).toShort()
    }

    /**
     * Parses a server-to-client Vibration report (reportType == 128, >= 13 bytes) from the `input` DataChannel.
     */
    fun parseVibrationPacket(bytes: ByteArray): VibrationFrame? {
        if (bytes.size < 13) return null
        val reportType = bytes[0].toInt() and 0xFF
        if (reportType != REPORT_VIBRATION) return null
        val buf = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        return VibrationFrame(
            gamepadIndex = buf.get(3).toInt() and 0xFF,
            leftMotorPercent = (buf.get(4).toInt() and 0xFF).coerceIn(0, 100),
            rightMotorPercent = (buf.get(5).toInt() and 0xFF).coerceIn(0, 100),
            leftTriggerMotorPercent = (buf.get(6).toInt() and 0xFF).coerceIn(0, 100),
            rightTriggerMotorPercent = (buf.get(7).toInt() and 0xFF).coerceIn(0, 100),
            durationMs = buf.getShort(8).toInt() and 0xFFFF,
            delayMs = buf.getShort(10).toInt() and 0xFFFF,
            repeat = buf.get(12).toInt() and 0xFF,
        )
    }
}
