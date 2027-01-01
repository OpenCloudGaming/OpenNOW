package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.OpenNowJson
import com.opencloudgaming.opennow.PartnerHttpFailure
import java.io.IOException
import kotlinx.serialization.json.*

private val oauthErrors = setOf(
    "access_denied", "authorization_declined", "bad_verification_code", "expired_token",
    "invalid_client", "invalid_grant", "invalid_request", "invalid_scope", "invalid_token",
    "interaction_required", "server_error", "temporarily_unavailable", "unauthorized_client",
    "unsupported_grant_type",
)

// Only parse small error envelopes. Free-form provider fields may echo codes or credentials.
internal class XboxHttpFailure(val status: Int, body: String = "") : IOException("Xbox HTTP $status"), PartnerHttpFailure {
    var invalidCountry = false
        private set
    override val summary = buildString {
        append("http=$status")
        if (body.length > 16_384 || body.isBlank()) return@buildString
        val json = runCatching { OpenNowJson.parseToJsonElement(body) as? JsonObject }.getOrNull() ?: return@buildString
        invalidCountry = status == 403 && (json["code"] as? JsonPrimitive)?.content == "InvalidCountry"
        if (invalidCountry) append(" code=InvalidCountry")
        (json["error"] as? JsonPrimitive)?.content?.takeIf { it in oauthErrors }?.let { append(" oauth=$it") }
        (json["XErr"] as? JsonPrimitive)?.longOrNull?.takeIf { it in 1..4294967295L }?.let { append(" xerr=$it") }
        ((json["error_codes"] as? JsonArray)?.firstOrNull() as? JsonPrimitive)?.intOrNull?.let { append(" aad=$it") }
    }
}
