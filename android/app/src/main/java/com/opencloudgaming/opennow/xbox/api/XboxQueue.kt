package com.opencloudgaming.opennow.xbox.api

import com.opencloudgaming.opennow.PartnerLaunch
import com.opencloudgaming.opennow.PartnerLaunchStage

internal data class XboxQueue(
    val position: Int?,
    val estimatedSeconds: Int?,
)

// Xbox responses vary across regions. Missing values must not turn into a fictitious position or ETA.
internal fun xboxQueue(field: (String) -> Int?, detail: (String) -> Int?): XboxQueue {
    fun positive(n: Int?) = n?.takeIf { it > 0 }
    val position = positive(field("position")) ?: positive(field("queuePosition"))
        ?: positive(detail("position")) ?: positive(detail("positionInQueue"))
    val allocation = positive(field("estimatedAllocationTimeInSeconds"))
    val provisioning = positive(field("estimatedProvisioningTimeInSeconds"))
    val estimate = positive(field("estimatedTotalWaitTimeInSeconds"))
        ?: positive(detail("estimatedTotalWaitTimeInSeconds")) ?: positive(detail("estimatedWaitInSeconds"))
        ?: positive((allocation ?: 0) + (provisioning ?: 0)) ?: positive(field("waitingTimes"))
    return XboxQueue(position, estimate)
}

internal fun PartnerLaunch.withXboxQueue(queue: XboxQueue?, nowMs: Long) = copy(
    stage = if (queue == null) PartnerLaunchStage.Preparing else PartnerLaunchStage.Waiting,
    position = queue?.position,
    estimatedWaitSeconds = queue?.estimatedSeconds,
    waitingSinceMs = if (queue == null) null else waitingSinceMs ?: nowMs,
)
