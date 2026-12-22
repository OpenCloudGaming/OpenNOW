package com.opencloudgaming.opennow

import kotlinx.serialization.json.*
import java.io.File
import java.io.OutputStream
import java.io.OutputStreamWriter
import java.util.zip.Deflater
import java.util.zip.GZIPInputStream
import java.util.zip.GZIPOutputStream
import okio.buffer
import okio.source
import okio.utf8Size

internal data class PreviousDiagnosticSnapshot(
    val capturedAtEpochMs: Long,
    val text: String,
)

/**
 * Keeps the latest bounded diagnostic export from the current process so the next app run can
 * attach it. Snapshots are compressed because HTTP response diagnostics are intentionally rich,
 * and writing an uncompressed copy every few seconds would create unnecessary storage traffic on
 * lower-end Android TV hardware.
 */
internal class DiagnosticHistoryStore(
    directory: File,
    private val nowEpochMs: () -> Long = System::currentTimeMillis,
) {
    private val historyDirectory = File(directory, DIRECTORY_NAME)
    private val currentFile = File(historyDirectory, CURRENT_FILE_NAME)
    private val previousFile = File(historyDirectory, PREVIOUS_FILE_NAME)
    private val partnerFailureFile = File(historyDirectory, "partner-failure.txt.gz")
    private val lastStreamFile = File(historyDirectory, LAST_STREAM_FILE_NAME)

    private var lastStreamHistory: Pair<Long, JsonObject>? = null
    private var lastStreamLoaded = false

    /** Promote only a complete snapshot. An interrupted replacement preserves the older run. */
    @Synchronized
    fun beginAppRun() {
        historyDirectory.mkdirs()
        prepareHistoryFile(currentFile, DIAGNOSTIC_HISTORY_FILE_BYTES)
        prepareHistoryFile(previousFile, DIAGNOSTIC_HISTORY_FILE_BYTES)
        prepareHistoryFile(partnerFailureFile, DIAGNOSTIC_PARTNER_FAILURE_BYTES)
        prepareHistoryFile(lastStreamFile, DIAGNOSTIC_LAST_STREAM_BYTES)
        if (readSnapshot(currentFile, DIAGNOSTIC_HISTORY_FILE_BYTES) == null) {
            currentFile.delete()
            return
        }
        check(currentFile.renameTo(previousFile)) { "Could not rotate diagnostic history" }
    }

    @Synchronized
    fun saveCurrent(text: String) {
        writeSnapshot(
            currentFile,
            nowEpochMs(),
            boundDiagnosticSnapshot(text, DIAGNOSTIC_HISTORY_TEXT_BYTES),
            DIAGNOSTIC_HISTORY_FILE_BYTES,
        )
    }

    @Synchronized
    fun previousSnapshot(): PreviousDiagnosticSnapshot? =
        readSnapshot(previousFile, DIAGNOSTIC_HISTORY_FILE_BYTES)

    // Authentication can fail and the process can close between idle history snapshots.
    // Persist just the latest short failure, without rebuilding or compressing a full report.
    @Synchronized
    fun savePartnerFailure(at: Long, summary: String) {
        writeSnapshot(partnerFailureFile, at, summary.take(220), DIAGNOSTIC_PARTNER_FAILURE_BYTES)
    }

    @Synchronized
    fun lastPartnerFailure(): PreviousDiagnosticSnapshot? =
        readSnapshot(partnerFailureFile, DIAGNOSTIC_PARTNER_FAILURE_BYTES)

    /** Keep the last measured stream independently of the rolling current-app snapshot. */
    @Synchronized
    fun saveLastStream(capturedAtEpochMs: Long, stream: JsonObject) {
        if ((loadLastStream()?.first ?: Long.MIN_VALUE) > capturedAtEpochMs) return
        val sanitized = sanitizeDiagnosticParserJson(stream).jsonObject
        val maxTextBytes = DIAGNOSTIC_LAST_STREAM_BYTES - GZIP_HEADROOM_BYTES
        val full = sanitized.toString()
        val retained = if (full.utf8Size() <= maxTextBytes) sanitized else {
            val samples = (sanitized["samples"] as? JsonArray).orEmpty()
            val recent = samples.takeLast(25)
            val evicted = (sanitized["evictedSamples"] as? JsonPrimitive)?.longOrNull ?: 0L
            val reduced = JsonObject(sanitized + mapOf(
                "samples" to JsonArray(recent),
                "evictedSamples" to JsonPrimitive(evicted + samples.size - recent.size),
            ))
            check(reduced.toString().utf8Size() <= maxTextBytes) { "Completed stream exceeds its diagnostic byte limit" }
            reduced
        }
        writeSnapshot(lastStreamFile, capturedAtEpochMs, if (retained === sanitized) full else retained.toString(), DIAGNOSTIC_LAST_STREAM_BYTES)
        lastStreamHistory = capturedAtEpochMs to retained
    }

    @Synchronized
    fun lastStreamSnapshot(): JsonObject? = loadLastStream()?.second

    private fun loadLastStream(): Pair<Long, JsonObject>? {
        if (!lastStreamLoaded) {
            lastStreamHistory = readSnapshot(lastStreamFile, DIAGNOSTIC_LAST_STREAM_BYTES)?.let { snapshot ->
                runCatching { snapshot.capturedAtEpochMs to OpenNowJson.parseToJsonElement(snapshot.text).jsonObject }.getOrNull()
            }
            lastStreamLoaded = true
        }
        return lastStreamHistory
    }

    private fun writeSnapshot(target: File, capturedAt: Long, text: String, maxBytes: Int) {
        historyDirectory.mkdirs()
        val staged = File(historyDirectory, "${target.name}.stage")
        staged.delete()
        try {
            DiagnosticFileOutput(staged.outputStream().buffered(), maxBytes).use { output ->
                OutputStreamWriter(FastGzipOutputStream(output), Charsets.UTF_8).use { writer ->
                    writer.append(capturedAt.toString()).append('\n').append(text)
                }
            }
            check(staged.renameTo(target)) { "Could not save diagnostic history" }
        } finally {
            staged.delete()
        }
    }

    private fun readSnapshot(file: File, maxBytes: Int): PreviousDiagnosticSnapshot? {
        if (!file.isFile || file.length() !in 1L..maxBytes.toLong()) return null
        return runCatching {
            file.inputStream().buffered().use { input ->
                GZIPInputStream(input).source().buffer().use { source ->
                    // Limit inflated data too. Read through the gzip trailer to verify completeness.
                    if (source.request(maxBytes + 1L)) return null
                    val capturedAt = source.readUtf8Line()?.toLongOrNull() ?: return null
                    val text = source.readUtf8().trimEnd()
                    if (text.isBlank()) null else PreviousDiagnosticSnapshot(capturedAt, text)
                }
            }
        }.getOrNull()
    }

    private fun prepareHistoryFile(target: File, maxBytes: Int) {
        File(historyDirectory, "${target.name}.stage").delete()
        val backup = File(historyDirectory, "${target.name}.backup")
        target.discardOversizedDiagnostic(maxBytes)
        backup.discardOversizedDiagnostic(maxBytes)
        if (!target.exists() && backup.isFile) {
            check(backup.renameTo(target)) { "Could not recover diagnostic history" }
        } else if (backup.exists()) {
            check(backup.delete()) { "Could not remove diagnostic backup" }
        }
    }

    private companion object {
        const val GZIP_HEADROOM_BYTES = 20_000
        const val DIRECTORY_NAME = "diagnostic-history"
        const val CURRENT_FILE_NAME = "current.txt.gz"
        const val PREVIOUS_FILE_NAME = "previous.txt.gz"
        const val LAST_STREAM_FILE_NAME = "last-stream.json.gz"
    }
}

