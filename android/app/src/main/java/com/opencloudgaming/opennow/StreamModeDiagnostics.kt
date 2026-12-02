package com.opencloudgaming.opennow

import java.util.Locale

internal enum class ActiveStreamModeChangeKind {
    Resolution,
    Codec,
    Fps,
    Bitrate,
    Hdr,
    Color,
    L4S,
    Sharpening,
}

internal data class ActiveStreamModeDisplayChange(
    val label: String,
    val requestedValue: String,
    val actualValue: String,
    val kind: ActiveStreamModeChangeKind,
)

internal fun activeStreamModeDisplayChanges(status: ActiveStreamModeStatus): List<ActiveStreamModeDisplayChange> {
    val requested = status.requestedProfile
    val actual = status.transportProfile
    return buildList {
        if (status.requestedResolution != status.displayedResolution) {
            add(
                ActiveStreamModeDisplayChange(
                    label = "Resolution",
                    requestedValue = formatRuntimeResolution(status.requestedResolution),
                    actualValue = formatRuntimeResolution(status.displayedResolution),
                    kind = ActiveStreamModeChangeKind.Resolution,
                ),
            )
        }
        if (requested.codec != actual.codec) {
            add(
                ActiveStreamModeDisplayChange(
                    "Codec",
                    requested.codec.name,
                    actual.codec.name,
                    ActiveStreamModeChangeKind.Codec,
                ),
            )
        }
        if (requested.fps != actual.fps) {
            add(
                ActiveStreamModeDisplayChange(
                    "FPS",
                    requested.fps.toString(),
                    actual.fps.toString(),
                    ActiveStreamModeChangeKind.Fps,
                ),
            )
        }
        if (requested.maxBitrateMbps != actual.maxBitrateMbps) {
            add(
                ActiveStreamModeDisplayChange(
                    "Max bitrate",
                    "${requested.maxBitrateMbps} Mbps",
                    "${actual.maxBitrateMbps} Mbps",
                    ActiveStreamModeChangeKind.Bitrate,
                ),
            )
        }
        if (requested.hdrEnabled != actual.hdrEnabled) {
            add(
                ActiveStreamModeDisplayChange(
                    "HDR",
                    requested.hdrEnabled.onOffLabel(),
                    actual.hdrEnabled.onOffLabel(),
                    ActiveStreamModeChangeKind.Hdr,
                ),
            )
        }
        if (requested.colorQuality != actual.colorQuality) {
            add(
                ActiveStreamModeDisplayChange(
                    "Color",
                    requested.colorQuality.label,
                    actual.colorQuality.label,
                    ActiveStreamModeChangeKind.Color,
                ),
            )
        }
        if (requested.enableL4S != actual.enableL4S) {
            add(
                ActiveStreamModeDisplayChange(
                    "L4S",
                    requested.enableL4S.onOffLabel(),
                    actual.enableL4S.onOffLabel(),
                    ActiveStreamModeChangeKind.L4S,
                ),
            )
        }
        if (requested.streamSharpeningEnabled != actual.streamSharpeningEnabled) {
            add(
                ActiveStreamModeDisplayChange(
                    "Sharpening",
                    requested.streamSharpeningEnabled.onOffLabel(),
                    actual.streamSharpeningEnabled.onOffLabel(),
                    ActiveStreamModeChangeKind.Sharpening,
                ),
            )
        }
    }
}

internal fun Boolean.onOffLabel(): String = if (this) "On" else "Off"

internal data class ActiveStreamModeCauseAssessment(
    val summary: String,
)

internal fun activeStreamModeCauseAssessment(
    status: ActiveStreamModeStatus,
    recoveryReason: String?,
    primaryChange: ActiveStreamModeDisplayChange? = activeStreamModeDisplayChanges(status).firstOrNull(),
): ActiveStreamModeCauseAssessment {
    val requestedCodec = status.requestedProfile.codec.name
    val actualCodec = status.transportProfile.codec.name
    val saferProfileSummary = primaryChange?.let {
        "a safer profile (${it.label} ${it.requestedValue} to ${it.actualValue})"
    } ?: "a safer live profile"
    val recordedReason = recoveryReason?.trim()?.takeIf(String::isNotEmpty)
    val lowerReason = recordedReason?.lowercase(Locale.US).orEmpty()
    val profileSummary = when {
        "did not negotiate" in lowerReason ->
            "WebRTC could not negotiate the requested $requestedCodec codec for this connection, so OpenNOW retried the local video transport with $actualCodec."
        "video offer" in lowerReason ->
            "The session did not provide a video offer before the startup timeout, so OpenNOW retried the local video transport with $actualCodec."
        "no frame rendered" in lowerReason || "first video frame" in lowerReason ->
            "Video data arrived, but the device did not render a frame before the recovery timeout. OpenNOW applied $saferProfileSummary to restore video."
        "decoder stalled" in lowerReason || "media stall" in lowerReason ->
            "The device decoder stopped producing video frames during startup. OpenNOW applied $saferProfileSummary while keeping the same cloud session."
        "decoded at" in lowerReason ->
            "The decoder produced an unexpected output size for the requested stream mode, so OpenNOW tried the $actualCodec transport profile. Recorded detail: $recordedReason"
        status.profileChangeSource == ActiveStreamProfileChangeSource.ResumedSession ->
            "OpenNOW resumed an existing cloud session using its previous stream settings. Start a new session to request your saved profile."
        recordedReason != null ->
            "OpenNOW recorded this recovery reason: $recordedReason"
        status.profileChangeSource == ActiveStreamProfileChangeSource.LocalProfileAdjustment ->
            "OpenNOW used a different profile for this connection. No video recovery event was recorded."
        else -> null
    }
    val resolutionSummary = when (status.resolutionSource) {
        StreamResolutionChangeSource.ServerNegotiatedFallback ->
            "The cloud server selected ${status.displayedResolution} during session negotiation."
        StreamResolutionChangeSource.ProviderOrGameModeChange ->
            "The decoded stream changed to ${status.displayedResolution} after startup without matching the server's initial mode. This points to a game or cloud-provider output-mode change."
        null -> null
    }
    return ActiveStreamModeCauseAssessment(listOfNotNull(profileSummary, resolutionSummary).joinToString(" "))
}

internal fun ActiveStreamModeStatus.diagnosticSummary(recoveryReason: String?): String {
    val changes = activeStreamModeDisplayChanges(this)
    val changesSummary = changes.joinToString(", ") { "${it.label} ${it.requestedValue} -> ${it.actualValue}" }
    val cause = activeStreamModeCauseAssessment(this, recoveryReason, changes.firstOrNull()).summary
    return "profileSource=${profileChangeSource?.name ?: "none"} resolutionSource=${resolutionSource?.name ?: "none"} " +
        "transport=${transportProfile.resolution}@${transportProfile.fps} displayed=$displayedResolution " +
        "server=${serverNegotiatedResolution ?: "unknown"} final=${serverFinalSelectedResolution ?: "unknown"} " +
        "changes=[$changesSummary] cause=$cause"
}
