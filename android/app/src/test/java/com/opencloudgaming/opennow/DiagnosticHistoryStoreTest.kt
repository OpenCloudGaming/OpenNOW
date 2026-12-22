package com.opencloudgaming.opennow

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.nio.file.Files
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Test

class DiagnosticHistoryStoreTest {
    @Test
    fun latestPartnerFailureSurvivesAnImmediateRestartWithinItsByteBudget() {
        val directory = Files.createTempDirectory("partner-history").toFile()
        try {
            val writer = DiagnosticHistoryStore(directory)
            writer.beginAppRun()
            writer.savePartnerFailure(100L, "obsolete")
            writer.savePartnerFailure(200L, "[XBOX] failed step=xsts http=401")
            val next = DiagnosticHistoryStore(directory)
            next.beginAppRun()
            assertEquals(PreviousDiagnosticSnapshot(200L, "[XBOX] failed step=xsts http=401"), next.lastPartnerFailure())
            assertTrue(directory.walk().filter { it.isFile }.sumOf { it.length() } <= DIAGNOSTIC_PARTNER_FAILURE_BYTES)
        } finally {
            directory.deleteRecursively()
        }
    }


    @Test
    fun nextProcessRetainsLatestCompleteStreamCheckpointAfterInterruptedWrite() {
        val directory = Files.createTempDirectory("stream-checkpoint").toFile()
        try {
            val writer = StreamDiagnosticCheckpointStore(directory)
            writer.save(1_000, 5_000, "MediaCodec recovering")
            writer.save(3_000, 7_000, "MediaCodec failed account=private-account")
            writer.save(5_000, 9_000, "MediaCodec failed account=private-account")
            File(directory, "current-stream-checkpoint.stage").writeText("interrupted next write")

            val next = StreamDiagnosticCheckpointStore(directory)
            next.beginAppRun()
            val checkpoint = next.previousCheckpoint().orEmpty()
            assertTrue(checkpoint.contains("uptimeMs=7000"))
            assertTrue(checkpoint.contains("MediaCodec failed account=[redacted]"))
            assertFalse(checkpoint.contains("private-account"))
            assertFalse(checkpoint.contains("interrupted"))
            next.beginAppRun()
            assertEquals(checkpoint, next.previousCheckpoint())

            next.save(6_000, 10_000, "a later process")
            next.beginAppRun()
            assertTrue(next.previousCheckpoint().orEmpty().contains("a later process"))
        } finally {
            directory.deleteRecursively()
        }
    }

    @Test
    fun lastMeasuredStreamSurvivesNewSnapshotsAndAppRuns() {
        val directory = Files.createTempDirectory("diagnostic-last-stream").toFile()
        val store = DiagnosticHistoryStore(directory) { 2000L }
        val stream = buildJsonObject {
            put("game", "Previous game")
            put("totalSamples", 3)
        }

        store.beginAppRun()
        store.saveLastStream(1000L, stream)
        store.saveCurrent("new launch stayed in queue")
        store.beginAppRun()

        assertEquals("Previous game", store.lastStreamSnapshot()?.get("game")?.jsonPrimitive?.content)
        assertEquals(stream, DiagnosticHistoryStore(directory).lastStreamSnapshot())
        store.saveLastStream(900L, buildJsonObject { put("game", "stale write") })
        assertEquals(stream, store.lastStreamSnapshot())
    }

    @Test
    fun currentProcessSnapshotBecomesPreviousOnNextAppRun() {
        val directory = Files.createTempDirectory("diagnostic-history").toFile()
        val store = DiagnosticHistoryStore(directory) { 1234L }

        store.beginAppRun()
        assertNull(store.previousSnapshot())
        store.saveCurrent("OpenNOW Android diagnostics\nevent.1 stream failed")
        store.beginAppRun()

        assertEquals(
            PreviousDiagnosticSnapshot(
                capturedAtEpochMs = 1234L,
                text = "OpenNOW Android diagnostics\nevent.1 stream failed",
            ),
            store.previousSnapshot(),
        )
    }

    @Test
    fun launchWithoutANewCurrentSnapshotPreservesPreviousEvidence() {
        val directory = Files.createTempDirectory("diagnostic-history").toFile()
        var now = 1L
        val store = DiagnosticHistoryStore(directory) { now }
        store.saveCurrent("first run")
        store.beginAppRun()
        assertEquals("first run", store.previousSnapshot()?.text)

        now = 2L
        store.beginAppRun()

        assertEquals(1L, store.previousSnapshot()?.capturedAtEpochMs)
        assertEquals("first run", store.previousSnapshot()?.text)
    }

    @Test
    fun latestSnapshotFromTheRunReplacesEarlierSnapshots() {
        val directory = Files.createTempDirectory("diagnostic-history").toFile()
        var now = 10L
        val store = DiagnosticHistoryStore(directory) { now }
        store.saveCurrent("early")
        now = 20L
        store.saveCurrent("latest")

        store.beginAppRun()

        assertEquals(20L, store.previousSnapshot()?.capturedAtEpochMs)
        assertEquals("latest", store.previousSnapshot()?.text)
    }

    @Test
    fun corruptCurrentSnapshotDoesNotEraseTheLastReadableRun() {
        val directory = Files.createTempDirectory("diagnostic-history").toFile()
        val store = DiagnosticHistoryStore(directory) { 10L }
        store.saveCurrent("readable previous run")
        store.beginAppRun()
        File(directory, "diagnostic-history/current.txt.gz").writeText("not gzip")

        store.beginAppRun()

        assertEquals("readable previous run", store.previousSnapshot()?.text)
    }

