package com.opencloudgaming.opennow.xbox.input

import org.junit.Assert.assertEquals
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

class InputPacketSerializerTest {

    @Test
    fun clientMetadataPacketHasExact15ByteWireFormat() {
        val bytes = InputPacketSerializer.buildClientMetadataPacket(
            sequence = 7,
            timestampMs = 1234.5,
            maxTouchpoints = 0,
        )
        assertEquals(15, bytes.size)
        val buf = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(InputPacketSerializer.REPORT_CLIENT_METADATA.toShort(), buf.getShort(0))
        assertEquals(7, buf.getInt(2))
        assertEquals(1234.5, buf.getDouble(6), 0.0001)
        assertEquals(0.toByte(), buf.get(14))
    }

    @Test
    fun gamepadPacketEncodesButtonsInvertedYAndTriggers() {
        val frame = GamepadFrame(
            gamepadIndex = 0,
            a = true,
            dpadUp = true,
            rightShoulder = true,
            leftThumbX = 1.0f,
            leftThumbY = 1.0f, // Android down=+1 -> xCloud -32767
            rightThumbX = -0.5f,
            rightThumbY = -1.0f, // Android up=-1 -> xCloud +32767
            leftTrigger = 1.0f,
            rightTrigger = 0.5f,
        )
        val bytes = InputPacketSerializer.buildGamepadPacket(
            sequence = 42,
            timestampMs = 999.25,
            frame = frame,
        )
        assertEquals(38, bytes.size)
        val buf = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(InputPacketSerializer.REPORT_GAMEPAD.toShort(), buf.getShort(0))
        assertEquals(42, buf.getInt(2))
        assertEquals(999.25, buf.getDouble(6), 0.0001)
        assertEquals(1.toByte(), buf.get(14)) // count
        assertEquals(0.toByte(), buf.get(15)) // gamepadIndex

        val expectedMask = InputPacketSerializer.BTN_A or
            InputPacketSerializer.BTN_DPAD_UP or
            InputPacketSerializer.BTN_RIGHT_SHOULDER
        assertEquals(expectedMask, buf.getShort(16).toInt() and 0xFFFF)

        assertEquals(32767.toShort(), buf.getShort(18))  // LX
        assertEquals((-32767).toShort(), buf.getShort(20)) // -LY
        assertEquals((-16383).toShort(), buf.getShort(22)) // RX (-0.5 * 32767 = -16383.5 -> -16383)
        assertEquals(32767.toShort(), buf.getShort(24))  // -RY
        assertEquals(65535, buf.getShort(26).toInt() and 0xFFFF) // LT
        assertEquals(32768, buf.getShort(28).toInt() and 0xFFFF) // RT
        assertEquals(1, buf.getInt(30)) // PhysicalPhysicality (LE)
        assertEquals(1, ByteBuffer.wrap(bytes, 34, 4).order(ByteOrder.BIG_ENDIAN).int) // VirtualPhysicality (BE)
    }

    @Test
    fun vibrationPacketParsesFourMotorsAndDuration() {
        val raw = ByteBuffer.allocate(13).order(ByteOrder.LITTLE_ENDIAN)
            .put(InputPacketSerializer.REPORT_VIBRATION.toByte()) // 0: reportType
            .put(0.toByte())                                      // 1: reserved
            .put(0.toByte())                                      // 2: rumbleType
            .put(0.toByte())                                      // 3: gamepadIndex
            .put(80.toByte())                                     // 4: leftMotor%
            .put(45.toByte())                                     // 5: rightMotor%
            .put(20.toByte())                                     // 6: leftTrigger%
            .put(10.toByte())                                     // 7: rightTrigger%
            .putShort(250.toShort())                              // 8..9: durationMs
            .putShort(0.toShort())                                // 10..11: delayMs
            .put(1.toByte())                                      // 12: repeat
            .array()

        val vib = InputPacketSerializer.parseVibrationPacket(raw)!!
        assertEquals(0, vib.gamepadIndex)
        assertEquals(80, vib.leftMotorPercent)
        assertEquals(45, vib.rightMotorPercent)
        assertEquals(20, vib.leftTriggerMotorPercent)
        assertEquals(10, vib.rightTriggerMotorPercent)
        assertEquals(250, vib.durationMs)
        assertEquals(0, vib.delayMs)
        assertEquals(1, vib.repeat)
    }
}
