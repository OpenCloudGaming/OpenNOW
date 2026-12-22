package com.opencloudgaming.opennow.xbox

import com.opencloudgaming.opennow.*
import com.opencloudgaming.opennow.xbox.api.XboxQueue
import com.opencloudgaming.opennow.xbox.api.withXboxQueue
import com.opencloudgaming.opennow.xbox.api.xboxQueue
import org.junit.Assert.*
import org.junit.Test

class XboxQueueTest {
    private val game = GameInfo(id = "xbox:test", title = "Test")
    private val base = OpenNowUiState(page = AppPage.Library)
    private val partner = PartnerPresentation(
        active = true, account = SavedAccount("id", "Player", providerCode = XBOX_PROVIDER_CODE),
        launch = PartnerLaunch(game), streamStatus = "queue",
    )

    @Test fun parsesOptionalEstimatesWithoutInventingPosition() {
        val root = mapOf("estimatedAllocationTimeInSeconds" to 25, "estimatedProvisioningTimeInSeconds" to 10)
        val nested = mapOf("positionInQueue" to 7, "estimatedWaitInSeconds" to 45)
        assertEquals(XboxQueue(null, 35), xboxQueue(root::get) { null })
        assertEquals(XboxQueue(7, 45), xboxQueue(root::get, nested::get))
        assertEquals(XboxQueue(null, null), xboxQueue({ 0 }, { -1 }))
        assertEquals(XboxQueue(null, 5), xboxQueue(mapOf("waitingTimes" to 5)::get) { null })
    }

    @Test fun readyCueOnlyFiresForTheLaunchThatWaited() {
        val tracker = QueueReadyNotificationTracker()
        val launch = PartnerLaunch(game).withXboxQueue(XboxQueue(null, null), 1000)
        val waiting = base.withPartnerPresentation(partner.copy(launch = launch))
        val connecting = base.withPartnerPresentation(partner.copy(streamStatus = "connecting",
            launch = launch.copy(stage = PartnerLaunchStage.Connecting)))
        assertFalse(tracker.update(waiting))
        assertTrue(tracker.update(connecting))
        assertFalse(tracker.update(connecting))
        assertFalse(tracker.update(waiting))
        assertFalse(tracker.update(base.withPartnerPresentation(partner.copy(streamStatus = "connecting",
            launch = PartnerLaunch(game, PartnerLaunchStage.Connecting)))))
    }

    @Test fun queueWithoutPositionTracksElapsedTimeAndClearsOnProvisioning() {
        val waiting = PartnerLaunch(game).withXboxQueue(XboxQueue(null, null), 1000)
        val screen = base.withPartnerPresentation(partner.copy(launch = waiting))
        assertEquals(QueueLaunchStatusKind.WaitingForRig, queueLaunchStatus(screen).kind)
        assertTrue(screen.canMinimizeLaunch())
        assertTrue(isActivelyQueued(screen))
        assertEquals(game, screen.streamGame)
        assertNull(screen.streamSession)
        val updated = waiting.copy(minimized = true).withXboxQueue(XboxQueue(4, 20), 4000)
        val minimized = base.withPartnerPresentation(partner.copy(launch = updated))
        assertEquals(1000L, updated.waitingSinceMs)
        assertEquals(4, queueLaunchStatus(minimized).queuePosition)
        assertTrue(minimized.streamLaunchMinimized)
        assertEquals(AppPage.Library, minimized.page)
        val preparing = updated.withXboxQueue(null, 5000)
        assertNull(preparing.waitingSinceMs)
        assertNull(preparing.position)
        assertNull(preparing.estimatedWaitSeconds)
        assertEquals(PartnerLaunchStage.Preparing, preparing.stage)
        val connecting = base.withPartnerPresentation(partner.copy(streamStatus = "connecting",
            launch = PartnerLaunch(game, PartnerLaunchStage.Connecting)))
        assertEquals(AppPage.Stream, connecting.page)
        assertFalse(connecting.canMinimizeLaunch())
        assertEquals(QueueLaunchStatusKind.ConnectingStream, queueLaunchStatus(connecting).kind)
        assertFalse(shouldShowQueueLaunchStatus(base.withPartnerPresentation(
            partner.copy(streamStatus = "streaming", launch = null))))
    }
}
