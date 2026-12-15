package com.opencloudgaming.opennow

import java.nio.ByteBuffer
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class GfnDlssStatsTest {
    private val gameplay = """
        {"fgOverrideActive":true,"srOverrideActive":true,"rrOverrideActive":false,
         "fgCurrentMultiplier":2,"overrides":{"fgMode":1,"fgModel":2,"fgMultiplier":4,
         "srMode":2,"srModel":12,"srScale":58,"rrModel":7}}
    """.trimIndent()

    private fun custom(data: String) = buildJsonObject {
        put("messageType", "DlssState")
        put("data", data)
    }.toString()

    private fun control(data: String) = buildJsonObject { put("customMessage", custom(data)) }.toString()

    @Test
    fun readsNestedControlMessageWithoutConsumingDirectBufferAndUsesCurrentMultiplier() {
        val stats = GfnDlssStats()
        assertNull(stats.latest)
        val bytes = control(gameplay).encodeToByteArray()
        val buffer = ByteBuffer.allocateDirect(bytes.size + 8)
        buffer.position(4)
        buffer.put(bytes)
        buffer.flip()
        buffer.position(4)
        stats.receive(buffer)
        assertEquals(4, buffer.position())
        val report = checkNotNull(stats.latest)
        assertTrue(report.frameGenerationActive)
        assertEquals(2, report.currentMultiplier)
        assertTrue(report.superResolutionActive)
        assertEquals(12, report.srModel)
        assertEquals(58, report.srScale)
        assertFalse(report.rayReconstructionActive)
    }

    @Test
    fun subsequentReportsReplaceTheWholeSnapshotAndANewChannelStartsUnknown() {
        val stats = GfnDlssStats()
        stats.receive(custom(gameplay))
        stats.receive(control(gameplay.replace("Multiplier\":2", "Multiplier\":3")))
        assertEquals(3, stats.latest?.currentMultiplier)
        stats.receive(control("""{"fgOverrideActive":false,"srOverrideActive":false,"rrOverrideActive":false,
            "fgCurrentMultiplier":0,"overrides":{}}"""))
        val menu = checkNotNull(stats.latest)
        assertFalse(menu.frameGenerationActive)
        assertFalse(menu.superResolutionActive)
        assertNull(menu.srModel)
        stats.clear()
        assertNull(stats.latest)
        val replacement = GfnDlssStats()
        stats.receive(control(gameplay))
        assertNull(replacement.latest)
    }

    @Test
    fun unrelatedPartialOrOversizedMessagesCannotOverwriteLiveStats() {
        val stats = GfnDlssStats()
        stats.receive(control(gameplay))
        val first = checkNotNull(stats.latest)
        listOf(
            """{"customMessage":"DlssState"}""",
            control("{"),
            control(gameplay.replace("true", "\"true\"")),
            control(gameplay.replace("fgCurrentMultiplier", "fgMultiplier")),
            control(gameplay.replace("overrides", "requested")),
            control(gameplay).replace("DlssState", "ActionZones"),
            control(gameplay).padEnd(20_000),
        ).forEach {
            stats.receive(it)
            assertSame(first, stats.latest)
        }
    }

    @Test
    fun existingSettingsKeepDlssMetricsOffAndSelectionsPersistIndependently() {
        val old = OpenNowJson.decodeFromString<AppSettings>("""{"streamStatsMetrics":{"fps":false}}""")
        assertFalse(old.streamStatsMetrics.hasDlss)
        val items = listOf(
            StreamStatusItem.DlssFrameGeneration,
            StreamStatusItem.DlssSuperResolution,
            StreamStatusItem.DlssRayReconstruction,
        )
        for (item in items) {
            val changed = item.setEnabled(old, true)
            val saved = OpenNowJson.encodeToString(AppSettings.serializer(), changed)
            val restored = OpenNowJson.decodeFromString<AppSettings>(saved).normalizedForAndroid()
            assertEquals(listOf(item), items.filter { it.enabledIn(restored) })
            assertEquals(old.streamStatsMetrics.enabledCount() + 1, restored.streamStatsMetrics.enabledCount())
            assertEquals(old.streamStatsMetrics, item.setEnabled(restored, false).streamStatsMetrics)
        }
    }
}
