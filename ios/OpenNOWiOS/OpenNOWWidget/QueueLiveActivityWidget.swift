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
                    QueueValueText(presentation: presentation, compact: false)
                        .padding(.trailing, 8)
                        .padding(.top, 4)
                }
                DynamicIslandExpandedRegion(.center) {
                    VStack(spacing: 3) {
                        Text(verbatim: context.attributes.gameTitle)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(.white)
                            .lineLimit(1)
                        Text(verbatim: presentation.phaseLabel)
                            .font(.caption.weight(.medium))
                            .foregroundStyle(palette.accent)
                            .lineLimit(1)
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
                .accessibilityLabel(showsPosition ? presentation.phaseLabel : presentation.accessibilityValue)
        } else if showsPosition {
            QueueValueText(presentation: presentation, compact: true)
                .padding(.leading, 2)
                .padding(.trailing, 4)
        }
    }
}

private struct QueueActivityPalette {
    let presentation: QueueActivityPresentation

    var accent: Color {
        if presentation.isStale { return Color(red: 1, green: 0.83, blue: 0.51) }
        switch presentation.state.phase {
        case .queued: return Color(red: 0.55, green: 0.89, blue: 1)
        case .waiting: return Color(red: 0.84, green: 0.76, blue: 1)
        case .ready: return Color(red: 0.61, green: 1, blue: 0.76)
        }
    }

    var background: Color {
        if presentation.isStale { return Color(red: 0.16, green: 0.21, blue: 0.28) }
        switch presentation.state.phase {
        case .queued: return Color(red: 0.06, green: 0.23, blue: 0.38)
        case .waiting: return Color(red: 0.23, green: 0.16, blue: 0.40)
        case .ready: return Color(red: 0.05, green: 0.29, blue: 0.24)
        }
    }

}

struct LockScreenQueueLiveActivityView: View {
    let attributes: QueueActivityAttributes
    let presentation: QueueActivityPresentation

    private var palette: QueueActivityPalette { QueueActivityPalette(presentation: presentation) }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 12) {
                QueueStatusEmblem(presentation: presentation, diameter: 42)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(verbatim: attributes.gameTitle)
                        .font(.headline.weight(.bold))
                        .foregroundStyle(.white)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Text(verbatim: presentation.headline)
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(palette.accent)
                        .lineLimit(1)
                }
                .layoutPriority(1)
                Spacer(minLength: 0)
                QueueValueText(presentation: presentation, compact: false)
            }

            QueueProgressStatus(presentation: presentation)
            QueueActivityFooter(presentation: presentation, expandedIsland: false)
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 15)
        .background(palette.background)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: "OpenNOW. \(attributes.gameTitle). \(presentation.headline)"))
        .accessibilityValue(Text(verbatim: presentation.accessibilityValue))
        .accessibilityHint(presentation.isStale ? "Opens OpenNOW to check the session" : "Opens your session in OpenNOW")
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
                HStack(spacing: 10) {
                    Text(presentation.state.phase == .queued ? "Queue movement" : "Setup progress")
                        .font(.caption2)
                        .foregroundStyle(.white.opacity(0.8))
                        .lineLimit(1)
                    ProgressView(value: progress)
                        .progressViewStyle(.linear)
                        .tint(accent)
                    Text(progress, format: .percent.precision(.fractionLength(0)))
                        .font(.caption2.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(accent)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(presentation.state.phase == .queued ? "Measured queue movement" : "Setup progress")
                .accessibilityValue(Text(progress, format: .percent.precision(.fractionLength(0))))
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
            } else if !presentation.isStale, let since = presentation.state.waitStartedAt {
                Spacer(minLength: 0)
                HStack(spacing: 4) {
                    Image(systemName: "clock")
                    Text(since, style: .timer)
                        .monospacedDigit()
                }
                .font(.caption2.weight(.medium))
                .foregroundStyle(.white.opacity(0.8))
                .fixedSize()
                .accessibilityElement(children: .combine)
                .accessibilityLabel("Elapsed wait")
            }
        }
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
                    progress: progress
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
