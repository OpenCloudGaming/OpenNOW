package com.opencloudgaming.opennow

import kotlinx.serialization.json.*
import okio.utf8Size
import java.io.File
import java.io.IOException
import java.io.OutputStream

internal const val DIAGNOSTIC_LOG_LIMIT_BYTES = 10_000_000
internal const val DIAGNOSTIC_CURRENT_EXPORT_BYTES = 6_900_000
internal const val DIAGNOSTIC_HISTORY_FILE_BYTES = 2_500_000
internal const val DIAGNOSTIC_HISTORY_TEXT_BYTES = 2_480_000
internal const val DIAGNOSTIC_LAST_STREAM_BYTES = 900_000
internal const val DIAGNOSTIC_CHECKPOINT_BYTES = 32_000
internal const val DIAGNOSTIC_PARTNER_FAILURE_BYTES = 1024
internal const val DIAGNOSTIC_CRASH_BYTES = 225_000

// At most one history stage is live under the history lock. Checkpoints and crash writes can
// run independently. Budget for all their stages as well as the committed files.
internal const val DIAGNOSTIC_DISK_MAX_BYTES = 3 * DIAGNOSTIC_HISTORY_FILE_BYTES +
    2 * DIAGNOSTIC_LAST_STREAM_BYTES + 3 * DIAGNOSTIC_CHECKPOINT_BYTES + 2 * DIAGNOSTIC_CRASH_BYTES +
    2 * DIAGNOSTIC_PARTNER_FAILURE_BYTES

private val diagnosticApiPayloadKeys = setOf("request", "response", "requestQuery", "requestHeaders", "responseHeaders")

internal fun boundDiagnosticSnapshot(text: String, maxBytes: Int, parserData: JsonObject? = null): String {
    require(maxBytes >= 256)
    if (text.length <= maxBytes / 3 || text.utf8Size() <= maxBytes) return text

    val parserStart = text.indexOf("<parser>\n")
    if (parserStart < 0) return boundDiagnosticPlainText(text, maxBytes)
    val parserEnd = text.lastIndexOf("\n</parser>")
    val parsed = parserData ?: if (parserEnd <= parserStart) null else runCatching {
        OpenNowJson.parseToJsonElement(text.substring(parserStart + "<parser>\n".length, parserEnd)) as? JsonObject
    }.getOrNull()
    val retention = buildJsonObject {
        put("truncated", true)
        put("originalCharacters", text.length)
        put("byteLimit", maxBytes)
    }
    val prefix = text.take(minOf(parserStart, maxBytes / 12, 16_000)).trimEnd() +
        "\n[persisted snapshot reduced to fit retention limit]\n\n"
    if (parsed != null) {
        val fields = parsed.toMutableMap()
        fields["persistence"] = retention
        val api = fields["api"] as? JsonArray
        if (api != null) {
            // Keep all record indexes and response statuses. Remove routine response bodies first.
            val compacted = api.map { element ->
                val record = element as? JsonObject ?: return@map element
                val status = record["statusCode"] as? JsonPrimitive
                val response = record["response"] as? JsonObject
                val url = (record["url"] as? JsonPrimitive)?.content.orEmpty()
                if ((status?.intOrNull ?: 0) in 200..299 && record["error"] == null && !url.contains("/v2/session") &&
                    response?.get("errors") == null && (response?.get("requestStatus") as? JsonObject)
                        ?.get("statusCode")?.let { (it as? JsonPrimitive)?.intOrNull != 1 } != true
                ) compactDiagnosticApiRecord(record) else record
            }
            fields["api"] = JsonArray(compacted)
            val reduced = prefix + diagnosticParserBlock(JsonObject(fields))
            if (reduced.utf8Size() <= maxBytes) return reduced
            fields["api"] = JsonArray(compacted.map { (it as? JsonObject)?.let(::compactDiagnosticApiRecord) ?: it })
        }
        val reduced = prefix + diagnosticParserBlock(JsonObject(fields))
        if (reduced.utf8Size() <= maxBytes) return reduced

        // Preserve whole sections and the freshest media samples if non-API content is oversized.
        val essential = linkedMapOf<String, JsonElement>(
            "schemaVersion" to JsonPrimitive(2), "incomplete" to JsonPrimitive(true), "persistence" to retention,
        )
        var remaining = maxBytes - prefix.utf8Size() - diagnosticParserBlock(JsonObject(essential)).utf8Size()
        for (key in listOf("capturedAt", "capturedAtEpochMs", "app", "stream", "previousJavaCrash",
            "processExitHistory", "streamConnections", "device", "deviceRuntime", "api", "events", "input",
            "lastCompletedStream", "failureAssessment", "retention", "sessionScore", "codecs",
        )) {
            val value = fields[key] ?: continue
            val section = if (key == "stream" || key == "lastCompletedStream") {
                val stream = value as? JsonObject ?: continue
                JsonObject(stream + ("samples" to JsonArray((stream["samples"] as? JsonArray).orEmpty().takeLast(25))))
            } else value
            val bytes = key.length + 4 + section.toString().replace("<", "\\u003c").utf8Size()
            if (bytes > remaining) continue
            essential[key] = section
            remaining -= bytes
        }
        val fallback = prefix + diagnosticParserBlock(JsonObject(essential))
        if (fallback.utf8Size() <= maxBytes) return fallback
    }
    return diagnosticParserBlock(buildJsonObject {
        put("schemaVersion", 2)
        put("incomplete", true)
        put("persistence", retention)
    })
}

private fun compactDiagnosticApiRecord(record: JsonObject): JsonObject = buildJsonObject {
    var omitted = false
    for ((key, value) in record) {
        if (key !in diagnosticApiPayloadKeys) {
            put(key, value)
            continue
        }
        val status = (value as? JsonObject)?.get("requestStatus") as? JsonObject
        if (key == "response" && status != null && status.toString().utf8Size() <= 2_048) {
            put(key, buildJsonObject { put("requestStatus", status) })
        }
        omitted = true
    }
    if (omitted) put("payloadOmission", "persisted_snapshot_limit")
}

internal fun boundDiagnosticPlainText(text: String, maxBytes: Int): String {
    if (text.length <= maxBytes / 3 || text.utf8Size() <= maxBytes) return text
    val marker = "\n... persisted diagnostic snapshot truncated to fit the byte limit ...\n"
    val half = (maxBytes - marker.length) / 6
    return text.take(half).dropLastWhile(Char::isHighSurrogate) + marker +
        text.takeLast(half).dropWhile(Char::isLowSurrogate)
}

internal fun File.discardOversizedDiagnostic(maxBytes: Int) {
    if (length() > maxBytes) check(delete()) { "Could not remove oversized diagnostic file" }
}

/** Refuse an entire write before any part of it could exceed the on-disk budget. */
internal class DiagnosticFileOutput(
    private val output: OutputStream,
    maxBytes: Int,
) : OutputStream() {
    private var remaining = maxBytes

    override fun write(value: Int) {
        reserve(1)
        output.write(value)
    }

    override fun write(bytes: ByteArray, offset: Int, length: Int) {
        reserve(length)
        output.write(bytes, offset, length)
    }

    override fun flush() = output.flush()
    override fun close() = output.close()

    private fun reserve(length: Int) {
        if (length > remaining) throw IOException("Diagnostic file exceeds its byte limit")
        remaining -= length
    }
}