private class FastGzipOutputStream(output: OutputStream) : GZIPOutputStream(output) {
    init {
        def.setLevel(Deflater.BEST_SPEED)
    }
}

internal fun appendPreviousDiagnosticSnapshot(
    current: String,
    previous: PreviousDiagnosticSnapshot?,
): String {
    if (previous == null) return current
    return buildString(current.length + previous.text.length + 160) {
        append(current.trimEnd())
        appendLine()
        appendLine()
        appendLine("previousAppRun.diagnostics:")
        appendLine("previousAppRun.capturedAtEpochMs=${previous.capturedAtEpochMs}")
        appendLine("previousAppRun.capturedAt=${diagnosticTimestamp(previous.capturedAtEpochMs)}")
        appendLine("----- BEGIN PREVIOUS APP RUN -----")
        appendLine(previous.text.trimEnd())
        append("----- END PREVIOUS APP RUN -----")
    }
}

internal fun assembleDiagnosticExport(
    current: String,
    checkpoint: String?,
    previous: PreviousDiagnosticSnapshot?,
): String {
    val withCheckpoint = if (checkpoint == null) current else
        "$current\n\n[Last retained stream checkpoint from an earlier app run]\n$checkpoint"
    val report = appendPreviousDiagnosticSnapshot(withCheckpoint, previous)
    check(report.utf8Size() < DIAGNOSTIC_LOG_LIMIT_BYTES) { "Diagnostics export exceeds its byte limit" }
    return report
}
