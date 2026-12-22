package com.opencloudgaming.opennow

import com.opencloudgaming.opennow.boosteroid.BoosteroidApiException
import com.opencloudgaming.opennow.xbox.XboxHttpFailure
import com.opencloudgaming.opennow.xbox.auth.XboxAuthAttempt
import java.io.IOException
import java.net.UnknownHostException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.runBlocking
import org.junit.Assert.*
import org.junit.Test

class PartnerDiagnosticsTest {
    private val events = mutableListOf<String>()
    private val failures = mutableListOf<String>()
    private val diagnostics = PartnerDiagnostics("XBOX") { provider, message, failed ->
        events.add("[$provider] $message")
        if (failed) failures.add(message)
    }

    @Test fun onlyKnownErrorFieldsCanReachTheLog() {
        val body = """{"error":"invalid_grant","error_description":"SECRET","user_code":"SECRET",
            "device_code":"SECRET","access_token":"SECRET","refresh_token":"SECRET","error_codes":[700082]}"""
        assertEquals("http=400 oauth=invalid_grant aad=700082", partnerFailureSummary(XboxHttpFailure(400, body)))
        assertEquals("http=401 xerr=2148916233", partnerFailureSummary(XboxHttpFailure(401,
            """{"XErr":"2148916233","Redirect":"https://SECRET","Message":"SECRET"}""")))
        for (raw in listOf("SECRET", "a".repeat(20_000), """{"XErr":"SECRET","error":"SECRET","error_codes":["SECRET"]}""")) {
            assertEquals("http=403", partnerFailureSummary(XboxHttpFailure(403, raw)))
        }
        assertEquals("http=403 code=12", partnerFailureSummary(BoosteroidApiException(403, 12, "SECRET")))
        assertEquals("reason=io", partnerFailureSummary(IOException("SECRET")))
    }

    @Test fun manyPollErrorsOnlyProduceOneTerminalFailure() = runBlocking {
        val error = XboxHttpFailure(401, """{"XErr":2148916233,"Token":"SECRET"}""")
        val result = runCatching {
            XboxAuthAttempt(diagnostics, "login").run {
                repeat(10_000) { pollFailed(UnknownHostException("SECRET")) }
                step = "xsts"
                retries = 2
                throw error
            }
        }
        assertSame(error, result.exceptionOrNull())
        assertEquals(2, events.size)
        assertEquals("failed step=xsts operation=login retries=2 pollErrors=10000 lastPoll=reason=dns http=401 xerr=2148916233",
            failures.single())
    }

    @Test fun streamingDenialsKeepBothResultsAndOnlyRetryTransientFailures() = runBlocking {
        val denied = XboxHttpFailure(403, "SECRET")
        val attempt = XboxAuthAttempt(diagnostics, "login")
        val result = runCatching {
            attempt.run {
                step = "xgpuweb"
                fallback(denied)
                step = "xgpuwebf2p"
                assertFalse(shouldRetry(denied))
                assertTrue(shouldRetry(XboxHttpFailure(503)))
                throw denied
            }
        }
        assertSame(denied, result.exceptionOrNull())
        assertEquals("failed step=xgpuwebf2p operation=login xgpuweb=[http=403] http=403", failures.single())
        attempt.fallback(UnknownHostException())
        assertTrue(attempt.shouldRetry(denied))
    }

    @Test fun cancellationAndSuccessfulFallbackAreNotFailures() = runBlocking {
        val cancelled = runCatching {
            XboxAuthAttempt(diagnostics, "login").run { throw CancellationException("SECRET") }
        }
        assertTrue(cancelled.exceptionOrNull() is CancellationException)
        XboxAuthAttempt(diagnostics, "refresh").run {
            step = "xgpuweb"
            fallback(XboxHttpFailure(403, "SECRET"))
        }
        assertTrue(events.any { it.contains("cancelled") })
        assertTrue(events.last().contains("refresh succeeded"))
        assertTrue(failures.isEmpty())
        assertFalse(events.any { it.contains("SECRET") })
    }
}
