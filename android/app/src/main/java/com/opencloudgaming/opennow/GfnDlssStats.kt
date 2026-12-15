package com.opencloudgaming.opennow

import java.nio.ByteBuffer
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.intOrNull

/** A complete rig report. Null stats mean no report, even if overrides were requested at launch. */
@Serializable
data class DlssRuntimeStats(
    val frameGenerationActive: Boolean,
    val superResolutionActive: Boolean,
    val rayReconstructionActive: Boolean,
    val currentMultiplier: Int,
    val fgModel: Int?,
    val fgMode: Int?,
    val srModel: Int?,
    val srMode: Int?,
    val srScale: Int?,
    val rrModel: Int?,
)

/** One per control channel. Updates are event-driven and can outlive many one-second stats polls. */
internal class GfnDlssStats {
    @Volatile var latest: DlssRuntimeStats? = null
        private set

    fun clear() {
        latest = null
    }

    fun receive(data: ByteBuffer) {
        if (data.remaining() !in 1..MAX_MESSAGE_BYTES) return
        // The WebRTC buffer belongs to the callback and may be a slice of a direct buffer.
        receive(Charsets.UTF_8.decode(data.duplicate()).toString())
    }

    fun receive(message: String) {
        if (message.length > MAX_MESSAGE_BYTES || "DlssState" !in message) return
        try {
            val envelope = Json.parseToJsonElement(message) as? JsonObject ?: return
            // WebRTC control_channel wraps the custom message and its data as JSON strings.
            val custom = envelope["customMessage"]?.objectValue() ?: envelope
            if (custom["messageType"] != JsonPrimitive("DlssState")) return
            val data = custom["data"]?.objectValue() ?: return
            val overrides = data["overrides"] as? JsonObject ?: return
            latest = DlssRuntimeStats(
                frameGenerationActive = data.flag("fgOverrideActive") ?: return,
                superResolutionActive = data.flag("srOverrideActive") ?: return,
                rayReconstructionActive = data.flag("rrOverrideActive") ?: return,
                currentMultiplier = data.number("fgCurrentMultiplier")?.takeIf { it >= 0 } ?: return,
                fgModel = overrides.number("fgModel"),
                fgMode = overrides.number("fgMode"),
                srModel = overrides.number("srModel"),
                srMode = overrides.number("srMode"),
                srScale = overrides.number("srScale")?.takeIf { it in 1..100 },
                rrModel = overrides.number("rrModel"),
            )
        } catch (_: IllegalArgumentException) {
            // A malformed custom message must not interrupt streaming or replace a valid report.
        }
    }

    private fun JsonElement.objectValue(): JsonObject? = when {
        this is JsonObject -> this
        this is JsonPrimitive && isString -> Json.parseToJsonElement(content) as? JsonObject
        else -> null
    }

    private fun JsonObject.flag(key: String) =
        (get(key) as? JsonPrimitive)?.takeUnless { it.isString }?.booleanOrNull

    private fun JsonObject.number(key: String) =
        (get(key) as? JsonPrimitive)?.takeUnless { it.isString }?.intOrNull

    private companion object {
        const val MAX_MESSAGE_BYTES = 16 * 1024
    }
}
