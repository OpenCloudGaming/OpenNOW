package com.opencloudgaming.opennow

import java.io.File

internal const val STREAM_DIAGNOSTIC_CHECKPOINT_INTERVAL_MS = 2_000L

/** A small process-death checkpoint with its own lock, independent of full report compression. */
internal class StreamDiagnosticCheckpointStore(directory: File) {
    private val current = directory.resolve("current-stream-checkpoint.txt")
    private val previous = directory.resolve("previous-stream-checkpoint.txt")
    private val staged = directory.resolve("current-stream-checkpoint.stage")
    private var lastBody: String? = null

    @Synchronized
    fun beginAppRun() {
        // File.renameTo replaces the target atomically on Android's same-directory filesystem.
        // A process killed during a write leaves the last complete current file in place.
        if (current.isFile) check(current.renameTo(previous)) { "Could not rotate stream checkpoint" }
        staged.delete()
        lastBody = null
    }

    @Synchronized
    fun save(capturedAtMs: Long, uptimeMs: Long, body: String) {
        if (body == lastBody) return
        current.parentFile?.mkdirs()
        staged.writeText("Captured: ${diagnosticTimestamp(capturedAtMs)} | uptimeMs=$uptimeMs\n${sanitizeDiagnosticText(body)}")
        check(staged.renameTo(current)) { "Could not save stream checkpoint" }
        lastBody = body
    }

    @Synchronized
    fun previousCheckpoint(): String? = previous.takeIf(File::isFile)?.readText()?.takeIf(String::isNotBlank)
}
