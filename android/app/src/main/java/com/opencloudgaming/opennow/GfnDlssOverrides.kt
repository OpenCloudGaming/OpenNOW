package com.opencloudgaming.opennow

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.put

// MES can advertise DLSS features even on Free. Prefer its tier over cached login data.
internal fun SubscriptionInfo.availableDlssOverrides(fallbackMembershipTier: String): DlssOverrideEntitlements? {
    val tier = membershipTier.trim().ifEmpty { fallbackMembershipTier.trim() }
    if (tier.isEmpty() || tier.equals("FREE", ignoreCase = true)) return null
    return dlssOverrideEntitlements?.takeIf { it.hasAnyOverride }
}

@Serializable
data class DlssOverrideEntitlements(
    val superResolution: Boolean,
    val frameGeneration: Boolean,
    val rayReconstruction: Boolean,
    val frameGenerationMultipliers: List<Int>,
) {
    val hasAnyOverride: Boolean get() = superResolution || frameGeneration || rayReconstruction
    val dynamicMultipliers: List<Int> get() = if (frameGeneration) frameGenerationMultipliers else emptyList()

    companion object {
        // Match the iOS client's supported Dynamic Multi Frame Generation range.
        private val supportedMultipliers = listOf(3, 4)

        internal fun fromSubscription(subscription: JsonObject): DlssOverrideEntitlements {
            val featureList = (subscription["features"] as? JsonObject)?.get("features") as? JsonArray
            val features = featureList.orEmpty().filterIsInstance<JsonObject>()
            fun feature(key: String) = features.firstOrNull { it.stringField("key") == key }
            fun entitled(suffix: String): Boolean =
                when (val value = feature("SUPPORTED_DLSS_OVERRIDE_$suffix")?.parsedTextValue()) {
                    is JsonPrimitive -> when {
                        value.isString -> value.content.isNotEmpty()
                        else -> value.booleanOrNull ?: value.doubleOrNull?.let { it.isFinite() && it != 0.0 } ?: false
                    }
                    is JsonArray -> value.isNotEmpty()
                    is JsonObject -> true
                    else -> false
                }

            val multipliers = feature("SUPPORTED_DLSS_FG_MULTIPLIERS")
            val labels = when (val value = multipliers?.parsedTextValue()) {
                is JsonArray -> value.filterIsInstance<JsonObject>()
                    .filter { it["isEntitled"] == JsonPrimitive(true) }
                    .mapNotNull { it.stringField("value") }
                JsonPrimitive(true) -> supportedMultipliers.map { "${it}X" }
                else -> if (multipliers?.stringField("textValue") == null) {
                    (multipliers?.get("setValue") as? JsonArray)
                        .orEmpty().filterIsInstance<JsonPrimitive>().filter { it.isString }.map { it.content }
                } else {
                    emptyList()
                }
            }
            return DlssOverrideEntitlements(
                superResolution = entitled("SR"),
                frameGeneration = entitled("FG"),
                rayReconstruction = entitled("RR"),
                frameGenerationMultipliers = supportedMultipliers.filter { "${it}X" in labels },
            )
        }

        private fun JsonObject.stringField(key: String): String? =
            (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

        private fun JsonObject.parsedTextValue() =
            stringField("textValue")?.let { runCatching { Json.parseToJsonElement(it) }.getOrNull() }
    }
}

internal enum class DlssSuperResolutionMode(val wireValue: Int, val fixedScale: Int?) {
    InGame(0, 100),
    Dlaa(5, 100),
    Quality(3, 67),
    Balanced(2, 58),
    Performance(1, 50),
    UltraPerformance(4, 33),
    Custom(6, null),
}

@Serializable
data class DlssOverrides(
    val srMode: Int = 0,
    val srModel: Int = 0,
    val srScale: Int = 100,
    val rrModel: Int = 0,
    val fgMode: Int = 0,
    val fgModel: Int = 0,
    val fgMultiplier: Int = 0,
) {
    internal val superResolutionMode: DlssSuperResolutionMode
        get() = DlssSuperResolutionMode.entries.firstOrNull { it.wireValue == srMode }
            ?: DlssSuperResolutionMode.InGame

    internal val usesDynamicFrameGeneration: Boolean get() = fgMode == DYNAMIC_FG_MODE && fgModel != 0

    internal fun withSuperResolutionMode(mode: DlssSuperResolutionMode): DlssOverrides =
        copy(
            srMode = mode.wireValue,
            srModel = if (mode != DlssSuperResolutionMode.InGame && srModel == 0) 1 else srModel,
            srScale = mode.fixedScale ?: DEFAULT_CUSTOM_SCALE,
        )

    internal fun withDynamicFrameGeneration(multiplier: Int?): DlssOverrides =
        if (multiplier == null) {
            copy(fgMode = 0, fgMultiplier = 0)
        } else {
            copy(fgMode = DYNAMIC_FG_MODE, fgModel = if (fgModel == 0) 1 else fgModel, fgMultiplier = multiplier)
        }

    internal fun normalized(): DlssOverrides {
        val superResolutionModel = srModel.takeIf { it in superResolutionModels } ?: 0
        val frameGenerationModel = fgModel.takeIf { it in frameGenerationModels } ?: 0
        val mode = if (superResolutionModel == 0) DlssSuperResolutionMode.InGame else superResolutionMode
        val dynamic = usesDynamicFrameGeneration && frameGenerationModel != 0
        return copy(
            srMode = mode.wireValue,
            srModel = superResolutionModel,
            srScale = mode.fixedScale ?: srScale.coerceIn(customScaleRange),
            rrModel = rrModel.takeIf { it in rayReconstructionModels } ?: 0,
            fgMode = if (dynamic) DYNAMIC_FG_MODE else 0,
            fgModel = frameGenerationModel,
            fgMultiplier = if (dynamic) fgMultiplier else 0,
        )
    }

    internal fun sessionRequest(entitlements: DlssOverrideEntitlements?): JsonObject? {
        if (entitlements == null || this == DlssOverrides()) return null
        val multipliers = entitlements.dynamicMultipliers
        val effective = copy(
            srModel = if (entitlements.superResolution) srModel else 0,
            rrModel = if (entitlements.rayReconstruction) rrModel else 0,
            fgModel = if (entitlements.frameGeneration) fgModel else 0,
            fgMode = if (multipliers.isNotEmpty()) fgMode else 0,
        ).normalized()
        if (effective == DlssOverrides()) return null
        return buildJsonObject {
            put("srMode", effective.srMode)
            put("srModel", effective.srModel)
            put("srScale", effective.srScale)
            put("rrModel", effective.rrModel)
            put("fgMode", effective.fgMode)
            put("fgModel", effective.fgModel)
            if (effective.usesDynamicFrameGeneration) {
                put("fgMultiplier", effective.fgMultiplier.takeIf { it in multipliers } ?: multipliers.first())
            }
        }
    }

    internal companion object {
        private const val DYNAMIC_FG_MODE = 1
        private const val DEFAULT_CUSTOM_SCALE = 75
        val customScaleRange = 33..100
        val superResolutionModels = listOf(0, 1, 2, 3, 4, 5, 6, 7, 11, 12, 13, 14)
        val frameGenerationModels = listOf(0, 1, 2, 3)
        val rayReconstructionModels = listOf(0, 1, 5, 7)
    }
}
