#if canImport(ActivityKit)
import ActivityKit
import Foundation
import OSLog

@MainActor
final class QueueLiveActivityManager {
    static let shared = QueueLiveActivityManager()

    private let logger = Logger(subsystem: "OpenNOWiOS", category: "QueueLiveActivity")
    private struct Snapshot {
        let sessionId: String?
        let gameTitle: String?
        let storeName: String?
        let state: QueueActivityAttributes.ContentState?
        let keepsUnverifiedActivity: Bool
        let canStartActivity: Bool
    }

    private var pendingSnapshot: Snapshot?
    private var isApplyingSnapshot = false

    private init() {}

    /// Applies one snapshot at a time. A newer one replaces whatever is still waiting.
    func sync(
        sessionId: String?,
        gameTitle: String?,
        storeName: String?,
        state: QueueActivityAttributes.ContentState?,
        keepsUnverifiedActivity: Bool = false,
        canStartActivity: Bool = true
    ) async {
        pendingSnapshot = Snapshot(sessionId: sessionId, gameTitle: gameTitle, storeName: storeName, state: state,
                                   keepsUnverifiedActivity: keepsUnverifiedActivity, canStartActivity: canStartActivity)
        guard !isApplyingSnapshot else { return }
        isApplyingSnapshot = true
        defer { isApplyingSnapshot = false }
        while let snapshot = pendingSnapshot {
            pendingSnapshot = nil
            await apply(snapshot)
        }
    }

    private func apply(_ snapshot: Snapshot) async {
        let activities = Activity<QueueActivityAttributes>.activities
        guard let sessionId = snapshot.sessionId else {
            await endAll(activities: activities)
            return
        }
        let matching = activities.first {
            $0.attributes.sessionId == sessionId && ($0.activityState == .active || $0.activityState == .stale)
        }
        if snapshot.keepsUnverifiedActivity, snapshot.state == nil {
            // An interrupted poll leaves the last verified state visible until its stale date.
            // Starting a replacement in the background would require an ActivityKit push.
            await endAll(activities: activities.filter { $0.id != matching?.id })
            return
        }
        guard let gameTitle = snapshot.gameTitle, let state = snapshot.state else {
            await endAll(activities: activities)
            return
        }

        let now = Date()
        let content = ActivityContent(state: state, staleDate: now.addingTimeInterval(60))

        if let existing = matching {
            // Renew the stale date every 15 seconds while polling confirms the same state.
            if existing.content.state != state
                || existing.content.staleDate.map({ $0.timeIntervalSince(now) <= 45 }) != false {
                await existing.update(content)
            }
            if pendingSnapshot == nil { await endAll(activities: activities.filter { $0.id != existing.id }) }
            return
        }

        await endAll(activities: activities)
        guard pendingSnapshot == nil, snapshot.canStartActivity,
              ActivityAuthorizationInfo().areActivitiesEnabled else { return }

        do {
            _ = try Activity.request(
                attributes: QueueActivityAttributes(sessionId: sessionId, gameTitle: gameTitle, storeName: snapshot.storeName),
                content: content
            )
        } catch {
            logger.error("Live Activity request failed error=\(error.localizedDescription, privacy: .public)")
        }
    }

    func endAll() async {
        await sync(sessionId: nil, gameTitle: nil, storeName: nil, state: nil)
    }

    private func endAll(activities: [Activity<QueueActivityAttributes>]) async {
        for activity in activities {
            await activity.end(nil, dismissalPolicy: .immediate)
        }
    }
}
#else
import Foundation

@MainActor
final class QueueLiveActivityManager {
    static let shared = QueueLiveActivityManager()

    private init() {}

    func sync(
        sessionId: String?,
        gameTitle: String?,
        storeName: String?,
        state: QueueActivityAttributes.ContentState?,
        keepsUnverifiedActivity: Bool = false,
        canStartActivity: Bool = true
    ) async {
    }

    func endAll() async {
    }
}
#endif
