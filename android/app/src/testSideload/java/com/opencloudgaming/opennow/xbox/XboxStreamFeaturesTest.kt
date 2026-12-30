package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.*
import com.opencloudgaming.opennow.xbox.api.*
import com.opencloudgaming.opennow.xbox.input.InputPacketSerializer
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

class XboxStreamFeaturesTest {
    @Test fun accountAndWebInputTypesAreDistinctFromControllerOverlays() {
        val account = XCloudApiClient().extractTitleEntries(JSONObject("""{"results":[
            {"titleId":"direct","details":{"productId":"A","supportedInputTypes":["Controller","NativeTouch"]}},
            {"titleId":"legacy","details":{"productId":"B","nativeTouch":true}},
            {"titleId":"overlay","details":{"productId":"C","supportedInputTypes":["GenericTouch",
                "CustomTouchOverlay","NativeTouchOrCustomTouchOverlay"]}}
        ]}"""))
        val games = mergeXboxTitles(xboxAccountTitles(account, emptyList()), emptySet(), emptyMap())
            .associate { it.productId to it.asGame() }
        assertTrue(catalogClaimsTouchSupport(games.getValue("A")))
        assertTrue(catalogClaimsTouchSupport(games.getValue("B")))
        assertFalse(catalogClaimsTouchSupport(games.getValue("C")))
        val web = xboxWebInputTypes(JSONObject("""{
            "XGPUWEB":{"SupportedInputTypes":["controller","nativetouch","generictouch","mkb"]},
            "TAKEHOMEWEB":{"SupportedInputTypes":["NativeTouch"]}}"""))
        assertEquals(setOf("nativetouch", "mkb"), web)
        val game = CloudTitle("FORTNITE", "BT5P2X999VH2", "Fortnite", inputTypes = web).asGame()
        assertTrue(catalogClaimsTouchSupport(game))
        assertTrue("MKB" in game.variants.single().supportedControls)
    }

    @Test fun serverTimeIsMonotonicAndPausedUpdatesDoNotRunDown() {
        val time = XboxPlaytime.parse("""{"SecondsLeft":602,"IsTimerActive":true,"NotificationType":5}""", 2000)!!
        assertEquals(602, time.remaining(1000))
        assertEquals(600, time.remaining(4999))
        assertEquals(0, time.remaining(700000))
        val paused = XboxPlaytime.parse("""{"SecondsLeft":355,"IsTimerActive":false}""", 5000)!!
        assertEquals(355, paused.remaining(700000))
        for (bad in listOf("{}", "[", """{"SecondsLeft":60}""", """{"SecondsLeft":-2,"IsTimerActive":true}""")) {
            assertNull(XboxPlaytime.parse(bad, 0))
        }
    }

    @Test fun warningThresholdsSurviveLateReportsSkippedTicksAndCorrections() {
        val warnings = XboxWarningTracker()
        val samples = listOf(1900, 1800, 1799, 600, 601, 599, 300, 179, 60, 0)
        assertEquals(listOf(1800, 600, 300, 179, 60), samples.filter(warnings::shouldWarn))
        val late = XboxWarningTracker()
        assertTrue(late.shouldWarn(55))
        assertFalse(late.shouldWarn(54))
        assertFalse(XboxWarningTracker().shouldWarn(0))
    }

    @Test fun serverMetadataAndSimultaneousContactsUseV8WireOrder() {
        val meta = ByteBuffer.allocate(10).order(ByteOrder.LITTLE_ENDIAN)
            .putShort(16).putInt(720).putInt(1280).array()
        assertEquals(1280 to 720, InputPacketSerializer.parseServerDimensions(meta))
        assertNull(InputPacketSerializer.parseServerDimensions(meta.copyOf(9)))
        val records = listOf(
            TouchRecord(2, TouchPhase.DOWN, 32768, 16384, 4, 6),
            TouchRecord(0, TouchPhase.MOVE, 65535, 0),
        )
        val contacts = arrayOfNulls<TouchRecord>(MAX_CONCURRENT_TOUCHES)
        val buf = ByteBuffer.wrap(InputPacketSerializer.buildPointerPacket(17, 20.5, records, 1280, 720, contacts))
            .order(ByteOrder.LITTLE_ENDIAN)
        assertEquals(56, buf.capacity())
        assertEquals(4, buf.short.toInt())
        assertEquals(17, buf.int)
        assertEquals(20.5, buf.double, 0.0)
        assertEquals(1, buf.get().toInt())
        assertEquals(2, buf.get().toInt())
        assertEquals(12, buf.short.toInt())
        assertEquals(8, buf.short.toInt())
        assertEquals(3, buf.getInt(23))
        assertEquals(640, buf.getInt(27))
        assertEquals(180, buf.getInt(31))
        assertEquals(1, buf.get(35).toInt())
        assertEquals(1, buf.getInt(43))
        assertEquals(1279, buf.getInt(47))
        assertEquals(3, buf.get(55).toInt())
        val cancel = InputPacketSerializer.buildPointerPacket(18, 21.0,
            listOf(TouchRecord(2, TouchPhase.CANCEL, 0, 0)), 1280, 720, contacts)
        assertEquals(640, ByteBuffer.wrap(cancel).order(ByteOrder.LITTLE_ENDIAN).getInt(27))
        assertNull(contacts[2])
        for (phase in listOf(TouchPhase.CANCEL, TouchPhase.UP)) {
            val release = InputPacketSerializer.buildPointerPacket(18, 21.0, listOf(records.first().copy(phase = phase)), 1280, 720)
            assertEquals(0, release[20].toInt())
            assertEquals(2, release.last().toInt())
        }
    }

    @Test fun fillUsesHiddenImageEdgesAndKeepsTheCenterFixed() {
        val video = StreamVideoBounds(0f, 0f, 200f, 90f)
        val crop = xboxCropBounds(video, 160 to 90)
        assertEquals(StreamVideoBounds(0f, -11.25f, 200f, 112.5f), crop)
        assertEquals(StreamPoint(80f, 45f), crop.streamPoint(100f, 45f, 160, 90))
        assertEquals(StreamPoint(80f, 9f), crop.streamPoint(100f, 0f, 160, 90))
    }

    @Test fun keyboardUsesBalancedVirtualKeysAndRejectsUnsupportedPastesAtomically() {
        val keys = xboxKeyboardKeys("A")!!
        val packet = InputPacketSerializer.buildKeyboardPacket(2, 100.0, keys)
        assertEquals(64, packet.first().toInt())
        assertArrayEquals(byteArrayOf(
            6, 2, 1, 0xa0.toByte(), 2, 1, 65, 2, 0, 65, 2, 0, 0xa0.toByte(), 2, 1, 13, 2, 0, 13,
        ), packet.copyOfRange(14, packet.size))
        assertNull(xboxKeyboardKeys("ok🎮"))
        assertNull(xboxKeyboardKeys("submit\nagain"))
        assertNull(xboxKeyboardKeys("a".repeat(257)))
        assertEquals(13, xboxKeyboardKeys("")!!.single().keycode)
    }
}
