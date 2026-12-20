import ActivityKit
import Foundation
import SwiftUI
import WidgetKit

#if OPENNOW_WIDGET_SNAPSHOT_TESTS
@testable import OpenNOWiOS
#endif

struct QueueLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: QueueActivityAttributes.self) { context in
            let presentation = QueueActivityPresentation(state: context.state, isStale: context.isStale)
            LockScreenQueueLiveActivityView(attributes: context.attributes, presentation: presentation)
                .activityBackgroundTint(QueueActivityPalette(presentation: presentation).background)
                .activitySystemActionForegroundColor(.white)
                .widgetURL(presentation.destination(sessionId: context.attributes.sessionId))
        } dynamicIsland: { context in
            let presentation = QueueActivityPresentation(state: context.state, isStale: context.isStale)
            let palette = QueueActivityPalette(presentation: presentation)

            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    QueueStatusEmblem(presentation: presentation, diameter: 36)
                        .padding(.leading, 8)
                        .padding(.top, 4)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    QueueActivityTrailingReadout(presentation: presentation)
                        .padding(.trailing, 8)
                        .padding(.top, 4)
                }
                DynamicIslandExpandedRegion(.center) {
                    VStack(spacing: 3) {
                        QueueActivityTitle(gameTitle: context.attributes.gameTitle)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(.white)
                            .lineLimit(1)
                        Text(verbatim: presentation.phaseLabel)
                            .font(.caption.weight(.medium))
                            .foregroundStyle(palette.accent)
                            .lineLimit(1)
                            .unredacted()
                    }
                    .padding(.horizontal, 6)
                    .padding(.top, 4)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 8) {
                        QueueProgressStatus(presentation: presentation)
                        QueueActivityFooter(presentation: presentation, expandedIsland: true)
                    }
                    .padding(.horizontal, 8)
                    .padding(.top, 6)
                    .padding(.bottom, 6)
                }
            } compactLeading: {
                QueueCompactIslandRegion(presentation: presentation, leading: true)
            } compactTrailing: {
                QueueCompactIslandRegion(presentation: presentation, leading: false)
            } minimal: {
                QueueMinimalIndicator(presentation: presentation)
            }
            .keylineTint(palette.accent)
            .widgetURL(presentation.destination(sessionId: context.attributes.sessionId))
        }
    }
}

private struct QueueCompactIslandRegion: View {
    @Environment(\.self) private var environment
    let presentation: QueueActivityPresentation
    let leading: Bool

    private var showsPosition: Bool {
        presentation.queuePosition.map { $0 < 10000 } ?? false
    }

    var body: some View {
        if #available(iOS 27.0, *), environment.isDynamicIslandLimitedInWidth {
            if leading {
                QueueMinimalIndicator(presentation: presentation)
            }
        } else if leading {
            QueueStatusEmblem(presentation: presentation, diameter: 18)
                .padding(.leading, 4)
                .padding(.trailing, 2)
                .accessibilityLabel(Text(verbatim: presentation.phaseLabel))
        } else if showsPosition {
            QueueValueText(presentation: presentation, compact: true)
                .padding(.leading, 2)
                .padding(.trailing, 4)
        } else if let since = presentation.elapsedWaitStart, !presentation.isStale {
            QueueActivityElapsedTime(since: since, showsIcon: false)
                .padding(.trailing, 4)
        } else {
            QueueValueText(presentation: presentation, compact: true)
                .padding(.trailing, 4)
        }
    }
}

private struct QueueActivityPalette {
    let presentation: QueueActivityPresentation

    var accent: Color {
        if presentation.isStale || presentation.state.phase == .waiting {
            return Color(red: 1, green: 0.83, blue: 0.51)
        }
        return Color(red: 0.61, green: 1, blue: 0.76)
    }

    var background: Color {
        Color(red: 0.07, green: 0.10, blue: 0.09)
    }
}