    @Test
    fun boundedSnapshotKeepsBothTheHeaderAndLatestEvidence() {
        val original = "header-" + "x".repeat(500) + "-latest"

        val bounded = boundDiagnosticSnapshot(original, maxBytes = 256)

        assertTrue(bounded.startsWith("header-"))
        assertTrue(bounded.endsWith("-latest"))
        assertTrue(bounded.contains("persisted diagnostic snapshot truncated"))
        assertTrue(bounded.length <= 256)
    }

    @Test
    fun persistenceLimitNeverCutsThroughParserJsonOrChangesApiIndexes() {
        val original = "Header\n<parser>\n" +
            """{"schemaVersion":2,"api":[{"statusCode":500,"response":{"detail":"${"x".repeat(10_000)}"}}]}""" + "\n</parser>"
        val bounded = boundDiagnosticSnapshot(original, 2048)
        val parser = OpenNowJson.parseToJsonElement(bounded.substringAfter("<parser>\n").substringBefore("\n</parser>"))
        val data = parser as kotlinx.serialization.json.JsonObject
        val api = data.getValue("api") as kotlinx.serialization.json.JsonArray
        assertTrue(api[0].toString().contains("500"))
        assertTrue(api[0].toString().contains("persisted_snapshot_limit"))
        assertTrue(bounded.length <= 2048)
    }

    @Test
    fun budgetIncludesAllStagingFilesAndBothExportRuns() {
        assertTrue(DIAGNOSTIC_DISK_MAX_BYTES < DIAGNOSTIC_LOG_LIMIT_BYTES)
        val current = "界".repeat(DIAGNOSTIC_CURRENT_EXPORT_BYTES / 3)
        val checkpoint = "🔥".repeat(DIAGNOSTIC_CHECKPOINT_BYTES / 4)
        val previous = "界".repeat(DIAGNOSTIC_HISTORY_TEXT_BYTES / 3)

        val export = assembleDiagnosticExport(current, checkpoint, PreviousDiagnosticSnapshot(42L, previous))

        assertTrue(export.toByteArray(Charsets.UTF_8).size < 10_000_000)
        assertTrue(export.contains(checkpoint))
        assertTrue(export.contains(previous))
    }

    @Test
    fun writeLimitRejectsOverflowBeforeWritingAndKeepsTheStageWithinBudget() {
        val bytes = ByteArrayOutputStream()
        val staged = DiagnosticFileOutput(bytes, 8)
        staged.write(ByteArray(7))
        assertThrows(IOException::class.java) { staged.write(ByteArray(2)) }
        assertEquals(7, bytes.size())
        staged.write(0)
        assertThrows(IOException::class.java) { staged.write(0) }
        assertEquals(8, bytes.size())
    }

    @Test
    fun startupDiscardsOversizedLegacyBodiesAndStagingWithoutReplacingPreviousEvidence() {
        val directory = Files.createTempDirectory("diagnostic-legacy").toFile()
        try {
            val store = DiagnosticHistoryStore(directory) { 1234L }
            store.saveCurrent("previous evidence")
            store.beginAppRun()
            val history = directory.resolve("diagnostic-history")
            val tooLarge = history.resolve("current.txt.gz")
            tooLarge.writeBytes(ByteArray(DIAGNOSTIC_HISTORY_FILE_BYTES + 1))
            val interrupted = history.resolve("last-stream.json.gz.stage")
            interrupted.writeText("interrupted")

            store.beginAppRun()

            assertFalse(tooLarge.exists())
            assertFalse(interrupted.exists())
            assertEquals("previous evidence", store.previousSnapshot()?.text)
        } finally {
            directory.deleteRecursively()
        }
    }

    @Test
    fun byteLimitCompactsMultibyteBodiesWhileKeepingFailureEvidenceAndJson() {
        val original = "Header\n<parser>\n" +
            """{"schemaVersion":2,"stream":{"state":"failed"},"api":[{"statusCode":200,"response":"${"界".repeat(800)}"},{"statusCode":500,"response":{"requestStatus":{"statusCode":89,"statusDescription":"STORAGE UNAVAILABLE"},"body":"${"界".repeat(800)}"}}]}""" +
            "\n</parser>"

        val bounded = boundDiagnosticSnapshot(original, 1_800)
        val parser = OpenNowJson.parseToJsonElement(bounded.substringAfter("<parser>\n").substringBefore("\n</parser>"))

        assertTrue(original.length < 2_000)
        assertTrue(bounded.toByteArray(Charsets.UTF_8).size <= 1_800)
        assertTrue(parser.toString().contains("STORAGE UNAVAILABLE"))
        assertTrue(parser.toString().contains("persisted_snapshot_limit"))
        assertTrue(parser.toString().contains("byteLimit"))
        assertTrue(parser.toString().contains("failed"))
    }

    @Test
    fun exportedLogLabelsPreviousRunWithoutChangingCurrentSection() {
        val current = "OpenNOW Android diagnostics\nstreamStatus=idle"
        val merged = appendPreviousDiagnosticSnapshot(
            current = current,
            previous = PreviousDiagnosticSnapshot(42L, "OpenNOW Android diagnostics\nstreamStatus=streaming"),
        )

        assertTrue(merged.startsWith(current))
        assertTrue(merged.contains("previousAppRun.capturedAtEpochMs=42"))
        assertTrue(merged.contains("----- BEGIN PREVIOUS APP RUN -----"))
        assertTrue(merged.contains("streamStatus=streaming"))
        assertFalse(appendPreviousDiagnosticSnapshot(current, null).contains("previousAppRun"))
    }
}
