package com.opencloudgaming.opennow

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class StreamSessionRecoveryTrackerTest {
    @Test
    fun firstLossIgnoresStaleCallbacksAndCoalescesSignalingAndIceFailures() {
        val gate = StreamLossProbeGate()
        val session = SessionInfo("a", 2, serverIp = "host", signalingServer = "host", signalingUrl = "wss://host/")
        val live = OpenNowUiState(streamStatus = "streaming", streamSession = session)
        assertFalse(gate.tryAcquire(live.copy(streamStatus = "stopping"), "a", 0))
        assertFalse(gate.tryAcquire(live.copy(streamStatus = "connecting"), "a", 0))
        assertFalse(gate.tryAcquire(live, "old", 0))
        assertTrue(gate.tryAcquire(live, "a", 0))
        assertFalse(gate.tryAcquire(live, "a", 2_000))
        assertFalse(gate.tryAcquire(live, "a", 10_000))
        assertTrue(gate.tryAcquire(live, "a", 15_000))
        assertTrue(gate.tryAcquire(live.copy(streamSession = session.copy(sessionId = "b")), "b", 15_001))
    }

    @Test
    fun firstLossSummaryRetainsProviderEvidenceWithoutCopyingTheBody() {
        val response = GfnSessionDiagnosticResponse(
            operation = "session.loss.probe.Signaling", method = "GET",
            url = "https://stream.example/v2/session/1234567890abcdef", statusCode = 200, requestBody = "",
            responseBody = """{"requestStatus":{"statusCode":1,"unifiedErrorCode":0},
                "session":{"status":7,"errorCode":1,"seatSetupInfo":{"seatSetupStep":4},
                "userIdleWarningTimeoutInMs":0,"terminationReason":"TEST_REASON",
                "errorDescription":{},"sessionRequestData":{"token":"private"}}}""",
        )
        val summary = requireNotNull(recoverySessionProbeDebugSummary(response))
        assertTrue(summary.startsWith("Stream loss GET"))
        assertTrue(summary.contains("sessionStatus=7 sessionError=1 seat=4 idleWarningMs=0 terminationReason=TEST_REASON"))
        assertFalse(summary.contains("private"))
        assertFalse(summary.contains("1234567890abcdef"))
        assertEquals(null, recoverySessionProbeDebugSummary(response.copy(operation = "session.poll")))
    }

    @Test
    fun recoveryAttemptsAreTrackedPerSession() {
        val tracker = StreamSessionRecoveryTracker()

        assertEquals(1, tracker.nextAttempt("session-a"))
        assertEquals(2, tracker.nextAttempt("session-a"))
        assertEquals(1, tracker.nextAttempt("session-b"))
        assertEquals(2, tracker.nextAttempt("session-b"))
    }

    @Test
    fun resetStartsRecoveryBudgetOver() {
        val tracker = StreamSessionRecoveryTracker()

        tracker.nextAttempt("session-a")
        tracker.reset()

        assertEquals(1, tracker.nextAttempt("session-a"))
    }

    @Test
    fun repeatedRecoveryStopsAfterThreeAttemptsWithoutReplacingTheSession() {
        assertEquals(
            StreamSessionRecoveryDisposition.ReclaimAllocatedSession,
            streamSessionRecoveryDisposition(recoveryAttempt = 1, probedStatus = null),
        )
        assertEquals(
            StreamSessionRecoveryDisposition.ReclaimAllocatedSession,
            streamSessionRecoveryDisposition(recoveryAttempt = 2, probedStatus = 2),
        )
        assertEquals(
            StreamSessionRecoveryDisposition.ReclaimAllocatedSession,
            streamSessionRecoveryDisposition(recoveryAttempt = 3, probedStatus = 6),
        )
        assertEquals(
            StreamSessionRecoveryDisposition.ReportRecoveryExhausted,
            streamSessionRecoveryDisposition(recoveryAttempt = 4, probedStatus = 2),
        )
        assertEquals(
            StreamSessionRecoveryDisposition.ReportRecoveryExhausted,
            streamSessionRecoveryDisposition(recoveryAttempt = 4, probedStatus = null),
        )
    }

    @Test
    fun providerEndedSessionIsReportedInsteadOfAutomaticallyReplaced() {
        assertEquals(
            StreamSessionRecoveryDisposition.ReportEndedSession,
            streamSessionRecoveryDisposition(recoveryAttempt = 1, probedStatus = 7),
        )
        assertEquals(
            StreamSessionRecoveryDisposition.ReportEndedSession,
            streamSessionRecoveryDisposition(recoveryAttempt = 5, probedStatus = 4),
        )
    }

    @Test
    fun removedPeerCanRestartFromOneFreshMatchingWebRtcProbeOnly() {
        val settings = StreamSettings(resolution = "1376x640", aspectRatio = "19.5:9", fps = 60)
        val monitor = SessionMonitorSnapshot(returnedResolution = "1376x640", returnedFps = 60)
        val ready = SessionInfo(
            sessionId = "running",
            status = 2,
            serverIp = "stream.example.test",
            signalingServer = "stream.example.test:443",
            signalingUrl = "wss://stream.example.test/nvst/",
            monitorSnapshot = monitor,
        )
        fun reuse(
            probe: SessionInfo = ready,
            mode: StreamSessionRecoveryMode = StreamSessionRecoveryMode.RefreshWebRtcPeer,
            attempt: Int = 1,
            profile: StreamSettings = settings,
        ) = canReuseWebRtcPeerProbe(mode, attempt, ready.sessionId, probe, profile)

        assertTrue(reuse())
        assertTrue(reuse(ready.copy(status = 3)))
        assertFalse(reuse(attempt = 2))
        assertFalse(reuse(mode = StreamSessionRecoveryMode.RefreshSession))
        assertFalse(reuse(mode = StreamSessionRecoveryMode.ResumeNvstAttachment))
        assertFalse(reuse(profile = settings.copy(experimentalNvst = true)))
        assertFalse(reuse(ready.copy(nativeTransportRequired = true)))
        assertFalse(reuse(ready.copy(sessionId = "other")))
        assertFalse(reuse(ready.copy(signalingUrl = "")))
        for (status in listOf(0, 1, 4, 6, 7)) assertFalse(reuse(ready.copy(status = status)))
        assertFalse(reuse(ready.copy(monitorSnapshot = null)))
        assertFalse(reuse(ready.copy(monitorSnapshot = monitor.copy(returnedFps = 30))))
        assertFalse(reuse(ready.copy(monitorSnapshot = monitor.copy(returnedResolution = "1280x720"))))
    }

    @Test
    fun directSessionHostsAreNotReusedForSessionCreation() {
        assertTrue(isLikelyDirectSessionServerUrl("https://66.22.139.37"))
        assertTrue(isLikelyDirectSessionServerUrl("https://66-22-139-37.cloudmatchbeta.nvidiagrid.net"))
        assertFalse(isLikelyDirectSessionServerUrl("https://np-bom-01.cloudmatchbeta.nvidiagrid.net"))
        assertFalse(isLikelyDirectSessionServerUrl("https://prod.cloudmatchbeta.nvidiagrid.net"))
    }

    @Test
    fun statusSevenIsTerminalWhileCleanupStatusCanStillProgress() {
        assertFalse(isTerminalSessionStatus(0))
        assertFalse(isTerminalSessionStatus(1))
        assertFalse(isTerminalSessionStatus(2))
        assertFalse(isTerminalSessionStatus(3))
        assertFalse(isTerminalSessionStatus(6))
        assertTrue(isTerminalSessionStatus(4))
        assertTrue(isTerminalSessionStatus(5))
        assertTrue(isTerminalSessionStatus(7))
    }

    @Test
    fun exactSessionProbePreservesProviderTerminationCodesInDebugEvents() {
        val summary = recoverySessionProbeDebugSummary(
            GfnSessionDiagnosticResponse(
                operation = "session.recovery.probe",
                method = "GET",
                url = "https://streamer.example/v2/session/1234567890abcdef",
                statusCode = 200,
                requestBody = "",
                responseBody = """
                    {
                      "session": { "status": 7, "errorCode": 42 },
                      "requestStatus": {
                        "statusCode": 1,
                        "statusDescription": "SUCCESS_STATUS",
                        "unifiedErrorCode": -1970536448
                      }
                    }
                """.trimIndent(),
            ),
        )

        assertEquals(
            "Old session GET session=123456...cdef source=session.recovery.probe http=200 requestStatus=1 " +
                "description=SUCCESS_STATUS unifiedError=-1970536448 sessionStatus=7 sessionError=42",
            summary,
        )
    }

    @Test
    fun exactSessionProbeStillRecordsAnHttpFailureWithoutJson() {
        val summary = recoverySessionProbeDebugSummary(
            GfnSessionDiagnosticResponse(
                operation = "session.recovery.probe",
                method = "GET",
                url = "https://streamer.example/v2/session/session-a",
                statusCode = 404,
                requestBody = "",
                responseBody = "Not Found",
            ),
        )

        assertEquals(
            "Old session GET session=session-a source=session.recovery.probe http=404 requestStatus=unknown description=unknown " +
                "unifiedError=unknown sessionStatus=unknown sessionError=unknown",
            summary,
        )
    }
}