struct LockScreenQueueLiveActivityView: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let attributes: QueueActivityAttributes
    let presentation: QueueActivityPresentation

    private var palette: QueueActivityPalette { QueueActivityPalette(presentation: presentation) }

    var body: some View {
        Group {
            if #available(iOSApplicationExtension 17.0, *) {
                VStack(alignment: .leading, spacing: 10) {
                    header
                    QueueProgressStatus(presentation: presentation)
                    QueueActivityFooter(presentation: presentation, expandedIsland: false)
                }
            } else {
                // Avoid iOS 16 StackLayout traps when WidgetKit measures the padded root.
                LegacyQueueActivityView(attributes: attributes, presentation: presentation)
            }
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 15)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.background)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("OpenNOW")
        .accessibilityValue(Text(verbatim: presentation.accessibilityValue))
        .accessibilityHint(presentation.isStale ? "Opens OpenNOW to check the session" : "Opens your session in OpenNOW")
    }

    @ViewBuilder private var header: some View {
        if dynamicTypeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: 8) {
                identity
                QueueActivityTrailingReadout(presentation: presentation)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
        } else {
            HStack(spacing: 12) {
                identity
                Spacer(minLength: 0)
                QueueActivityTrailingReadout(presentation: presentation)
            }
        }
    }

    private var identity: some View {
        HStack(spacing: 12) {
            QueueStatusEmblem(presentation: presentation, diameter: 38)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                QueueActivityTitle(gameTitle: attributes.gameTitle)
                    .font(.headline.weight(.bold))
                    .foregroundStyle(.white)
                    .lineLimit(1)
                Text(verbatim: presentation.headline)
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(palette.accent)
                    .lineLimit(2)
                    .unredacted()
            }
        }
        .layoutPriority(1)
    }
}

struct LegacyQueueActivityView: View {
    let attributes: QueueActivityAttributes
    let presentation: QueueActivityPresentation

    var body: some View {
        Grid(alignment: .leading, verticalSpacing: 5) {
            QueueActivityTitle(gameTitle: attributes.gameTitle)
                .font(.headline)
                .lineLimit(1)
            GridRow {
                Text(verbatim: presentation.headline)
                    .lineLimit(1)
                if let position = presentation.queuePosition {
                    Text(position, format: .number.grouping(.never))
                        .monospacedDigit()
                        .gridColumnAlignment(.trailing)
                }
                if let since = presentation.elapsedWaitStart {
                    QueueActivityElapsedTime(since: since, showsIcon: false)
                }
            }
            .foregroundStyle(QueueActivityPalette(presentation: presentation).accent)
            .unredacted()
            QueueProgressStatus(presentation: presentation)
                .gridCellUnsizedAxes(.horizontal)
            QueueActivityFooter(presentation: presentation, expandedIsland: false)
        }
        .foregroundStyle(.white)
    }
}

private struct QueueActivityTitle: View {
    @Environment(\.redactionReasons) private var redactionReasons
    let gameTitle: String

    var body: some View {
        if redactionReasons.contains(.privacy) {
            Text("OpenNOW").unredacted()
        } else {
            Text(verbatim: gameTitle)
                .privacySensitive()
        }
    }
}

private struct QueueStatusEmblem: View {
    let presentation: QueueActivityPresentation
    let diameter: CGFloat

    private var accent: Color { QueueActivityPalette(presentation: presentation).accent }

    var body: some View {
        ZStack {
            if diameter > 20 {
                Circle().fill(accent.opacity(0.12))
            }
            Image(systemName: presentation.symbol)
                .font(.system(size: diameter * 0.40, weight: .semibold))
                .foregroundStyle(accent)
        }
        .frame(width: diameter, height: diameter)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: presentation.phaseLabel))
    }
}

private struct QueueProgressStatus: View {
    let presentation: QueueActivityPresentation

    private var accent: Color { QueueActivityPalette(presentation: presentation).accent }

    var body: some View {
        Group {
            if let progress = presentation.progress, !presentation.canResume {
                ProgressView(value: progress)
                    .progressViewStyle(.linear)
                    .tint(accent)
                    .accessibilityLabel(presentation.state.phase == .queued ? "Measured queue movement" : "Setup progress")
            }
        }
    }
}

private struct QueueActivityFooter: View {
    let presentation: QueueActivityPresentation
    let expandedIsland: Bool

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if !presentation.detail.isEmpty {
                Text(verbatim: presentation.detail)
                    .font(.caption)
                    .foregroundStyle(.white.opacity(0.88))
                    .lineLimit(expandedIsland ? 2 : 1)
                    .layoutPriority(1)
            }
            if presentation.canResume {
                Spacer(minLength: 0)
                Label("Resume", systemImage: "arrow.up.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(QueueActivityPalette(presentation: presentation).accent)
                    .fixedSize()
            }
        }
        .unredacted()
    }
}

private struct QueueActivityTrailingReadout: View {
    let presentation: QueueActivityPresentation

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            QueueValueText(presentation: presentation, compact: false)
            if let since = presentation.elapsedWaitStart {
                QueueActivityElapsedTime(since: since)
            }
        }
        .layoutPriority(1)
    }
}

