package com.opencloudgaming.opennow.xbox

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class XboxSessionTest {
    @Test fun cancellationDuringStartStillReleasesServer() = runBlocking {
        val requested = CompletableDeferred<Unit>()
        val response = CompletableDeferred<String>()
        val stopped = mutableListOf<String>()
        val job = launch {
            withXboxSession(
                start = { requested.complete(Unit); response.await() },
                stop = { stopped.add(it) },
                use = { error("Must not connect after cancellation") },
            )
        }
        requested.await()
        job.cancel()
        response.complete("session/1")
        job.join()
        assertEquals(listOf("session/1"), stopped)
    }

    @Test fun failedProvisioningStopsExactlyOnce() = runBlocking {
        val stopped = mutableListOf<String>()
        val result = runCatching {
            withXboxSession({ "session/2" }, { stopped.add(it) }) { error("Provisioning failed") }
        }
        assertTrue(result.isFailure)
        assertEquals(listOf("session/2"), stopped)
    }
}
