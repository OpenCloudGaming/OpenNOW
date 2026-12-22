package com.opencloudgaming.opennow

import com.opencloudgaming.opennow.boosteroid.BoosteroidApiException
import com.opencloudgaming.opennow.xbox.XboxHttpFailure
import java.io.IOException
import java.io.InterruptedIOException
import java.net.ConnectException
import java.net.UnknownHostException
import java.security.GeneralSecurityException
import javax.net.ssl.SSLException
import kotlinx.coroutines.CancellationException
import org.json.JSONException

/** Never pass exception messages, URLs, request bodies, or account data to the timeline. */
internal fun partnerFailureSummary(error: Throwable): String = when (error) {
    is XboxHttpFailure -> error.summary
    is BoosteroidApiException -> "http=${error.statusCode}" + (error.errorCode?.let { " code=$it" } ?: "")
    is UnknownHostException -> "reason=dns"
    is ConnectException -> "reason=connection"
    is SSLException -> "reason=tls"
    is InterruptedIOException -> "reason=timeout"
    is GeneralSecurityException -> "reason=credential_storage"
    is JSONException, is IllegalArgumentException -> "reason=invalid_data"
    is IOException -> "reason=io"
    else -> "reason=unexpected"
}

internal class PartnerDiagnostics(
    private val provider: String,
    private val record: PartnerDiagnosticSink,
) {
    fun event(message: String) = record(provider, message, false)

    fun failure(step: String, error: Throwable? = null) {
        if (error is CancellationException) return
        record(provider, "failed step=$step" + (error?.let { " " + partnerFailureSummary(it) } ?: ""), true)
    }
}
