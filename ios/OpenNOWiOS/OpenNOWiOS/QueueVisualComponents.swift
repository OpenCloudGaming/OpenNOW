import SwiftUI

enum QueueStatus: Equatable {
    case starting
    case waiting
    case waitingForRig
    case position(Int)
    case paused
    case settingUp
    case connecting

    var title: LocalizedStringKey {
        switch self {
        case .starting: "Starting session"
        case .waiting: "Waiting in queue"
        case .waitingForRig: "Waiting for a rig"
        case .position(let position): "Queue position \(position)"
        case .paused: "Queue paused"
        case .settingUp: "Setting up your rig"
        case .connecting: "Connecting stream"
        }
    }
}

struct QueueBackdrop: View {
    @Environment(\.openNowExpressive) private var expressive
    let accent: Color

    var body: some View {
        OpenNOWPalette.surfaceBase
            .overlay {
                if expressive {
                    RadialGradient(colors: [accent.opacity(0.13), .clear], center: .center,
                                   startRadius: 0, endRadius: 440)
                }
            }
            .accessibilityHidden(true)
    }
}

struct QueueStatusLine: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.openNowAccent) private var accent
    @Environment(\.scenePhase) private var scenePhase

    let status: QueueStatus
    let isPaused: Bool

    var body: some View {
        HStack(spacing: OpenNOWSpacing.sm) {
            Group {
                if isPaused {
                    Image(systemName: "pause.circle")
                } else if reduceMotion || scenePhase != .active {
                    Image(systemName: "hourglass")
                } else {
                    // Keep one system indicator mounted as the queue advances into setup.
                    ProgressView()
                        .progressViewStyle(.circular)
                        .tint(accent.color)
                }
            }
            .foregroundStyle(accent.color)
            .accessibilityHidden(true)

            if case .position(let position) = status {
                Text(status.title)
                    .monospacedDigit()
                    .numericQueueTransition(value: position, reduceMotion: reduceMotion || scenePhase != .active)
            } else {
                Text(status.title)
            }
        }
        .font(.body.weight(.semibold))
        .foregroundStyle(.secondary)
    }
}

extension View {
    @ViewBuilder
    func numericQueueTransition(value: Int, reduceMotion: Bool) -> some View {
        if #available(iOS 17.0, tvOS 17.0, *), !reduceMotion {
            self
                .contentTransition(.numericText(value: Double(value)))
                .animation(.easeInOut(duration: 0.24), value: value)
        } else {
            self
        }
    }
}

struct QueueTrendLine: View {
    let trend: QueueTrendEstimator

    var body: some View {
        TimelineView(.periodic(from: .now, by: 30)) { context in
            if let line = trend.supportLine(now: context.date) {
                Text(verbatim: line)
                    .foregroundStyle(.secondary)
            }
        }
    }
}
