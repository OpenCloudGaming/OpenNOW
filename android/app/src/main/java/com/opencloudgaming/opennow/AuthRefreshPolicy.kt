package com.opencloudgaming.opennow

import kotlinx.coroutines.CancellationException
import java.io.IOException
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/** Only an explicit credential rejection can invalidate a saved refresh mechanism. */
internal class AuthRefreshException(val statusCode: Int, val oauthError: String?) :
    IOException("Sign-in refresh failed (HTTP $statusCode)${oauthError?.let { ": $it" }.orEmpty()}") {
    val credentialsRejected: Boolean
        get() = statusCode in setOf(400, 401) && oauthError in setOf("invalid_grant", "invalid_token")
}

internal fun authRefreshResponse(statusCode: Int, text: String): JsonObject {
    val root = runCatching { OpenNowJson.parseToJsonElement(text) as? JsonObject }.getOrNull()
    if (statusCode !in 200..299) {
        val oauthError = (root?.get("error") as? JsonPrimitive)?.contentOrNull
            ?.takeIf { it.matches(Regex("[a-z_]{1,64}")) }
        throw AuthRefreshException(statusCode, oauthError)
    }
    return root ?: throw IOException("Sign-in refresh returned an invalid response. Try again shortly.")
}

/** A timeout, outage, wrong client ID, or failed user-info request must preserve saved sign-in. */
internal fun refreshCredentialsRejected(failures: List<Exception>): Boolean =
    failures.isNotEmpty() && failures.all { it is AuthRefreshException && it.credentialsRejected }

internal fun AuthSession?.isSameAuthAccount(expected: AuthSession): Boolean =
    this != null && user.userId == expected.user.userId &&
        provider.idpId == expected.provider.idpId && provider.code == expected.provider.code

internal fun AuthSession.gfnRequestToken(): String = tokens.idToken ?: tokens.accessToken

internal suspend fun <T> retryGfnCatalogUnauthorized(
    session: AuthSession,
    refresh: suspend (AuthSession) -> AuthSession?,
    request: suspend (String) -> T,
): T {
    val token = session.gfnRequestToken()
    try {
        return request(token)
    } catch (rejected: GfnGraphQlUnauthorizedException) {
        val refreshed = try {
            refresh(session)
        } catch (error: CancellationException) {
            throw error
        } catch (_: Exception) {
            throw rejected
        }
        if (refreshed == null || !refreshed.isSameAuthAccount(session)) throw rejected
        val newToken = refreshed.gfnRequestToken()
        if (newToken == token) throw rejected
        return request(newToken)
    }
}

internal class GfnQueueUnauthorizedException : IOException("GeForce NOW session poll returned HTTP 401")

/** One per queue. WorkManager can rotate credentials while the launch coroutine is suspended. */
internal class GfnQueuePollAuth(
    private val account: AuthSession,
    private val active: () -> AuthSession?,
    private val refresh: suspend (rejected: AuthSession?) -> Unit,
    private val elapsedMs: () -> Long,
) {
    private var nextRefreshMs = 0L

    private fun current(): AuthSession =
        active()?.takeIf { it.isSameAuthAccount(account) }
            ?: throw CancellationException("The signed-in account changed")

    private suspend fun refreshIfDue(rejected: AuthSession?) {
        val now = elapsedMs()
        if (now < nextRefreshMs) return
        // A failing sign-in service must not receive a refresh request every two seconds.
        nextRefreshMs = now + 60_000L
        refresh(rejected)
    }

    suspend fun <T> poll(request: suspend (String) -> T): T {
        var session = current()
        if (session.tokens.expiresAt - System.currentTimeMillis() < TOKEN_REFRESH_WINDOW_MS) {
            refreshIfDue(null)
            session = current()
        }
        val token = session.gfnRequestToken()
        return try {
            request(token)
        } catch (rejected: GfnQueueUnauthorizedException) {
            refreshIfDue(session)
            val replacement = current().gfnRequestToken()
            if (replacement == token) throw rejected
            request(replacement)
        }
    }
}
