package com.opencloudgaming.opennow

import android.content.Context

internal enum class QueueLaunchStatusKind {
    QueuePosition,
    WaitingForRig,
    ConnectingStream,
    ResumingSession,
    SettingUpRig,
    StartingSession,
}

internal data class QueueLaunchStatus(
    val kind: QueueLaunchStatusKind,
    val queuePosition: Int? = null,
)

private fun SessionInfo.isInQueueMode(): Boolean =
    seatSetupStep == 1 || (queuePosition ?: 0) > 1

private fun SessionInfo?.isPastQueue(): Boolean =
    this != null && (status in setOf(2, 3) || (seatSetupStep in 3..5 && !isInQueueMode()))

internal fun queueLaunchStatus(
    state: OpenNowUiState,
    queuePosition: Int? = queueDisplayPosition(state),
): QueueLaunchStatus {
    state.partner.launch?.let { launch ->
        return when (launch.stage) {
            PartnerLaunchStage.Starting -> QueueLaunchStatus(QueueLaunchStatusKind.StartingSession)
            PartnerLaunchStage.Preparing -> QueueLaunchStatus(QueueLaunchStatusKind.SettingUpRig)
            PartnerLaunchStage.Waiting -> if (queuePosition == null) QueueLaunchStatus(QueueLaunchStatusKind.WaitingForRig)
                else QueueLaunchStatus(QueueLaunchStatusKind.QueuePosition, queuePosition)
            PartnerLaunchStage.Connecting -> QueueLaunchStatus(QueueLaunchStatusKind.ConnectingStream)
        }
    }
    val session = state.streamSession
    return when {
        state.launchPhase.equals("Resuming session", ignoreCase = true) -> QueueLaunchStatus(QueueLaunchStatusKind.ResumingSession)
        state.launchPhase.equals("Connecting stream", ignoreCase = true) -> QueueLaunchStatus(QueueLaunchStatusKind.ConnectingStream)
        session.isPastQueue() ->
            QueueLaunchStatus(
                if (session?.seatSetupStep in 3..4 && session?.status !in setOf(2, 3)) {
                    QueueLaunchStatusKind.SettingUpRig
                } else {
                    QueueLaunchStatusKind.ConnectingStream
                },
            )
        queuePosition != null -> QueueLaunchStatus(QueueLaunchStatusKind.QueuePosition, queuePosition)
        session?.seatSetupStep == 1 -> QueueLaunchStatus(QueueLaunchStatusKind.WaitingForRig)
        state.launchPhase.equals("Setting up rig", ignoreCase = true) -> QueueLaunchStatus(QueueLaunchStatusKind.SettingUpRig)
        else -> QueueLaunchStatus(QueueLaunchStatusKind.StartingSession)
    }
}

internal fun queueLaunchStatusText(state: OpenNowUiState): String {
    val status = queueLaunchStatus(state)
    return when (status.kind) {
        QueueLaunchStatusKind.QueuePosition -> "Queue position ${status.queuePosition}"
        QueueLaunchStatusKind.WaitingForRig -> "Waiting for a rig"
        QueueLaunchStatusKind.ConnectingStream -> "Connecting..."
        QueueLaunchStatusKind.ResumingSession -> "Resuming session"
        QueueLaunchStatusKind.SettingUpRig -> "Setting up rig"
        QueueLaunchStatusKind.StartingSession -> "Starting session"
    }
}

internal fun QueueLaunchStatus.labelResource(xbox: Boolean): Int = when (kind) {
    QueueLaunchStatusKind.QueuePosition -> R.string.queue_position
    QueueLaunchStatusKind.WaitingForRig -> if (xbox) R.string.xbox_queue_waiting else R.string.queue_waiting_for_rig
    QueueLaunchStatusKind.ConnectingStream -> R.string.queue_connecting_stream
    QueueLaunchStatusKind.ResumingSession -> R.string.queue_resuming_session
    QueueLaunchStatusKind.SettingUpRig -> if (xbox) R.string.xbox_queue_preparing else R.string.queue_setting_up_rig
    QueueLaunchStatusKind.StartingSession -> R.string.queue_starting_session
}

internal fun localizedQueueLaunchStatusText(context: Context, state: OpenNowUiState): String {
    val localizedContext = localizedAndroidContext(context)
    val status = queueLaunchStatus(state)
    val label = status.labelResource(state.xboxActive)
    return status.queuePosition?.let { localizedContext.getString(label, it) } ?: localizedContext.getString(label)
}

internal val OpenNowUiState.queueLaunchId: String?
    get() = partner.launch?.launchId ?: streamSession?.sessionId

internal fun queueDisplayPosition(state: OpenNowUiState): Int? {
    val session = state.streamSession
    if (session.isPastQueue() || state.streamStatus == "connecting") return null
    return state.queuePosition?.takeIf { it > 0 } ?: queueDisplayPosition(session)
}

internal fun queueDisplayPosition(session: SessionInfo?): Int? {
    if (session.isPastQueue()) return null
    return session?.queuePosition?.takeIf { it > 0 }
}

/** Ignore one upward spike, but never pin a session to its historical minimum. */
internal fun stableQueueDisplayPosition(state: OpenNowUiState, session: SessionInfo): Int? {
    val incoming = queueDisplayPosition(session) ?: return null
    val previous = state.streamSession?.takeIf { it.sessionId == session.sessionId } ?: return incoming
    val displayed = queueDisplayPosition(state) ?: return incoming
    val lastReport = queueDisplayPosition(previous) ?: return incoming
    return if (incoming > displayed && lastReport <= displayed) displayed else incoming
}

internal fun shouldShowQueueLaunchStatus(state: OpenNowUiState): Boolean {
    if (state.partner.active) return state.streamStatus == "queue" || state.streamStatus == "connecting"
    if (state.streamStatus == "idle") return false
    val sessionStatus = state.streamSession?.status
    return sessionStatus == null || sessionStatus !in setOf(2, 3)
}

internal fun OpenNowUiState.canMinimizeLaunch(): Boolean =
    if (xboxActive) streamStatus == "queue"
    else canMinimizeStreamLaunch(streamStatus, streamSession?.isReadyForStream() == true)

internal fun isActivelyQueued(state: OpenNowUiState): Boolean =
    state.partner.launch?.stage == PartnerLaunchStage.Waiting ||
        queueDisplayPosition(state) != null ||
        (state.streamStatus == "queue" && state.launchPhase.equals("Queue", ignoreCase = true))

internal class QueueReadyNotificationTracker {
    private var queuedSessionId: String? = null

    fun update(state: OpenNowUiState): Boolean {
        if (isActivelyQueued(state)) {
            state.queueLaunchId?.let { queuedSessionId = it }
            return false
        }

        if (state.streamStatus == "idle") {
            reset()
            return false
        }
        if (state.streamStatus != "connecting") return false

        val currentSessionId = state.queueLaunchId
        val completedObservedQueue = currentSessionId != null && currentSessionId == queuedSessionId
        reset()
        return completedObservedQueue
    }

    private fun reset() {
        queuedSessionId = null
    }
}
