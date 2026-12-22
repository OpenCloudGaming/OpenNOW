package com.opencloudgaming.opennow.xbox.auth

import com.opencloudgaming.opennow.PartnerDiagnostics
import com.opencloudgaming.opennow.XboxRegion
import com.opencloudgaming.opennow.XboxRouting
import com.opencloudgaming.opennow.partnerFailureSummary
import com.opencloudgaming.opennow.xbox.XboxHttpFailure
import java.io.IOException
import kotlinx.coroutines.CancellationException

internal class XboxRegionUnavailable(cause: IOException? = null) : Exception("Xbox region unavailable", cause)

/** One trace per operation. Count transient failures locally instead of logging each poll. */
internal class XboxAuthAttempt(private val diagnostics: PartnerDiagnostics, private val operation: String, val routing: XboxRouting = XboxRouting()) {
    var step = operation
    var retries = 0
    private var primaryFailure: IOException? = null

    fun shouldRetry(error: IOException): Boolean {
        fun transient(e: IOException) = e !is XboxHttpFailure || e.status == 408 || e.status in 500..599
        return transient(error) || (step == "xgpuwebf2p" && primaryFailure?.let(::transient) == true)
    }

    private var pollErrors = 0
    private var lastPollError: String? = null

    fun pollFailed(error: IOException) {
        pollErrors++
        lastPollError = partnerFailureSummary(error)
    }

    fun fallback(error: IOException) {
        primaryFailure = error
        if (retries == 0) diagnostics.event("$operation fallback step=$step ${partnerFailureSummary(error)}")
    }

    suspend fun <T> run(block: suspend XboxAuthAttempt.() -> T): T {
        diagnostics.event("$operation started")
        try {
            val value = block()
            diagnostics.event("$operation succeeded" + counts())
            return value
        } catch (e: CancellationException) {
            diagnostics.event("$operation cancelled step=$step")
            throw e
        } catch (e: Exception) {
            val primary = primaryFailure?.takeIf { step == "xgpuwebf2p" }
            val detail = primary?.let { " xgpuweb=[${partnerFailureSummary(it)}]" }.orEmpty()
            diagnostics.failure("$step operation=$operation" + counts() + detail, e)
            // The free-to-play fallback can hide the original country denial.
            if (primary is XboxHttpFailure && primary.invalidCountry && e is XboxHttpFailure && e.status == 403) {
                throw primary
            }
            if (routing.region != XboxRegion.Auto && step == "xgpuwebf2p" && e is IOException &&
                (e !is XboxHttpFailure || e.status == 408 || e.status in 500..599)
            ) throw XboxRegionUnavailable(e)
            throw e
        }
    }

    private fun counts() = buildString {
        if (retries > 0) append(" retries=$retries")
        if (pollErrors > 0) append(" pollErrors=$pollErrors lastPoll=$lastPollError")
    }
}