private struct QueueActivityElapsedTime: View {
    @ScaledMetric(relativeTo: .caption2) private var timerWidth = 48
    let since: Date
    var showsIcon = true

    var body: some View {
        HStack(spacing: 4) {
            Text(timerInterval: since...Date.distantFuture, countsDown: false, showsHours: false)
                .monospacedDigit()
                .multilineTextAlignment(.trailing)
                .frame(width: timerWidth, alignment: .trailing)

            if showsIcon {
                Image(systemName: "clock")
                    .accessibilityLabel("Elapsed wait")
            }
        }
        .font(.caption2.weight(.medium))
        .foregroundStyle(.white.opacity(0.85))
        .lineLimit(1)
        .accessibilityElement(children: .combine)
        .unredacted()
    }
}

private struct QueueValueText: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let presentation: QueueActivityPresentation
    let compact: Bool

    var body: some View {
        Group {
            if let position = presentation.queuePosition, !compact || position < 10000 {
                VStack(alignment: .trailing, spacing: 0) {
                    Text(position, format: .number.grouping(.never))
                        .font(compact ? .caption.weight(.bold) : .system(.title, design: .rounded, weight: .bold))
                        .monospacedDigit()
                        .contentTransition(reduceMotion ? .identity : .numericText(countsDown: true))
                    if !compact {
                        Text("position")
                            .font(.caption2)
                    }
                }
            } else if compact {
                Image(systemName: presentation.canResume ? "checkmark" : presentation.symbol)
                    .font(.caption.weight(.semibold))
            } else {
                Text(presentation.isStale ? "Check" : presentation.canResume ? "Ready" : presentation.state.phase == .waiting ? "Setup" : "Queue")
                    .font(compact ? .caption2.weight(.semibold) : .subheadline.weight(.semibold))
            }
        }
        .foregroundStyle(QueueActivityPalette(presentation: presentation).accent)
        .lineLimit(1)
        .minimumScaleFactor(0.8)
        .accessibilityLabel(Text(verbatim: presentation.accessibilityValue))
        .unredacted()
    }
}

struct QueueMinimalIndicator: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let presentation: QueueActivityPresentation

    var body: some View {
        Group {
            if let position = presentation.queuePosition, position < 100 {
                Text(position, format: .number.grouping(.never))
                    .monospacedDigit()
                    .contentTransition(reduceMotion ? .identity : .numericText(countsDown: true))
            } else {
                Image(systemName: presentation.symbol)
            }
        }
        .font(.caption2.weight(.bold))
        .lineLimit(1)
        .minimumScaleFactor(0.75)
        .foregroundStyle(QueueActivityPalette(presentation: presentation).accent)
        .frame(width: 28, height: 28)
        .accessibilityLabel(Text(verbatim: presentation.accessibilityValue))
        .unredacted()
    }
}

#if DEBUG
private struct QueueActivityPreview: View {
    let phase: QueueActivityAttributes.ContentState.Phase
    var isStale = false
    var progress: Double? = nil

    var body: some View {
        LockScreenQueueLiveActivityView(
            attributes: QueueActivityAttributes(sessionId: "preview", gameTitle: "Cyberpunk 2077", storeName: "Steam"),
            presentation: QueueActivityPresentation(
                state: .init(
                    phase: phase,
                    headline: phase == .ready ? "Ready to play" : phase == .waiting ? "Preparing your rig" : "In queue",
                    detail: phase == .ready ? "Your cloud rig is ready" : phase == .waiting ? "Setting up your cloud rig" : "Waiting for a cloud rig",
                    queueLabel: "Queue",
                    queuePosition: phase == .queued ? 24 : nil,
                    progress: progress,
                    waitStartedAt: Date().addingTimeInterval(-123)
                ),
                isStale: isStale
            )
        )
        .clipShape(RoundedRectangle(cornerRadius: 24))
        .padding()
        .background(Color.black)
        .previewLayout(.fixed(width: 393, height: 190))
    }
}

private struct QueueLiveActivityPreviews: PreviewProvider {
    static var previews: some View {
        Group {
            QueueActivityPreview(phase: .queued, progress: 0.4).previewDisplayName("Queue · measured movement")
            QueueActivityPreview(phase: .queued).previewDisplayName("Queue · unknown progress")
            QueueActivityPreview(phase: .waiting).previewDisplayName("Setup · unknown progress")
            QueueActivityPreview(phase: .ready).previewDisplayName("Ready")
            QueueActivityPreview(phase: .ready, isStale: true).previewDisplayName("Stale · previously ready")
        }
    }
}
#endif
