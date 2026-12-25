import Foundation
import SwiftUI

#if os(iOS)
import UIKit
#endif

#if os(iOS) && canImport(WebRTC)
import AVFoundation
import Accelerate
import CoreImage
import MetalKit
import Network
@preconcurrency import WebRTC
import os
#endif

#if os(iOS) && canImport(WebRTC)
enum NativeStreamAudioSessionPolicy {
    static func category(enableMic: Bool) -> AVAudioSession.Category {
        .playback
    }

    static func mode(enableMic: Bool) -> AVAudioSession.Mode {
        .moviePlayback
    }

    static func options(enableMic: Bool) -> AVAudioSession.CategoryOptions {
        // `.playback` already routes to AirPlay and Bluetooth A2DP. Apple only permits explicitly
        // setting `.allowAirPlay` with `.playAndRecord`; passing it here can make `setCategory`
        // reject the entire media session before the output engine starts.
        []
    }
}

func nativeStreamShouldUseFilteredRenderer(
    osMajorVersion: Int,
    videoCodec: NativeStreamVideoCodec,
    streamSharpeningEnabled: Bool,
    isSimulator: Bool
) -> Bool {
    // VideoToolbox HEVC frames can reach RTCMTLVideoView without producing a picture
    // on older iOS devices. Use the same surface that restores video with sharpening,
    // independently of whether the user wants the sharpening effect.
    isSimulator || osMajorVersion >= 26 || videoCodec == .h265 || streamSharpeningEnabled
}

/// The display clock runs at the panel's full rate, never slower than it must to show every
/// stream frame. Frames arrive off the network with jitter; a clock that ticks only as often as
/// they arrive drops one whenever two land between the same pair of ticks and holds the next up
/// to a whole stream interval. On a 120 Hz panel a 60 fps stream then waits at most 8 ms.
func nativeStreamDisplayFrameRateRange(streamFPS: Int, displayMaximumFPS: Int) -> CAFrameRateRange {
    let display = Float(max(1, displayMaximumFPS))
    let stream = min(Float(max(1, streamFPS)), display)
    return CAFrameRateRange(minimum: stream, maximum: display, preferred: display)
}

/// How many decoded frames may wait for a display tick.
///
/// Frames come off the network in bunches: one late, the next right behind it. When the screen
/// ticks well faster than the stream, the second of two close frames can simply be shown on the
/// following tick. Keeping only the newest throws the first away instead, so the picture skips
/// a frame and holds the one before it for twice as long. When the screen is no faster than the
/// stream a second waiting frame would never catch up, so only the newest is kept.
func nativeStreamWaitingFrameCapacity(streamFPS: Int, displayMaximumFPS: Int) -> Int {
    Double(displayMaximumFPS) >= Double(max(1, streamFPS)) * 1.5 ? 2 : 1
}

/// A frame this much later than the stream's pace misses the refresh it was meant for on a 120 Hz
/// screen.
let nativeStreamLateFrameSeconds: TimeInterval = 1.0 / 120

/// How many frames may wait while they are being held back by `delay`: every frame of the hold,
/// plus a burst's worth arriving at once after a pause.
func nativeStreamHeldFrameCapacity(delay: TimeInterval, streamFPS: Int) -> Int {
    Int(((delay + 0.15) * Double(max(1, streamFPS))).rounded(.up)) + 2
}

/// Picks the candidate pair the stream is actually using out of a statistics report.
///
/// A report lists every pair that ever succeeded, and more appear during a session as the device
/// gathers new routes. Reading latency or the route from any succeeded pair reports whichever
/// one happens to come last, which need not carry any media.
enum NativeStreamSelectedCandidatePair {
    static func choose(transportSelectedID: String?, succeeded: [String: [String: NSObject]]) -> [String: NSObject]? {
        if let transportSelectedID, let pair = succeeded[transportSelectedID] { return pair }
        func bytes(_ pair: [String: NSObject]) -> Int64 { (pair["bytesReceived"] as? NSNumber)?.int64Value ?? 0 }
        // No transport entry: the pair that has carried the most is the one in use.
        return succeeded.values.max { bytes($0) < bytes($1) }
    }
}

enum NativeStreamTransportPolicy {
    static let offerTimeout: TimeInterval = 12
    static let iceDisconnectedGrace: TimeInterval = 3.5
    static let allowsTCPCandidates = true
}

/// Tells a network change that ends the native stream from one it can ride out. The host keeps
/// sending to the address the stream was opened from, so a new local IPv4 address (another Wi-Fi
/// network, Wi-Fi to cellular) means nothing more will arrive; a path that only drops and comes
/// back on the same address can resume.
struct NativeStreamNetworkWatch {
    private(set) var satisfied = true
    private var address: String?

    /// Returns true when the path is usable again on a different address than before.
    mutating func observe(satisfied: Bool, address: String?) -> Bool {
        self.satisfied = satisfied
        guard satisfied, let address else { return false }
        defer { self.address = address }
        return self.address.map { $0 != address } ?? false
    }

    /// The IPv4 address of the interface the path prefers.
    static func address(for path: NWPath) -> String? {
        guard let name = path.availableInterfaces.first?.name else { return nil }
        var list: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&list) == 0, let first = list else { return nil }
        defer { freeifaddrs(list) }
        for entry in sequence(first: first, next: { $0.pointee.ifa_next }) {
            guard let socketAddress = entry.pointee.ifa_addr, socketAddress.pointee.sa_family == UInt8(AF_INET),
                  String(cString: entry.pointee.ifa_name) == name else { continue }
            var host = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            guard getnameinfo(socketAddress, socklen_t(socketAddress.pointee.sa_len), &host, socklen_t(host.count),
                              nil, 0, NI_NUMERICHOST) == 0 else { continue }
            return String(cString: host)
        }
        return nil
    }
}

struct NativeStreamRemoteIceBuffer {
    private var remoteDescriptionReady = false
    private(set) var pending: [RTCIceCandidate] = []
    private(set) var droppedCandidates = 0

    mutating func receive(_ candidate: RTCIceCandidate) -> [RTCIceCandidate] {
        if remoteDescriptionReady { return [candidate] }
        if pending.count == 120 {
            pending.removeFirst()
            droppedCandidates += 1
        }
        pending.append(candidate)
        return []
    }

    mutating func remoteDescriptionWasSet() -> [RTCIceCandidate] {
        remoteDescriptionReady = true
        let candidates = pending
        pending.removeAll(keepingCapacity: true)
        return candidates
    }
}

enum NativeStreamLivenessAction: Equatable {
    case none
    case requestKeyframe(stalledFor: TimeInterval, attempt: Int)
    case restartTransport(stalledFor: TimeInterval)
}

struct NativeStreamLivenessWatchdog {
    private let keyframeAfter: TimeInterval
    private let keyframeInterval: TimeInterval
    private let restartAfter: TimeInterval
    private var lastProgressAt: TimeInterval?
    private var lastBytesReceived: Int?
    private var lastFramesDecoded: Int?
    private var lastKeyframeRequestAt: TimeInterval?
    private var keyframeAttempts = 0
    private(set) var latestObservationProgressed = false

    init(
        keyframeAfter: TimeInterval = 2,
        keyframeInterval: TimeInterval = 2,
        restartAfter: TimeInterval = 10
    ) {
        self.keyframeAfter = keyframeAfter
        self.keyframeInterval = keyframeInterval
        self.restartAfter = restartAfter
    }

    mutating func reset() {
        lastProgressAt = nil
        lastBytesReceived = nil
        lastFramesDecoded = nil
        lastKeyframeRequestAt = nil
        keyframeAttempts = 0
        latestObservationProgressed = false
    }

    mutating func markConnected(now: TimeInterval) {
        lastProgressAt = now
        lastKeyframeRequestAt = nil
        keyframeAttempts = 0
    }

    mutating func observe(
        now: TimeInterval,
        bytesReceived: Int?,
        framesDecoded: Int?,
        connected: Bool
    ) -> NativeStreamLivenessAction {
        latestObservationProgressed = false
        guard connected else {
            reset()
            return .none
        }

        let progressed: Bool
        if let framesDecoded {
            progressed = lastFramesDecoded.map { framesDecoded > $0 } ?? (framesDecoded > 0)
        } else if let bytesReceived {
            progressed = lastBytesReceived.map { bytesReceived > $0 } ?? (bytesReceived > 0)
        } else {
            progressed = false
        }
        if let bytesReceived {
            lastBytesReceived = bytesReceived
        }
        if let framesDecoded {
            lastFramesDecoded = framesDecoded
        }
        if progressed {
            latestObservationProgressed = true
            lastProgressAt = now
            lastKeyframeRequestAt = nil
            keyframeAttempts = 0
            return .none
        }

        guard let lastProgressAt else {
            self.lastProgressAt = now
            return .none
        }
        let stalledFor = now - lastProgressAt
        if stalledFor >= restartAfter {
            reset()
            return .restartTransport(stalledFor: stalledFor)
        }
        let keyframeDue = lastKeyframeRequestAt.map { now - $0 >= keyframeInterval } ?? true
        if stalledFor >= keyframeAfter, keyframeDue {
            lastKeyframeRequestAt = now
            keyframeAttempts += 1
            return .requestKeyframe(stalledFor: stalledFor, attempt: keyframeAttempts)
        }
        return .none
    }
}

struct NativeStreamRecoveryProgressTracker {
    private static let stableSampleCount = 3
    private var consecutiveProgressSamples = 0
    private var stable = false

    mutating func observe(progressed: Bool) -> Bool {
        guard !stable else { return false }
        guard progressed else {
            consecutiveProgressSamples = 0
            return false
        }
        consecutiveProgressSamples += 1
        guard consecutiveProgressSamples >= Self.stableSampleCount else { return false }
        stable = true
        return true
    }
}

/// The video receiver's own running totals, read from its `inbound-rtp` statistics.
struct NativeStreamReceiverCounters: Equatable {
    var freezes: Int?
    var keyframeRequests: Int?
    var resendRequests: Int?
    var framesDropped: Int?
    var bufferDelaySeconds: Double?
    var bufferEmitted: Int?

    /// How long a frame waited in the receive buffer, on average, since `previous`.
    func bufferMs(since previous: NativeStreamReceiverCounters) -> Double? {
        guard let delay = bufferDelaySeconds, let emitted = bufferEmitted,
              let previousDelay = previous.bufferDelaySeconds, let previousEmitted = previous.bufferEmitted,
              emitted > previousEmitted, delay >= previousDelay else { return nil }
        return (delay - previousDelay) / Double(emitted - previousEmitted) * 1_000
    }

    mutating func read(_ values: [String: NSObject]) {
        bufferDelaySeconds = (values["jitterBufferDelay"] as? NSNumber)?.doubleValue ?? bufferDelaySeconds
        bufferEmitted = (values["jitterBufferEmittedCount"] as? NSNumber)?.intValue ?? bufferEmitted
        freezes = (values["freezeCount"] as? NSNumber)?.intValue ?? freezes
        keyframeRequests = (values["pliCount"] as? NSNumber)?.intValue ?? keyframeRequests
        resendRequests = (values["nackCount"] as? NSNumber)?.intValue ?? resendRequests
    }
}

/// Requires sustained proof that packets are arriving near the requested rate while decoded
/// output falls behind and decoding exceeds one frame budget. This keeps network loss and a slow
/// cloud game from being misdiagnosed as a local decoder failure.
struct NativeStreamDecoderRecoveryGate {
    private let badSamplesBeforeRecovery: Int
    private let minimumReceivedRatio: Double
    private let maximumDecodedRatio: Double
    private let minimumDecodeBudgetRatio: Double
    private var badSamples = 0
    private var recoveryIssued = false

    init(
        badSamplesBeforeRecovery: Int = 5,
        minimumReceivedRatio: Double = 0.85,
        maximumDecodedRatio: Double = 0.80,
        minimumDecodeBudgetRatio: Double = 1.10
    ) {
        precondition(badSamplesBeforeRecovery > 0)
        self.badSamplesBeforeRecovery = badSamplesBeforeRecovery
        self.minimumReceivedRatio = minimumReceivedRatio
        self.maximumDecodedRatio = maximumDecodedRatio
        self.minimumDecodeBudgetRatio = minimumDecodeBudgetRatio
    }

    mutating func reset() {
        badSamples = 0
        recoveryIssued = false
    }

    mutating func observe(
        receivedFPS: Int?,
        decodedFPS: Int?,
        decodeMs: Double?,
        requestedFPS: Int,
        advancedCodecActive: Bool,
        recoveryEligible: Bool
    ) -> Bool {
        guard advancedCodecActive, recoveryEligible, !recoveryIssued else {
            badSamples = 0
            return false
        }
        let frameBudgetMs = 1_000.0 / Double(max(requestedFPS, 1))
        let overloaded: Bool
        if let receivedFPS, let decodedFPS, let decodeMs {
            overloaded = Double(receivedFPS) >= Double(requestedFPS) * minimumReceivedRatio
                && Double(decodedFPS) <= Double(receivedFPS) * maximumDecodedRatio
                && decodeMs >= frameBudgetMs * minimumDecodeBudgetRatio
        } else {
            overloaded = false
        }
        badSamples = overloaded ? badSamples + 1 : 0
        guard badSamples >= badSamplesBeforeRecovery else { return false }
        badSamples = 0
        recoveryIssued = true
        return true
    }
}

/// Arms during sustained raw packet loss, then asks for one clean keyframe after the path becomes
/// healthy. Recovery waits for congestion to clear and never changes settings or restarts media.
struct NativeStreamPacketLossRecoveryGate {
    private let badSamplesBeforeArmed: Int
    private let lossThresholdPercent: Double
    private let minimumPacketSample: Int
    private let cooldownSamples: Int
    private var consecutiveBadSamples = 0
    private var recoveryArmed = false
    private var remainingCooldownSamples = 0

    init(
        badSamplesBeforeArmed: Int = 2,
        lossThresholdPercent: Double = 5,
        minimumPacketSample: Int = 100,
        cooldownSamples: Int = 15
    ) {
        precondition(badSamplesBeforeArmed > 0)
        precondition((0...100).contains(lossThresholdPercent))
        precondition(minimumPacketSample > 0)
        precondition(cooldownSamples >= 0)
        self.badSamplesBeforeArmed = badSamplesBeforeArmed
        self.lossThresholdPercent = lossThresholdPercent
        self.minimumPacketSample = minimumPacketSample
        self.cooldownSamples = cooldownSamples
    }

    mutating func reset() {
        consecutiveBadSamples = 0
        recoveryArmed = false
        remainingCooldownSamples = 0
    }

    mutating func observe(
        lostDelta: Int?,
        receivedDelta: Int?,
        recoveryEligible: Bool
    ) -> Bool {
        guard recoveryEligible else {
            consecutiveBadSamples = 0
            recoveryArmed = false
            return false
        }
        guard let lostDelta, let receivedDelta,
              lostDelta >= 0, receivedDelta >= 0 else { return false }
        let total = lostDelta + receivedDelta
        guard total >= minimumPacketSample else { return false }
        if remainingCooldownSamples > 0 { remainingCooldownSamples -= 1 }

        let lossPercent = Double(lostDelta) / Double(total) * 100
        if lossPercent >= lossThresholdPercent {
            consecutiveBadSamples += 1
            if consecutiveBadSamples >= badSamplesBeforeArmed { recoveryArmed = true }
            return false
        }

        consecutiveBadSamples = 0
        guard recoveryArmed, remainingCooldownSamples == 0 else { return false }
        recoveryArmed = false
        remainingCooldownSamples = cooldownSamples
        return true
    }
}

enum NativeStreamSignalingFailureDisposition: Equatable {
    case retryTransport
    case retrySignaling
    case recoverSession
    case sessionEnded
}

func nativeStreamSignalingFailureDisposition(_ message: String) -> NativeStreamSignalingFailureDisposition {
    let value = message.lowercased()
    if value.contains("http=410") || value.contains("410 gone") { return .sessionEnded }
    if value.contains("http=404") || value.contains("404 not found") { return .recoverSession }
    let transientStatuses = ["http=429", "http=500", "http=502", "http=503", "http=504"]
    if transientStatuses.contains(where: value.contains) || value.contains("service unavailable") {
        return .retrySignaling
    }
    return .retryTransport
}

func nativeStreamShouldPreserveMediaAfterSignalingFailure(
    _ disposition: NativeStreamSignalingFailureDisposition,
    mediaConnected: Bool
) -> Bool {
    guard mediaConnected else { return false }
    return disposition == .retryTransport || disposition == .retrySignaling
}
#endif

enum StreamSessionTimerMode: Equatable {
    case countdown
    case stopwatch
}

struct StreamSessionLimit: Equatable {
    let tierLabel: String
    let limitHours: Int
    let mode: StreamSessionTimerMode

    var limitSeconds: Int {
        limitHours * 60 * 60
    }
}

struct StreamSessionTimerSnapshot: Equatable {
    let elapsedSeconds: Int
    let remainingSeconds: Int
    let progress: Double

    var isWarning: Bool {
        remainingSeconds <= 10 * 60
    }
}

let streamSessionWarningThresholdsSeconds = [
    30 * 60,
    10 * 60,
    5 * 60,
    3 * 60,
    60
]

func streamSessionLimit(for membershipTier: String?) -> StreamSessionLimit {
    switch StreamSettingsResolver.plan(for: membershipTier) {
    case .free:
        return StreamSessionLimit(tierLabel: "Free", limitHours: 1, mode: .countdown)
    case .priority:
        return StreamSessionLimit(tierLabel: "Performance", limitHours: 6, mode: .stopwatch)
    case .ultimate:
        return StreamSessionLimit(tierLabel: "Ultimate", limitHours: 8, mode: .stopwatch)
    }
}

func streamSessionTimerSnapshot(
    limit: StreamSessionLimit,
    startedAt: Date,
    now: Date = Date()
) -> StreamSessionTimerSnapshot {
    let elapsedSeconds = max(0, Int(now.timeIntervalSince(startedAt)))
    let remainingSeconds = max(0, limit.limitSeconds - elapsedSeconds)
    let progress = limit.limitSeconds > 0
        ? min(max(Double(elapsedSeconds) / Double(limit.limitSeconds), 0), 1)
        : 0
    return StreamSessionTimerSnapshot(
        elapsedSeconds: elapsedSeconds,
        remainingSeconds: remainingSeconds,
        progress: progress
    )
}

struct StreamSessionWarningTracker: Equatable {
    private(set) var previousRemainingSeconds: Int?
    private(set) var warnedThresholds: Set<Int> = []

    mutating func nextWarning(remainingSeconds: Int) -> Int? {
        defer { previousRemainingSeconds = remainingSeconds }
        guard let previousRemainingSeconds else { return nil }
        guard let crossedThreshold = streamSessionWarningThresholdsSeconds
            .filter({ previousRemainingSeconds > $0 && remainingSeconds <= $0 })
            .min() else {
            return nil
        }
        return warnedThresholds.insert(crossedThreshold).inserted ? crossedThreshold : nil
    }
}

func streamTouchLayoutProfile(gameTitle: String, settings: AppSettings) -> String {
    NativeTouchSupport.touchLayoutProfile(gameTitle: gameTitle, settings: settings)
}

#if os(iOS) && canImport(WebRTC)
fileprivate enum NativeStreamNetworkTransport: Equatable, Sendable {
    case wifi
    case cellular
    case ethernet
    case other
    case offline

    init(path: NWPath) {
        guard path.status == .satisfied else {
            self = .offline
            return
        }
        if path.usesInterfaceType(.wifi) {
            self = .wifi
        } else if path.usesInterfaceType(.cellular) {
            self = .cellular
        } else if path.usesInterfaceType(.wiredEthernet) {
            self = .ethernet
        } else {
            self = .other
        }
    }

    var shortLabel: String {
        switch self {
        case .wifi: return "Wi-Fi"
        case .cellular: return "Cell"
        case .ethernet: return "LAN"
        case .other: return "Net"
        case .offline: return "Off"
        }
    }

    var accessibilityLabel: String {
        switch self {
        case .wifi: return "Network: Wi-Fi"
        case .cellular: return "Network: Cellular"
        case .ethernet: return "Network: Ethernet"
        case .other: return "Network: Other"
        case .offline: return "Network: Offline"
        }
    }

    var systemImage: String {
        switch self {
        case .wifi: return "wifi"
        case .cellular: return "antenna.radiowaves.left.and.right"
        case .ethernet: return "cable.connector.horizontal"
        case .other: return "network"
        case .offline: return "network.slash"
        }
    }

    /// The coarser classification the session report reasons about. "Other" and "offline" both
    /// become unknown: neither tells the report anything it can turn into advice.
    var sessionNetworkKind: SessionNetworkKind {
        switch self {
        case .wifi: return .wifi
        case .cellular: return .cellular
        case .ethernet: return .wired
        case .other, .offline: return .unknown
        }
    }
}
#endif

/// Fires only when the server hands back something different from what was asked for.
///
/// Silence is the normal case and the point of the whole thing: a notice that appears on every
/// session teaches people to ignore it, so this one is worth reading precisely because it is rare.
struct StreamModeChangeNotice: Equatable, Identifiable {
    let requested: String
    let delivered: String
    let reason: Reason

    enum Reason: Equatable {
        case serverNegotiated
        case runtimeChange
        case safeRecovery(String)
    }

    var id: String { "\(requested)->\(delivered)" }

    var message: String {
        switch reason {
        case .serverNegotiated:
            return "Server chose \(delivered) — your \(requested) request wasn't available."
        case .runtimeChange:
            return "The game switched to \(delivered); you asked for \(requested)."
        case .safeRecovery(let why):
            return "Dropped to \(delivered) to keep the stream up. \(why)"
        }
    }

    /// Compares two geometries, ignoring the noise CloudMatch emits before video actually starts.
    static func between(
        requested: StreamVideoProfile,
        deliveredResolution: String?,
        reason: Reason
    ) -> StreamModeChangeNotice? {
        guard let deliveredResolution,
              let parts = parsedResolution(deliveredResolution),
              parts.width >= 320, parts.height >= 180 else { return nil }
        guard parts.width != requested.width || parts.height != requested.height else { return nil }
        return StreamModeChangeNotice(
            requested: "\(requested.width)x\(requested.height)",
            delivered: "\(parts.width)x\(parts.height)",
            reason: reason
        )
    }

    private static func parsedResolution(_ value: String) -> (width: Int, height: Int)? {
        let parts = value.split(separator: "x", maxSplits: 1).map(String.init)
        guard parts.count == 2, let w = Int(parts[0]), let h = Int(parts[1]), w > 0, h > 0 else { return nil }
        return (w, h)
    }
}

fileprivate enum NativeStreamGuidanceSheet: String, Identifiable {
    case streamTutorial
    case controllerTouchPrompt

    var id: String { rawValue }
}

fileprivate enum NativeStreamInputMode: Equatable {
    case nativeTouch
    case keyboardMouse
}

fileprivate enum NativeStreamInputModePrompt: String, Identifiable, Equatable {
    case switchToKeyboardMouse
    case switchToNativeTouch

    var id: String { rawValue }
    var title: String {
        switch self {
        case .switchToKeyboardMouse: return "Keyboard or mouse detected"
        case .switchToNativeTouch: return "Keyboard and mouse disconnected"
        }
    }
    var message: String {
        switch self {
        case .switchToKeyboardMouse: return "You’re using native touch. Switch to keyboard and mouse for this stream?"
        case .switchToNativeTouch: return "You’re using keyboard and mouse. Switch back to native touch for this stream?"
        }
    }
    var switchLabel: String {
        switch self {
        case .switchToKeyboardMouse: return "Switch to Keyboard & Mouse"
        case .switchToNativeTouch: return "Switch to Native Touch"
        }
    }
    var stayLabel: String {
        switch self {
        case .switchToKeyboardMouse: return "Stay on Native Touch"
        case .switchToNativeTouch: return "Keep Keyboard & Mouse"
        }
    }
}

struct StreamerView: View {
    #if os(iOS) && canImport(WebRTC)
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.openNowShellMode) private var shellMode
    @StateObject private var coordinator: NativeStreamCoordinator
    @State private var streamControlsRevealed = false
    private var streamChromeHidden: Bool {
        coordinator.liveSettings.hideStreamButtons && !streamControlsRevealed
    }

    init(
        session: ActiveSession,
        settings: AppSettings,
        sessionHistory: StreamSessionHistoryStore? = nil,
        membershipTier: String? = nil,
        onTouchLayoutChange: @escaping (String, TouchControlLayout) -> Void,
        onStreamerPreferencesChange: @escaping (StreamerPreferences) -> Void,
        onStreamSharpeningChange: @escaping (Bool, Double) -> Void,
        onFingerMouseEnabledChange: @escaping (Bool) -> Void,
        onPhoneRumbleFallbackChange: @escaping (Bool) -> Void,
        onStreamTutorialCompleted: @escaping () -> Void = {},
        onControllerTouchPromptDismissed: @escaping () -> Void = {},
        onStatsOverlayChange: @escaping (Bool) -> Void = { _ in },
        onTransportStable: @escaping () -> Void = {},
        onStreamTermination: @escaping (NvstSeatTermination) -> Void = { _ in },
        onTransportFailure: @escaping () -> Void = {},
        onSelectedVideoProfileRetry: @escaping (String) -> Void,
        onNativeFallbackRequiresFreshEndpoint: @escaping (String) -> Void,
        onRuntimeSample: @escaping (StreamRuntimeSample) -> Void = { _ in },
        onSettingsChange: @escaping (AppSettings) -> Void = { _ in },
        onBuildBugReportDeck: @escaping () -> BugReportPreflightDeck = { BugReportPreflightDeck() },
        onSubmitBugReport: @escaping (BugReportDraft, BugReportPreflightDeck) async -> Result<String, Error> = { _, _ in
            .failure(BugReportError.invalid("Bug reporting isn't available in this build."))
        },
        onClose: @escaping () -> Void,
        onEndSession: (() -> Void)? = nil,
        onRetry: (() -> Void)? = nil,
        retryBudgetLeft: @escaping () -> Bool = { true },
        onReopen: (() -> Void)? = nil,
        onVideoRequest: ((String, Int) -> Void)? = nil
    ) {
        _coordinator = StateObject(
            wrappedValue: NativeStreamCoordinator(
                session: session,
                settings: settings,
                membershipTier: membershipTier,
                sessionHistory: sessionHistory,
                onTouchLayoutChange: onTouchLayoutChange,
                onStreamerPreferencesChange: onStreamerPreferencesChange,
                onStreamSharpeningChange: onStreamSharpeningChange,
                onFingerMouseEnabledChange: onFingerMouseEnabledChange,
                onPhoneRumbleFallbackChange: onPhoneRumbleFallbackChange,
                onStreamTutorialCompleted: onStreamTutorialCompleted,
                onControllerTouchPromptDismissed: onControllerTouchPromptDismissed,
                onStatsOverlayChange: onStatsOverlayChange,
                onTransportStable: onTransportStable,
                onStreamTermination: onStreamTermination,
                onTransportFailure: onTransportFailure,
                onSelectedVideoProfileRetry: onSelectedVideoProfileRetry,
                onRuntimeSample: onRuntimeSample,
                onSettingsChange: onSettingsChange,
                onBuildBugReportDeck: onBuildBugReportDeck,
                onSubmitBugReport: onSubmitBugReport,
                onClose: onClose,
                onRetry: onRetry,
                retryBudgetLeft: retryBudgetLeft,
                onReopen: onReopen,
                onVideoRequest: onVideoRequest,
                onEndSession: onEndSession
            )
        )
        _ = onNativeFallbackRequiresFreshEndpoint
    }

    /// True while the game owns hardware mouse input: playing, with nothing of ours on top.
    private var pointerCaptureWanted: Bool {
        NativeStreamPointerCapturePolicy.shouldCapture(
            videoActive: coordinator.videoActive && !coordinator.showStatusOverlay,
            sceneActive: scenePhase == .active, controlsVisible: coordinator.controlsPanelVisible,
            editing: coordinator.touchLayoutEditing,
            guidanceVisible: coordinator.presentedGuidanceSheet != nil || coordinator.inputModePrompt != nil)
    }

    /// Whether the Paste pill is in the top row: Paste Into Games on. Console mode leaves it
    /// out: the controller's focus cannot reach it, and in the game the controller belongs to
    /// the game.
    private var pastePillShown: Bool {
        coordinator.liveSettings.clipboardPasteEnabled && shellMode != .console
    }

    /// Whether the Paste pill watches the clipboard: on screen over a running stream, so not in
    /// immersive mode, and with nothing open on top.
    private var pastePillAllowed: Bool {
        pastePillShown && !streamChromeHidden
            && coordinator.videoActive && !coordinator.showStatusOverlay
            && scenePhase == .active
            && !coordinator.controlsPanelVisible && !coordinator.touchLayoutEditing
            && coordinator.presentedGuidanceSheet == nil && coordinator.inputModePrompt == nil
    }

    var body: some View {
        GeometryReader { proxy in
            let belowPicture = coordinator.fold.map { proxy.size.height - $0.lowerBound } ?? 0
            let pictureSize = CGSize(width: proxy.size.width, height: proxy.size.height - belowPicture)
            ZStack {
                Color.black
                    .ignoresSafeArea()

                NativeStreamVideoView(coordinator: coordinator).equatable()
                    .padding(.bottom, belowPicture)
                    .ignoresSafeArea()
                    .offset(y: -coordinator.keyboardLift)

                NativeStreamTouchCaptureView(
                    inputBridge: coordinator.inputBridge,
                    inputEnabled: coordinator.fingerMouseCaptureEnabled,
                    nativeTouchEnabled: coordinator.nativeTouchCaptureEnabled,
                    directClickEnabled: coordinator.liveSettings.touch.mouseDirectClick,
                    geometry: { [weak coordinator] in
                        coordinator?.currentTouchGeometry() ?? NativeStreamTouchGeometry()
                    },
                    onZoomGesture: coordinator.applyFingerMouseZoom,
                    keyboardPresented: coordinator.keyboardPresented,
                    onPointed: { [weak coordinator] in coordinator?.lastPointedY = $0 }
                )
                    .padding(.bottom, belowPicture)
                    .ignoresSafeArea()
                    .offset(y: -coordinator.keyboardLift)

                NativeStreamFoldTrackpad(coordinator: coordinator)
                NativeStreamKeyboardLayer(coordinator: coordinator, keysBelowFold: !streamChromeHidden
                    && coordinator.foldTrackpadEnabled && !coordinator.shouldShowVirtualController)

                if streamChromeHidden {
                    Color.clear
                        .frame(maxWidth: .infinity)
                        .frame(height: max(62, proxy.safeAreaInsets.top + 48))
                        .contentShape(Rectangle())
                        .accessibilityLabel("Show stream controls")
                        .accessibilityAddTraits(.isButton)
                        .accessibilityAction { streamControlsRevealed = true }
                        .frame(maxHeight: .infinity, alignment: .top)
                        .allowsHitTesting(true)
                }

                NativeStreamTouchControlsLayer(coordinator: coordinator)

                VStack {
                    // Three stats positions, so the HUD can be moved off whichever corner the
                    // current game already uses. The overlay buttons take the opposite side.
                    HStack(alignment: .top, spacing: 10) {
                        let statsPosition = coordinator.streamerPreferences.statsPosition

                        if !streamChromeHidden {
                            if coordinator.showStatsOverlay, statsPosition == .left {
                                streamStatsPill
                            }

                            if statsPosition != .left {
                                streamOverlayButtons
                            }

                            Spacer(minLength: 10)

                            if coordinator.showStatsOverlay, statsPosition == .center {
                                streamStatsPill
                                Spacer(minLength: 10)
                            }

                            if statsPosition == .left {
                                streamOverlayButtons
                            }

                            if coordinator.showStatsOverlay, statsPosition == .right {
                                streamStatsPill
                            }
                        }
                    }
                    .padding(.top, max(22, proxy.safeAreaInsets.top + 8))
                    .padding(.horizontal, max(12, proxy.safeAreaInsets.leading + 12))

                    if let notice = coordinator.modeChangeNotice {
                        NativeStreamModePill(notice: notice) {
                            coordinator.dismissModeChangeNotice()
                        }
                        .padding(.horizontal, max(12, proxy.safeAreaInsets.leading + 12))
                        .padding(.top, 8)
                        .transition(.opacity.combined(with: .move(edge: .top)))
                    }

                    Spacer()

                    if coordinator.antiAfkActive {
                        NativeStreamAntiAfkIndicator()
                            .padding(.leading, max(12, proxy.safeAreaInsets.leading + 12))
                            .padding(.bottom, max(10, proxy.safeAreaInsets.bottom + 8))
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .top)
                .animation(.easeInOut(duration: 0.22), value: coordinator.modeChangeNotice)



                if coordinator.showStatusOverlay {
                    NativeStreamStatusOverlay(
                        status: coordinator.statusText,
                        detail: coordinator.detailText
                    )
                    .frame(maxWidth: min(proxy.size.width - 48, 420))
                    .padding(.bottom, belowPicture)
                    .allowsHitTesting(false)
                }

                if coordinator.controlsPanelVisible {
                    // The drawer lays itself out against the safe area, with its own scrim.
                    NativeStreamControlsPanel(coordinator: coordinator)
                        .transition(reduceMotion ? .opacity : .move(edge: .leading).combined(with: .opacity))
                }

                if let sessionWarningText = coordinator.sessionWarningText {
                    VStack {
                        Spacer()
                        NativeStreamSessionWarningBanner(message: sessionWarningText)
                            .frame(maxWidth: min(proxy.size.width - 32, 420))
                            .padding(.horizontal, 16)
                            .padding(.bottom, max(24, proxy.safeAreaInsets.bottom + 18))
                    }
                    .allowsHitTesting(false)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                    .zIndex(50)
                }
            }
            .simultaneousGesture(
                SpatialTapGesture(count: 2).onEnded { tap in
                    guard coordinator.liveSettings.hideStreamButtons,
                          !coordinator.controlsPanelVisible,
                          tap.location.y <= max(62, proxy.safeAreaInsets.top + 48) else { return }
                    streamControlsRevealed.toggle()
                },
                including: coordinator.liveSettings.hideStreamButtons ? .all : .none
            )
            .animation(.easeInOut(duration: 0.18), value: coordinator.controlsPanelVisible)
            .animation(.easeInOut(duration: 0.18), value: coordinator.showStatsOverlay)
            .animation(.easeInOut(duration: 0.18), value: coordinator.shouldShowVirtualController)
            .animation(.easeInOut(duration: 0.18), value: coordinator.sessionWarningText)
            .task(id: coordinator.sessionID) {
                coordinator.handleScenePhase(scenePhase)
                coordinator.start(viewportSize: pictureSize)
            }
            .onAppear { coordinator.pastePill.setAllowed(pastePillAllowed) }
            .onChangeCompat(of: pastePillAllowed) { allowed in
                coordinator.pastePill.setAllowed(allowed)
            }
            .onChangeCompat(of: scenePhase) { newPhase in
                coordinator.handleScenePhase(newPhase)
            }
            .onChangeCompat(of: pictureSize) { newSize in
                coordinator.updateViewportSize(newSize)
            }
            .trackingFold(of: proxy, coordinator: coordinator)
            .onChangeCompat(of: coordinator.liveSettings.hideStreamButtons) { _ in
                streamControlsRevealed = false
            }
            .onDisappear {
                coordinator.pastePill.setAllowed(false)
                coordinator.handleViewDisappear(scenePhase: scenePhase)
            }
        }
        .background(NativeStreamPresentationPreferences(pointerCaptureRequested: pointerCaptureWanted))
        .sheet(item: $coordinator.presentedGuidanceSheet) { destination in
            switch destination {
            case .streamTutorial:
                NativeStreamTutorialSheet(coordinator: coordinator)
            case .controllerTouchPrompt:
                NativeControllerTouchPromptSheet(coordinator: coordinator)
            }
        }
        .alert(item: $coordinator.inputModePrompt) { prompt in
            Alert(
                title: Text(prompt.title),
                message: Text(prompt.message),
                primaryButton: .default(Text(prompt.switchLabel)) {
                    coordinator.acceptInputModePrompt(prompt)
                },
                secondaryButton: .cancel(Text(prompt.stayLabel)) {
                    coordinator.dismissInputModePrompt()
                }
            )
        }
        .onChangeCompat(of: coordinator.controlsPanelVisible) { _ in
            coordinator.presentPendingInputModePromptIfPossible()
        }
        .onChangeCompat(of: coordinator.presentedGuidanceSheet) { _ in
            coordinator.presentPendingInputModePromptIfPossible()
        }
    }

    @ViewBuilder
    private var streamStatsPill: some View {
        NativeStreamStatsPill(
            gameTitle: coordinator.gameTitle,
            status: coordinator.statusText,
            snapshot: coordinator.statsSnapshot,
            preferences: coordinator.streamerPreferences,
            metrics: coordinator.statsMetrics,
            deviceStatus: coordinator.deviceStatus,
            style: coordinator.statsDisplayStyle,
            sessionDurationText: coordinator.sessionDurationText
        )
        .transition(.opacity.combined(with: .move(edge: .top)))
    }

    private var streamOverlayButtons: some View {
        HStack(spacing: 10) {
            NativeStreamOverlayButton(systemImage: "slider.horizontal.3", label: "Stream controls") {
                coordinator.toggleControlsPanel()
            }
            if shellMode != .console {
                NativeStreamKeyboardButton(coordinator: coordinator)
            }
            if pastePillShown {
                NativeStreamPastePill(model: coordinator.pastePill) { text in
                    coordinator.pasteTextIntoStream(text)
                }
            }
        }
    }
    #else
    private let session: ActiveSession
    private let onClose: () -> Void

    init(
        session: ActiveSession,
        settings: AppSettings,
        sessionHistory: StreamSessionHistoryStore? = nil,
        membershipTier: String? = nil,
        onTouchLayoutChange: @escaping (String, TouchControlLayout) -> Void,
        onStreamerPreferencesChange: @escaping (StreamerPreferences) -> Void,
        onStreamSharpeningChange: @escaping (Bool, Double) -> Void,
        onFingerMouseEnabledChange: @escaping (Bool) -> Void,
        onPhoneRumbleFallbackChange: @escaping (Bool) -> Void,
        onStreamTutorialCompleted: @escaping () -> Void = {},
        onControllerTouchPromptDismissed: @escaping () -> Void = {},
        onStatsOverlayChange: @escaping (Bool) -> Void = { _ in },
        onTransportStable: @escaping () -> Void = {},
        onStreamTermination: @escaping (NvstSeatTermination) -> Void = { _ in },
        onTransportFailure: @escaping () -> Void = {},
        onSelectedVideoProfileRetry: @escaping (String) -> Void,
        onNativeFallbackRequiresFreshEndpoint: @escaping (String) -> Void,
        onRuntimeSample: @escaping (StreamRuntimeSample) -> Void = { _ in },
        onSettingsChange: @escaping (AppSettings) -> Void = { _ in },
        onBuildBugReportDeck: @escaping () -> BugReportPreflightDeck = { BugReportPreflightDeck() },
        onSubmitBugReport: @escaping (BugReportDraft, BugReportPreflightDeck) async -> Result<String, Error> = { _, _ in
            .failure(BugReportError.invalid("Bug reporting isn't available in this build."))
        },
        onClose: @escaping () -> Void,
        onEndSession: (() -> Void)? = nil,
        onRetry: (() -> Void)? = nil
    ) {
        self.session = session
        self.onClose = onClose
        _ = onEndSession
        _ = settings
        _ = membershipTier
        _ = onTouchLayoutChange
        _ = onStreamerPreferencesChange
        _ = onStreamSharpeningChange
        _ = onFingerMouseEnabledChange
        _ = onPhoneRumbleFallbackChange
        _ = onStreamTutorialCompleted
        _ = onControllerTouchPromptDismissed
        _ = onStatsOverlayChange
        _ = onTransportStable
        _ = onStreamTermination
        _ = onTransportFailure
        _ = onSelectedVideoProfileRetry
        _ = onNativeFallbackRequiresFreshEndpoint
        _ = onRuntimeSample
        _ = onSettingsChange
        _ = onBuildBugReportDeck
        _ = onSubmitBugReport
        _ = onRetry
    }

    var body: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            VStack(spacing: 16) {
                Image(systemName: "display.trianglebadge.exclamationmark")
                    .font(.largeTitle)
                Text("Streaming Unavailable")
                    .font(.headline)
                Text("\(session.game.title) is ready, but this platform build does not include the iOS WebRTC runtime.")
                    .font(.subheadline)
                    .multilineTextAlignment(.center)
                    .foregroundStyle(.secondary)
                Button("Close") {
                    onClose()
                }
                .buttonStyle(.borderedProminent)
            }
            .padding()
            .foregroundStyle(.white)
        }
    }
    #endif
}

#if os(iOS) && canImport(WebRTC)
private struct NativeStreamStatsSnapshot: Equatable {
    var codec = "--"
    var effects = ""
    var presentationRates: NativeStreamPresentationRates?
    var colorMode = "--"
    var requestedColor = ""
    var resolution = "--"
    var fps: Int?
    var bitrateKbps: Int?
    var pingMs: Int?
    var decoded = 0
    var rendered = 0
    var dropped = 0
    var lossPercent = 0.0
    var jitterMs: Int?
    /// Input-to-output decode latency for the last window, in milliseconds.
    var decodeMs: Double?
    /// The zone the session is running in, for the HUD's Server metric.
    var serverLabel: String?
    var gpuLabel: String?
    var targetFps: Int = 60
    var inputSummary = "r0/p0"
    var detail = ""

    static let empty = NativeStreamStatsSnapshot()

    var decodeText: String {
        decodeMs.map { String(format: "%.1fms", $0) } ?? "--"
    }

    var lossText: String {
        String(format: "%.1f%%", lossPercent)
    }

    var fpsText: String {
        fps.map(String.init) ?? "--"
    }

    var bitrateText: String {
        guard let bitrateKbps else { return "--" }
        if bitrateKbps >= 1000 {
            return String(format: "%.1f Mbps", Double(bitrateKbps) / 1000.0)
        }
        return "\(bitrateKbps) Kbps"
    }

    var compactBitrateText: String {
        guard let bitrateKbps else { return "--" }
        if bitrateKbps >= 1000 {
            return String(format: "%.1fM", Double(bitrateKbps) / 1000.0)
        }
        return "\(bitrateKbps)K"
    }

    var pingText: String {
        pingMs.map { "\($0)ms" } ?? "--"
    }
}

private struct NativeStreamDeviceStatus: Equatable {
    var timeText: String = "--:--"
    var batteryPercent: Int?
    var batteryState: UIDevice.BatteryState = .unknown
    var sessionBattery = StreamSessionBattery()
    var networkTransport: NativeStreamNetworkTransport = .offline

    static func current(
        networkTransport: NativeStreamNetworkTransport = .offline
    ) -> NativeStreamDeviceStatus {
        let level = UIDevice.current.batteryLevel
        let percent = level >= 0 ? Int((level * 100).rounded()) : nil
        return NativeStreamDeviceStatus(
            timeText: timeFormatter.string(from: Date()),
            batteryPercent: percent,
            batteryState: UIDevice.current.batteryState,
            networkTransport: networkTransport
        )
    }

    var batterySymbol: String {
        if batteryState == .charging || batteryState == .full {
            return "battery.100.bolt"
        }
        guard let batteryPercent else { return "battery.100" }
        switch batteryPercent {
        case 76...100: return "battery.100"
        case 51...75: return "battery.75"
        case 26...50: return "battery.50"
        case 1...25: return "battery.25"
        default: return "battery.0"
        }
    }

    private static let timeFormatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.timeStyle = .short
        formatter.dateStyle = .none
        return formatter
    }()
}

/// The one overlay that is allowed to interrupt gameplay, because it explains something the
/// player would otherwise blame on their connection.
private struct NativeStreamModePill: View {
    let notice: StreamModeChangeNotice
    let onDismiss: () -> Void
    @Environment(\.openNowTheme) private var theme

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "rectangle.on.rectangle.angled")
                .font(.caption)
                .accessibilityHidden(true)
            Text(notice.message)
                .font(.caption)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.caption2.weight(.bold))
                    .frame(width: 28, height: 28)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Dismiss")
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: 460, alignment: .leading)
        .background(.black.opacity(0.72), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .stroke(theme.warningText.opacity(0.6), lineWidth: 1)
        )
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isStaticText)
    }
}

/// A twelve-point dot, bottom-left, present only while the keepalive is running. Deliberately
/// nothing more: it exists so a player can tell the input they did not make came from OpenNOW.
private struct NativeStreamAntiAfkIndicator: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.openNowTheme) private var theme
    @State private var pulsing = false

    var body: some View {
        Circle()
            .fill(theme.warningText)
            .frame(width: 12, height: 12)
            .opacity(pulsing ? 0.35 : 0.9)
            .animation(
                reduceMotion ? nil : .easeInOut(duration: 1.4).repeatForever(autoreverses: true),
                value: pulsing
            )
            .onAppear { pulsing = !reduceMotion }
            .accessibilityLabel("Anti-AFK is keeping the session awake")
    }
}

private struct NativeStreamStatusOverlay: View {
    let status: String
    let detail: String

    var body: some View {
        VStack(spacing: 8) {
            ProgressView()
                .tint(.white)
            Text(status)
                .font(.headline)
            if !detail.isEmpty {
                Text(detail)
                    .font(.footnote)
                    .foregroundStyle(.white.opacity(0.72))
                    .multilineTextAlignment(.center)
                    .lineLimit(3)
            }
        }
        .foregroundStyle(.white)
        .padding(16)
        .background(.black.opacity(0.58), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}

private struct NativeStreamSessionWarningBanner: View {
    let message: String

    var body: some View {
        Label {
            Text(message)
                .font(.subheadline.weight(.semibold))
        } icon: {
            Image(systemName: "clock.badge.exclamationmark")
                .foregroundStyle(.orange)
        }
        .foregroundStyle(.primary)
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(Color.orange.opacity(0.28), lineWidth: 1)
        )
        .shadow(color: .black.opacity(0.24), radius: 12, y: 4)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(message)
    }
}

private struct NativeStreamOverlayButton: View {
    let systemImage: String
    let label: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: systemImage)
                .font(.system(size: 17, weight: .semibold))
                .frame(width: 42, height: 42)
        }
        .buttonStyle(.plain)
        .foregroundStyle(.white)
        .background(.black.opacity(0.52), in: Circle())
        .overlay(Circle().stroke(Color.white.opacity(0.12), lineWidth: 1))
        .accessibilityLabel(label)
    }
}

/// Brings the iOS keyboard up over the game, and puts it away again.
private struct NativeStreamKeyboardButton: View {
    @ObservedObject var coordinator: NativeStreamCoordinator

    var body: some View {
        NativeStreamOverlayButton(
            systemImage: coordinator.keyboardPresented ? "keyboard.chevron.compact.down" : "keyboard",
            label: coordinator.keyboardPresented ? "Hide keyboard" : "Keyboard"
        ) {
            coordinator.keyboardPresented.toggle()
        }
        .accessibilityIdentifier("stream-keyboard")
    }
}

/// The in-stream stats HUD.
///
/// Two rules govern everything here. First, a reading in the normal range renders in plain white —
/// tinting the healthy case is what makes the unhealthy one hard to spot. Second, the whole view
/// reads a throttled snapshot, never the live stats stream: it must not re-render on the video's
/// timeline, because a HUD that costs four percent of a frame budget costs the player two frames
/// a second.
private struct NativeStreamStatsPill: View {
    let gameTitle: String
    let status: String
    let snapshot: NativeStreamStatsSnapshot
    let preferences: StreamerPreferences
    let metrics: StreamStatsMetrics
    let deviceStatus: NativeStreamDeviceStatus
    let style: StreamStatsStyle
    let sessionDurationText: String?

    @Environment(\.accessibilityDifferentiateWithoutColor) private var differentiateWithoutColor
    @Environment(\.openNowTheme) private var theme

    private struct Readout: Identifiable {
        let id: String
        let label: String
        let compact: String
        let detailed: String
        var level: StreamQualityLevel = .good
        var symbol: String?
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Group {
                if style == .compact {
                    compactPill
                } else {
                    detailedPanel
                }
            }
            if metrics.displayedFPS, let rates = snapshot.presentationRates {
                Text(rates.label).font(.caption2.monospacedDigit()).foregroundStyle(.white)
                    .padding(.horizontal, 10).padding(.vertical, 4)
                    .background(.black.opacity(0.50), in: Capsule())
            }
            if metrics.renderer, !snapshot.effects.isEmpty {
                Text(snapshot.effects).font(.caption2.monospacedDigit()).foregroundStyle(.white)
                    .padding(.horizontal, 10).padding(.vertical, 4)
                    .background(.black.opacity(0.50), in: Capsule())
            }
        }
        // The HUD sits under a thumb and updates every second, which makes it hostile to
        // VoiceOver's swipe navigation. The same numbers are readable in the control panel.
        .accessibilityHidden(true)
    }

    private var compactPill: some View {
        ViewThatFits(in: .horizontal) {
            readoutRow(readouts, spacing: 8)
            readoutRow(Array(readouts.prefix(4)), spacing: 7)
            readoutRow(Array(readouts.prefix(2)), spacing: 6)
        }
        .font(.caption2.weight(.semibold).monospacedDigit())
        .lineLimit(1)
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(.black.opacity(0.50), in: Capsule())
        .overlay(Capsule().stroke(Color.white.opacity(0.10), lineWidth: 1))
    }

    private func readoutRow(_ items: [Readout], spacing: CGFloat) -> some View {
        HStack(spacing: spacing) {
            if let sessionDurationText {
                Text(sessionDurationText).foregroundStyle(.white)
            }
            ForEach(items) { item in
                HStack(spacing: 3) {
                    if let symbol = item.symbol {
                        Image(systemName: symbol)
                    }
                    if differentiateWithoutColor, let glyph = item.level.glyph, item.level != .good {
                        Image(systemName: glyph)
                    }
                    Text(item.compact)
                }
                .foregroundStyle(item.level.tint(theme) ?? Color.white)
            }
        }
    }

    private var detailedPanel: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(gameTitle)
                .font(.caption.weight(.bold))
                .lineLimit(1)

            ForEach(readouts) { item in
                HStack(spacing: 8) {
                    Text(item.label)
                        .foregroundStyle(.white.opacity(0.66))
                    Spacer(minLength: 12)
                    if differentiateWithoutColor, let glyph = item.level.glyph, item.level != .good {
                        Image(systemName: glyph).font(.caption2)
                    }
                    Text(item.detailed)
                        .foregroundStyle(item.level.tint(theme) ?? Color.white)
                }
                .font(.caption2.monospacedDigit())
                .lineLimit(1)
            }

            if let sessionDurationText {
                HStack(spacing: 8) {
                    Label(sessionDurationText, systemImage: "stopwatch")
                    if status != "Streaming" { Text(status).lineLimit(1) }
                    if preferences.audioMuted { Text("muted") }
                }
                .font(.caption2)
                .foregroundStyle(.white.opacity(0.66))
                .padding(.top, 2)
            }
        }
        .foregroundStyle(.white)
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .frame(minWidth: 168, maxWidth: 300, alignment: .leading)
        .background(.black.opacity(0.70), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(Color.white.opacity(0.10), lineWidth: 1))
    }

    /// Built in a fixed order so the HUD never reshuffles between samples — a readout that moves
    /// is a readout nobody can glance at.
    private var readouts: [Readout] {
        var items: [Readout] = []
        if metrics.sessionBattery {
            items.append(Readout(id: "sessionBattery", label: "Session battery",
                compact: deviceStatus.sessionBattery.changeText, detailed: deviceStatus.sessionBattery.summary,
                symbol: deviceStatus.batterySymbol))
        }

        if metrics.fps {
            let level = snapshot.fps.map {
                StreamQuality.frameRate(Double($0), targetFps: snapshot.targetFps)
            } ?? .good
            items.append(Readout(
                id: "fps",
                label: "Frame rate",
                compact: "\(snapshot.fpsText) fps",
                detailed: "\(snapshot.fpsText) / \(snapshot.targetFps)",
                level: level
            ))
        }
        if metrics.ping {
            let level = snapshot.pingMs.map(StreamQuality.latency) ?? .good
            items.append(Readout(
                id: "ping",
                label: "Ping",
                compact: snapshot.pingText,
                detailed: snapshot.pingText,
                level: level
            ))
        }
        if metrics.latency {
            let level = snapshot.decodeMs.map {
                StreamQuality.decode($0, targetFps: snapshot.targetFps, actualFps: snapshot.fps.map(Double.init))
            } ?? .good
            items.append(Readout(
                id: "decode",
                label: "Decode",
                compact: snapshot.decodeText,
                detailed: snapshot.decodeText,
                level: level
            ))
        }
        if metrics.bitrate {
            items.append(Readout(
                id: "bitrate",
                label: "Bitrate",
                compact: snapshot.compactBitrateText,
                detailed: snapshot.bitrateText
            ))
        }
        if metrics.packetLoss {
            items.append(Readout(
                id: "loss",
                label: "Loss",
                compact: snapshot.lossText,
                detailed: snapshot.lossText,
                level: StreamQuality.packetLoss(snapshot.lossPercent)
            ))
        }
        if metrics.resolution {
            items.append(Readout(
                id: "resolution",
                label: "Resolution",
                compact: snapshot.resolution,
                detailed: snapshot.resolution
            ))
        }
        if metrics.codec {
            items.append(Readout(
                id: "codec",
                label: "Codec",
                compact: snapshot.codec,
                detailed: snapshot.codec
            ))
        }
        if metrics.codec {
            items.append(Readout(id: "color", label: "Color", compact: snapshot.colorMode + (snapshot.requestedColor.hasSuffix("HDR") && snapshot.colorMode.contains("SDR") ? " (HDR requested)" : ""),
                                 detailed: snapshot.requestedColor.isEmpty ? snapshot.colorMode : "Received: " + snapshot.colorMode + " · Requested: " + snapshot.requestedColor))
        }
        if metrics.location, let server = snapshot.serverLabel, !server.isEmpty {
            items.append(Readout(
                id: "server",
                label: "Server",
                compact: server,
                detailed: server
            ))
        }
        if metrics.gpu, let gpu = snapshot.gpuLabel, !gpu.isEmpty {
            items.append(Readout(id: "gpu", label: "GPU", compact: gpu, detailed: gpu))
        }
        if metrics.connection {
            items.append(Readout(
                id: "network",
                label: "Network",
                compact: deviceStatus.networkTransport.shortLabel,
                detailed: deviceStatus.networkTransport.shortLabel,
                symbol: deviceStatus.networkTransport.systemImage
            ))
        }
        if metrics.battery {
            let percent = deviceStatus.batteryPercent.map { "\($0)%" } ?? "--"
            items.append(Readout(
                id: "battery",
                label: "Battery",
                compact: percent,
                detailed: percent,
                // Below 20% and not charging is worth flagging: the stream is the reason.
                level: batteryLevel,
                symbol: deviceStatus.batterySymbol
            ))
        }
        if preferences.showStatsClock {
            items.append(Readout(
                id: "clock",
                label: "Time",
                compact: deviceStatus.timeText,
                detailed: deviceStatus.timeText
            ))
        }
        return items
    }

    private var batteryLevel: StreamQualityLevel {
        guard deviceStatus.batteryState != .charging, deviceStatus.batteryState != .full,
              let percent = deviceStatus.batteryPercent else { return .good }
        switch percent {
        case ..<10: return .poor
        case ..<20: return .fair
        default: return .good
        }
    }
}

private struct NativeStreamTutorialSheet: View {
    @ObservedObject var coordinator: NativeStreamCoordinator
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    Image(systemName: "slider.horizontal.3")
                        .font(.system(size: 44, weight: .semibold))
                        .foregroundStyle(.tint)
                        .accessibilityHidden(true)

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Step 1 of 2")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(.tint)
                        Text("Open Stream Controls")
                            .font(.title2.bold())
                        Text("Stream controls let you manage audio, video, input, and your touch layout without ending the session.")
                            .foregroundStyle(.secondary)
                    }

                    Label("Use the sliders button at the top of the stream.", systemImage: "1.circle.fill")
                    Label("The stream keeps running while controls are open.", systemImage: "2.circle.fill")
                    Label("Choose Back to game to return to gameplay.", systemImage: "3.circle.fill")
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(20)
            }
            .safeAreaInset(edge: .bottom) {
                HStack(spacing: 10) {
                    Button("Skip Tutorial") {
                        coordinator.skipStreamTutorial()
                        dismiss()
                    }
                    .buttonStyle(.bordered)

                    Button("Show Stream Controls") {
                        coordinator.beginStreamTutorialControlsStep()
                        dismiss()
                    }
                    .buttonStyle(.borderedProminent)
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
                .background(.bar)
            }
            .navigationTitle("Stream Tutorial")
            .navigationBarTitleDisplayMode(.inline)
        }
        .presentationDetents([.medium, .large])
        .interactiveDismissDisabled()
    }
}

private struct NativeControllerTouchPromptSheet: View {
    @ObservedObject var coordinator: NativeStreamCoordinator
    @Environment(\.dismiss) private var dismiss
    @State private var doNotShowAgain = false

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 18) {
                Label("Controller Connected", systemImage: "gamecontroller.fill")
                    .font(.title2.bold())
                    .foregroundStyle(.tint)

                Text("OpenNOW hides the on-screen controller while a physical controller is connected. You can keep it hidden or show both for this stream.")
                    .foregroundStyle(.secondary)

                Toggle("Don't show this again", isOn: $doNotShowAgain)

                VStack(spacing: 10) {
                    Button("Show Both") {
                        coordinator.resolveControllerTouchPrompt(
                            showTouchControls: true,
                            doNotShowAgain: doNotShowAgain
                        )
                        dismiss()
                    }
                    .buttonStyle(.borderedProminent)
                    .frame(maxWidth: .infinity)

                    Button("Keep Touch Controls Hidden") {
                        coordinator.resolveControllerTouchPrompt(
                            showTouchControls: false,
                            doNotShowAgain: doNotShowAgain
                        )
                        dismiss()
                    }
                    .buttonStyle(.bordered)
                    .frame(maxWidth: .infinity)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .padding(20)
            .navigationTitle("Input")
            .navigationBarTitleDisplayMode(.inline)
        }
        .presentationDetents([.medium])
        .interactiveDismissDisabled()
    }
}

private struct NativeStreamTutorialDoneCallout: View {
    @ObservedObject var coordinator: NativeStreamCoordinator

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "checkmark.circle.fill")
                .font(.title2)
                .foregroundStyle(.tint)
            VStack(alignment: .leading, spacing: 2) {
                Text("Step 2 of 2")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(.tint)
                Text("Choose Back to game to return to your game.")
                    .font(.subheadline.weight(.semibold))
            }
            Spacer(minLength: 8)
            Button("Skip") {
                coordinator.skipStreamTutorial()
            }
            .buttonStyle(.bordered)
            .controlSize(.small)
        }
        .padding(12)
        .background(Color.accentColor.opacity(0.12), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .stroke(Color.accentColor.opacity(0.35), lineWidth: 1)
        )
    }
}

/// S7 — the in-stream drawer (redesign §6.6).
///
/// A left drawer over the game, so the picture stays in view on the right. The root page holds
/// what a player reaches for mid-session: back to the game, the five toggles and the keys to send.
/// It lists the settings pages, which open inside the drawer and come back with B or the back
/// button. The footer holds the two ways out and is pinned at every text size, so it can always be
/// reached without scrolling. Below accessibility sizes the header and Back to game are pinned too.
struct NativeStreamControlsPanel: View {
    @ObservedObject var coordinator: NativeStreamCoordinator
    @State private var page: Tab
    @State private var endConfirmationVisible = false
    @State private var bugReportDeck: BugReportPreflightDeck?
    @State private var controllerMappingsPresented = false
    @State private var steamControllerPresented = false
    @State private var draftBitrateMbps: Int?
    @State private var draftCodec: String?
    @State private var draftResolution: String?
    @State private var draftFPS: Int?
    /// The part of the window's safe area this view covers but SwiftUI no longer reports: the
    /// stream's root ignores the safe area, so every proxy below it reads zero insets.
    @State private var ignoredSafeArea = EdgeInsets()
    @StateObject private var controllerNavigator: NativeStreamControllerHUDNavigator
    /// The end-session confirmation has its own navigator, so the D-pad moves only between its
    /// two buttons while it is open.
    @StateObject private var confirmationNavigator = NativeStreamControllerHUDNavigator()
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.openNowTheme) private var theme
    /// Console mode draws the drawer at console metrics with console focus frames (§12 step 3h).
    @Environment(\.openNowShellMode) private var shellMode
    @Environment(\.openNowConsoleMetrics) private var consoleMetrics

    /// `controllerNavigator` is for tests, which read where the D-pad can go.
    init(coordinator: NativeStreamCoordinator, initialPage: Tab = .quick,
         controllerNavigator: NativeStreamControllerHUDNavigator? = nil) {
        self.coordinator = coordinator
        _page = State(initialValue: initialPage)
        _controllerNavigator = StateObject(wrappedValue: controllerNavigator ?? NativeStreamControllerHUDNavigator())
    }

    /// The drawer's root (`quick`) and the settings pages it opens. The raw values are what
    /// `--opennow-stream-controls-tab` accepts.
    enum Tab: String, CaseIterable, Identifiable {
        case quick
        case stream
        case picture
        case controller
        case touch
        case mouse
        case stats

        var id: String { rawValue }

        /// The pages listed on the root, in order.
        static let subPages: [Tab] = allCases.filter { $0 != .quick }

        var title: String {
            switch self {
            case .quick: return "Quick"
            case .stream: return "Stream"
            case .picture: return "Picture"
            case .controller: return "Controller"
            case .touch: return "Touch"
            case .mouse: return "Mouse"
            case .stats: return "Stats"
            }
        }

        var symbolName: String {
            switch self {
            case .quick: return "bolt.fill"
            case .stream: return "antenna.radiowaves.left.and.right"
            case .picture: return "sparkles.tv"
            case .controller: return "gamecontroller.fill"
            case .touch: return "hand.tap.fill"
            case .mouse: return "cursorarrow"
            case .stats: return "chart.bar.fill"
            }
        }
    }

    /// `min(400, 46 %)` of the screen, but never so narrow that the rows stop fitting: a small
    /// window (Slide Over, a narrow Stage Manager window) gets up to 300 pt instead.
    static func drawerWidth(forScreenWidth width: CGFloat) -> CGFloat {
        NativeStreamDrawerMetrics.touch.width(forScreenWidth: width)
    }

    private var pinsTop: Bool { !dynamicTypeSize.isAccessibilitySize }

    private var metrics: NativeStreamDrawerMetrics {
        NativeStreamDrawerMetrics(shellMode: shellMode, console: consoleMetrics)
    }

    var body: some View {
        // Laid out inside the safe area, so the drawer starts at the leading inset (clear of the
        // Dynamic Island) and runs the full safe height; only the scrims reach the screen edges.
        // Under the stream's `.ignoresSafeArea()` the proxy reports no insets, so the window's
        // real ones come from UIKit and pad the drawer instead.
        GeometryReader { proxy in
            let reported = proxy.safeAreaInsets
            let ignored = ignoredSafeArea
            let screenWidth = proxy.size.width + reported.leading + reported.trailing
            let edge = metrics.edgeInset
            ZStack(alignment: .topLeading) {
                scrim

                drawer
                    .frame(width: metrics.width(forScreenWidth: screenWidth))
                    .frame(maxHeight: .infinity)
                    // Clear of the safe area, and at least `edge` from a screen edge that has no
                    // inset of its own.
                    .padding(.leading, ignored.leading + max(0, edge - reported.leading - ignored.leading))
                    .padding(.top, ignored.top + max(0, edge - reported.top - ignored.top))
                    .padding(.bottom, ignored.bottom + max(0, edge - reported.bottom - ignored.bottom))

                if endConfirmationVisible {
                    endConfirmation
                        .transition(.opacity)
                        .zIndex(1)
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height, alignment: .topLeading)
            .background(NativeStreamSafeAreaReader(insets: $ignoredSafeArea).accessibilityHidden(true))
        }
        .onChangeCompat(of: coordinator.controllerHUDInput) { input in
            guard let input else { return }
            if endConfirmationVisible {
                if input.command == .back { cancelEndSession() }
                else { confirmationNavigator.handle(input.command) }
                return
            }
            if input.command == .back {
                if controllerMappingsPresented { controllerMappingsPresented = false }
                else if steamControllerPresented { steamControllerPresented = false }
                else if bugReportDeck != nil { bugReportDeck = nil }
                else if page != .quick { open(.quick) }
                else { coordinator.finishControlsPanel() }
            } else if !controllerMappingsPresented && !steamControllerPresented && bugReportDeck == nil {
                controllerNavigator.handle(input.command)
            }
        }
        .sheet(isPresented: $controllerMappingsPresented) {
            NavigationStack {
                NativeStreamControllerShortcutsView(settings: Binding(get: { coordinator.liveSettings },
                    set: { next in coordinator.updateLiveSettings { $0.controllerShortcuts = next.controllerShortcuts } }))
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { controllerMappingsPresented = false } } }
            }
            .environment(\.openNowShellMode, .touch)
        }
        .sheet(isPresented: $steamControllerPresented) {
            NavigationStack {
                SteamControllerSettingsView(settings: Binding(get: { coordinator.liveSettings },
                    set: { next in coordinator.updateLiveSettings {
                        $0.steamControllerEnabled = next.steamControllerEnabled
                        $0.steamControllerLayout = next.steamControllerLayout
                        $0.steamControllerActiveLayout = next.steamControllerActiveLayout
                        $0.steamControllerGameLayouts = next.steamControllerGameLayouts
                        $0.steamControllerTuning = next.steamControllerTuning
                        $0.steamControllerLayoutRevision = next.steamControllerLayoutRevision
                    } }), gameTitle: coordinator.gameTitle)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { steamControllerPresented = false } } }
            }
            .environment(\.openNowShellMode, .touch)
        }
        // Fixed dark: this sits on live video, where a light surface would put a near-white slab
        // over the game for anyone not in dark mode. The report sheet below keeps
        // the system appearance, as it always has.
        .environment(\.colorScheme, .dark)
        // The sheets are touch screens in either mode; the D-pad does not reach them.
        .sheet(item: $bugReportDeck) { deck in
            BugReportView(deck: deck) { draft in
                await coordinator.submitBugReport(draft, deck: deck)
            }
            .environment(\.openNowShellMode, .touch)
        }
    }

    // MARK: Frame

    /// `#04060A` from 70 % at the leading edge to 35 % at 62 %, then clear, so the game stays
    /// visible on the right. A tap on it returns to the game.
    private var scrim: some View {
        let ink = Color(hex: 0x04060A)
        return LinearGradient(
            stops: [
                .init(color: ink.opacity(0.70), location: 0),
                .init(color: ink.opacity(0.35), location: 0.62),
                .init(color: ink.opacity(0), location: 1),
            ],
            startPoint: .leading,
            endPoint: .trailing
        )
        .contentShape(Rectangle())
        .onTapGesture { coordinator.dismissControlsPanelFromBackdrop() }
        .ignoresSafeArea()
        .accessibilityHidden(true)
    }

    private var drawer: some View {
        let shape = RoundedRectangle(cornerRadius: metrics.radius, style: .continuous)
        let inset = metrics.contentInset
        return VStack(spacing: 0) {
            if pinsTop {
                topSection
                    .padding(.horizontal, inset)
                    .padding(.top, inset)
                    .padding(.bottom, 10)
            }

            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        if !pinsTop { topSection }
                        pageContent
                    }
                    .padding(.horizontal, inset)
                    .padding(.top, pinsTop ? 2 : inset)
                    .padding(.bottom, 14)
                    .transition(.opacity)
                    .id(page)
                }
                .scrollIndicators(.visible)
                .onChangeCompat(of: controllerNavigator.selected) { selected in
                    guard let selected else { return }
                    withAnimation(OpenNOWMotionToken.focus.animation(reduceMotion: reduceMotion)) {
                        proxy.scrollTo(selected, anchor: .center)
                    }
                }
            }

            footer
        }
        .foregroundStyle(theme.label)
        .background(reduceTransparency ? theme.shell : theme.shell.opacity(0.96), in: shape)
        .overlay(shape.strokeBorder(theme.seam, lineWidth: 1))
        .clipShape(shape)
        .environment(\.controllerHUDNavigator, controllerNavigator)
        .onPreferenceChange(NativeStreamHUDPositions.self) { controllerNavigator.updatePositions($0) }
        .animation(OpenNOWMotionToken.pageEnter.animation(reduceMotion: reduceMotion), value: page)
        .accessibilityAction(.escape) { coordinator.finishControlsPanel() }
        .accessibilityHidden(endConfirmationVisible)
    }

    @ViewBuilder
    private var topSection: some View {
        if page == .quick {
            VStack(alignment: .leading, spacing: 12) {
                if coordinator.tutorialDoneCalloutVisible {
                    NativeStreamTutorialDoneCallout(coordinator: coordinator)
                }
                header
                backToGameButton
            }
        } else {
            subPageHeader
        }
    }

    @ViewBuilder
    private var pageContent: some View {
        switch page {
        case .quick: rootSections
        case .stream: streamTab
        case .picture: pictureTab
        case .controller: controllerTab
        case .touch: touchTab
        case .mouse: mouseTab
        case .stats: statsTab
        }
    }

    private func open(_ next: Tab) {
        page = next
    }

    // MARK: Header

    private var header: some View {
        VStack(alignment: .leading, spacing: 10) {
            if dynamicTypeSize.isAccessibilitySize {
                // Art and LIVE above, so the title and subtitle get the drawer's whole width.
                HStack(spacing: 10) {
                    headerArt
                    Spacer(minLength: 0)
                    OpenNOWLiveChip()
                }
                headerTitles
            } else {
                HStack(spacing: 10) {
                    headerArt
                    headerTitles
                    OpenNOWLiveChip()
                }
            }

            if let sessionDurationText = coordinator.sessionDurationText {
                NativeStreamSessionTimeRow(
                    value: sessionDurationText,
                    progress: coordinator.sessionTimerProgress,
                    isWarning: coordinator.sessionTimerWarningActive
                )
            }
        }
    }

    private var headerArt: some View {
        GameArtworkView(game: coordinator.game, iconSize: 16)
            .frame(width: 40, height: 40)
            .clipShape(RoundedRectangle(cornerRadius: OpenNOWRadius.control, style: .continuous))
            .accessibilityHidden(true)
    }

    private var headerTitles: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(coordinator.gameTitle)
                .font(OpenNOWFont.nunito(17, .black, relativeTo: .headline))
                .foregroundStyle(theme.label)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 1)
            Text(headerSubtitle)
                .font(OpenNOWFont.mono(11, relativeTo: .caption2))
                .foregroundStyle(theme.textMuted)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }

    /// The codec and the stream profile, as the panel header always showed them.
    private var headerSubtitle: String {
        "\(coordinator.selectedCodecLabel) · \(coordinator.profileLabel)"
    }

    private var backToGameButton: some View {
        Button {
            coordinator.finishControlsPanel()
        } label: {
            Label {
                Text("Back to game")
            } icon: {
                OpenNOWIcon(.play, size: 16, relativeTo: .headline)
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.openNowPrimary)
        .controllerHUDControl(radius: NativeStreamHUDFocusRadius.capsule, activate: { coordinator.finishControlsPanel() })
    }

    /// A settings page's header: a 48 pt back button and the page title.
    private var subPageHeader: some View {
        HStack(spacing: 8) {
            Button {
                open(.quick)
            } label: {
                Label("Back", systemImage: "chevron.left")
            }
            .buttonStyle(.openNowIconCircle)
            .frame(minWidth: OpenNOWSpacing.hitTargetInStream, minHeight: OpenNOWSpacing.hitTargetInStream)
            .contentShape(Rectangle())
            .controllerHUDControl(radius: NativeStreamHUDFocusRadius.capsule, activate: { open(.quick) })

            Text(page.title)
                .font(Font.openNow.shelfHeading)
                .foregroundStyle(theme.label)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityAddTraits(.isHeader)
        }
    }

    // MARK: Root

    private var rootSections: some View {
        Group {
            NativeStreamPanelGrid(
                minimumColumnWidth: 96,
                maximumColumns: dynamicTypeSize.isAccessibilitySize ? 1 : 3
            ) {
                NativeStreamTile(
                    title: "Audio",
                    systemImage: coordinator.streamerPreferences.audioMuted ? "speaker.slash.fill" : "speaker.wave.2.fill",
                    isOn: !coordinator.streamerPreferences.audioMuted
                ) {
                    coordinator.setAudioEnabled(coordinator.streamerPreferences.audioMuted)
                }
                NativeStreamTile(title: "Stats", systemImage: "chart.bar.fill", isOn: coordinator.showStatsOverlay) {
                    coordinator.setStatsOverlayVisible(!coordinator.showStatsOverlay)
                }
                NativeStreamTile(
                    title: "Touch pad",
                    systemImage: "gamecontroller.fill",
                    isOn: coordinator.streamerPreferences.touchControllerVisible
                ) {
                    coordinator.setTouchControllerVisible(!coordinator.streamerPreferences.touchControllerVisible)
                }
                NativeStreamTile(
                    title: "Immersive",
                    systemImage: "rectangle.dashed",
                    isOn: coordinator.liveSettings.hideStreamButtons
                ) {
                    coordinator.updateLiveSettings { $0.hideStreamButtons.toggle() }
                }
                NativeStreamTile(
                    title: "Stay awake",
                    systemImage: "moon.zzz.fill",
                    isOn: coordinator.liveSettings.showAntiAfkIndicator
                ) {
                    coordinator.updateLiveSettings { $0.showAntiAfkIndicator.toggle() }
                }
            }

            VStack(alignment: .leading, spacing: 8) {
                OpenNOWSectionHeader("Send to game")
                OpenNOWWrapLayout(spacing: 8, rowPitch: OpenNOWSpacing.hitTargetInStream + 8) {
                    NativeStreamKeyChip(title: "Keyboard", systemImage: "keyboard") {
                        coordinator.finishControlsPanel()
                        coordinator.keyboardPresented = true
                    }
                    NativeStreamKeyChip(title: "Escape", keycap: "esc") { coordinator.sendVirtualKey(.escape) }
                    NativeStreamKeyChip(title: "Enter", systemImage: "return") { coordinator.sendVirtualKey(.enter) }
                    NativeStreamKeyChip(title: "Delete", systemImage: "delete.left") { coordinator.sendVirtualKey(.backspace) }
                }
            }

            NativeStreamDrawerRowGroup {
                ForEach(Tab.subPages) { item in
                    NativeStreamDrawerPageRow(
                        title: item.title,
                        summary: item == .stream ? coordinator.streamQualitySummary : nil,
                        systemImage: item.symbolName
                    ) {
                        open(item)
                    }
                    .controllerHUDControl(radius: metrics.rowRadius, activate: { open(item) })
                }
            }

            NativeStreamDrawerRowGroup {
                NativeStreamDrawerPageRow(
                    title: "Report a problem",
                    summary: "Attaches this session",
                    systemImage: "exclamationmark.bubble"
                ) {
                    bugReportDeck = coordinator.bugReportPreflightDeck()
                }
                .controllerHUDControl(radius: metrics.rowRadius,
                                      activate: { bugReportDeck = coordinator.bugReportPreflightDeck() })
            }

            NativeStreamPanelNote("Immersive hides the stream buttons and stats; double tap near the top to show them. Stay awake nudges the cursor after two idle minutes.")
        }
    }

    // MARK: Footer

    /// Leave stream and End session…, side by side when they fit and stacked when they do not.
    private var footer: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                leaveButton
                endButton
            }
            VStack(spacing: 8) {
                leaveButton
                endButton
            }
        }
        .padding(.horizontal, metrics.contentInset)
        .padding(.top, 10)
        .padding(.bottom, metrics.contentInset)
        .overlay(alignment: .top) {
            Rectangle()
                .fill(theme.seamSoft)
                .frame(height: 1)
        }
    }

    private var leaveButton: some View {
        Button {
            coordinator.close()
        } label: {
            Label("Leave stream", systemImage: "rectangle.portrait.and.arrow.right")
                .frame(maxWidth: .infinity, minHeight: OpenNOWSpacing.hitTargetInStream - 16)
        }
        .buttonStyle(.openNowSecondary)
        .accessibilityHint("The session keeps running. Rejoin from Home.")
        .controllerHUDControl(radius: NativeStreamHUDFocusRadius.capsule, activate: { coordinator.close() })
    }

    private var endButton: some View {
        Button {
            presentEndConfirmation()
        } label: {
            Label("End session…", systemImage: "power")
                .frame(maxWidth: .infinity, minHeight: OpenNOWSpacing.hitTargetInStream - 16)
        }
        .buttonStyle(.openNowDanger)
        .controllerHUDControl(radius: NativeStreamHUDFocusRadius.capsule, activate: presentEndConfirmation)
    }

    // MARK: End confirmation

    private func presentEndConfirmation() {
        withAnimation(OpenNOWMotionToken.sheetIn.animation(reduceMotion: reduceMotion)) {
            endConfirmationVisible = true
        }
    }

    private func cancelEndSession() {
        withAnimation(OpenNOWMotionToken.sheetOut.animation(reduceMotion: reduceMotion)) {
            endConfirmationVisible = false
        }
    }

    private func confirmEndSession() {
        endConfirmationVisible = false
        coordinator.endSession()
    }

    /// Desktop's `DesktopStreamExitConfirm`, word for word: a dark scrim and a centred card.
    private var endConfirmation: some View {
        ZStack {
            Color.black.opacity(0.85)
                .contentShape(Rectangle())
                .onTapGesture { cancelEndSession() }
                .ignoresSafeArea()
                .accessibilityHidden(true)

            ViewThatFits(in: .vertical) {
                endConfirmationCard
                ScrollView {
                    endConfirmationCard
                        .padding(.vertical, 12)
                }
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 12)
        }
        .environment(\.controllerHUDNavigator, confirmationNavigator)
        .onPreferenceChange(NativeStreamHUDPositions.self) { confirmationNavigator.updatePositions($0) }
        .onAppear { UIAccessibility.post(notification: .screenChanged, argument: nil) }
    }

    private var endConfirmationCard: some View {
        OpenNOWConfirmCard(
            eyebrow: "END SESSION",
            title: "End this cloud session?",
            message: "Your game will close on the remote rig. This session cannot be resumed after it ends."
        ) {
            Button { cancelEndSession() } label: { OpenNOWConfirmButtonLabel("Keep playing") }
                .buttonStyle(.openNowPrimary)
                .controllerHUDControl(radius: NativeStreamHUDFocusRadius.capsule, activate: cancelEndSession)
        } confirm: {
            Button { confirmEndSession() } label: { OpenNOWConfirmButtonLabel("End session") }
                .buttonStyle(.openNowDanger)
                .controllerHUDControl(radius: NativeStreamHUDFocusRadius.capsule, activate: confirmEndSession)
        }
        .accessibilityAction(.escape) { cancelEndSession() }
    }

    // MARK: Stream

    private var streamTab: some View {
        let options = StreamSettingsResolver.bitrateOptionsMbps
        let bitrate = draftBitrateMbps ?? coordinator.liveSettings.maxBitrateMbps
        let codec = draftCodec ?? coordinator.liveCodecPreference
        let codecs = coordinator.liveCodecChoices
        let changed = bitrate != coordinator.liveSettings.maxBitrateMbps || codec != coordinator.liveCodecPreference
        return Group {
            NativeStreamPanelSection(
                title: "Quality",
                note: coordinator.liveStreamQualityAvailable
                    ? "GeForce NOW negotiates bitrate and codec each time the stream connects, so they can change mid-session. Your choice is saved for future sessions."
                    : nil
            ) {
                if coordinator.liveStreamQualityAvailable {
                    NativeStreamSliderRow(
                        title: "Max bitrate",
                        value: Binding(
                            get: { Double(options.firstIndex(of: bitrate) ?? 0) },
                            set: { index in
                                draftBitrateMbps = options[min(max(Int(index.rounded()), 0), options.count - 1)]
                            }
                        ),
                        range: 0...Double(options.count - 1),
                        step: 1,
                        format: { index in
                            let value = options[min(max(Int(index.rounded()), 0), options.count - 1)]
                            return value == 0 ? "Auto (\(coordinator.liveBitrateMbps(for: 0)) Mbps)" : "\(value) Mbps"
                        }
                    )
                    NativeStreamChoiceRow(
                        title: "Codec",
                        options: codecs.map { (label: $0, value: $0) },
                        selection: codecs.contains(codec) ? codec : coordinator.selectedCodecLabel,
                        onSelect: { draftCodec = $0 }
                    )
                    if changed {
                        NativeStreamApplyRow(
                            note: "Reconnects the stream for a few seconds. Your game keeps running.",
                            onReset: {
                                draftBitrateMbps = nil
                                draftCodec = nil
                            },
                            onApply: {
                                coordinator.applyLiveStreamQuality(maxBitrateMbps: bitrate, codec: codec)
                                draftBitrateMbps = nil
                                draftCodec = nil
                            }
                        )
                    }
                } else {
                    NativeStreamInfoRow(title: "Codec", value: coordinator.selectedCodecLabel)
                    NativeStreamInfoRow(
                        title: "Max bitrate",
                        value: "\(coordinator.liveBitrateMbps(for: coordinator.liveSettings.maxBitrateMbps)) Mbps"
                    )
                }
            }

            if coordinator.liveResolutionChangeAvailable {
                liveResolutionSection
            }

            NativeStreamPanelSection(
                title: "Fixed for this session",
                note: "GeForce NOW sets resolution, frame rate, color, HDR, connection type, L4S, keyboard layout, language and server when it starts the session. Change them in Settings for your next session."
            ) {
                NativeStreamInfoRow(title: "Resolution", value: coordinator.profileLabel)
                NativeStreamInfoRow(title: "Color", value: coordinator.sessionColorLabel)
                NativeStreamInfoRow(title: "Connection", value: coordinator.connectionLabel)
                NativeStreamInfoRow(title: "Server", value: coordinator.serverLabel)
            }
        }
    }

    /// Experimental: asks GeForce NOW for another size or frame rate on a reconnect. Whether the
    /// server honours a resume with new geometry is what this is here to find out.
    private var liveResolutionSection: some View {
        let resolutions = coordinator.liveResolutionChoices
        let fpsChoices = coordinator.liveFPSChoices
        let resolution = draftResolution ?? coordinator.liveStreamResolution
        let fps = draftFPS ?? coordinator.liveStreamFPS
        let changed = resolution != coordinator.liveStreamResolution || fps != coordinator.liveStreamFPS
        return NativeStreamPanelSection(title: "Experimental") {
            NativeStreamChoiceRow(
                title: "Resolution \(resolution.replacingOccurrences(of: "x", with: " × "))",
                options: resolutions.map { value in
                    let height = value.split(separator: "x").last.map(String.init) ?? value
                    let shared = resolutions.filter { $0.hasSuffix("x\(height)") }.count > 1
                    return (label: shared ? value.replacingOccurrences(of: "x", with: "×") : height, value: value)
                },
                selection: resolution,
                onSelect: { draftResolution = $0 }
            )
            NativeStreamChoiceRow(
                title: "Frame rate",
                options: fpsChoices.map { (label: "\($0)", value: $0) },
                selection: fps,
                onSelect: { draftFPS = $0 }
            )
            if changed {
                NativeStreamApplyRow(
                    note: "Reconnects and asks GeForce NOW for this size. The server may keep the old one; the session report records what arrived.",
                    onReset: {
                        draftResolution = nil
                        draftFPS = nil
                    },
                    onApply: {
                        coordinator.applyLiveResolution(resolution, fps: fps)
                        draftResolution = nil
                        draftFPS = nil
                    }
                )
            }
        }
    }

    // MARK: Picture

    private var pictureTab: some View {
        Group {
            NativeStreamPanelSection(title: "Scaling") {
                NativeStreamToggleRow(
                    title: "Stretch to fill",
                    value: coordinator.streamerPreferences.stretchStreamToFill ? "Fills the screen" : "Keeps the game's shape",
                    isOn: Binding(
                        get: { coordinator.streamerPreferences.stretchStreamToFill },
                        set: { coordinator.setStretchStreamToFill($0) }
                    )
                )
                NativeStreamToggleRow(title: "MetalFX upscaling",
                    value: coordinator.liveSettings.metalFXUpscalingEnabled ? "On" : "Off",
                    isOn: Binding(get: { coordinator.liveSettings.metalFXUpscalingEnabled },
                        set: { value in coordinator.updateLiveSettings { $0.metalFXUpscalingEnabled = value } }))
            }

            NativeStreamPanelSection(title: "Sharpening") {
                NativeStreamToggleRow(
                    title: "Stream sharpening",
                    value: coordinator.streamSharpeningEnabled ? "On" : "Off",
                    isOn: Binding(
                        get: { coordinator.streamSharpeningEnabled },
                        set: { coordinator.setStreamSharpeningEnabled($0) }
                    )
                )
                if coordinator.streamSharpeningEnabled {
                    NativeStreamSliderRow(
                        title: "Sharpness",
                        value: Binding(
                            get: { coordinator.streamSharpeningAmount },
                            set: { coordinator.setStreamSharpeningAmount($0) }
                        ),
                        range: 0...1
                    )
                }
            }

            NativeStreamPanelSection(
                title: "Renderer",
                note: coordinator.statsSnapshot.effects.isEmpty ? nil : coordinator.statsSnapshot.effects
            ) {
                NativeStreamToggleRow(title: "Metal 4 rendering",
                    value: coordinator.liveSettings.metal4Enabled ? "On" : "Off",
                    isOn: Binding(get: { coordinator.liveSettings.metal4Enabled },
                        set: { value in coordinator.updateLiveSettings { $0.metal4Enabled = value } }))
                NativeStreamToggleRow(title: "Even frame pacing",
                    value: coordinator.liveSettings.evenFramePacing ? "Steadier motion" : "Each frame as soon as it arrives",
                    isOn: Binding(get: { coordinator.liveSettings.evenFramePacing },
                        set: { value in coordinator.updateLiveSettings { $0.evenFramePacing = value } }))
                if let rates = coordinator.statsSnapshot.presentationRates {
                    NativeStreamInfoRow(title: "Presented", value: rates.label)
                }
            }
        }
    }

    // MARK: Controller

    private var controllerTab: some View {
        Group {
            NativeStreamPanelSection(
                title: "Vibration",
                note: "Set rumble strength to 0% to turn controller vibration off."
            ) {
                NativeStreamSliderRow(title: "Rumble strength",
                    value: Binding(get: { coordinator.liveSettings.controllerRumbleStrength },
                        set: { value in coordinator.updateLiveSettings { $0.controllerRumbleStrength = value } }),
                    range: NativeStreamControllerRumbleGain.range, step: 0.64, format: NativeStreamControllerRumbleGain.label)
                NativeStreamToggleRow(
                    title: "Phone vibration fallback",
                    value: coordinator.phoneRumbleFallbackEnabled ? "On" : "Off",
                    isOn: Binding(
                        get: { coordinator.phoneRumbleFallbackEnabled },
                        set: { coordinator.setPhoneRumbleFallback($0) }
                    )
                )
            }

            NativeStreamPanelSection(title: "Buttons") {
                NativeStreamToggleRow(
                    title: "Controller passthrough",
                    value: coordinator.streamerPreferences.physicalControllerPassthrough ? "On" : "Off",
                    isOn: Binding(
                        get: { coordinator.streamerPreferences.physicalControllerPassthrough },
                        set: { coordinator.setPhysicalControllerPassthrough($0) }
                    )
                )
                NativeStreamToggleRow(
                    title: "Controller mouse mode",
                    value: coordinator.liveSettings.controllerMouseEmulation ? "Sticks move the cursor" : "Off",
                    isOn: Binding(
                        get: { coordinator.liveSettings.controllerMouseEmulation },
                        set: { value in coordinator.updateLiveSettings { $0.controllerMouseEmulation = value } }
                    )
                )
                NativeStreamActionRow(title: "Back button shortcuts", value: "Learn buttons and choose HUD actions", actionLabel: "Configure") {
                    controllerMappingsPresented = true
                }
                NativeStreamActionRow(title: "Steam Controller", value: "Trackpads, back buttons and gyro", actionLabel: "Configure") {
                    steamControllerPresented = true
                }
            }
        }
    }

    // MARK: Touch controls

    private var touchTab: some View {
        let touch = coordinator.liveSettings.touch
        return Group {
            NativeStreamPanelSection(
                title: "On-screen controller",
                note: touch.controllerPreset.supportsControlModeSelection && touch.controlMode == .splitTouchpad
                    ? "Drag the left half to move and the right half to look."
                    : nil
            ) {
                NativeStreamToggleRow(
                    title: "Touch controller",
                    value: touchControllerStateLabel,
                    isOn: Binding(
                        get: { coordinator.streamerPreferences.touchControllerVisible },
                        set: { coordinator.setTouchControllerVisible($0) }
                    )
                )
                NativeStreamChoiceRow(
                    title: "Preset",
                    options: TouchControllerPreset.allCases.map { (label: $0.label, value: $0) },
                    selection: touch.controllerPreset,
                    onSelect: { preset in coordinator.updateLiveSettings { $0.touch.controllerPreset = preset } }
                )
                if touch.controllerPreset.supportsControlModeSelection {
                    NativeStreamChoiceRow(
                        title: "Control layout",
                        options: [TouchControlMode.virtualSticks, .splitTouchpad].map { (label: $0.label, value: $0) },
                        selection: touch.controlMode,
                        onSelect: { mode in coordinator.updateLiveSettings { $0.touch.controlMode = mode } }
                    )
                }
                if touch.controllerPreset.supportsControlModeSelection && touch.controlMode == .splitTouchpad {
                    NativeStreamSliderRow(
                        title: "Touchpad sensitivity",
                        value: Binding(
                            get: { coordinator.liveSettings.touch.touchpadSensitivity },
                            set: { value in coordinator.updateLiveSettings { $0.touch.touchpadSensitivity = value } }
                        ),
                        range: 0.5...2
                    )
                }
                NativeStreamChoiceRow(
                    title: "Joystick",
                    options: [TouchJoystickMode.fixed, .dynamic].map { (label: $0.label, value: $0) },
                    selection: touch.joystickMode,
                    onSelect: { mode in coordinator.updateLiveSettings { $0.touch.joystickMode = mode } }
                )
                NativeStreamChoiceRow(
                    title: "Aim lock",
                    options: [TouchAimMode.lockJoystick, .lockZone].map { (label: $0.label, value: $0) },
                    selection: touch.aimMode,
                    onSelect: { mode in coordinator.updateLiveSettings { $0.touch.aimMode = mode } }
                )
                NativeStreamSliderRow(
                    title: "Dead zone",
                    value: Binding(
                        get: { coordinator.liveSettings.touch.joystickDeadZone },
                        set: { value in coordinator.updateLiveSettings { $0.touch.joystickDeadZone = value } }
                    ),
                    range: 0...0.3
                )
            }

            NativeStreamPanelSection(title: "Appearance") {
                NativeStreamActionRow(title: "Skin", value: touch.controllerSkin.label, actionLabel: "Change") {
                    coordinator.updateLiveSettings { $0.touch.controllerSkin = $0.touch.controllerSkin.next }
                }
                NativeStreamActionRow(title: "Tint", value: touch.skinTint.label, actionLabel: "Change") {
                    coordinator.updateLiveSettings { $0.touch.skinTint = $0.touch.skinTint.next }
                }
                NativeStreamToggleRow(
                    title: "Button labels",
                    value: touch.showsButtonLabels ? "On" : "Off",
                    isOn: Binding(
                        get: { coordinator.liveSettings.touch.showsButtonLabels },
                        set: { value in coordinator.updateLiveSettings { $0.touch.showsButtonLabels = value } }
                    )
                )
                NativeStreamSliderRow(
                    title: "Button fill",
                    value: Binding(
                        get: { coordinator.liveSettings.touch.buttonFillOpacity },
                        set: { value in coordinator.updateLiveSettings { $0.touch.buttonFillOpacity = value } }
                    ),
                    range: 0...1
                )
                NativeStreamSliderRow(
                    title: "Stick knob size",
                    value: Binding(
                        get: { coordinator.liveSettings.touch.stickKnobScale },
                        set: { value in coordinator.updateLiveSettings { $0.touch.stickKnobScale = value } }
                    ),
                    range: 0.65...1.4
                )
            }

            NativeStreamPanelSection(title: "Size") {
                NativeStreamSliderRow(
                    title: "Layout scale",
                    value: Binding(
                        get: { coordinator.touchLayout.scale },
                        set: { coordinator.setTouchLayoutScale($0) }
                    ),
                    range: 0.6...1.4
                )
                NativeStreamSliderRow(
                    title: "Button size",
                    value: Binding(
                        get: { coordinator.touchLayout.buttonScale },
                        set: { coordinator.setTouchButtonScale($0) }
                    ),
                    range: 0.65...1.5
                )
                NativeStreamSliderRow(
                    title: "Stick size",
                    value: Binding(
                        get: { coordinator.touchLayout.stickScale },
                        set: { coordinator.setTouchStickScale($0) }
                    ),
                    range: 0.65...1.5
                )
                NativeStreamSliderRow(
                    title: "Opacity",
                    value: Binding(
                        get: { coordinator.touchLayout.opacity },
                        set: { coordinator.setTouchOpacity($0) }
                    ),
                    range: 0.15...1.0
                )
            }

            NativeStreamPanelSection(title: "Position") {
                NativeStreamActionRow(
                    title: "Edit layout",
                    value: touch.controllerPreset.usesIndependentControls ? "Drag individual controls" : "Drag control groups",
                    actionLabel: coordinator.touchLayoutEditing ? "Resume" : "Edit"
                ) {
                    coordinator.beginTouchLayoutEditing()
                }
                NativeStreamActionRow(title: "Reset layout", value: "Back to defaults", actionLabel: "Reset") {
                    coordinator.resetTouchLayout()
                }
                touchOffsetSlider("Edge padding", \.edgePadding, range: 0...72, step: 1)
                touchOffsetSlider("Bottom padding", \.bottomPadding, range: 0...120, step: 1)
                touchOffsetSlider("Left controls across", \.leftOffsetX, range: -220...220, step: 2)
                touchOffsetSlider("Left controls up", \.leftOffsetY, range: -160...160, step: 2, inverted: true)
                touchOffsetSlider("Right controls across", \.rightOffsetX, range: -220...220, step: 2)
                touchOffsetSlider("Right controls up", \.rightOffsetY, range: -160...160, step: 2, inverted: true)
            }
        }
    }

    private func touchOffsetSlider(
        _ title: String,
        _ keyPath: WritableKeyPath<TouchSettings, Double>,
        range: ClosedRange<Double>,
        step: Double,
        inverted: Bool = false
    ) -> some View {
        NativeStreamSliderRow(
            title: title,
            value: Binding(
                get: { coordinator.liveSettings.touch[keyPath: keyPath] },
                set: { value in coordinator.updateLiveSettings { $0.touch[keyPath: keyPath] = value } }
            ),
            range: range,
            step: step,
            format: { "\(Int(inverted ? -$0 : $0)) pt" }
        )
    }

    private var touchControllerStateLabel: String {
        guard coordinator.streamerPreferences.touchControllerVisible else { return "Hidden" }
        guard coordinator.physicalControllerConnected else { return "Shown" }
        return coordinator.showTouchControlsWithPhysicalController
            ? "Shown with controller"
            : "Hidden while controller connected"
    }

    // MARK: Mouse & touch input

    private var mouseTab: some View {
        Group {
            NativeStreamPanelSection(title: "How touch is sent") {
                NativeStreamChoiceRow(
                    title: "Native touch",
                    options: NativeTouchMode.allCases.map { (label: $0.label, value: $0) },
                    selection: coordinator.liveSettings.touch.nativeTouchMode,
                    onSelect: { mode in coordinator.updateLiveSettings { $0.touch.nativeTouchMode = mode } }
                )
                // The resolved state is what actually matters, and it is not obvious from the
                // inputs around it.
                NativeStreamInfoRow(title: "Currently", value: coordinator.resolvedTouchModeLabel)
                if coordinator.liveSettings.touch.nativeTouchMode != .never {
                    NativeStreamSliderRow(
                        title: "Touch scroll speed",
                        value: Binding(
                            get: { coordinator.liveSettings.touch.nativeTouchScrollScale },
                            set: { value in coordinator.updateLiveSettings { $0.touch.nativeTouchScrollScale = value } }
                        ),
                        range: 0.25...2
                    )
                    NativeStreamSliderRow(
                        title: "Tap stability",
                        value: Binding(
                            get: { coordinator.liveSettings.touch.nativeTouchJitterThreshold },
                            set: { value in coordinator.updateLiveSettings { $0.touch.nativeTouchJitterThreshold = value } }
                        ),
                        range: 0...24
                    )
                }
            }

            NativeStreamPanelSection(title: "Pointer") {
                NativeStreamToggleRow(
                    title: "Finger mouse",
                    value: coordinator.fingerMouseEnabled ? "Touch moves the cursor" : "Off",
                    isOn: Binding(
                        get: { coordinator.fingerMouseEnabled },
                        set: { coordinator.setFingerMouseEnabled($0) }
                    )
                )
                if coordinator.fingerMouseEnabled {
                    NativeStreamToggleRow(
                        title: "Tap clicks where you touch",
                        value: coordinator.liveSettings.touch.mouseDirectClick ? "On" : "Off",
                        isOn: Binding(
                            get: { coordinator.liveSettings.touch.mouseDirectClick },
                            set: { value in coordinator.updateLiveSettings { $0.touch.mouseDirectClick = value } }
                        )
                    )
                }
                NativeStreamSliderRow(
                    title: "Mouse sensitivity",
                    value: Binding(
                        get: { coordinator.liveSettings.mouseSensitivity },
                        set: { value in coordinator.updateLiveSettings { $0.mouseSensitivity = value } }
                    ),
                    range: 0.25...3
                )
                NativeStreamChoiceRow(
                    title: "Mouse acceleration",
                    options: [(label: "Off", value: 0), (label: "Standard", value: 1), (label: "High", value: 2)],
                    selection: min(max(coordinator.liveSettings.mouseAcceleration, 0), 2),
                    onSelect: { value in coordinator.updateLiveSettings { $0.mouseAcceleration = value } }
                )
                NativeStreamSliderRow(
                    title: "Scroll sensitivity",
                    value: Binding(
                        get: { Double(coordinator.liveSettings.mouseScrollSensitivity) },
                        set: { value in
                            coordinator.updateLiveSettings { $0.mouseScrollSensitivity = Int(value.rounded()) }
                        }
                    ),
                    range: 10...100,
                    step: 5,
                    format: { "\(Int($0.rounded()))" }
                )
            }

            // Refreshed every second while open: whether a mouse works here depends on what iOS
            // reports, and that is the first thing to check when one does nothing.
            TimelineView(.periodic(from: .now, by: 1)) { timeline in
                let status = coordinator.inputBridge.hardwareInputStatus
                NativeStreamPanelSection(
                    title: "Hardware mouse and keyboard",
                    note: "A mouse drives the game only while iOS delivers its events here. iPhone lists a mouse but delivers nothing unless AssistiveTouch is on. On a keyboard, Command works as Ctrl in games."
                ) {
                    NativeStreamInfoRow(
                        title: "Mouse",
                        value: status.mouseNames.isEmpty ? "Not reported by iOS" : status.mouseNames.joined(separator: ", ")
                    )
                    NativeStreamInfoRow(
                        title: "Mouse events",
                        value: Self.mouseEventSummary(status, now: timeline.date)
                    )
                    NativeStreamInfoRow(title: "Pointer capture", value: NativeStreamPointerLockDiagnostics.lastOutcome.label)
                    NativeStreamInfoRow(title: "Keyboard", value: status.keyboardConnected ? "Connected" : "Not reported by iOS")
                    NativeStreamInfoRow(
                        title: "AssistiveTouch",
                        value: UIAccessibility.isAssistiveTouchRunning ? "On" : "Off"
                    )
                }
            }

            NativeStreamPanelSection(title: "Clipboard") {
                NativeStreamToggleRow(
                    title: "Paste into games",
                    value: coordinator.liveSettings.clipboardPasteEnabled ? "Paste button beside stream controls" : "Off",
                    isOn: Binding(
                        get: { coordinator.liveSettings.clipboardPasteEnabled },
                        set: { value in coordinator.updateLiveSettings { $0.clipboardPasteEnabled = value } }
                    )
                )
            }
        }
    }

    // MARK: Stats

    private var statsTab: some View {
        Group {
            NativeStreamPanelSection(title: "Overlay") {
                NativeStreamToggleRow(
                    title: "Stream stats",
                    value: coordinator.showStatsOverlay ? "Shown" : "Hidden",
                    isOn: Binding(
                        get: { coordinator.showStatsOverlay },
                        set: { coordinator.setStatsOverlayVisible($0) }
                    )
                )
                NativeStreamToggleRow(
                    title: "Clock",
                    value: coordinator.streamerPreferences.showStatsClock ? "Shown" : "Hidden",
                    isOn: Binding(
                        get: { coordinator.streamerPreferences.showStatsClock },
                        set: { coordinator.setStatsClockVisible($0) }
                    )
                )
                NativeStreamChoiceRow(
                    title: "Style",
                    options: StreamStatsStyle.allCases.map { (label: $0.label, value: $0) },
                    selection: coordinator.statsDisplayStyle,
                    onSelect: { coordinator.setStatsStyle($0) }
                )
                NativeStreamChoiceRow(
                    title: "Position",
                    options: StreamStatsPosition.allCases.map { (label: $0.label, value: $0) },
                    selection: coordinator.streamerPreferences.statsPosition,
                    onSelect: { coordinator.setStatsPosition($0) }
                )
            }

            NativeStreamPanelSection(title: "Connection metrics") {
                metricToggle("Frame rate", \.fps)
                metricToggle("Displayed FPS", \.displayedFPS)
                metricToggle("Ping", \.ping)
                metricToggle("Decode", \.latency)
                metricToggle("Bitrate", \.bitrate)
                metricToggle("Packet loss", \.packetLoss)
                metricToggle("Network", \.connection)
            }

            NativeStreamPanelSection(title: "Session metrics") {
                metricToggle("Renderer status", \.renderer)
                metricToggle("GPU", \.gpu)
                metricToggle("Resolution", \.resolution)
                metricToggle("Codec", \.codec)
                metricToggle("Server", \.location)
                metricToggle("Battery", \.battery)
                metricToggle("Session battery", \.sessionBattery)
                if coordinator.statsMetrics.sessionBattery {
                    NativeStreamInfoRow(title: "Battery this session", value: coordinator.deviceStatus.sessionBattery.summary)
                }
            }
        }
    }

    private static func mouseEventSummary(_ status: NativeStreamHardwareInputStatus, now: Date) -> String {
        guard status.mouseEventCount > 0, let last = status.lastMouseEventAt else { return "None received" }
        let seconds = max(0, Int(now.timeIntervalSince(last)))
        return "\(status.mouseEventCount) · last \(seconds < 1 ? "just now" : "\(seconds)s ago")"
    }

    private func metricToggle(
        _ title: String,
        _ keyPath: WritableKeyPath<StreamStatsMetrics, Bool>
    ) -> some View {
        let metrics = coordinator.statsMetrics
        let isLastEnabled = metrics[keyPath: keyPath] && metrics.enabledCount == 1
        return NativeStreamToggleRow(
            title: title,
            value: metrics[keyPath: keyPath] ? "Shown" : "Hidden",
            isOn: Binding(
                get: { coordinator.statsMetrics[keyPath: keyPath] },
                set: { newValue in
                    // The last metric cannot be turned off — an empty HUD looks like a bug and
                    // there is no way back to this page without one.
                    guard newValue || coordinator.statsMetrics.enabledCount > 1 else { return }
                    coordinator.updateLiveSettings { $0.streamStatsMetrics[keyPath: keyPath] = newValue }
                }
            )
        )
        .disabled(isLastEnabled)
    }
}

#if DEBUG
/// The in-game controls over a stand-in picture, for checking layout without a cloud session.
/// `--opennow-stream-controls-preview`, optionally with `--opennow-stream-controls-tab=<tab>`.
/// With `--opennow-controller-preview` the drawer is in console mode, as a stream started from the
/// console shell shows it, with the controller's focus on its first control.
/// With `--opennow-stream-paste-pill` the drawer starts closed and the Paste pill is in the
/// stream's top row, lit for a new copy; its paste is typed into this preview's input bridge.
/// The drawer's Keyboard key opens the iOS keyboard over the same stand-in, which lists the keys
/// (+ down, - up) and text a game would get.
struct NativeStreamControlsPreview: View {
    @StateObject private var coordinator: NativeStreamCoordinator
    @State private var pastedCharacters: Int?
    @StateObject private var gameInput = PreviewGameInput()
    private static let pastePillPreview = ProcessInfo.processInfo.arguments.contains("--opennow-stream-paste-pill")

    /// A clipboard that always holds a copy not offered yet.
    private final class PreviewPasteboard: NativeStreamPasteboardProbe {
        let changeCount = 1
        let hasStrings = true
    }

    init() {
        var settings = AppSettings.default
        settings.maxBitrateMbps = 30
        let game = OpenNOWStore.debugStorePreviewGames[0]
        let session = ActiveSession(
            id: "debug-stream-controls", game: game, startedAt: Date().addingTimeInterval(-4_500), status: 3,
            queuePosition: nil, seatSetupStep: nil, serverIp: nil, mediaIp: nil, mediaPort: 0,
            signalingServer: nil, signalingUrl: nil, iceServers: [], zone: "EU Central",
            streamingBaseUrl: "https://example.invalid", clientId: "preview", deviceId: "preview", adState: nil
        )
        let coordinator = NativeStreamCoordinator(
            session: session, settings: settings, membershipTier: "ULTIMATE", sessionHistory: nil,
            onTouchLayoutChange: { _, _ in }, onStreamerPreferencesChange: { _ in },
            onStreamSharpeningChange: { _, _ in }, onFingerMouseEnabledChange: { _ in },
            onPhoneRumbleFallbackChange: { _ in }, onStreamTutorialCompleted: {},
            onControllerTouchPromptDismissed: {}, onStatsOverlayChange: { _ in },
            onTransportStable: {}, onSelectedVideoProfileRetry: { _ in }, onRuntimeSample: { _ in },
            onSettingsChange: { _ in }, onBuildBugReportDeck: { BugReportPreflightDeck() },
            onSubmitBugReport: { _, _ in .failure(BugReportError.invalid("Preview")) }, onClose: {}, onRetry: nil,
            onReopen: {}, onEndSession: {}
        )
        if Self.pastePillPreview {
            coordinator.showStatsOverlay = true
            coordinator.pastePill = NativeStreamPastePillModel(pasteboard: PreviewPasteboard(), defaults: nil)
        } else {
            coordinator.controlsPanelVisible = true
        }
        _coordinator = StateObject(wrappedValue: coordinator)
    }

    private var initialPage: NativeStreamControlsPanel.Tab {
        let prefix = "--opennow-stream-controls-tab="
        let name = ProcessInfo.processInfo.arguments.first { $0.hasPrefix(prefix) }?.dropFirst(prefix.count)
        return name.flatMap { NativeStreamControlsPanel.Tab(rawValue: String($0)) } ?? .quick
    }

    var body: some View {
        ZStack {
            LinearGradient(colors: [Color(hex: 0x27402B), Color(hex: 0x6B4A22), Color(hex: 0x1C2633)],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
                .ignoresSafeArea()
            if coordinator.controlsPanelVisible {
                NativeStreamControlsPanel(coordinator: coordinator, initialPage: initialPage)
                    .transition(.move(edge: .leading).combined(with: .opacity))
            } else if Self.pastePillPreview || coordinator.keyboardPresented {
                pastePillStage
            } else {
                // Back to game closed the drawer; there is no game here, so offer it again.
                Button("Show stream controls") { coordinator.setControlsPanelVisible(true) }
                    .buttonStyle(.openNowSecondary)
            }
        }
        // As in a real stream, where ContentView lays StreamerView out ignoring the safe area.
        .ignoresSafeArea()
        .environment(\.colorScheme, .dark)
        .environment(\.openNowShellMode, consoleMode ? .console : .touch)
        .environment(\.openNowConsoleMetrics, ConsoleMetrics.current)
        .task {
            guard consoleMode else { return }
            // Once the drawer has laid out: the first D-pad press only lands focus.
            try? await Task.sleep(nanoseconds: 600_000_000)
            coordinator.controllerHUDInput = NativeStreamControllerHUDInput(command: .down)
        }
    }

    private var consoleMode: Bool { OpenNOWDebugLaunchOptions.controllerPreview }

    /// The stream's top row and on-screen controller as `StreamerView` lays them out, with the
    /// Paste pill beside the stream controls button.
    private var pastePillStage: some View {
        GeometryReader { proxy in
            ZStack {
                // A stand-in game: its chat box is at the bottom, where the keyboard would cover it.
                VStack {
                    Text(verbatim: "Top of the picture").padding(.top, 70)
                    Spacer()
                    Text(verbatim: "> " + gameInput.log.suffix(8).joined(separator: "  "))
                        .accessibilityIdentifier("preview-game-input")
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(10)
                        .background(.black.opacity(0.6))
                }
                .font(.footnote.monospaced())
                .foregroundStyle(.white)
                .background(.black.opacity(0.4))
                .padding(.bottom, coordinator.fold.map { proxy.size.height - $0.lowerBound } ?? 0)
                .offset(y: -coordinator.keyboardLift)
                NativeStreamTouchCaptureView(
                    inputBridge: coordinator.inputBridge, inputEnabled: true, nativeTouchEnabled: false,
                    directClickEnabled: true, geometry: { coordinator.currentTouchGeometry() }, onZoomGesture: { _, _ in },
                    keyboardPresented: coordinator.keyboardPresented, onPointed: { coordinator.lastPointedY = $0 })
                    .padding(.bottom, coordinator.fold.map { proxy.size.height - $0.lowerBound } ?? 0)
                    .offset(y: -coordinator.keyboardLift)
                NativeStreamFoldTrackpad(coordinator: coordinator)
                NativeStreamKeyboardLayer(coordinator: coordinator, keysBelowFold: !coordinator.shouldShowVirtualController)
                NativeStreamTouchControlsLayer(coordinator: coordinator)
                VStack {
                    HStack(alignment: .top, spacing: 10) {
                        NativeStreamOverlayButton(systemImage: "slider.horizontal.3", label: "Stream controls") {
                            coordinator.setControlsPanelVisible(true)
                        }
                        NativeStreamKeyboardButton(coordinator: coordinator)
                        NativeStreamPastePill(model: coordinator.pastePill) { text in
                            pastedCharacters = coordinator.pasteTextIntoStream(text)
                        }
                        Spacer(minLength: 10)
                        NativeStreamStatsPill(
                            gameTitle: coordinator.gameTitle, status: coordinator.statusText,
                            snapshot: coordinator.statsSnapshot, preferences: coordinator.streamerPreferences,
                            metrics: coordinator.statsMetrics, deviceStatus: coordinator.deviceStatus,
                            style: coordinator.statsDisplayStyle, sessionDurationText: coordinator.sessionDurationText)
                    }
                    .padding(.top, 22)
                    .padding(.horizontal, max(12, proxy.safeAreaInsets.leading + 12))

                    if let pastedCharacters {
                        Text("Typed \(pastedCharacters) pasted characters")
                            .font(.footnote.weight(.semibold))
                            .foregroundStyle(.white)
                            .padding(8)
                            .background(.black.opacity(0.6), in: Capsule())
                    }
                    Spacer()
                }
            }
            .trackingFold(of: proxy, coordinator: coordinator)
            .onAppear {
                coordinator.pastePill.setAllowed(true)
                coordinator.inputBridge.sink = gameInput
            }
        }
    }

    /// Shows the keys and text a game would get.
    private final class PreviewGameInput: ObservableObject, NativeStreamInputSink {
        @Published var log: [String] = []

        func sendReliableInput(_ data: Data) {
            var bytes = [UInt8](data)
            if bytes.first == 0x23, bytes.count > 10 { bytes.removeFirst(9) }
            if bytes.first == 0x22 { bytes.removeFirst() }
            guard bytes.count > 4 else { return }
            switch bytes[0] {
            case 3 where bytes.count > 5: log.append(String(format: "+%02X", bytes[5]))
            case 4 where bytes.count > 5: log.append(String(format: "-%02X", bytes[5]))
            case 23: log.append("'" + String(decoding: bytes[4...], as: UTF8.self) + "'")
            default: break
            }
        }

        func sendPartiallyReliableInput(_ data: Data) {}
        func logInputEvent(_ message: String) {}
    }
}
#endif

/// The drawer's frame and its root's sizes (§6.6). In console mode (§12 step 3h) they follow the
/// console session guide (`GuideOverlay.qml`: a 620 px panel 48 px from the edges, radius 40,
/// 33 px inside, 118 px tiles at radius 24) on the console canvas (§5.7), never narrower than the
/// touch drawer and never under the stream's 48 pt targets.
struct NativeStreamDrawerMetrics: Equatable {
    /// The console canvas, or nil in touch mode.
    let console: ConsoleMetrics?

    static let touch = NativeStreamDrawerMetrics(console: nil)

    init(console: ConsoleMetrics?) {
        self.console = console
    }

    init(shellMode: OpenNOWShellMode, console: ConsoleMetrics) {
        self.console = shellMode == .console ? console : nil
    }

    private func scaled(_ px: CGFloat) -> CGFloat? {
        console.map { (px * $0.scale).rounded() }
    }

    /// Touch: `min(400, 46 %)`, at least 300 pt (or the window less 20) in a narrow window.
    /// Console: the guide's 620 px, kept within 46 % of the screen so the game stays in view, and
    /// never narrower than the touch drawer.
    func width(forScreenWidth width: CGFloat) -> CGFloat {
        let touchWidth = min(400, max(width * 0.46, min(300, width - 20)))
        guard let guide = scaled(620) else { return touchWidth }
        return max(touchWidth, min(guide, width * 0.46))
    }

    /// The least distance from a screen edge that has no safe-area inset of its own.
    var edgeInset: CGFloat { scaled(48) ?? 10 }
    var radius: CGFloat { scaled(40) ?? OpenNOWRadius.drawer }
    /// Between the drawer's edge and its content.
    var contentInset: CGFloat { max(12, scaled(33) ?? 12) }
    var tileHeight: CGFloat { max(64, scaled(118) ?? 64) }
    var tileRadius: CGFloat { scaled(24) ?? OpenNOWRadius.panel }
    /// The page rows' corners: the guide row's 22 px, or the touch focus ring's.
    var rowRadius: CGFloat { scaled(22) ?? NativeStreamHUDFocusRadius.standard }
    /// Console page rows (`GuideRow`): 64 px high, never under the stream's 48 pt targets, 20 px
    /// inside and 8 px apart.
    var rowMinHeight: CGFloat { max(OpenNOWSpacing.hitTargetInStream, scaled(64) ?? 64) }
    var rowPadding: CGFloat { scaled(20) ?? 12 }
    var rowSpacing: CGFloat { scaled(8) ?? 0 }
}

/// Drawer sub-pages (§6.6): each section is an `OpenNOWSectionHeader`, then its rows on one
/// `raised` card with a 1 pt `seamSoft` divider between rows (§1.5), then an optional note. The
/// drawer is fixed dark over live video, so every colour comes from the theme's dark tokens.
private enum StreamPanelStyle {
    /// Narrower than Settings' `rowInsetH`: the drawer is at most 400 pt wide.
    static let rowInsetH: CGFloat = 14
    static let rowInsetV: CGFloat = 12
}

/// The bounds of every row in a section, so the section draws a divider between rows whatever
/// rows the page shows at the moment.
private struct NativeStreamPanelRowBounds: PreferenceKey {
    static var defaultValue: [Anchor<CGRect>] = []
    static func reduce(value: inout [Anchor<CGRect>], nextValue: () -> [Anchor<CGRect>]) {
        value.append(contentsOf: nextValue())
    }
}

private extension View {
    /// The shared row container. Every row goes through this so a padding change happens once.
    /// Rows that hold a control are at least `rowMinHeight`; read-only rows pass 48.
    func streamPanelRow(minHeight: CGFloat = OpenNOWSpacing.rowMinHeight) -> some View {
        self
            .padding(.horizontal, StreamPanelStyle.rowInsetH)
            .padding(.vertical, StreamPanelStyle.rowInsetV)
            .frame(maxWidth: .infinity, minHeight: minHeight, alignment: .leading)
            .contentShape(Rectangle())
            .anchorPreference(key: NativeStreamPanelRowBounds.self, value: .bounds) { [$0] }
    }
}

private struct NativeStreamPanelSection<Content: View>: View {
    let title: String
    var note: String?
    @ViewBuilder let content: () -> Content

    @Environment(\.openNowTheme) private var theme

    init(title: String, note: String? = nil, @ViewBuilder content: @escaping () -> Content) {
        self.title = title
        self.note = note
        self.content = content
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: OpenNOWRadius.panel, style: .continuous)
        VStack(alignment: .leading, spacing: 8) {
            OpenNOWSectionHeader(title)
                .padding(.horizontal, 4)
            VStack(spacing: 0) {
                content()
            }
            .background(theme.raised, in: shape)
            .overlay(shape.strokeBorder(theme.seamSoft, lineWidth: 1))
            .overlayPreferenceValue(NativeStreamPanelRowBounds.self) { anchors in
                GeometryReader { proxy in
                    let tops = anchors.map { proxy[$0].minY }.sorted().dropFirst()
                    ForEach(Array(tops.enumerated()), id: \.offset) { _, y in
                        Rectangle()
                            .fill(theme.seamSoft)
                            .frame(width: max(0, proxy.size.width - StreamPanelStyle.rowInsetH * 2), height: 1)
                            .position(x: proxy.size.width / 2, y: y)
                    }
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
            .transformPreference(NativeStreamPanelRowBounds.self) { $0 = [] }
            if let note {
                NativeStreamPanelNote(note)
            }
        }
    }
}

/// Lays the root's tiles out in as many equal columns as fit. Not lazy on purpose: controller
/// navigation needs every tile's position, including the ones scrolled out of view.
private struct NativeStreamPanelGrid: Layout {
    var minimumColumnWidth: CGFloat = 250
    var maximumColumns = 2
    var spacing: CGFloat = 8

    private func frames(for subviews: Subviews, width: CGFloat) -> (frames: [CGRect], height: CGFloat) {
        let fitting = Int((width + spacing) / (minimumColumnWidth + spacing))
        let columns = max(1, min(maximumColumns, fitting))
        let columnWidth = (width - spacing * CGFloat(columns - 1)) / CGFloat(columns)
        var frames = Array(repeating: CGRect.zero, count: subviews.count)
        var y: CGFloat = 0
        var index = 0
        while index < subviews.count {
            var row: [Int] = []
            while row.count < columns, index < subviews.count {
                row.append(index)
                index += 1
            }
            let height = row.map {
                subviews[$0].sizeThatFits(ProposedViewSize(width: columnWidth, height: nil)).height
            }.max() ?? 0
            var x: CGFloat = 0
            for item in row {
                frames[item] = CGRect(x: x, y: y, width: columnWidth, height: height)
                x += columnWidth + spacing
            }
            y += height + spacing
        }
        return (frames, max(0, y - spacing))
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 320
        return CGSize(width: width, height: frames(for: subviews, width: width).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let layout = frames(for: subviews, width: bounds.width)
        for (index, subview) in subviews.enumerated() {
            let frame = layout.frames[index]
            subview.place(
                at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY),
                proposal: ProposedViewSize(width: frame.width, height: frame.height)
            )
        }
    }
}

/// Explanatory text under a section or a group of rows: `caption` in `textMuted`.
private struct NativeStreamPanelNote: View {
    let text: String

    @Environment(\.openNowTheme) private var theme

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(Font.openNow.caption)
            .foregroundStyle(theme.textMuted)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 4)
    }
}

/// One of the drawer's five toggles (§6.6): 64 pt, radius 14, `raised` at rest; on is `focus` at
/// 16 % with a 1 pt `focus` border and a `focus` glyph, and the state is spelled out under the
/// title so it never rests on colour alone.
private struct NativeStreamTile: View {
    let title: String
    let systemImage: String
    let isOn: Bool
    let action: () -> Void

    @Environment(\.openNowTheme) private var theme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.openNowShellMode) private var shellMode
    @Environment(\.openNowConsoleMetrics) private var consoleMetrics
    @ScaledMetric(relativeTo: .footnote) private var glyphSize: CGFloat = 18

    private var metrics: NativeStreamDrawerMetrics {
        NativeStreamDrawerMetrics(shellMode: shellMode, console: consoleMetrics)
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Image(systemName: systemImage)
                    .font(.system(size: glyphSize, weight: .semibold))
                    .foregroundStyle(isOn ? theme.focus : theme.label)
                    .frame(width: glyphSize + 2)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    // One line in the three-column grid, shrinking a little rather than breaking
                    // "Immersive" mid-word; at accessibility sizes the grid is one column and wraps.
                    Text(title)
                        .font(OpenNOWFont.nunito(13, .black, relativeTo: .footnote))
                        .foregroundStyle(theme.label)
                        .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 1)
                        .minimumScaleFactor(dynamicTypeSize.isAccessibilitySize ? 1 : 0.8)
                    Text(isOn ? "On" : "Off")
                        .font(OpenNOWFont.nunito(11, .bold, relativeTo: .caption2))
                        .foregroundStyle(theme.textMuted)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: metrics.tileHeight, maxHeight: .infinity, alignment: .leading)
        }
        .buttonStyle(NativeStreamTileStyle(isOn: isOn, radius: metrics.tileRadius))
        .controllerHUDControl(radius: metrics.tileRadius, activate: action)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityValue(isOn ? "On" : "Off")
        .accessibilityAddTraits(isOn ? [.isSelected, .isButton] : .isButton)
    }
}

private struct NativeStreamTileStyle: ButtonStyle {
    let isOn: Bool
    let radius: CGFloat

    func makeBody(configuration: Configuration) -> some View {
        TileBody(configuration: configuration, isOn: isOn, radius: radius)
    }

    private struct TileBody: View {
        let configuration: ButtonStyleConfiguration
        let isOn: Bool
        let radius: CGFloat
        @Environment(\.openNowTheme) private var theme

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
            configuration.label
                .background(isOn ? theme.focus.opacity(0.16) : configuration.isPressed ? theme.raisedStrong : theme.raised,
                            in: shape)
                .overlay(shape.strokeBorder(isOn ? theme.focus : theme.seamSoft, lineWidth: 1))
                .contentShape(shape)
                .openNowInteractive(shape, isPressed: configuration.isPressed)
        }
    }
}

/// A key the drawer sends to the game, or the keyboard: a 48 pt chip with a glyph or keycap.
private struct NativeStreamKeyChip: View {
    let title: String
    var systemImage: String?
    /// Shown as a keycap instead of a symbol, for keys whose symbol reads as something else.
    var keycap: String?
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if let keycap {
                    Text(keycap)
                        .font(OpenNOWFont.mono(11, relativeTo: .caption2))
                        .padding(.horizontal, 5)
                        .frame(minWidth: 28, minHeight: 18)
                        .overlay(RoundedRectangle(cornerRadius: 5, style: .continuous).strokeBorder(lineWidth: 1.5))
                        .accessibilityHidden(true)
                } else if let systemImage {
                    Image(systemName: systemImage)
                        .font(.system(size: 16, weight: .semibold))
                        .accessibilityHidden(true)
                }
                Text(title)
            }
        }
        .buttonStyle(NativeStreamKeyChipStyle())
        .controllerHUDControl(radius: OpenNOWRadius.chip, activate: action)
        .accessibilityLabel(title)
    }
}

private struct NativeStreamKeyChipStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        ChipBody(configuration: configuration)
    }

    private struct ChipBody: View {
        let configuration: ButtonStyleConfiguration
        @Environment(\.openNowTheme) private var theme

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: OpenNOWRadius.chip, style: .continuous)
            configuration.label
                .font(OpenNOWFont.nunito(14, .bold, relativeTo: .subheadline))
                .foregroundStyle(theme.label)
                .lineLimit(1)
                .padding(.horizontal, 14)
                .frame(minWidth: OpenNOWSpacing.hitTargetInStream, minHeight: OpenNOWSpacing.hitTargetInStream)
                .background(configuration.isPressed ? theme.raisedStrong : theme.raised, in: shape)
                .overlay(shape.strokeBorder(theme.seamSoft, lineWidth: 1))
                .contentShape(shape)
                .openNowInteractive(shape, isPressed: configuration.isPressed)
        }
    }
}

/// The drawer's page rows. Touch mode groups them on one `raised` card; console mode stacks them
/// as the session guide's separate pills, 8 px apart (`GuideOverlay.qml:607`).
private struct NativeStreamDrawerRowGroup<Content: View>: View {
    @ViewBuilder let content: () -> Content
    @Environment(\.openNowTheme) private var theme
    @Environment(\.openNowShellMode) private var shellMode
    @Environment(\.openNowConsoleMetrics) private var consoleMetrics

    var body: some View {
        let metrics = NativeStreamDrawerMetrics(shellMode: shellMode, console: consoleMetrics)
        if metrics.console != nil {
            VStack(spacing: metrics.rowSpacing) {
                content()
            }
        } else {
            let shape = RoundedRectangle(cornerRadius: OpenNOWRadius.card, style: .continuous)
            VStack(spacing: 0) {
                content()
            }
            .padding(4)
            .background(theme.raised, in: shape)
            .overlay(shape.strokeBorder(theme.seamSoft, lineWidth: 1))
        }
    }
}

/// A drawer row that opens a page or sheet. Touch mode draws an `OpenNOWListRow`. Console mode
/// draws the session guide's `GuideRow` (`GuideOverlay.qml:226-300`): a pill at radius 22 px filled
/// with `face` 6 %, 12 % while the D-pad is on it, the title in Nunito Black and a chevron. The
/// focus frame comes from the row's `controllerHUDControl`.
private struct NativeStreamDrawerPageRow: View {
    let title: String
    var summary: String?
    let systemImage: String
    let action: () -> Void

    @Environment(\.openNowTheme) private var theme
    @Environment(\.openNowShellMode) private var shellMode
    @Environment(\.openNowConsoleMetrics) private var consoleMetrics
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.controllerHUDFocused) private var focused
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let metrics = NativeStreamDrawerMetrics(shellMode: shellMode, console: consoleMetrics)
        if let console = metrics.console {
            guideRow(metrics: metrics, isPad: console.isPad)
        } else {
            OpenNOWListRow(title: title, summary: summary, systemImage: systemImage, action: action)
        }
    }

    private func guideRow(metrics: NativeStreamDrawerMetrics, isPad: Bool) -> some View {
        let shape = RoundedRectangle(cornerRadius: metrics.rowRadius, style: .continuous)
        return Button(action: action) {
            HStack(spacing: isPad ? 14 : 10) {
                OpenNOWIconSquare(systemImage: systemImage)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(OpenNOWFont.nunito(isPad ? 15 : 14, .black, relativeTo: .body))
                        .foregroundStyle(theme.label)
                        .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 1)
                    if let summary {
                        Text(summary)
                            .font(OpenNOWFont.nunito(12, .semiBold, relativeTo: .footnote))
                            .foregroundStyle(theme.textMuted)
                            .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 2)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .multilineTextAlignment(.leading)
                Image(systemName: "chevron.right")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(theme.label)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, metrics.rowPadding)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: metrics.rowMinHeight, alignment: .leading)
            .background(theme.face.opacity(focused ? 0.12 : 0.06), in: shape)
            // Increase Contrast: the faint pill gets a `seamStrong` edge.
            .overlay {
                if contrast == .increased { shape.strokeBorder(theme.seamStrong, lineWidth: 1) }
            }
            .contentShape(shape)
        }
        .buttonStyle(OpenNOWPressScaleStyle())
    }
}

/// A row's title in `rowTitle` and, under it, its current state in `caption` `textMuted`.
private struct NativeStreamRowLabel: View {
    let title: String
    var value: String?

    @Environment(\.openNowTheme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(Font.openNow.rowTitle)
                .foregroundStyle(theme.label)
            if let value {
                Text(value)
                    .font(Font.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .multilineTextAlignment(.leading)
    }
}

/// Every option visible and one tap away, as an `OpenNOWSegmented` under the title. The
/// controller treats the row as one control: A moves to the next option (wrapping) and left and
/// right step through them.
private struct NativeStreamChoiceRow<Value: Hashable>: View {
    let title: String
    let options: [(label: String, value: Value)]
    let selection: Value
    let onSelect: (Value) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            NativeStreamRowLabel(title: title)
            OpenNOWSegmented(
                selection: Binding(get: { selection }, set: onSelect),
                options: options.map { OpenNOWOption(value: $0.value, label: $0.label) },
                accessibilityLabel: title,
                hitHeight: OpenNOWSpacing.hitTargetInStream
            )
        }
        .streamPanelRow()
        .controllerHUDControl(activate: { step(1, wrapping: true) }, adjust: { direction in
            step(direction < 0 ? -1 : 1, wrapping: false)
        })
    }

    private func step(_ offset: Int, wrapping: Bool) {
        guard !options.isEmpty else { return }
        let current = options.firstIndex { $0.value == selection } ?? 0
        let next = wrapping
            ? (current + offset + options.count) % options.count
            : min(max(current + offset, 0), options.count - 1)
        guard next != current else { return }
        onSelect(options[next].value)
    }
}

/// A capsule button in the drawer: `prominent` is the primary (Apply), otherwise secondary
/// (Reset). Both are 52 pt, so a pair sits level, and they share the width they are given.
private struct NativeStreamPanelPillButton<Content: View>: View {
    var prominent: Bool = false
    let action: () -> Void
    @ViewBuilder let content: () -> Content

    var body: some View {
        Button(action: action) {
            content()
                .frame(maxWidth: .infinity, minHeight: 36)
        }
        .buttonStyle(prominent ? .openNowPrimary : .openNowSecondary)
        .controllerHUDControl(radius: NativeStreamHUDFocusRadius.capsule, activate: action)
    }
}

/// A pending live change: what applying it does, then Reset and Apply, side by side when they
/// fit and stacked when they do not.
private struct NativeStreamApplyRow: View {
    let note: String
    let onReset: () -> Void
    let onApply: () -> Void

    @Environment(\.openNowTheme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(note)
                .font(Font.openNow.caption)
                .foregroundStyle(theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { buttons }
                VStack(spacing: 8) { buttons }
            }
        }
        .streamPanelRow()
    }

    @ViewBuilder
    private var buttons: some View {
        NativeStreamPanelPillButton(action: onReset) { Text("Reset") }
        NativeStreamPanelPillButton(prominent: true, action: onApply) { Text("Apply") }
    }
}

/// A setting that is on or off: the label and its state on the left, the touch switch on the
/// right. The whole row toggles, by touch and with A.
private struct NativeStreamToggleRow: View {
    let title: String
    let value: String
    @Binding var isOn: Bool

    var body: some View {
        HStack(spacing: 12) {
            NativeStreamRowLabel(title: title, value: value)
            Toggle(title, isOn: $isOn)
                .toggleStyle(.openNowSwitchOnly)
        }
        .streamPanelRow()
        .onTapGesture { isOn.toggle() }
        .controllerHUDControl(activate: { isOn.toggle() })
        // One VoiceOver stop: the switch, named by the title and read with the row's state.
        .accessibilityElement(children: .combine)
        .accessibilityLabel(title)
        .accessibilityValue(value)
    }
}

/// A value on a range: the title, then an `OpenNOWSlider` with the value beside it. Left and
/// right on the controller move it by `step`.
private struct NativeStreamSliderRow: View {
    @Environment(\.openNowTheme) private var theme
    let title: String
    @Binding var value: Double
    let range: ClosedRange<Double>
    let step: Double
    let format: ((Double) -> String)?

    init(
        title: String,
        value: Binding<Double>,
        range: ClosedRange<Double>,
        step: Double = 0.05,
        format: ((Double) -> String)? = nil
    ) {
        self.title = title
        self._value = value
        self.range = range
        self.step = step
        self.format = format
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            // The value beside the title, as Settings' bitrate row reads, so the track keeps the
            // drawer's whole width even for "Auto (30 Mbps)".
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Text(title)
                    .font(Font.openNow.rowTitle)
                    .foregroundStyle(theme.label)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(label(value))
                    .font(Font.openNow.monoValue)
                    .openNowNumeric()
                    .foregroundStyle(theme.label)
                    .multilineTextAlignment(.trailing)
            }
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityHidden(true)
            OpenNOWSlider(
                value: $value,
                in: range,
                step: step,
                accessibilityLabel: title,
                hitHeight: OpenNOWSpacing.hitTargetInStream,
                showsValue: false,
                format: label
            )
        }
        .streamPanelRow()
        .controllerHUDControl(activate: {}, adjust: { direction in
            value = min(max(value + direction * step, range.lowerBound), range.upperBound)
        })
    }

    private func label(_ value: Double) -> String {
        format?(value) ?? "\(Int((value * 100).rounded()))%"
    }
}

/// A row that opens something: title and detail, then the action in `focus` with a chevron.
private struct NativeStreamActionRow: View {
    let title: String
    let value: String
    let actionLabel: String
    let action: () -> Void

    @Environment(\.openNowTheme) private var theme

    init(
        title: String,
        value: String,
        actionLabel: String = "Change",
        action: @escaping () -> Void
    ) {
        self.title = title
        self.value = value
        self.actionLabel = actionLabel
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                NativeStreamRowLabel(title: title, value: value)
                Text(actionLabel)
                    .font(OpenNOWFont.nunito(14, .extraBold, relativeTo: .subheadline))
                    .foregroundStyle(theme.focus)
                    .lineLimit(1)
                    .fixedSize()
                Image(systemName: "chevron.right")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(theme.textMuted)
            }
            .streamPanelRow()
        }
        .buttonStyle(NativeStreamRowButtonStyle())
        .controllerHUDControl(activate: action)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(title)
        .accessibilityValue(value)
        .accessibilityHint(actionLabel)
        .accessibilityAddTraits(.isButton)
    }
}

/// A whole row as a button: `raised` while pressed, as `OpenNOWListRow` does.
private struct NativeStreamRowButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        RowBody(configuration: configuration)
    }

    private struct RowBody: View {
        let configuration: ButtonStyleConfiguration
        @Environment(\.openNowTheme) private var theme

        var body: some View {
            configuration.label
                .background(configuration.isPressed ? theme.raised : Color.clear)
                .openNowInteractive(Rectangle(), isPressed: configuration.isPressed)
        }
    }
}

/// A read-only fact: the title on the left and the value trailing, or stacked at accessibility
/// sizes so a long value keeps the width.
private struct NativeStreamInfoRow: View {
    let title: String
    let value: String

    @Environment(\.openNowTheme) private var theme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        let titleText = Text(title)
            .font(Font.openNow.body)
            .foregroundStyle(theme.label)
        let valueText = Text(value)
            .font(Font.openNow.caption)
            .foregroundStyle(theme.textMuted)
        Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) {
                    titleText
                    valueText
                }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    titleText
                    Spacer(minLength: 12)
                    valueText.multilineTextAlignment(.trailing)
                }
            }
        }
        .streamPanelRow(minHeight: OpenNOWSpacing.hitTargetInStream)
        .accessibilityElement(children: .combine)
    }
}

/// The session clock under the drawer header: a 4 pt progress bar and the time in Plex, both in
/// the warning colour once the session limit is near.
private struct NativeStreamSessionTimeRow: View {
    let value: String
    let progress: Double
    let isWarning: Bool

    @Environment(\.openNowTheme) private var theme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        let clamped = min(max(progress, 0), 1)
        let bar = GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(theme.raisedStrong)
                Capsule()
                    .fill(isWarning ? theme.warningText : theme.focus)
                    .frame(width: proxy.size.width * clamped)
            }
        }
        .frame(height: 4)
        let time = Text(value)
            .font(OpenNOWFont.mono(12, relativeTo: .caption))
            .openNowNumeric()
            .foregroundStyle(isWarning ? theme.warningText : theme.label)
        Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 6) {
                    time
                    bar
                }
            } else {
                HStack(spacing: 12) {
                    bar
                    time.lineLimit(1).fixedSize()
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Session time")
        .accessibilityValue("\(value), \(Int((clamped * 100).rounded())) percent")
    }
}

private enum NativeStreamVirtualKey {
    case escape
    case enter
    case backspace

    var mapping: NativeStreamKeyboardMapping {
        switch self {
        case .escape:
            return .init(virtualKey: 0x1b, scanCode: 0x0001)
        case .enter:
            return .init(virtualKey: 0x0d, scanCode: 0x001c)
        case .backspace:
            return .init(virtualKey: 0x08, scanCode: 0x000e)
        }
    }
}

@MainActor
final class NativeStreamCoordinator: NSObject, ObservableObject {
    @Published var statusText = "Preparing stream"
    @Published var detailText = ""
    @Published var statsText = ""
    @Published fileprivate var statsSnapshot = NativeStreamStatsSnapshot.empty
    @Published var showStatusOverlay = true
    @Published var retryAvailable = false
    @Published var showStatsOverlay = false
    @Published var controlsPanelVisible = false {
        didSet {
            inputBridge.setControllerHUDActive(controlsPanelVisible)
            // The mouse is aimed at the menu while it is open, not at the game. Tied to the
            // menu's own state and nothing else, so the mouse can never be left switched off.
            inputBridge.setHardwareMouseForwarding(!controlsPanelVisible)
            if controlsPanelVisible { keyboardPresented = false }
        }
    }
    /// The iOS keyboard is up over the game.
    @Published var keyboardPresented = false {
        didSet {
            guard keyboardPresented != oldValue, !keyboardPresented else { return }
            keyboardModifiers = []
        }
    }
    /// Modifiers tapped on the key bar, held for the next key.
    @Published private(set) var keyboardModifiers: Set<NativeStreamKeyModifier> = []
    /// How far the picture is moved up to stay in view above the keyboard.
    @Published private(set) var keyboardLift: CGFloat = 0
    /// The picture is too tall to fit above the keyboard, so part of it is hidden.
    @Published private(set) var keyboardCoversPicture = false
    /// The fold of a half-open iPhone when it runs across the screen, like a laptop's hinge: the
    /// picture goes above it and the controls below.
    @Published var fold: ClosedRange<CGFloat>? {
        didSet { if fold != oldValue { updateKeyboardOverlap(keyboardOverlap.height, container: keyboardOverlap.container) } }
    }
    private var keyboardOverlap: (height: CGFloat, container: CGSize) = (0, .zero)
    private var keyboardHiddenHeight: CGFloat = 0
    private var keyboardVisibleHeight: CGFloat = 0
    /// How far down the touch surface the player last pointed, from 0 to 1; nil when fingers
    /// only push the pointer around.
    var lastPointedY: CGFloat?
    @Published var controllerHUDInput: NativeStreamControllerHUDInput?
    @Published fileprivate var touchLayoutEditing = false
    @Published private var touchControlsRestoreAvailable = false
    @Published fileprivate var statsDisplayStyle: StreamStatsStyle = .compact
    @Published fileprivate var statsMetrics: StreamStatsMetrics = .default
    /// A live copy of app settings the panel can edit mid-session. Persisted through
    /// `onSettingsChange` so a change made in-game survives the session ending.
    @Published fileprivate var liveSettings: AppSettings
    @Published var streamerPreferences: StreamerPreferences
    @Published fileprivate var streamSharpeningEnabled: Bool
    @Published fileprivate var streamSharpeningAmount: Double
    @Published fileprivate var fingerMouseEnabled: Bool
    @Published fileprivate var phoneRumbleFallbackEnabled: Bool
    @Published fileprivate var deviceStatus = NativeStreamDeviceStatus.current()
    @Published var touchLayout: TouchControlLayout
    @Published var steamControllerMenus: [SteamInputEngine.Menu] = []
    @Published var steamControllerActionSet: String?
    @Published fileprivate var physicalControllerConnected = false
    @Published fileprivate var inputModePrompt: NativeStreamInputModePrompt?
    @Published fileprivate var showTouchControlsWithPhysicalController = false
    @Published fileprivate var presentedGuidanceSheet: NativeStreamGuidanceSheet?
    @Published fileprivate var tutorialDoneCalloutVisible = false
    @Published fileprivate var sessionDurationText: String?
    @Published fileprivate var sessionTimerProgress = 0.0
    @Published fileprivate var sessionTimerWarningActive = false
    @Published fileprivate var sessionWarningText: String?
    @Published fileprivate var modeChangeNotice: StreamModeChangeNotice?
    @Published fileprivate var antiAfkActive = false

    let sessionID: String
    let inputBridge = NativeStreamInputBridge()
    /// The Paste pill beside the stream controls button.
    lazy var pastePill: NativeStreamPastePillModel = {
        let model = NativeStreamPastePillModel()
        model.onNewCopy = { [weak self] in self?.inputBridge.notePastePillShown() }
        return model
    }()

    private let session: ActiveSession
    private let settings: AppSettings
    private let sessionLimit: StreamSessionLimit
    private let touchLayoutProfile: String
    private let onTouchLayoutChange: (String, TouchControlLayout) -> Void
    private let onStreamerPreferencesChange: (StreamerPreferences) -> Void
    private let onStreamSharpeningChange: (Bool, Double) -> Void
    private let onFingerMouseEnabledChange: (Bool) -> Void
    private let onPhoneRumbleFallbackChange: (Bool) -> Void
    private let onStreamTutorialCompleted: () -> Void
    private let onControllerTouchPromptDismissed: () -> Void
    private let onStatsOverlayChange: (Bool) -> Void
    private let onTransportStable: () -> Void
    private let onStreamTermination: (NvstSeatTermination) -> Void
    private let onTransportFailure: () -> Void
    private let onSelectedVideoProfileRetry: (String) -> Void
    /// Fired roughly once a second with the numbers behind the HUD, so the store can accumulate
    /// them into a session report. Deliberately a plain closure rather than a Combine publisher —
    /// nothing in the view hierarchy should observe it.
    private let sessionHistory: StreamSessionHistoryStore?
    private var historyRecord: StreamSessionRecord?
    private var batteryMonitoringWasEnabled: Bool?
    private let onRuntimeSample: (StreamRuntimeSample) -> Void
    private let onSettingsChange: (AppSettings) -> Void
    private let membershipTier: String?
    /// Reopens the stream on the same cloud session. The native receiver negotiates its
    /// connection once, so a new bitrate or codec reaches it only through a reopen.
    private let onReopen: (() -> Void)?
    /// Experimental: hands the store a resolution and frame rate to ask for on the next reopen.
    private let onVideoRequest: ((String, Int) -> Void)?
    private let onBuildBugReportDeck: () -> BugReportPreflightDeck
    private let onSubmitBugReport: (BugReportDraft, BugReportPreflightDeck) async -> Result<String, Error>
    private let onClose: () -> Void
    /// Ends the cloud session after the drawer's confirmation. Nil falls back to `onClose`.
    private let onEndSession: (() -> Void)?
    private let onRetry: (() -> Void)?
    private let retryBudgetLeft: () -> Bool
    /// `onRetry` while the parent still allows an automatic retry. Read at the moment of need:
    /// a coordinator outlives the parent's budget resetting once its stream has settled.
    private var autoRetry: (() -> Void)? { retryBudgetLeft() ? onRetry : nil }
    private let logger = Logger(subsystem: "OpenNOWiOS", category: "NativeStreamer")
    /// Follows the app leaving and returning during a stream. The SwiftUI scene phase stops
    /// reaching this view once it is presented by UIKit: it arrives at launch and never again, so
    /// leaving the app was never seen (no time away in any report, no reconnect on return). Also
    /// logs each change at a level the diagnostics bundle keeps.
    private var appStateObservers: [NSObjectProtocol] = []
    private let workQueue = DispatchQueue(label: "OpenNOW.NativeStreamer")
    private var nativeNVST: (any NativeStreamNVSTTransport)?
    private var nativeNVSTStart: Task<Void, Never>?
    private var nativeNVSTFailed = false
    private var nativeNVSTFinished = false

    private let networkMonitor = NWPathMonitor()
    private var wifiPauseSmoothing = NativeStreamWiFiPauseSmoothing()
    /// The hold the renderer is applying now, in milliseconds.
    private var appliedPlayoutDelayMs = 0

    private func updateWiFiPauseSmoothing(longestSilenceMilliseconds: Double) {
        let wanted = Int(wifiPauseSmoothing.record(longestSilenceMilliseconds: longestSilenceMilliseconds).rounded())
        guard wanted != appliedPlayoutDelayMs else { return }
        let applied = renderer?.setPlayoutDelay(Double(wanted) / 1_000) ?? false
        let effective = applied ? wanted : 0
        if (effective > 0) != (appliedPlayoutDelayMs > 0) {
            logger.notice("Wi-Fi pause smoothing \(effective > 0 ? "on, holding frames \(effective) ms" : "off", privacy: .public)")
        }
        appliedPlayoutDelayMs = effective
    }
    private var lastInterfaceCounters: NetworkInterfaceActivity.Counters?
    /// Packets per interface since the previous stats sample; nil on the first.
    private func drainInterfaceActivity() -> NetworkInterfaceActivity? {
        let current = NetworkInterfaceActivity.readCounters()
        defer { lastInterfaceCounters = current }
        return lastInterfaceCounters.map { NetworkInterfaceActivity.between($0, current) }
    }
    private let networkMonitorQueue = DispatchQueue(label: "OpenNOW.NativeStreamer.Network")
    private let peerName = "peer-\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(12))"
    private var peerId = 0
    private var remotePeerId = 1
    private var ackCounter = 0
    private var started = false
    private var stopped = false
    private var selectedCodec: NativeStreamVideoCodec = .h264 {
        didSet { renderer?.setVideoCodec(selectedCodec) }
    }
    private var streamProfile: StreamVideoProfile
    /// What the user actually asked for, before CloudMatch had a say. `streamProfile` already
    /// carries the negotiated geometry, so the two have to be kept apart to spot a difference.
    private let requestedProfile: StreamVideoProfile
    private var modeNoticeDismissTask: Task<Void, Never>?
    private var reportedModeChangeKey: String?
    /// Set when the app itself dropped the profile, so the notice can say so instead of blaming
    /// the server for something OpenNOW did.
    private var safeVideoRecoveryReason: String?
    private var antiAfkTimer: Timer?
    private var lastUserInputAt: TimeInterval = ProcessInfo.processInfo.systemUptime
    private var lastObservedInputPacketCount = 0
    private var antiAfkGeneratedPacketCount = 0
    private var viewportSize: CGSize = .zero
    private var signalingSession: URLSession?
    private var webSocket: URLSessionWebSocketTask?
    private var signalingHeartbeat: DispatchSourceTimer?
    private var connectionDiagnosticID: UUID?
    private var offerTimeoutWorkItem: DispatchWorkItem?
    private var iceDisconnectWorkItem: DispatchWorkItem?
    private var statsTimer: DispatchSourceTimer?
    private var factory: RTCPeerConnectionFactory?
    private var peerConnection: RTCPeerConnection?
    private var reliableInputChannel: RTCDataChannel?
    private var partiallyReliableInputChannel: RTCDataChannel?
    private var controlChannel: RTCDataChannel?
    private weak var renderer: NativeStreamRenderView?
    private let videoSink = NativeStreamVideoSink()
    private var videoTrack: RTCVideoTrack?
    private var videoSinkAttached = false
    private var receivedColorMode = "--"
    private var renderedFrameCount = 0
    private var renderedVideoSize: CGSize = .zero
    private var streamZoomScale: CGFloat = 1
    private var streamZoomOffset: CGSize = .zero
    private var decodedWithoutRenderStartedAt: TimeInterval?
    private var lastRenderKeyframeRequestAt: TimeInterval?
    private var renderKeyframeAttempts = 0
    private var codecReport = NativeStreamCodecProbe.report()
    private var reliableInputPackets = 0
    private var partiallyReliableInputPackets = 0
    private var negotiationDebugText = ""
    private var localCodecDebugText = ""
    private var answerSent = false
    private var queuedLocalIceCandidates: [[String: Any]] = []
    private var remoteIceCandidates = NativeStreamRemoteIceBuffer()
    private var lastStatsSampleAt: TimeInterval?
    private var lastStatsFramesReceived: Int?
    private var lastStatsFramesDecoded: Int?
    private var lastStatsFramesRendered: Int?
    private var lastStatsBytesReceived: Int?
    private var lastStatsTotalDecodeTime: Double?
    private var lastStatsPacketsLost: Int?
    private var lastAudioTotals: StreamAudioSecond?
    private var lastStatsPacketsReceived: Int?
    private var lastStatsReceiverCounters = NativeStreamReceiverCounters()
    private var sceneHasBeenAway = false
    var interruptionPhase: StreamInterruptionPhase {
        latestScenePhase != .active ? .away : (sceneHasBeenAway ? .returned : .none)
    }
    private var mediaTransportConnected = false
    private var mediaLivenessWatchdog = NativeStreamLivenessWatchdog()
    private var recoveryProgressTracker = NativeStreamRecoveryProgressTracker()
    private var packetLossRecoveryGate = NativeStreamPacketLossRecoveryGate()
    private var decoderRecoveryGate = NativeStreamDecoderRecoveryGate()
    private var selectedProfileRetryApplied = false
    private var transportWasStable = false
    private var lastRenderedStatsProgressAt: TimeInterval?
    private var lastPostStartKeyframeRequestAt: TimeInterval?
    private var postStartKeyframeAttempts = 0
    private var autoRetryScheduled = false
    private var streamAudioPlaybackConfigured = false
    private var mutedAudioDevice: NativeStreamMutedAudioDevice?
    private var playbackAudioDevice: NativeStreamPlaybackAudioDevice?
    private var audioTrack: RTCAudioTrack?
    private var audioSessionObservers: [NSObjectProtocol] = []
    private var audioSessionRecoveryTask: Task<Void, Never>?
    private var latestScenePhase: ScenePhase = .active
    private var needsForegroundReconnect = false
    @Published fileprivate var videoActive = false
    private var streamTutorialCompleted: Bool
    private var controllerTouchPromptDismissed: Bool
    private var controllerTouchPromptHandledThisSession = false
    private var guidancePresentationTask: Task<Void, Never>?
    private var sessionWarningTracker = StreamSessionWarningTracker()
    private var sessionWarningDismissTask: Task<Void, Never>?
    private var networkMonitorStarted = false
    private var networkWatch = NativeStreamNetworkWatch()
    private var nativeReconnectPending = false
    private var streamInputMode: NativeStreamInputMode
    private var physicalKeyboardMouseConnected: Bool
    private var pendingInputModePrompt: NativeStreamInputModePrompt?

    init(
        session: ActiveSession,
        settings: AppSettings,
        membershipTier: String?,
        sessionHistory: StreamSessionHistoryStore?,
        onTouchLayoutChange: @escaping (String, TouchControlLayout) -> Void,
        onStreamerPreferencesChange: @escaping (StreamerPreferences) -> Void,
        onStreamSharpeningChange: @escaping (Bool, Double) -> Void,
        onFingerMouseEnabledChange: @escaping (Bool) -> Void,
        onPhoneRumbleFallbackChange: @escaping (Bool) -> Void,
        onStreamTutorialCompleted: @escaping () -> Void,
        onControllerTouchPromptDismissed: @escaping () -> Void,
        onStatsOverlayChange: @escaping (Bool) -> Void,
        onTransportStable: @escaping () -> Void,
        onStreamTermination: @escaping (NvstSeatTermination) -> Void = { _ in },
        onTransportFailure: @escaping () -> Void = {},
        onSelectedVideoProfileRetry: @escaping (String) -> Void,
        onRuntimeSample: @escaping (StreamRuntimeSample) -> Void,
        onSettingsChange: @escaping (AppSettings) -> Void,
        onBuildBugReportDeck: @escaping () -> BugReportPreflightDeck,
        onSubmitBugReport: @escaping (BugReportDraft, BugReportPreflightDeck) async -> Result<String, Error>,
        onClose: @escaping () -> Void,
        onRetry: (() -> Void)?,
        retryBudgetLeft: @escaping () -> Bool = { true },
        onReopen: (() -> Void)? = nil,
        onVideoRequest: ((String, Int) -> Void)? = nil,
        onEndSession: (() -> Void)? = nil
    ) {
        let resolvedSessionLimit = streamSessionLimit(for: membershipTier)
        let resolvedTouchLayoutProfile = streamTouchLayoutProfile(
            gameTitle: session.game.title,
            settings: settings
        )
        let initialTimerSnapshot = streamSessionTimerSnapshot(
            limit: resolvedSessionLimit,
            startedAt: session.startedAt
        )
        self.session = session
        self.sessionHistory = sessionHistory
        self.settings = settings
        self.sessionLimit = resolvedSessionLimit
        self.touchLayoutProfile = resolvedTouchLayoutProfile
        self.sessionID = session.id
        self.streamerPreferences = settings.streamerPreferences
        self.streamSharpeningEnabled = settings.streamSharpeningEnabled
        self.streamSharpeningAmount = min(max(settings.streamSharpeningAmount, 0), 1)
        self.fingerMouseEnabled = settings.fingerMouseEnabled
        self.phoneRumbleFallbackEnabled = settings.phoneRumbleFallback
        let keyboardMouseConnected = NativeStreamPhysicalInput.keyboardOrMouseConnected
        let nativeTouchAvailable = NativeTouchSupport.shouldStartWithNativeTouch(
                mode: settings.touch.nativeTouchMode,
                game: session.game,
                keyboardMouseConnected: keyboardMouseConnected,
                provisioned: session.touchProvisioned,
                preferVirtualController: settings.streamerPreferences.touchControllerVisible
            )
        self.physicalKeyboardMouseConnected = keyboardMouseConnected
        self.streamInputMode = nativeTouchAvailable
            ? .nativeTouch
            : .keyboardMouse
        self.pendingInputModePrompt = nil
        self.touchLayout = settings.touchLayout(for: resolvedTouchLayoutProfile)
        self.onTouchLayoutChange = onTouchLayoutChange
        self.onStreamerPreferencesChange = onStreamerPreferencesChange
        self.onStreamSharpeningChange = onStreamSharpeningChange
        self.onFingerMouseEnabledChange = onFingerMouseEnabledChange
        self.onPhoneRumbleFallbackChange = onPhoneRumbleFallbackChange
        self.onStreamTutorialCompleted = onStreamTutorialCompleted
        self.onControllerTouchPromptDismissed = onControllerTouchPromptDismissed
        self.onStatsOverlayChange = onStatsOverlayChange
        self.onTransportStable = onTransportStable
        self.onStreamTermination = onStreamTermination
        self.onTransportFailure = onTransportFailure
        self.onSelectedVideoProfileRetry = onSelectedVideoProfileRetry
        self.onRuntimeSample = onRuntimeSample
        self.onSettingsChange = onSettingsChange
        self.onBuildBugReportDeck = onBuildBugReportDeck
        self.onSubmitBugReport = onSubmitBugReport
        self.liveSettings = settings
        self.onClose = onClose
        self.onEndSession = onEndSession
        self.onRetry = onRetry
        self.retryBudgetLeft = retryBudgetLeft
        self.membershipTier = membershipTier
        self.onReopen = onReopen
        self.onVideoRequest = onVideoRequest
        self.streamProfile = Self.effectiveProfile(for: session, settings: settings, membershipTier: membershipTier)
        self.requestedProfile = StreamSettingsResolver.profile(for: settings, membershipTier: membershipTier)
        self.showStatsOverlay = settings.showStatsOverlay
        self.statsDisplayStyle = settings.streamerPreferences.statsStyle
        self.statsMetrics = settings.streamStatsMetrics
        self.streamTutorialCompleted = settings.streamTutorialCompleted
        self.controllerTouchPromptDismissed = settings.controllerTouchPromptDismissed
        self.sessionDurationText = settings.sessionCounterEnabled
            ? Self.formatSessionDuration(snapshot: initialTimerSnapshot, limit: resolvedSessionLimit)
            : nil
        self.sessionTimerProgress = settings.sessionCounterEnabled ? initialTimerSnapshot.progress : 0
        self.sessionTimerWarningActive = settings.sessionCounterEnabled && initialTimerSnapshot.isWarning
        super.init()
        inputBridge.sink = self
        inputBridge.configureUserPreferences(
            mouseSensitivity: settings.mouseSensitivity,
            mouseAcceleration: settings.mouseAcceleration,
            phoneRumbleFallback: settings.phoneRumbleFallback,
            physicalControllerPassthrough: settings.streamerPreferences.physicalControllerPassthrough,
            controllerMouseEmulation: settings.controllerMouseEmulation,
            mouseScrollSensitivity: settings.mouseScrollSensitivity,
            controllerRumbleStrength: settings.controllerRumbleStrength
        )
        inputBridge.setControllerShortcuts(settings.controllerShortcuts)
        inputBridge.configureSteamController(
            enabled: settings.steamControllerEnabled,
            config: settings.steamControllerConfig(forGame: session.game.title),
            tuning: settings.steamControllerTuning)
        inputBridge.onSteamControllerMenus = { [weak self] menus in
            self?.steamControllerMenus = menus
        }
        inputBridge.onSteamControllerActionSet = { [weak self] title in
            guard let self else { return }
            self.steamControllerActionSet = title
            // Shown briefly, like Steam's own notice; a later switch restarts the wait.
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak self] in
                if self?.steamControllerActionSet == title { self?.steamControllerActionSet = nil }
            }
        }
        inputBridge.onControllerShortcut = { [weak self] action in
            Task { @MainActor in
                guard let self else { return }
                switch action {
                case .controls: self.toggleControlsPanel()
                case .stats: self.setStatsOverlayVisible(!self.showStatsOverlay)
                case .none: break
                }
            }
        }
        inputBridge.onControllerHUDCommand = { [weak self] command in
            Task { @MainActor in
                guard let self, self.controlsPanelVisible else { return }
                self.controllerHUDInput = NativeStreamControllerHUDInput(command: command)
            }
        }
        inputBridge.onPhysicalControllerAvailabilityChanged = { [weak self] connected in
            Task { @MainActor in
                guard let self else { return }
                self.handlePhysicalControllerAvailabilityChanged(connected)
            }
        }
        inputBridge.onPhysicalKeyboardMouseAvailabilityChanged = { [weak self] connected in
            Task { @MainActor in
                self?.handlePhysicalKeyboardMouseAvailabilityChanged(connected)
            }
        }
        videoSink.onFrame = { [weak self] count, size, colorMode in
            Task { @MainActor in
                self?.noteRenderedFrame(count: count, size: size, colorMode: colorMode)
            }
        }
    }

    func start(viewportSize: CGSize) {
        guard !started else { return }
        started = true
        stopped = false
        self.viewportSize = viewportSize
        observeAppState()
        batteryMonitoringWasEnabled = UIDevice.current.isBatteryMonitoringEnabled
        UIDevice.current.isBatteryMonitoringEnabled = true
        if let error = session.transportPreferenceError(settings: settings) {
            fail(error)
            return
        }
        historyRecord = StreamSessionRecord(gameTitle: session.game.title,
            resolution: "\(streamProfile.width)×\(streamProfile.height)", targetFPS: streamProfile.fps,
            codec: settings.preferredCodec.uppercased(), hdr: settings.hdrEnabled,
            transport: session.usesNativeTransport(settings: settings) ? "Native NVST" : "WebRTC")
        refreshDeviceStatus()
        if let historyRecord { sessionHistory?.update(historyRecord, force: true) }
        retryAvailable = autoRetry != nil
        updateStatus("Checking codecs", detail: codecReport.summary)

        let requires444 = StreamSettingsResolver.colorQuality(for: settings) == .tenBit444
        if requires444 && !session.usesNativeTransport(settings: settings) {
            fail("10-bit 4:4:4 requires the Native NVST Receiver. Enable it in Settings → Stream → Connection.")
            return
        }
        if session.usesNativeTransport(settings: settings) {
            guard !(session.nativeRtspsEndpoints ?? []).isEmpty else {
                fail("The session requires native streaming but has no native control endpoint. Try reopening the session.")
                return
            }
            guard #available(iOS 17.0, *) else { fail("Native NVST requires iOS 17 or newer"); return }
            let codec = NativeStreamVideoCodec.normalized(settings.preferredCodec)
                ?? (requires444 ? .h265 : [.h265, .av1, .h264].first { codecReport.capability(for: $0)?.videoToolboxHardwareDecode == true } ?? .h264)
            guard !requires444 || codec == .h265 else {
                fail("Use H.265 for the experimental 10-bit 4:4:4 mode. AV1 remains available with 4:2:0.")
                return
            }
            guard codecReport.capability(for: codec)?.videoToolboxHardwareDecode == true else {
                fail("\(codec.rawValue) hardware decoding is unavailable on this device"); return
            }
            selectedCodec = codec
            startNetworkMonitoring()
            inputBridge.attach()
            setIdleTimerDisabled(true)
            startNativeNVST()
            return
        }

        let requested = NativeStreamVideoCodec.normalized(settings.preferredCodec)
        let resolved = codecReport.launchSafeCodec(preferred: settings.preferredCodec)
        if let requested, requested != resolved {
            if allowsUnsafeCodecDiagnostics,
               codecReport.capability(for: requested)?.webRTCSupported == true {
                selectedCodec = requested
                updateStatus("Checking codecs", detail: "Diagnostic unsafe codec override: \(requested.rawValue)")
            } else {
                fail("\(requested.rawValue) is not available through iOS hardware WebRTC on this runtime")
                return
            }
        } else {
            selectedCodec = resolved
        }

        startNetworkMonitoring()
        startAudioSessionObservation()
        configureStreamAudioPlayback()
        inputBridge.attach()
        setIdleTimerDisabled(true)
        connectSignaling()
    }

    @available(iOS 17.0, *)
    private func startNativeNVST() {
        updateStatus("Connecting native NVST", detail: "Negotiating the dedicated video connection")
        connectionDiagnosticID = StreamConnectionDiagnostics.shared.begin(endpoint: session.nativeRtspsEndpoints?.first ?? "unknown")
        let diagnosticID = connectionDiagnosticID
        let sink = videoSink
        let maxDisplayFPS = max(
            streamProfile.fps,
            renderer?.window?.windowScene?.screen.maximumFramesPerSecond ?? streamProfile.fps
        )
        let transport = NativeStreamNVST(allocation: session, settings: settings, profile: streamProfile,
            codec: selectedCodec, displayFPS: maxDisplayFPS,
            onFrame: { frame in sink.renderFrame(frame) },
            onSample: { [weak self] sample in Task { @MainActor in
                guard let self, !self.stopped else { return }
                self.updateNativeNVSTStats(sample)
            } },
            onFailure: { [weak self] reason in Task { @MainActor in
                self?.handleNativeStreamFailure(reason: reason)
            } },
            onTermination: { [weak self] event in Task { @MainActor in
                self?.handleNativeStreamTermination(event)
            } },
            onHaptics: { [weak self] events in Task { @MainActor in
                guard let self, !self.stopped else { return }
                for event in events {
                    self.inputBridge.applyRumble(controllerId: Int(event.gamepadIndex),
                        weakMagnitude: Int(event.rightMotor), strongMagnitude: Int(event.leftMotor))
                }
            } },
            onProgress: { [weak self] stage in Task { @MainActor in
                guard let self, !self.stopped, !self.nativeNVSTFinished, !self.nativeNVSTFailed,
                      !self.mediaTransportConnected else { return }
                StreamConnectionDiagnostics.shared.update(diagnosticID) { $0.stage = "nvst_\(stage.rawValue)" }
                self.updateStatus("Connecting native NVST", detail: stage.rawValue)
            } })
        nativeNVST = transport
        nativeNVSTStart = Task { [weak self] in
            do {
                try await transport.start()
                guard let self, !self.stopped, !self.nativeNVSTFinished, !self.nativeNVSTFailed,
                      !Task.isCancelled else { return }
                StreamConnectionDiagnostics.shared.update(diagnosticID) { $0.stage = "nvst_negotiated" }
                self.markMediaTransportConnected()
            }
            catch {
                guard let self, !self.stopped, !self.nativeNVSTFinished, !self.nativeNVSTFailed,
                      !Task.isCancelled, !OpenNOWErrorPresenter.isCancellation(error) else { return }
                StreamConnectionDiagnostics.shared.failure(diagnosticID, error: error)
                self.handleNativeStreamFailure(reason: error.localizedDescription)
            }
        }
    }

    func handleNativeStreamTermination(_ event: NvstSeatTermination) {
        guard !stopped, !nativeNVSTFinished else { return }
        nativeNVSTFinished = true
        stop()
        StreamConnectionDiagnostics.shared.update(connectionDiagnosticID) { $0.stage = "nvst_host_terminated" }
        onStreamTermination(event)
    }

    func handleNativeStreamFailure(reason: String) {
        guard !stopped, !nativeNVSTFinished, !nativeNVSTFailed else { return }
        nativeNVSTFailed = true
        StreamConnectionDiagnostics.shared.update(connectionDiagnosticID) {
            $0.lastFailure = "native_transport_failure at=\($0.stage)"
            $0.stage = "nvst_failed"
        }
        markMediaTransportDisconnected()
        // The cloud session outlives a dropped connection: open the stream on it again, as leaving
        // and rejoining would, until several reconnects in a row have failed.
        if autoRetry != nil {
            logger.warning("Reconnecting native stream after: \(reason, privacy: .public)")
            nativeReconnectPending = true
            reconnectNativeStreamIfReady()
            return
        }
        updateStatus("Native NVST failed", detail: reason)
        retryAvailable = false
        onTransportFailure()
    }

    /// Reopening needs the app on screen and a usable network; until both hold, the pending
    /// reconnect waits for the scene or network change that completes them.
    private func reconnectNativeStreamIfReady() {
        guard nativeReconnectPending, !stopped else { return }
        guard latestScenePhase == .active else {
            updateStatus("Reconnecting", detail: "Connection paused while OpenNOW was in the background")
            return
        }
        guard networkWatch.satisfied else {
            updateStatus("Reconnecting", detail: "Waiting for the network. Your game keeps running.")
            return
        }
        nativeReconnectPending = false
        updateStatus("Reconnecting", detail: "The connection dropped. Your game keeps running.")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { [weak self] in
            guard let self, !self.stopped else { return }
            guard self.latestScenePhase == .active, self.networkWatch.satisfied else {
                self.nativeReconnectPending = true
                self.reconnectNativeStreamIfReady()
                return
            }
            self.retry()
        }
    }

    private func updateNativeNVSTStats(_ sample: NativeStreamNVSTSample) {
        guard !nativeNVSTFailed else { return }
        updateSessionTimer()
        refreshDeviceStatus()
        let progressed = Int(clamping: sample.decoded) > (lastStatsFramesDecoded ?? 0)
        if !transportWasStable, recoveryProgressTracker.observe(progressed: progressed) {
            transportWasStable = true
            onTransportStable()
        }
        let now = ProcessInfo.processInfo.systemUptime
        let decoded = Int(clamping: sample.decoded), received = Int(clamping: sample.received)
        let bytes = Int(clamping: sample.bytes)
        let decodedFPS = estimatedRate(current: decoded, previous: lastStatsFramesDecoded, now: now)
        let receivedFPS = estimatedRate(current: received, previous: lastStatsFramesReceived, now: now)
        let bitrate = estimatedBitrateKbps(bytesReceived: bytes, now: now)
        let lost = Int(clamping: sample.lost), packets = Int(clamping: sample.packets)
        let lostDelta = monotonicDelta(current: lost, previous: lastStatsPacketsLost)
        let packetsDelta = monotonicDelta(current: packets, previous: lastStatsPacketsReceived)
        let loss = Double(lost) * 100 / Double(max(1, lost + packets))
        let resolution = sample.resolution ?? streamProfile.resolutionString
        statsText = "Native NVST  \(sample.bitstream) \(sample.pixelFormat)  \(sample.detail)"
        statsSnapshot = NativeStreamStatsSnapshot(codec: selectedCodec.rawValue.uppercased(), colorMode: receivedColorMode,
            resolution: resolution, fps: decodedFPS, bitrateKbps: bitrate,
            pingMs: sample.pingMilliseconds.map { Int($0.rounded()) }, decoded: decoded,
            rendered: renderedFrameCount, dropped: max(0, received - decoded), lossPercent: loss,
            jitterMs: Int(sample.jitterMilliseconds.rounded()), decodeMs: sample.decodeMilliseconds >= 0 ? sample.decodeMilliseconds : nil,
            serverLabel: session.zone.isEmpty ? nil : session.zone, gpuLabel: session.gpuType,
            targetFps: streamProfile.fps, inputSummary: "r\(reliableInputPackets)/p\(partiallyReliableInputPackets)", detail: statsText)
        statsSnapshot.requestedColor = "\(StreamSettingsResolver.colorQuality(for: settings).label) \(settings.hdrEnabled ? "HDR" : "SDR")"
        statsSnapshot.effects = renderer?.videoEffectsStatus ?? ""
        statsSnapshot.presentationRates = renderer?.presentationRates
        if decoded > 0 { handleDecodedVideoProgress(framesDecoded: decoded); raiseModeChangeNoticeIfNeeded(deliveredResolution: resolution) }
        updateWiFiPauseSmoothing(longestSilenceMilliseconds: sample.networkSilences.longestMilliseconds)
        let cadence = renderer?.drainFrameCadence()
        let late = renderer?.drainLateFrames()
        let audioTotals = sample.audio.map(StreamAudioSecond.totals(of:))
        onRuntimeSample(StreamRuntimeSample(timestamp: now, pingMs: sample.pingMilliseconds.map { Int($0.rounded()) },
            bitrateKbps: bitrate, jitterMs: sample.jitterMilliseconds, fps: decodedFPS, receivedFps: receivedFPS,
            decodedFps: decodedFPS, decodeMs: sample.decodeMilliseconds >= 0 ? sample.decodeMilliseconds : nil,
            packetsLostDelta: lostDelta, packetsReceivedDelta: packetsDelta, packetLossPercent: loss,
            resolution: resolution, codec: selectedCodec.rawValue.uppercased(), networkKind: deviceStatus.networkTransport.sessionNetworkKind,
            displayedFps: statsSnapshot.presentationRates?.displayedFPS,
            renderer: "Native NVST · \(statsSnapshot.effects)",
            arrivedCadence: cadence?.arrived, shownCadence: cadence?.shown,
            interruption: interruptionPhase,
            networkSilences: sample.networkSilences.count,
            longestNetworkSilenceMs: sample.networkSilences.longestMilliseconds,
            lateReceiveWakeUps: sample.networkSilences.lateWakeUps,
            longestLateReceiveWakeUpMs: sample.networkSilences.longestLateMilliseconds,
            interfaces: drainInterfaceActivity(),
            smoothingDelayMs: appliedPlayoutDelayMs,
            lateFrames: late?.count, longestFrameLatenessMs: late?.longestMs,
            audio: audioTotals?.since(lastAudioTotals),
            transportDetail: sample.detail + inputBridge.steamInputTiming,
            keyboard: inputBridge.drainKeyboardDiagnostics()))
        lastAudioTotals = audioTotals
        lastStatsSampleAt = now; lastStatsFramesReceived = received; lastStatsFramesDecoded = decoded
        lastStatsBytesReceived = bytes; lastStatsPacketsLost = lost; lastStatsPacketsReceived = packets
    }

    func updateViewportSize(_ size: CGSize) {
        if viewportSize != .zero,
           abs(viewportSize.width - size.width) > 0.5 || abs(viewportSize.height - size.height) > 0.5 {
            resetStreamZoom()
        }
        viewportSize = size
    }

    func handleScenePhase(_ phase: ScenePhase) {
        latestScenePhase = phase
        if phase != .active { sceneHasBeenAway = true }
        updateVirtualControllerAvailability()
        if phase != .active, started, !stopped {
            refreshDeviceStatus()
            if let historyRecord { sessionHistory?.update(historyRecord, force: true) }
        }
        if phase == .active {
            reconnectAfterBackgroundIfNeeded()
            reconnectNativeStreamIfReady()
            scheduleGuidancePresentation()
        }
    }

    func handleViewDisappear(scenePhase: ScenePhase) {
        latestScenePhase = scenePhase
        guard scenePhase == .active else {
            log("Preserving native stream during \(String(describing: scenePhase)) scene transition")
            return
        }
        stop()
    }

    var gameTitle: String {
        session.game.title
    }

    var game: CloudGame {
        session.game
    }

    var selectedCodecLabel: String {
        selectedCodec.rawValue.uppercased()
    }

    var profileLabel: String {
        "\(streamProfile.resolutionString) @ \(streamProfile.fps) fps"
    }

    var sessionColorLabel: String {
        "\(StreamSettingsResolver.colorQuality(for: settings).label) \(settings.hdrEnabled ? "HDR" : "SDR")"
    }

    var streamQualitySummary: String {
        "\(selectedCodecLabel) · up to \(streamProfile.maxBitrateKbps / 1_000) Mbps · \(profileLabel)"
    }

    // MARK: - In-stream quality
    //
    // GeForce NOW fixes resolution, frame rate and colour when it allocates the session. The
    // bitrate range and the codec are negotiated again on every connection, so they can change
    // by rebuilding the local transport — the same path a stalled stream already recovers through.

    var usesNativeReceiver: Bool {
        nativeNVST != nil || session.usesNativeTransport(settings: settings)
    }

    var connectionLabel: String { usesNativeReceiver ? "Native NVST" : "WebRTC" }

    var serverLabel: String {
        let zone = session.zone.trimmingCharacters(in: .whitespacesAndNewlines)
        return zone.isEmpty ? "—" : zone
    }

    var liveStreamQualityAvailable: Bool {
        !stopped && (!usesNativeReceiver || onReopen != nil)
    }

    /// "Auto" or a codec name, as stored in `AppSettings.preferredCodec`.
    var liveCodecPreference: String {
        NativeStreamVideoCodec.normalized(liveSettings.preferredCodec)?.rawValue ?? "Auto"
    }

    /// The session's colour format was fixed at allocation: H.264 cannot carry a 10-bit one, and
    /// the native receiver's 4:4:4 mode exists only for H.265.
    var liveCodecChoices: [String] {
        let colour = StreamSettingsResolver.colorQuality(for: settings)
        if colour == .tenBit444 { return ["H265"] }
        let tenBit = settings.hdrEnabled || colour.bitDepth == 10
        let native = usesNativeReceiver
        let codecs = NativeStreamVideoCodec.allCases.filter { codec in
            guard let capability = codecReport.capability(for: codec), !(tenBit && codec == .h264) else { return false }
            return native ? capability.videoToolboxHardwareDecode : capability.launchSafe
        }
        return ["Auto"] + codecs.map(\.rawValue)
    }

    /// The ceiling a bitrate setting resolves to for this session; 0 means automatic.
    func liveBitrateMbps(for preset: Int) -> Int {
        var quality = settings
        quality.maxBitrateMbps = StreamSettingsResolver.normalizedBitratePreset(preset)
        return Self.effectiveProfile(for: session, settings: quality, membershipTier: membershipTier).maxBitrateKbps / 1_000
    }

    /// The mid-session resolution request needs the native receiver's reopen, which re-claims the seat.
    var liveResolutionChangeAvailable: Bool {
        usesNativeReceiver && onReopen != nil && onVideoRequest != nil && !stopped
    }

    var liveStreamResolution: String { streamProfile.resolutionString }
    var liveStreamFPS: Int { streamProfile.fps }

    /// The sizes this plan allows in the session's aspect ratio, plus the one being streamed.
    var liveResolutionChoices: [String] {
        var choices = StreamSettingsResolver.choices(forAspectRatio: liveSettings.preferredAspectRatio)
            .filter { StreamSettingsResolver.isResolutionAvailable($0, membershipTier: membershipTier) }
            .map(\.value)
        if !choices.contains(liveStreamResolution) { choices.append(liveStreamResolution) }
        return choices
    }

    var liveFPSChoices: [Int] {
        StreamSettingsResolver.plan(for: membershipTier) >= .ultimate ? [30, 60, 120] : [30, 60]
    }

    func applyLiveResolution(_ resolution: String, fps: Int) {
        guard liveResolutionChangeAvailable, liveResolutionChoices.contains(resolution), liveFPSChoices.contains(fps) else { return }
        guard resolution != liveStreamResolution || fps != liveStreamFPS else { return }
        onVideoRequest?(resolution, fps)
        log("In-stream resolution request through reopen resolution=\(resolution) fps=\(fps) from=\(profileLabel)")
        updateStatus("Requesting \(resolution) at \(fps) FPS", detail: "Reopening the stream on this session")
        onReopen?()
    }

    func applyLiveStreamQuality(maxBitrateMbps: Int, codec: String) {
        guard liveStreamQualityAvailable, liveCodecChoices.contains(codec) else { return }
        let native = usesNativeReceiver
        guard native || mediaTransportConnected else { return }
        let bitrate = StreamSettingsResolver.normalizedBitratePreset(maxBitrateMbps)
        guard bitrate != liveSettings.maxBitrateMbps || codec != liveCodecPreference else { return }
        updateLiveSettings {
            $0.maxBitrateMbps = bitrate
            $0.preferredCodec = codec
            $0.streamPreset = .custom
        }
        if native {
            // The saved settings now carry the change; the reopened stream negotiates with them.
            log("In-stream quality change through reopen codec=\(codec) bitratePreset=\(bitrate)")
            updateStatus("Applying stream quality", detail: "Reopening the stream on this session")
            onReopen?()
            return
        }
        streamProfile = StreamVideoProfile(
            width: streamProfile.width,
            height: streamProfile.height,
            fps: streamProfile.fps,
            maxBitrateKbps: liveBitrateMbps(for: bitrate) * 1_000
        )
        selectedCodec = codecReport.launchSafeCodec(preferred: codec)
        log(
            "In-stream quality change codec=\(selectedCodec.rawValue) "
                + "bitrate=\(streamProfile.maxBitrateKbps) resolution=\(streamProfile.resolutionString) fps=\(streamProfile.fps)"
        )
        updateStatus(
            "Applying stream quality",
            detail: "Reconnecting with \(selectedCodecLabel) at up to \(streamProfile.maxBitrateKbps / 1_000) Mbps"
        )
        closeLocalTransportForRetry()
        workQueue.asyncAfter(deadline: .now() + 0.18) { [weak self] in
            Task { @MainActor in
                guard let self, !self.stopped else { return }
                self.connectSignaling()
            }
        }
    }

    var shouldShowVirtualController: Bool {
        streamerPreferences.touchControllerVisible &&
            (!physicalControllerConnected || showTouchControlsWithPhysicalController || touchLayoutEditing)
    }

    var shouldShowTouchControlsVisibilityButton: Bool {
        guard !touchLayoutEditing else { return false }
        return (shouldShowVirtualController && liveSettings.touch.controllerPreset == .standard)
            || (touchControlsRestoreAvailable && !streamerPreferences.touchControllerVisible)
    }

    var virtualControllerInputEnabled: Bool {
        latestScenePhase == .active && streamerPreferences.touchControllerVisible &&
            (!physicalControllerConnected || showTouchControlsWithPhysicalController) &&
            !touchLayoutEditing
    }

    /// Whether this session sends real fingers to the host rather than a synthetic cursor.
    ///
    /// The catalog's `TOUCHSCREEN` capability decides it under `.automatic`; asking for the
    /// on-screen controller overrides it, because the two need exclusive ownership of the same
    /// fingers. Mirrors `nativeTouchActive` in `OpenNowStreamSurface.kt`.
    fileprivate var nativeTouchActive: Bool {
        // A session created without `appLaunchMode: touchFriendly` has no digitizer and never will,
        // so sending contacts into it would be silence with no explanation. Sessions from before
        // this was recorded report `nil` and keep trusting the setting.
        guard session.touchProvisioned != false, streamInputMode == .nativeTouch else { return false }
        return NativeTouchSupport.shouldUseNativeTouchForStream(
            mode: liveSettings.touch.nativeTouchMode,
            game: session.game,
            preferVirtualController: streamerPreferences.touchControllerVisible
        )
    }

    fileprivate var nativeTouchCaptureEnabled: Bool {
        nativeTouchActive &&
            !controlsPanelVisible &&
            presentedGuidanceSheet == nil
    }

    /// The trackpad below the fold works beside touches on the picture, whichever kind they are.
    fileprivate var foldTrackpadEnabled: Bool { fingerMouseCaptureEnabled || nativeTouchCaptureEnabled }

    var fingerMouseCaptureEnabled: Bool {
        fingerMouseEnabled &&
            !nativeTouchActive &&
            !controlsPanelVisible &&
            presentedGuidanceSheet == nil
    }

    /// What the touch surface needs to map a finger onto the picture. Read at touch time rather
    /// than published, because the zoom transform changes once per frame during a pinch and
    /// nothing in the view hierarchy should re-render for it.
    fileprivate func currentTouchGeometry() -> NativeStreamTouchGeometry {
        let decoded = renderedVideoSize
        let streamSize = decoded.width > 0 && decoded.height > 0
            ? decoded
            : CGSize(width: streamProfile.width, height: streamProfile.height)
        return NativeStreamTouchGeometry(
            streamSize: streamSize,
            stretchToFill: streamerPreferences.stretchStreamToFill,
            zoomScale: streamZoomScale,
            zoomOffset: streamZoomOffset,
            scrollScale: CGFloat(liveSettings.touch.nativeTouchScrollScale),
            jitterThreshold: CGFloat(liveSettings.touch.nativeTouchJitterThreshold)
        )
    }

    func toggleControlsPanel() {
        if controlsPanelVisible {
            finishControlsPanel()
        } else {
            setControlsPanelVisible(true)
        }
    }

    func setControlsPanelVisible(_ visible: Bool) {
        withAnimation(.easeInOut(duration: 0.18)) {
            controlsPanelVisible = visible
        }
        if !visible {
            scheduleGuidancePresentation()
        }
    }

    func dismissControlsPanelFromBackdrop() {
        guard !tutorialDoneCalloutVisible else { return }
        setControlsPanelVisible(false)
    }

    func finishControlsPanel() {
        let completesTutorial = tutorialDoneCalloutVisible
        withAnimation(.easeInOut(duration: 0.18)) {
            controlsPanelVisible = false
        }
        if completesTutorial {
            completeStreamTutorial()
        } else {
            scheduleGuidancePresentation()
        }
    }

    func beginStreamTutorialControlsStep() {
        presentedGuidanceSheet = nil
        tutorialDoneCalloutVisible = true
        setControlsPanelVisible(true)
    }

    func skipStreamTutorial() {
        withAnimation(.easeInOut(duration: 0.18)) {
            controlsPanelVisible = false
        }
        completeStreamTutorial()
    }

    func resolveControllerTouchPrompt(showTouchControls: Bool, doNotShowAgain: Bool) {
        controllerTouchPromptHandledThisSession = true
        showTouchControlsWithPhysicalController = showTouchControls
        presentedGuidanceSheet = nil
        updateVirtualControllerAvailability()
        if doNotShowAgain && !controllerTouchPromptDismissed {
            controllerTouchPromptDismissed = true
            onControllerTouchPromptDismissed()
        }
    }

    func setStatsOverlayVisible(_ visible: Bool) {
        showStatsOverlay = visible
        onStatsOverlayChange(visible)
    }

    func cycleStatsStyle() {
        let next: StreamStatsStyle = statsDisplayStyle == .compact ? .detailed : .compact
        statsDisplayStyle = next
        var preferences = streamerPreferences
        preferences.statsStyle = next
        setStreamerPreferences(preferences)
    }

    func setStatsStyle(_ style: StreamStatsStyle) {
        guard statsDisplayStyle != style else { return }
        statsDisplayStyle = style
        var preferences = streamerPreferences
        preferences.statsStyle = style
        setStreamerPreferences(preferences)
    }

    func setStatsPosition(_ position: StreamStatsPosition) {
        guard streamerPreferences.statsPosition != position else { return }
        var preferences = streamerPreferences
        preferences.statsPosition = position
        setStreamerPreferences(preferences)
    }

    func toggleStatsPosition() {
        var preferences = streamerPreferences
        let order = StreamStatsPosition.allCases
        let index = order.firstIndex(of: preferences.statsPosition) ?? 0
        preferences.statsPosition = order[(index + 1) % order.count]
        setStreamerPreferences(preferences)
    }

    func bugReportPreflightDeck() -> BugReportPreflightDeck { onBuildBugReportDeck() }

    func submitBugReport(
        _ draft: BugReportDraft,
        deck: BugReportPreflightDeck
    ) async -> Result<String, Error> {
        await onSubmitBugReport(draft, deck)
    }

    /// What the touch-routing settings actually add up to right now. The three inputs that
    /// produce it are not individually readable as an outcome, so the panel shows this instead.
    var resolvedTouchModeLabel: String {
        if nativeTouchActive {
            if StreamSettingsResolver.requiresDesktopColorProvisioning(for: liveSettings),
               liveSettings.experimentalDesktop444TouchEnabled {
                return "Native Touch · experimental 4:4:4"
            }
            return ResolvedTouchMode.nativeTouch.label
        }
        // Turning touch on inside a session the host provisioned without a digitizer cannot take
        // effect, and the picker above gives no hint of that. Say so rather than quietly reporting
        // whatever the fallback happens to be.
        if session.touchProvisioned == false,
           NativeTouchSupport.shouldUseNativeTouchForStream(
            mode: liveSettings.touch.nativeTouchMode,
            game: session.game,
            preferVirtualController: streamerPreferences.touchControllerVisible
           ) {
            return ResolvedTouchMode.nativeTouchUnavailable.label
        }
        // The resolved state, not the stored preference: with the controller wanted but suppressed
        // by a connected gamepad, the fingers are still driving the cursor.
        if shouldShowVirtualController {
            return ResolvedTouchMode.virtualGamepad.label
        }
        if fingerMouseEnabled {
            return ResolvedTouchMode.trackpadCursor(directClick: liveSettings.touch.mouseDirectClick).label
        }
        return ResolvedTouchMode.inert.label
    }

    /// Single channel for the settings the control panel edits that are not part of
    /// `StreamerPreferences`. Keeps the panel from needing one callback per control.
    func updateLiveSettings(_ transform: (inout AppSettings) -> Void) {
        var next = liveSettings
        transform(&next)
        next.normalizeStreamDefaults()
        guard next != liveSettings else { return }
        liveSettings = next
        statsMetrics = next.streamStatsMetrics
        renderer?.setVideoEffects(upscaling: next.metalFXUpscalingEnabled, metal4: next.metal4Enabled)
        renderer?.setEvenFramePacing(next.evenFramePacing)
        inputBridge.configureUserPreferences(
            mouseSensitivity: next.mouseSensitivity,
            mouseAcceleration: next.mouseAcceleration,
            phoneRumbleFallback: phoneRumbleFallbackEnabled,
            physicalControllerPassthrough: streamerPreferences.physicalControllerPassthrough,
            controllerMouseEmulation: next.controllerMouseEmulation,
            mouseScrollSensitivity: next.mouseScrollSensitivity,
            controllerRumbleStrength: next.controllerRumbleStrength
        )
        inputBridge.setControllerShortcuts(next.controllerShortcuts)
        inputBridge.configureSteamController(
            enabled: next.steamControllerEnabled, config: next.steamControllerConfig(forGame: session.game.title),
            tuning: next.steamControllerTuning)
        if mediaTransportConnected, (antiAfkTimer != nil) != next.showAntiAfkIndicator {
            setAntiAfkEnabled(next.showAntiAfkIndicator)
        }
        onSettingsChange(next)
    }

    func setStretchStreamToFill(_ enabled: Bool) {
        resetStreamZoom()
        var preferences = streamerPreferences
        preferences.stretchStreamToFill = enabled
        setStreamerPreferences(preferences)
        renderer?.setStretchStreamToFill(enabled)
    }

    func setStreamSharpeningEnabled(_ enabled: Bool) {
        guard streamSharpeningEnabled != enabled else { return }
        streamSharpeningEnabled = enabled
        renderer?.setStreamSharpening(enabled: enabled, amount: streamSharpeningAmount)
        onStreamSharpeningChange(enabled, streamSharpeningAmount)
    }

    func setStreamSharpeningAmount(_ amount: Double) {
        let normalized = min(max(amount, 0), 1)
        guard streamSharpeningAmount != normalized else { return }
        streamSharpeningAmount = normalized
        renderer?.setStreamSharpening(enabled: streamSharpeningEnabled, amount: normalized)
        onStreamSharpeningChange(streamSharpeningEnabled, normalized)
    }

    func setFingerMouseEnabled(_ enabled: Bool) {
        guard fingerMouseEnabled != enabled else { return }
        fingerMouseEnabled = enabled
        onFingerMouseEnabledChange(enabled)
    }

    func setPhoneRumbleFallback(_ enabled: Bool) {
        guard phoneRumbleFallbackEnabled != enabled else { return }
        phoneRumbleFallbackEnabled = enabled
        inputBridge.setPhoneRumbleFallback(enabled)
        onPhoneRumbleFallbackChange(enabled)
    }

    fileprivate func applyFingerMouseZoom(_ scaleChange: CGFloat, _ pan: CGSize) {
        guard fingerMouseCaptureEnabled, !shouldShowVirtualController else { return }
        let normalizedScaleChange = min(max(scaleChange, 0.82), 1.22)
        let nextScale = min(max(streamZoomScale * normalizedScaleChange, 1), 3)
        streamZoomScale = nextScale
        if nextScale <= 1.001 {
            streamZoomOffset = .zero
        } else {
            let proposedOffset = CGSize(
                width: streamZoomOffset.width + pan.width,
                height: streamZoomOffset.height + pan.height
            )
            streamZoomOffset = clampedStreamZoomOffset(proposedOffset, scale: nextScale)
        }
        renderer?.setViewportTransform(scale: streamZoomScale, offset: streamZoomOffset)
    }

    private func clampedStreamZoomOffset(_ offset: CGSize, scale: CGFloat) -> CGSize {
        guard scale > 1.001, viewportSize.width > 0, viewportSize.height > 0 else {
            return .zero
        }
        let maximumX = viewportSize.width * (scale - 1) / 2
        let maximumY = viewportSize.height * (scale - 1) / 2
        return CGSize(
            width: min(max(offset.width, -maximumX), maximumX),
            height: min(max(offset.height, -maximumY), maximumY)
        )
    }

    private func resetStreamZoom() {
        guard streamZoomScale != 1 || streamZoomOffset != .zero else { return }
        streamZoomScale = 1
        streamZoomOffset = .zero
        renderer?.setViewportTransform(scale: 1, offset: .zero)
    }

    private func updateRenderedVideoSize(_ size: CGSize) {
        guard size.width > 0, size.height > 0 else { return }
        if renderedVideoSize.width > 0, renderedVideoSize.height > 0 {
            let previousAspectRatio = renderedVideoSize.width / renderedVideoSize.height
            let nextAspectRatio = size.width / size.height
            let relativeDifference = abs(previousAspectRatio - nextAspectRatio) / max(previousAspectRatio, 0.001)
            if relativeDifference > 0.01 {
                resetStreamZoom()
            }
        }
        renderedVideoSize = size
    }

    func setAudioEnabled(_ enabled: Bool) {
        var preferences = streamerPreferences
        preferences.audioMuted = !enabled
        setStreamerPreferences(preferences)
        applyLiveAudioPreference()
    }

    func setStatsClockVisible(_ visible: Bool) {
        var preferences = streamerPreferences
        preferences.showStatsClock = visible
        setStreamerPreferences(preferences)
        refreshDeviceStatus()
    }

    func setStatsBatteryVisible(_ visible: Bool) {
        var preferences = streamerPreferences
        preferences.showStatsBattery = visible
        setStreamerPreferences(preferences)
        refreshDeviceStatus()
    }

    func setStatsNetworkVisible(_ visible: Bool) {
        var preferences = streamerPreferences
        preferences.showStatsCellular = visible
        setStreamerPreferences(preferences)
    }

    func setTouchControllerVisible(_ visible: Bool) {
        if visible {
            touchControlsRestoreAvailable = false
        } else {
            if streamerPreferences.touchControllerVisible { touchControlsRestoreAvailable = true }
            touchLayoutEditing = false
        }
        var preferences = streamerPreferences
        preferences.touchControllerVisible = visible
        setStreamerPreferences(preferences)
        updateVirtualControllerAvailability()
        if visible {
            scheduleGuidancePresentation()
        }
    }

    func setPhysicalControllerPassthrough(_ enabled: Bool) {
        var preferences = streamerPreferences
        preferences.physicalControllerPassthrough = enabled
        setStreamerPreferences(preferences)
        inputBridge.setPhysicalControllerPassthrough(enabled)
    }

    func setTouchLayoutScale(_ value: Double) {
        updateTouchLayout { $0.scale = min(max(value, 0.6), 1.4) }
    }

    func setTouchButtonScale(_ value: Double) {
        updateTouchLayout { $0.buttonScale = min(max(value, 0.65), 1.5) }
    }

    func setTouchStickScale(_ value: Double) {
        updateTouchLayout { $0.stickScale = min(max(value, 0.65), 1.5) }
    }

    func setTouchOpacity(_ value: Double) {
        updateTouchLayout { $0.opacity = min(max(value, 0.15), 1.0) }
    }

    func beginTouchLayoutEditing() {
        if !streamerPreferences.touchControllerVisible {
            var preferences = streamerPreferences
            preferences.touchControllerVisible = true
            setStreamerPreferences(preferences)
        }
        touchLayoutEditing = true
        controlsPanelVisible = false
        updateVirtualControllerAvailability()
    }

    fileprivate func endTouchLayoutEditing() {
        touchLayoutEditing = false
        updateVirtualControllerAvailability()
    }

    fileprivate func resetTouchLayout() {
        touchLayout = TouchControlLayout.preset(for: touchLayoutProfile)
        onTouchLayoutChange(touchLayoutProfile, touchLayout)
    }

    fileprivate func setTouchLayoutPosition(
        _ group: String,
        _ point: TouchControlPoint
    ) {
        let normalized = TouchControlPoint(
            x: min(max(point.x, 0), 1),
            y: min(max(point.y, 0), 1)
        )
        updateTouchLayout { layout in
            switch group {
            case "topLeft": layout.topLeft = normalized
            case "topCenter": layout.topCenter = normalized
            case "topRight": layout.topRight = normalized
            case "leftStick": layout.leftStick = normalized
            case "rightCluster": layout.rightCluster = normalized
            case "bottomCenter": layout.bottomCenter = normalized
            default: layout.independentPositions[group] = normalized
            }
        }
    }

    fileprivate func sendVirtualKey(_ key: NativeStreamVirtualKey) {
        let mapping = key.mapping
        inputBridge.sendKey(mapping: mapping, pressed: true, modifiers: 0)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.045) { [weak self] in
            self?.inputBridge.sendKey(mapping: mapping, pressed: false, modifiers: 0)
        }
    }

    /// Repeats in the game what the iOS keyboard did to its field.
    func typeFromKeyboard(deleted: Int, inserted: String) {
        noteUserInput()
        let actions = NativeStreamLiveKeyboard.actions(deleted: deleted, inserted: inserted,
                                                       modifiers: keyboardModifiers.union(inputBridge.heldModifiers),
                                                       layout: settings.keyboardLayout)
        for action in actions {
            switch action {
            case .key(let key, let modifiers): inputBridge.pressKey(virtualKey: key, modifiers: modifiers)
            case .text(let text): inputBridge.sendUnicodeText(text)
            }
        }
        if !keyboardModifiers.isEmpty { keyboardModifiers = [] }
    }

    func pressKeyboardKey(_ virtualKey: UInt16) {
        noteUserInput()
        inputBridge.pressKey(virtualKey: virtualKey, modifiers: keyboardModifiers)
        if !keyboardModifiers.isEmpty { keyboardModifiers = [] }
    }

    /// A key on the key bar, down for as long as it is touched.
    func holdKeyboardKey(_ virtualKey: UInt16, down: Bool) {
        noteUserInput()
        guard down else { return inputBridge.releaseKey(virtualKey: virtualKey) }
        // Tapped modifiers wait for a key that is not one itself, as in ctrl+shift+W.
        if NativeStreamKeyModifier.allCases.contains(where: { $0.virtualKey == virtualKey }) {
            return inputBridge.holdKey(virtualKey: virtualKey)
        }
        inputBridge.holdKey(virtualKey: virtualKey, modifiers: keyboardModifiers)
        if !keyboardModifiers.isEmpty { keyboardModifiers = [] }
    }

    func toggleKeyboardModifier(_ modifier: NativeStreamKeyModifier) {
        keyboardModifiers.formSymmetricDifference([modifier])
    }

    /// The keyboard now covers `overlap` points of the bottom of the stream.
    func updateKeyboardOverlap(_ height: CGFloat, container: CGSize) {
        keyboardOverlap = (height, container)
        // Half open, the picture is above the fold and the keyboard below it.
        let overlap = fold == nil ? height : 0
        let geometry = currentTouchGeometry()
        var pictureHeight = container.height
        if !geometry.stretchToFill, geometry.zoomScale <= 1.001, geometry.streamSize.width > 0 {
            pictureHeight = min(pictureHeight, container.width * geometry.streamSize.height / geometry.streamSize.width)
        }
        let top = (container.height - pictureHeight) / 2
        let picture = top...(top + pictureHeight)
        keyboardCoversPicture = overlap > 0 && pictureHeight > container.height - overlap
        keyboardVisibleHeight = container.height - overlap
        keyboardHiddenHeight = max(0, picture.upperBound - keyboardVisibleHeight)
        keyboardLift = NativeStreamLiveKeyboard.pictureLift(
            containerHeight: container.height, picture: picture, keyboardOverlap: overlap,
            focusY: lastPointedY.map { $0 * container.height })
    }

    /// Shows the next part of a picture that does not fit above the keyboard.
    func toggleKeyboardPicturePosition() {
        keyboardLift = NativeStreamLiveKeyboard.nextLift(after: keyboardLift, covered: keyboardHiddenHeight,
                                                         visible: keyboardVisibleHeight)
    }

    var keyboardClearNeedsConfirmation: Bool { !liveSettings.streamKeyboardClearConfirmationDisabled }

    func clearStreamText(disableFutureConfirmation: Bool = false) {
        inputBridge.clearRemoteText()
        if disableFutureConfirmation, !liveSettings.streamKeyboardClearConfirmationDisabled {
            liveSettings.streamKeyboardClearConfirmationDisabled = true
            onSettingsChange(liveSettings)
        }
        log("Cleared focused stream text field")
    }

    private func setStreamerPreferences(_ preferences: StreamerPreferences) {
        streamerPreferences = preferences
        onStreamerPreferencesChange(preferences)
    }

    private func refreshDeviceStatus() {
        var current = NativeStreamDeviceStatus.current(networkTransport: deviceStatus.networkTransport)
        if var record = historyRecord, record.endedAt == nil {
            record.updatedAt = Date()
            record.battery.record(percent: current.batteryPercent,
                charging: current.batteryState == .charging || current.batteryState == .full)
            historyRecord = record
            current.sessionBattery = record.battery
            sessionHistory?.update(record)
        } else if let historyRecord {
            current.sessionBattery = historyRecord.battery
        }
        deviceStatus = current
    }

    private func startNetworkMonitoring() {
        guard !networkMonitorStarted else { return }
        networkMonitorStarted = true
        networkMonitor.pathUpdateHandler = { [weak self] path in
            let transport = NativeStreamNetworkTransport(path: path)
            let satisfied = path.status == .satisfied
            let address = satisfied ? NativeStreamNetworkWatch.address(for: path) : nil
            Task { @MainActor [weak self] in
                guard let self, !self.stopped else { return }
                self.handleNetworkPath(satisfied: satisfied, address: address)
                var updatedStatus = self.deviceStatus
                guard updatedStatus.networkTransport != transport else { return }
                updatedStatus.networkTransport = transport
                self.deviceStatus = updatedStatus
            }
        }
        networkMonitor.start(queue: networkMonitorQueue)
    }

    func handleNetworkPath(satisfied: Bool, address: String?) {
        let addressChanged = networkWatch.observe(satisfied: satisfied, address: address)
        guard satisfied else { return }
        if nativeReconnectPending {
            reconnectNativeStreamIfReady()
        } else if addressChanged, usesNativeReceiver {
            // Waiting for the video to time out would leave a frozen picture for 20 seconds.
            handleNativeStreamFailure(reason: "The network changed")
        }
    }

    private func stopNetworkMonitoring() {
        guard networkMonitorStarted else { return }
        networkMonitor.pathUpdateHandler = nil
        networkMonitor.cancel()
    }

    private func updateVirtualControllerAvailability() {
        inputBridge.setVirtualControllerEnabled(virtualControllerInputEnabled)
    }

    private func handlePhysicalControllerAvailabilityChanged(_ connected: Bool) {
        physicalControllerConnected = connected
        if !connected, presentedGuidanceSheet == .controllerTouchPrompt {
            presentedGuidanceSheet = nil
        }
        updateVirtualControllerAvailability()
        if connected {
            scheduleGuidancePresentation()
        }
    }

    private func handlePhysicalKeyboardMouseAvailabilityChanged(_ connected: Bool) {
        guard connected != physicalKeyboardMouseConnected else { return }
        physicalKeyboardMouseConnected = connected
        inputModePrompt = nil
        switch (streamInputMode, connected, session.touchProvisioned == true) {
        case (.nativeTouch, true, _):
            pendingInputModePrompt = .switchToKeyboardMouse
        case (.keyboardMouse, false, true):
            pendingInputModePrompt = .switchToNativeTouch
        default:
            pendingInputModePrompt = nil
        }
        presentPendingInputModePromptIfPossible()
    }

    fileprivate func presentPendingInputModePromptIfPossible() {
        guard inputModePrompt == nil,
              !controlsPanelVisible,
              presentedGuidanceSheet == nil,
              let pendingInputModePrompt else { return }
        self.pendingInputModePrompt = nil
        inputModePrompt = pendingInputModePrompt
    }

    fileprivate func acceptInputModePrompt(_ prompt: NativeStreamInputModePrompt) {
        streamInputMode = prompt == .switchToKeyboardMouse ? .keyboardMouse : .nativeTouch
        inputModePrompt = nil
        log("Stream input mode switched to \(streamInputMode == .nativeTouch ? "native touch" : "keyboard and mouse")")
    }

    fileprivate func dismissInputModePrompt() {
        inputModePrompt = nil
    }

    private func completeStreamTutorial() {
        presentedGuidanceSheet = nil
        tutorialDoneCalloutVisible = false
        if !streamTutorialCompleted {
            streamTutorialCompleted = true
            onStreamTutorialCompleted()
        }
        scheduleGuidancePresentation()
    }

    private func scheduleGuidancePresentation(delayNanoseconds: UInt64 = 350_000_000) {
        guidancePresentationTask?.cancel()
        guard videoActive else { return }
        guidancePresentationTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: delayNanoseconds)
            guard !Task.isCancelled, let self else { return }
            self.presentNextGuidanceIfNeeded()
        }
    }

    private func presentNextGuidanceIfNeeded() {
        guard videoActive,
              latestScenePhase == .active,
              presentedGuidanceSheet == nil,
              !controlsPanelVisible,
              !touchLayoutEditing else {
            return
        }
        if !streamTutorialCompleted {
            presentedGuidanceSheet = .streamTutorial
            return
        }
        guard physicalControllerConnected,
              streamerPreferences.touchControllerVisible,
              !controllerTouchPromptDismissed,
              !controllerTouchPromptHandledThisSession else {
            return
        }
        presentedGuidanceSheet = .controllerTouchPrompt
    }

    private func updateTouchLayout(_ update: (inout TouchControlLayout) -> Void) {
        var next = touchLayout
        update(&next)
        touchLayout = next
        onTouchLayoutChange(touchLayoutProfile, next)
    }

    fileprivate func attachRenderer(_ renderer: NativeStreamRenderView) {
        if self.renderer !== renderer {
            self.renderer?.metalDelegate = nil
            renderer.metalDelegate = self
            renderer.setStretchStreamToFill(streamerPreferences.stretchStreamToFill)
            renderer.setStreamSharpening(enabled: streamSharpeningEnabled, amount: streamSharpeningAmount)
            renderer.setViewportTransform(scale: streamZoomScale, offset: streamZoomOffset)
            videoSink.attach(renderView: renderer)
        }
        self.renderer = renderer
        renderer.setStreamFrameRate(streamProfile.fps)
        renderer.setVideoCodec(selectedCodec)
        renderer.setStretchStreamToFill(streamerPreferences.stretchStreamToFill)
        renderer.setStreamSharpening(enabled: streamSharpeningEnabled, amount: streamSharpeningAmount)
        renderer.setViewportTransform(scale: streamZoomScale, offset: streamZoomOffset)
        renderer.setVideoEffects(upscaling: liveSettings.metalFXUpscalingEnabled, metal4: liveSettings.metal4Enabled)
        renderer.setEvenFramePacing(liveSettings.evenFramePacing)
        attachCurrentVideoSinkIfNeeded()
    }

    /// Leave stream: stops the local stream; the cloud session keeps running.
    func close() {
        stop()
        onClose()
    }

    /// End session, after its confirmation: stops the local stream, then ends the cloud session.
    func endSession() {
        stop()
        if let onEndSession { onEndSession() } else { onClose() }
    }

    func retry() {
        stop()
        onRetry?()
    }

    func stop() {
        guard !stopped else { return }
        refreshDeviceStatus()
        if var record = historyRecord {
            record.endedAt = record.updatedAt
            historyRecord = record
            sessionHistory?.update(record, force: true)
        }
        if let batteryMonitoringWasEnabled {
            UIDevice.current.isBatteryMonitoringEnabled = batteryMonitoringWasEnabled
            self.batteryMonitoringWasEnabled = nil
        }
        stopped = true
        appStateObservers.forEach(NotificationCenter.default.removeObserver)
        appStateObservers = []
        StreamConnectionDiagnostics.shared.update(connectionDiagnosticID) { $0.stage = "local_stop" }
        nativeNVSTStart?.cancel(); nativeNVSTStart = nil
        let heldKeys = releaseHeldKeys()
        let nativeTransport = nativeNVST; nativeNVST = nil
        Task {
            for release in heldKeys {
                _ = await nativeTransport?.send(release, enqueuedAt: ProcessInfo.processInfo.systemUptime)
            }
            await nativeTransport?.close()
        }
        guidancePresentationTask?.cancel()
        guidancePresentationTask = nil
        sessionWarningDismissTask?.cancel()
        sessionWarningDismissTask = nil
        sessionWarningText = nil
        presentedGuidanceSheet = nil
        setAntiAfkEnabled(false)
        modeNoticeDismissTask?.cancel()
        modeNoticeDismissTask = nil
        modeChangeNotice = nil
        stopNetworkMonitoring()
        inputBridge.detach()
        setIdleTimerDisabled(false)
        stopAudioSessionObservation()
        audioSessionRecoveryTask?.cancel()
        audioSessionRecoveryTask = nil
        audioTrack?.isEnabled = false
        audioTrack = nil
        teardownStreamAudioPlayback()
        offerTimeoutWorkItem?.cancel()
        offerTimeoutWorkItem = nil
        iceDisconnectWorkItem?.cancel()
        iceDisconnectWorkItem = nil
        mediaTransportConnected = false
        mediaLivenessWatchdog.reset()
        packetLossRecoveryGate.reset()
        signalingHeartbeat?.cancel()
        signalingHeartbeat = nil
        statsTimer?.cancel()
        statsTimer = nil
        webSocket?.cancel(with: .goingAway, reason: nil)
        webSocket = nil
        signalingSession?.invalidateAndCancel()
        signalingSession = nil
        reliableInputChannel?.delegate = nil
        partiallyReliableInputChannel?.delegate = nil
        controlChannel?.delegate = nil
        reliableInputChannel?.close()
        partiallyReliableInputChannel?.close()
        controlChannel?.close()
        reliableInputChannel = nil
        partiallyReliableInputChannel = nil
        controlChannel = nil
        if let videoTrack, videoSinkAttached {
            videoTrack.remove(videoSink)
        }
        videoSink.detach()
        renderer?.metalDelegate = nil
        videoTrack = nil
        videoSinkAttached = false
        peerConnection?.delegate = nil
        peerConnection?.close()
        peerConnection = nil
        factory = nil
        mutedAudioDevice = nil
        playbackAudioDevice = nil
        answerSent = false
        queuedLocalIceCandidates.removeAll(keepingCapacity: true)
        remoteIceCandidates = NativeStreamRemoteIceBuffer()
    }

    /// Rebuilds only the local signaling/decoder transport. The CloudMatch allocation, selected
    /// codec, resolution, frame rate, bitrate, input attachment, and visible stream surface all
    /// remain owned by this coordinator. In particular this never ends or requeues the session.
    @discardableResult
    private func requestSelectedVideoProfileRetry(_ reason: String) -> Bool {
        guard !stopped, !selectedProfileRetryApplied else { return false }
        selectedProfileRetryApplied = true
        let hadStableMedia = transportWasStable
        onSelectedVideoProfileRetry(reason)
        log(
            "Selected profile transport retry codec=\(selectedCodec.rawValue) "
                + "resolution=\(streamProfile.resolutionString) fps=\(streamProfile.fps) "
                + "bitrate=\(streamProfile.maxBitrateKbps) reason=\(reason)"
        )
        updateStatus("Reconnecting", detail: "Retrying your selected stream settings")
        closeLocalTransportForRetry()

        let settleDelay: TimeInterval = hadStableMedia && selectedCodec != .h264 ? 0.18 : 0
        workQueue.asyncAfter(deadline: .now() + settleDelay) { [weak self] in
            Task { @MainActor in
                guard let self, !self.stopped else { return }
                self.connectSignaling()
            }
        }
        return true
    }

    /// Lets go of typed keys over the open WebRTC channel before it closes, as the game goes on
    /// without us. Returns the releases, for a native transport to send.
    @discardableResult
    private func releaseHeldKeys() -> [Data] {
        let releases = inputBridge.drainHeldKeys()
        for release in releases {
            _ = reliableInputChannel?.sendData(RTCDataBuffer(data: release, isBinary: true))
        }
        return releases
    }

    private func closeLocalTransportForRetry() {
        releaseHeldKeys()
        StreamConnectionDiagnostics.shared.update(connectionDiagnosticID) { $0.stage = "local_retry" }
        offerTimeoutWorkItem?.cancel()
        offerTimeoutWorkItem = nil
        iceDisconnectWorkItem?.cancel()
        iceDisconnectWorkItem = nil
        signalingHeartbeat?.cancel()
        signalingHeartbeat = nil
        statsTimer?.cancel()
        statsTimer = nil

        let closingWebSocket = webSocket
        webSocket = nil
        closingWebSocket?.cancel(with: .goingAway, reason: nil)
        let closingSignalingSession = signalingSession
        signalingSession = nil
        closingSignalingSession?.invalidateAndCancel()

        reliableInputChannel?.delegate = nil
        partiallyReliableInputChannel?.delegate = nil
        controlChannel?.delegate = nil
        reliableInputChannel?.close()
        partiallyReliableInputChannel?.close()
        controlChannel?.close()
        reliableInputChannel = nil
        partiallyReliableInputChannel = nil
        controlChannel = nil

        audioTrack?.isEnabled = false
        audioTrack = nil
        if let videoTrack, videoSinkAttached {
            videoTrack.remove(videoSink)
        }
        videoTrack = nil
        videoSinkAttached = false
        if let renderer {
            videoSink.attach(renderView: renderer)
        }

        let closingPeerConnection = peerConnection
        peerConnection = nil
        closingPeerConnection?.delegate = nil
        closingPeerConnection?.close()
        teardownStreamAudioPlayback()
        factory = nil
        mutedAudioDevice = nil
        playbackAudioDevice = nil

        peerId = 0
        remotePeerId = 1
        answerSent = false
        queuedLocalIceCandidates.removeAll(keepingCapacity: true)
        remoteIceCandidates = NativeStreamRemoteIceBuffer()
        mediaTransportConnected = false
        transportWasStable = false
        mediaLivenessWatchdog.reset()
        recoveryProgressTracker = NativeStreamRecoveryProgressTracker()
        packetLossRecoveryGate.reset()
        decoderRecoveryGate.reset()
        videoActive = false
        renderedFrameCount = 0
        receivedColorMode = "--"
        decodedWithoutRenderStartedAt = nil
        lastRenderKeyframeRequestAt = nil
        renderKeyframeAttempts = 0
        lastRenderedStatsProgressAt = nil
        lastPostStartKeyframeRequestAt = nil
        postStartKeyframeAttempts = 0
        lastStatsSampleAt = nil
        lastStatsFramesReceived = nil
        lastStatsFramesDecoded = nil
        lastStatsFramesRendered = nil
        lastAudioTotals = nil
        lastStatsBytesReceived = nil
        lastStatsTotalDecodeTime = nil
        lastStatsPacketsLost = nil
        lastStatsPacketsReceived = nil
        lastStatsReceiverCounters = NativeStreamReceiverCounters()
    }

    private func setVideoTrack(_ track: RTCVideoTrack) {
        if let videoTrack, videoTrack !== track {
            resetStreamZoom()
        }
        if let existingTrack = videoTrack, existingTrack !== track, videoSinkAttached {
            existingTrack.remove(videoSink)
            videoSinkAttached = false
        }
        videoTrack = track
        attachCurrentVideoSinkIfNeeded()
        updateStatus("Video track attached", detail: "Waiting for rendered frames")
    }

    private func setAudioTrack(_ track: RTCAudioTrack) {
        audioTrack = track
        // The remote track can arrive after the one-time startup configuration. Re-arming here
        // closes the first-session race where WebRTC creates its audio unit after iOS has already
        // accepted the app's playback category, but never starts playout for that first track.
        configureStreamAudioPlayback()
        track.isEnabled = shouldPlayAudio
        log("Native audio track attached enabled=\(track.isEnabled)")
    }

    private func attachCurrentVideoSinkIfNeeded() {
        guard !videoSinkAttached, let videoTrack, renderer != nil else { return }
        videoTrack.add(videoSink)
        videoSinkAttached = true
        log("Attached native Metal video sink")
    }

    private func connectSignaling() {
        guard !stopped else { return }
        guard let url = signalingURL() else {
            fail("Missing signaling endpoint")
            return
        }
        updateStatus("Connecting", detail: url.host ?? "signaling")
        let configuration = URLSessionConfiguration.default
        configuration.timeoutIntervalForRequest = 20
        configuration.timeoutIntervalForResource = 60
        let urlSession = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
        signalingSession = urlSession
        var request = URLRequest(url: url)
        request.timeoutInterval = 20
        request.setValue("x-nv-sessionid.\(session.id)", forHTTPHeaderField: "Sec-WebSocket-Protocol")
        request.setValue("https://play.geforcenow.com", forHTTPHeaderField: "Origin")
        request.setValue("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/131.0.0.0 Safari/537.36", forHTTPHeaderField: "User-Agent")
        if let host = url.host {
            let hostHeader = url.port.map { "\(host):\($0)" } ?? host
            request.setValue(hostHeader, forHTTPHeaderField: "Host")
        }
        let task = urlSession.webSocketTask(with: request)
        connectionDiagnosticID = StreamConnectionDiagnostics.shared.begin(endpoint: url.absoluteString)
        task.taskDescription = connectionDiagnosticID?.uuidString
        webSocket = task
        scheduleOfferTimeout()
        task.resume()
        receiveSignaling(from: task)
    }

    private func signalingURL() -> URL? {
        let rawBase = session.signalingUrl?.trimmingCharacters(in: .whitespacesAndNewlines)
        let fallbackHost = session.signalingServer?.trimmingCharacters(in: .whitespacesAndNewlines)
            ?? session.serverIp?.trimmingCharacters(in: .whitespacesAndNewlines)
            ?? ""
        let base: String
        if let rawBase, !rawBase.isEmpty {
            base = rawBase
        } else if !fallbackHost.isEmpty {
            let host = fallbackHost.contains(":") ? fallbackHost : "\(fallbackHost):443"
            base = "wss://\(host)/nvst/"
        } else {
            return nil
        }
        return SessionConnectionPolicy.signInURL(base: base, peerName: peerName, sessionID: session.id)
    }

    private func receiveSignaling(from task: URLSessionWebSocketTask) {
        task.receive { [weak self, weak task] result in
            guard let self else { return }
            Task { @MainActor in
                guard let task, !self.stopped, self.webSocket === task else { return }
                switch result {
                case .success(.string(let text)):
                    self.handleSignalingText(text)
                    self.receiveSignaling(from: task)
                case .success(.data(let data)):
                    if let text = String(data: data, encoding: .utf8) {
                        self.handleSignalingText(text)
                    }
                    self.receiveSignaling(from: task)
                case .failure(let error):
                    StreamConnectionDiagnostics.shared.failure(self.connectionDiagnosticID, error: error)
                    self.handleSignalingFailure("Signaling failed: \(error.localizedDescription)", task: task)
                @unknown default:
                    self.receiveSignaling(from: task)
                }
            }
        }
    }

    private func handleSignalingFailure(_ message: String, task: URLSessionWebSocketTask) {
        guard !stopped, webSocket === task else { return }
        let disposition = nativeStreamSignalingFailureDisposition(message)
        if nativeStreamShouldPreserveMediaAfterSignalingFailure(
            disposition,
            mediaConnected: mediaTransportConnected || peerConnection?.iceConnectionState == .checking
        ) {
            signalingHeartbeat?.cancel()
            signalingHeartbeat = nil
            webSocket = nil
            task.cancel(with: .goingAway, reason: nil)
            signalingSession?.invalidateAndCancel()
            signalingSession = nil
            log("Signaling ended while media remained connected; preserving the active stream")
            return
        }

        switch disposition {
        case .recoverSession, .sessionEnded:
            // The outer retry refreshes the provider's active-session record and claims its
            // current endpoint. It does not stop or replace the cloud allocation.
            fail(message)
        case .retryTransport, .retrySignaling:
            if !requestSelectedVideoProfileRetry(message) { fail(message) }
        }
    }

    private func handleSignalingText(_ text: String) {
        StreamConnectionDiagnostics.shared.update(connectionDiagnosticID) { $0.packets += 1 }
        guard let data = text.data(using: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            StreamConnectionDiagnostics.shared.update(connectionDiagnosticID) { $0.invalidPackets += 1 }
            log("Ignoring non-JSON signaling packet")
            return
        }

        if let info = object["peer_info"] as? [String: Any],
           let name = info["name"] as? String,
           name == peerName {
            peerId = SessionConnectionPolicy.integer(info["id"]) ?? peerId
        }

        if let ack = SessionConnectionPolicy.integer(object["ackid"]) {
            let sourceId = SessionConnectionPolicy.integer((object["peer_info"] as? [String: Any])?["id"])
            if sourceId != peerId {
                sendJSON(["ack": ack])
            }
        }

        if object["error"] != nil, !(object["error"] is NSNull) {
            StreamConnectionDiagnostics.shared.update(connectionDiagnosticID) { $0.lastFailure = "server_rejection" }
        }

        if object["hb"] != nil, !(object["hb"] is NSNull) {
            sendJSON(["hb": 1])
            return
        }

        guard let peerMessage = object["peer_msg"] as? [String: Any] else { return }
        remotePeerId = SessionConnectionPolicy.integer(peerMessage["from"]) ?? remotePeerId
        guard let message = peerMessage["msg"] as? String,
              let messageData = message.data(using: .utf8),
              let payload = try? JSONSerialization.jsonObject(with: messageData) as? [String: Any] else {
            return
        }

        if payload["type"] as? String == "offer", let sdp = payload["sdp"] as? String {
            handleOffer(sdp)
        } else if let candidate = payload["candidate"] as? String {
            addRemoteCandidate(
                candidate,
                sdpMid: payload["sdpMid"] as? String,
                sdpMLineIndex: SessionConnectionPolicy.integer(payload["sdpMLineIndex"])
            )
        }
    }

    private func sendPeerInfo() {
        sendJSON([
            "ackid": nextAckId(),
            "peer_info": [
                "browser": "Chrome",
                "browserVersion": "131",
                "connected": true,
                "id": peerId,
                "name": peerName,
                "peerRole": 0,
                "resolution": streamProfile.resolutionString,
                "version": 2
            ]
        ])
    }

    private func handleOffer(_ offerSDP: String) {
        guard !stopped, peerConnection == nil, let socket = webSocket else { return }
        StreamConnectionDiagnostics.shared.update(connectionDiagnosticID) { $0.offers += 1; $0.stage = "offer_received" }
        offerTimeoutWorkItem?.cancel()
        updateStatus("Negotiating video", detail: "\(selectedCodec.rawValue) \(streamProfile.resolutionString) @ \(streamProfile.fps) fps")
        inputBridge.configure(
            protocolVersion: NativeStreamSDP.parseInputProtocolVersion(from: offerSDP),
            partiallyReliableGamepadMask: NativeStreamSDP.parsePartiallyReliableGamepadMask(from: offerSDP)
        )

        workQueue.async { [weak self] in
            guard let self else { return }
            Task { @MainActor in
                guard !self.stopped, self.webSocket === socket, self.peerConnection == nil else { return }
                self.createPeerConnection(with: offerSDP)
            }
        }
    }

    private func createPeerConnection(with offerSDP: String) {
        if factory == nil {
            NativeStreamWebRTCPolicy.initialize()
            _ = RTCInitializeSSL()
            #if targetEnvironment(simulator)
            let audioDevice = NativeStreamMutedAudioDevice()
            mutedAudioDevice = audioDevice
            factory = RTCPeerConnectionFactory(
                encoderFactory: RTCDefaultVideoEncoderFactory(),
                decoderFactory: NativeStreamVideoDecoderFactory(),
                audioDevice: audioDevice
            )
            log("Using muted WebRTC audio device")
            #else
            let audioDevice = NativeStreamPlaybackAudioDevice(
                playbackEnabled: shouldPlayAudio,
                onEvent: { [weak self] message in
                    Task { @MainActor [weak self] in self?.log(message) }
                }
            )
            playbackAudioDevice = audioDevice
            factory = RTCPeerConnectionFactory(
                encoderFactory: RTCDefaultVideoEncoderFactory(),
                decoderFactory: NativeStreamVideoDecoderFactory(),
                audioDevice: audioDevice
            )
            log("Using output-only WebRTC playback device")
            #endif
        }
        guard let factory else {
            fail("Could not create WebRTC factory")
            return
        }
        answerSent = false
        queuedLocalIceCandidates.removeAll(keepingCapacity: true)

        let configuration = RTCConfiguration()
        configuration.iceServers = session.iceServers.map {
            RTCIceServer(urlStrings: $0.urls, username: $0.username, credential: $0.credential)
        }
        configuration.sdpSemantics = .unifiedPlan
        configuration.bundlePolicy = .maxBundle
        configuration.rtcpMuxPolicy = .require
        configuration.tcpCandidatePolicy = NativeStreamTransportPolicy.allowsTCPCandidates ? .enabled : .disabled
        configuration.continualGatheringPolicy = .gatherContinually

        let constraints = RTCMediaConstraints(mandatoryConstraints: nil, optionalConstraints: nil)
        guard let peerConnection = factory.peerConnection(
            with: configuration,
            constraints: constraints,
            delegate: self
        ) else {
            fail("Could not create WebRTC peer connection")
            return
        }
        self.peerConnection = peerConnection

        let reliableConfig = RTCDataChannelConfiguration()
        reliableConfig.isOrdered = true
        reliableInputChannel = peerConnection.dataChannel(forLabel: "input_channel_v1", configuration: reliableConfig)
        reliableInputChannel?.delegate = self

        let partialConfig = RTCDataChannelConfiguration()
        partialConfig.isOrdered = false
        partialConfig.maxPacketLifeTime = Int32(NativeStreamSDP.parsePartialReliableThresholdMs(from: offerSDP))
        partiallyReliableInputChannel = peerConnection.dataChannel(
            forLabel: "input_channel_partially_reliable",
            configuration: partialConfig
        )
        partiallyReliableInputChannel?.delegate = self

        var processedOffer = prepareRemoteOffer(offerSDP)
        let didRewriteCandidate = processedOffer != offerSDP
        negotiationDebugText = [
            "media \(session.mediaIp ?? "nil"):\(session.mediaPort)",
            "sdpFix \(didRewriteCandidate ? "yes" : "no")"
        ].joined(separator: " ")
        let preferTenBit = settings.hdrEnabled || settings.preferredColorQuality.hasPrefix("10bit")
        processedOffer = NativeStreamSDP.preferCodec(in: processedOffer, codec: selectedCodec, preferTenBit: preferTenBit)
        negotiationDebugText = [
            negotiationDebugText,
            NativeStreamSDP.describeOfferedVideoCodecs(from: processedOffer)
        ].filter { !$0.isEmpty }.joined(separator: " ")
        let remoteDescription = RTCSessionDescription(type: .offer, sdp: processedOffer)
        peerConnection.setRemoteDescription(remoteDescription) { [weak self] error in
            Task { @MainActor in
                guard let self, self.peerConnection === peerConnection else { return }
                if let error {
                    self.fail("Remote SDP failed: \(error.localizedDescription)")
                    return
                }
                let candidates = self.remoteIceCandidates.remoteDescriptionWasSet()
                self.log("Remote SDP ready; flushing ICE candidates count=\(candidates.count)")
                for candidate in candidates { self.deliverRemoteCandidate(candidate) }
                self.applyCodecPreferences()
                self.createAnswer(for: processedOffer)
            }
        }
    }

    private func prepareRemoteOffer(_ offerSDP: String) -> String {
        var prepared = NativeStreamSDP.prepareRemoteOffer(
            offerSDP,
            serverIP: session.serverIp,
            mediaIP: session.mediaIp,
            mediaPort: session.mediaPort
        )
        guard selectedCodec == .h265 else { return prepared }

        let maxLevels = h265ReceiverMaxLevelsByProfile()
        if !maxLevels.isEmpty {
            let rewritten = NativeStreamSDP.rewriteH265LevelIdByProfile(in: prepared, maxLevelByProfile: maxLevels)
            if rewritten.replacements > 0 {
                log("H265 level-id clamped replacements=\(rewritten.replacements) maxLevels=\(maxLevels)")
                prepared = rewritten.sdp
            }
        }

        if !supportsH265TierFlagOne() {
            let rewritten = NativeStreamSDP.rewriteH265TierFlag(in: prepared, tierFlag: 0)
            if rewritten.replacements > 0 {
                log("H265 tier-flag rewritten replacements=\(rewritten.replacements)")
                prepared = rewritten.sdp
            }
        }

        return prepared
    }

    private func applyCodecPreferences() {
        guard let peerConnection, let factory else { return }
        guard let videoTransceiver = peerConnection.transceivers.first(where: { $0.mediaType == .video }) else {
            log("Codec preferences skipped: no video transceiver")
            return
        }

        let receiverCapabilities = factory.rtpReceiverCapabilities(forKind: kRTCMediaStreamTrackKindVideo)
        var preferred = receiverCapabilities.codecs.filter { capabilityMatches($0, codec: selectedCodec) }
        let auxiliary = receiverCapabilities.codecs.filter { capability in
            let name = capability.name.uppercased()
            let mime = capability.mimeType.uppercased()
            return name.contains("RTX") || name.contains("FLEXFEC") || mime.contains("RTX") || mime.contains("FLEXFEC")
        }

        guard !preferred.isEmpty else {
            log("Codec preferences skipped: \(selectedCodec.rawValue) not in receiver capabilities")
            return
        }

        if selectedCodec == .h265 {
            preferred.sort { hevcCapabilityPriority($0) < hevcCapabilityPriority($1) }
        }

        let codecList = preferred + auxiliary
        do {
            try videoTransceiver.setCodecPreferences(codecList, error: ())
            log("Codec preferences set: \(selectedCodec.rawValue) preferred=\(preferred.count) auxiliary=\(auxiliary.count)")
        } catch {
            log("Codec preferences failed: \(error.localizedDescription)")
        }
    }

    private func capabilityMatches(_ capability: RTCRtpCodecCapability, codec: NativeStreamVideoCodec) -> Bool {
        let name = capability.name.uppercased()
        let mime = capability.mimeType.uppercased()
        switch codec {
        case .h264:
            return name == "H264" || name == "AVC" || mime == "VIDEO/H264" || mime == "VIDEO/AVC"
        case .h265:
            return name == "H265" || name == "HEVC" || mime == "VIDEO/H265" || mime == "VIDEO/HEVC"
        case .av1:
            return name == "AV1" || name == "AV01" || mime == "VIDEO/AV1" || mime == "VIDEO/AV01"
        }
    }

    private func hevcCapabilityPriority(_ capability: RTCRtpCodecCapability) -> Int {
        let profileID = capability.parameters["profile-id"] ?? capability.parameters["profile_id"]
        if profileID == "1" { return 0 }
        if profileID == nil { return 1 }
        return 2
    }

    private func h265ReceiverMaxLevelsByProfile() -> [Int: Int] {
        receiverH265Capabilities()
            .compactMap { capability -> (Int, Int)? in
                guard let profile = capability.codecParameterInt("profile-id"),
                      let level = capability.codecParameterInt("level-id") else {
                    return nil
                }
                return (profile, level)
            }
            .reduce(into: [Int: Int]()) { partial, pair in
                partial[pair.0] = max(partial[pair.0] ?? 0, pair.1)
            }
            .filter { $0.value > 0 }
    }

    private func supportsH265TierFlagOne() -> Bool {
        receiverH265Capabilities().contains { $0.codecParameterInt("tier-flag") == 1 }
    }

    private func receiverH265Capabilities() -> [RTCRtpCodecCapability] {
        guard let factory else { return [] }
        return factory.rtpReceiverCapabilities(forKind: kRTCMediaStreamTrackKindVideo).codecs.filter {
            capabilityMatches($0, codec: .h265)
        }
    }

    private func createAnswer(for processedOffer: String) {
        guard let peerConnection else { return }
        let constraints = RTCMediaConstraints(mandatoryConstraints: nil, optionalConstraints: nil)
        peerConnection.answer(for: constraints) { [weak self] answer, error in
            Task { @MainActor in
                guard let self, self.peerConnection === peerConnection else { return }
                if let error {
                    self.fail("Answer creation failed: \(error.localizedDescription)")
                    return
                }
                guard let answer else {
                    self.fail("Answer creation returned no SDP")
                    return
                }
                let mungedSDP = NativeStreamSDP.mungeAnswerSDP(answer.sdp, maxBitrateKbps: self.streamProfile.maxBitrateKbps)
                self.localCodecDebugText = NativeStreamSDP.describeNegotiatedVideo(from: mungedSDP)
                self.log("Local video SDP \(self.localCodecDebugText)")
                if self.selectedCodec != .h264,
                   !NativeStreamSDP.negotiatesCodec(mungedSDP, codec: self.selectedCodec) {
                    let reason = "\(self.selectedCodec.rawValue) was requested but WebRTC did not negotiate it"
                    self.log("Local answer did not negotiate requested codec \(self.selectedCodec.rawValue); retrying selected profile")
                    if !self.requestSelectedVideoProfileRetry(reason) {
                        self.fail(reason)
                    }
                    return
                }
                let localDescription = RTCSessionDescription(type: .answer, sdp: mungedSDP)
                guard let connection = self.peerConnection else {
                    self.fail("Peer connection closed before local SDP")
                    return
                }
                do {
                    try await connection.setLocalDescription(localDescription)
                } catch {
                    self.fail("Local SDP failed: \(error.localizedDescription)")
                    return
                }
                self.sendAnswer(offerSDP: processedOffer)
                self.startStatsTimer()
            }
        }
    }

    private func sendAnswer(offerSDP: String) {
        guard let localSDP = peerConnection?.localDescription?.sdp else {
            fail("Local answer SDP was unavailable")
            return
        }
        let nvst = NativeStreamSDP.buildNvstSDP(
            offerSDP: offerSDP,
            localAnswerSDP: localSDP,
            profile: streamProfile,
            settings: settings,
            codec: selectedCodec
        )
        sendPeerMessage([
            "type": "answer",
            "sdp": localSDP,
            "nvstSdp": nvst
        ])
        answerSent = true
        flushQueuedLocalIceCandidates()
        updateStatus("Connecting media", detail: "Waiting for first frame")
    }

    private func sendLocalIceCandidate(_ candidate: RTCIceCandidate) {
        let payload: [String: Any] = [
            "candidate": candidate.sdp,
            "sdpMid": candidate.sdpMid ?? "",
            "sdpMLineIndex": Int(candidate.sdpMLineIndex)
        ]
        if answerSent {
            sendPeerMessage(payload)
        } else {
            queuedLocalIceCandidates.append(payload)
        }
    }

    private func flushQueuedLocalIceCandidates() {
        guard answerSent, !queuedLocalIceCandidates.isEmpty else { return }
        let queued = queuedLocalIceCandidates
        queuedLocalIceCandidates.removeAll(keepingCapacity: true)
        for candidate in queued {
            sendPeerMessage(candidate)
        }
    }

    private func addRemoteCandidate(_ candidate: String, sdpMid: String?, sdpMLineIndex: Int?) {
        guard !stopped, let lineIndex = Int32(exactly: sdpMLineIndex ?? 0), lineIndex >= 0 else { return }
        let ice = RTCIceCandidate(
            sdp: candidate,
            sdpMLineIndex: lineIndex,
            sdpMid: sdpMid
        )
        let candidates = remoteIceCandidates.receive(ice)
        log("Remote ICE received deliver=\(candidates.count) pending=\(remoteIceCandidates.pending.count) dropped=\(remoteIceCandidates.droppedCandidates)")
        for candidate in candidates { deliverRemoteCandidate(candidate) }
    }

    private func deliverRemoteCandidate(_ candidate: RTCIceCandidate) {
        guard !stopped, let peerConnection else { return }
        peerConnection.add(candidate) { [weak self] error in
            Task { @MainActor in
                guard let self, self.peerConnection === peerConnection else { return }
                if let error {
                    self.log("Remote ICE rejected: \(error.localizedDescription)")
                } else {
                    self.log("Remote ICE accepted")
                }
            }
        }
    }

    private func sendPeerMessage(_ payload: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let message = String(data: data, encoding: .utf8) else {
            return
        }
        sendJSON([
            "peer_msg": [
                "from": peerId,
                "to": remotePeerId,
                "msg": message
            ],
            "ackid": nextAckId()
        ])
    }

    private func sendJSON(_ object: [String: Any]) {
        guard !stopped, let socket = webSocket,
              let data = try? JSONSerialization.data(withJSONObject: object),
              let text = String(data: data, encoding: .utf8) else { return }
        let diagnosticID = connectionDiagnosticID
        StreamConnectionDiagnostics.shared.update(diagnosticID) { $0.sends += 1 }
        socket.send(.string(text)) { [weak self, weak socket] error in
            guard let error else { return }
            Task { @MainActor in
                StreamConnectionDiagnostics.shared.update(diagnosticID) { $0.sendFailures += 1 }
                StreamConnectionDiagnostics.shared.failure(diagnosticID, error: error)
                guard let self, let socket, !self.stopped, self.webSocket === socket else { return }
                self.handleSignalingFailure("Signaling send failed: \(error.localizedDescription)", task: socket)
            }
        }
    }

    private func nextAckId() -> Int {
        ackCounter += 1
        return ackCounter
    }

    private func scheduleOfferTimeout() {
        offerTimeoutWorkItem?.cancel()
        let socket = webSocket
        let item = DispatchWorkItem { [weak self] in
            Task { @MainActor in
                guard let self, !self.stopped, self.peerConnection == nil, self.webSocket === socket else { return }
                StreamConnectionDiagnostics.shared.update(self.connectionDiagnosticID) { $0.stage = "offer_timeout"; $0.lastFailure = "offer_timeout" }
                let reason = "Timed out waiting for WebRTC offer"
                if !self.requestSelectedVideoProfileRetry(reason) { self.fail(reason) }
            }
        }
        offerTimeoutWorkItem = item
        workQueue.asyncAfter(deadline: .now() + NativeStreamTransportPolicy.offerTimeout, execute: item)
    }

    private func startSignalingHeartbeat() {
        signalingHeartbeat?.cancel()
        let timer = DispatchSource.makeTimerSource(queue: workQueue)
        timer.schedule(deadline: .now() + 5, repeating: 5)
        timer.setEventHandler { [weak self] in
            Task { @MainActor in
                self?.sendJSON(["hb": 1])
            }
        }
        signalingHeartbeat = timer
        timer.resume()
    }

    private func startStatsTimer() {
        statsTimer?.cancel()
        let timer = DispatchSource.makeTimerSource(queue: workQueue)
        timer.schedule(deadline: .now() + 1, repeating: 1)
        timer.setEventHandler { [weak self] in
            Task { @MainActor in
                self?.collectStats()
            }
        }
        statsTimer = timer
        timer.resume()
    }

    private func collectStats() {
        updateSessionTimer()
        guard let peerConnection else { return }
        peerConnection.statistics { [weak self, weak activePeerConnection = peerConnection] report in
            Task { @MainActor in
                guard let self,
                      let activePeerConnection,
                      self.peerConnection === activePeerConnection else { return }
                self.updateStats(from: report)
            }
        }
    }

    private func updateSessionTimer(now: Date = Date()) {
        guard settings.sessionCounterEnabled else { return }
        let snapshot = streamSessionTimerSnapshot(
            limit: sessionLimit,
            startedAt: session.startedAt,
            now: now
        )
        sessionDurationText = Self.formatSessionDuration(snapshot: snapshot, limit: sessionLimit)
        sessionTimerProgress = snapshot.progress
        sessionTimerWarningActive = snapshot.isWarning

        guard videoActive,
              let threshold = sessionWarningTracker.nextWarning(
                  remainingSeconds: snapshot.remainingSeconds
              ) else {
            return
        }
        presentSessionWarning(thresholdSeconds: threshold)
    }

    private func presentSessionWarning(thresholdSeconds: Int) {
        let minutes = thresholdSeconds / 60
        let interval = minutes == 1 ? "1 minute" : "\(minutes) minutes"
        let message = "\(interval) left in this session"
        sessionWarningDismissTask?.cancel()
        sessionWarningText = message
        UIAccessibility.post(notification: .announcement, argument: message)
        sessionWarningDismissTask = Task { @MainActor [weak self] in
            do {
                try await Task.sleep(nanoseconds: 3_000_000_000)
            } catch {
                return
            }
            guard let self,
                  !Task.isCancelled,
                  self.sessionWarningText == message else {
                return
            }
            self.sessionWarningText = nil
            self.sessionWarningDismissTask = nil
        }
    }

    private static func formatSessionDuration(
        snapshot: StreamSessionTimerSnapshot,
        limit: StreamSessionLimit
    ) -> String {
        switch limit.mode {
        case .countdown:
            return "\(formatClock(snapshot.remainingSeconds)) left"
        case .stopwatch:
            return "\(formatClock(snapshot.elapsedSeconds)) / \(limit.limitHours)h"
        }
    }

    private static func formatClock(_ secondsValue: Int) -> String {
        let hours = secondsValue / 3_600
        let minutes = (secondsValue % 3_600) / 60
        let seconds = secondsValue % 60
        if hours > 0 {
            return String(format: "%d:%02d:%02d", hours, minutes, seconds)
        }
        return String(format: "%02d:%02d", minutes, seconds)
    }

    private func updateStats(from report: RTCStatisticsReport) {
        refreshDeviceStatus()
        var framesDecoded: Int?
        var framesReceived: Int?
        var framesRendered: Int?
        var framesPerSecond: Int?
        var framesDropped: Int?
        var width: Int?
        var height: Int?
        var bytesReceived: Int?
        var packetsLost: Int?
        var packetsReceived: Int?
        var jitterMs: Double?
        var rttMs: Double?
        var totalDecodeTimeSeconds: Double?
        var decoderImplementation: String?
        var receiverCounters = NativeStreamReceiverCounters()
        var selectedPairValues: [String: NSObject]?
        var selectedPairID: String?
        var succeededPairs: [String: [String: NSObject]] = [:]
        var candidateStats: [String: [String: NSObject]] = [:]

        for stat in report.statistics.values {
            guard stat.type == "inbound-rtp"
                    || stat.type == "local-candidate"
                    || stat.type == "remote-candidate"
                    || stat.type == "candidate-pair"
                    || stat.type == "transport" else { continue }
            if stat.type == "inbound-rtp" {
                if let kind = stat.values["kind"] as? String, kind != "video" { continue }

                decoderImplementation = stat.values["decoderImplementation"] as? String ?? decoderImplementation
                framesDecoded = (stat.values["framesDecoded"] as? NSNumber)?.intValue ?? framesDecoded
                framesReceived = (stat.values["framesReceived"] as? NSNumber)?.intValue ?? framesReceived
                framesRendered = (stat.values["framesRendered"] as? NSNumber)?.intValue ?? framesRendered
                framesPerSecond = (stat.values["framesPerSecond"] as? NSNumber)?.intValue ?? framesPerSecond
                framesDropped = (stat.values["framesDropped"] as? NSNumber)?.intValue ?? framesDropped
                receiverCounters.read(stat.values)
                width = (stat.values["frameWidth"] as? NSNumber)?.intValue ?? width
                height = (stat.values["frameHeight"] as? NSNumber)?.intValue ?? height
                bytesReceived = (stat.values["bytesReceived"] as? NSNumber)?.intValue ?? bytesReceived
                packetsLost = (stat.values["packetsLost"] as? NSNumber)?.intValue ?? packetsLost
                packetsReceived = (stat.values["packetsReceived"] as? NSNumber)?.intValue ?? packetsReceived
                if let jitter = stat.values["jitter"] as? NSNumber {
                    jitterMs = jitter.doubleValue * 1000
                }
                // Cumulative seconds spent decoding. Divided by the frames decoded in the same
                // window it gives per-frame decode latency, which is the number worth showing.
                if let total = stat.values["totalDecodeTime"] as? NSNumber {
                    totalDecodeTimeSeconds = total.doubleValue
                }
            } else if stat.type == "local-candidate" || stat.type == "remote-candidate" {
                candidateStats[stat.id] = stat.values
            } else if stat.type == "transport" {
                selectedPairID = stat.values["selectedCandidatePairId"] as? String ?? selectedPairID
            } else if stat.type == "candidate-pair",
                      (stat.values["state"] as? String) == "succeeded" {
                succeededPairs[stat.id] = stat.values
            }
        }
        selectedPairValues = NativeStreamSelectedCandidatePair.choose(
            transportSelectedID: selectedPairID, succeeded: succeededPairs)
        if let rtt = selectedPairValues?["currentRoundTripTime"] as? NSNumber {
            rttMs = rtt.doubleValue * 1000
        }

        let packetLossPercent: Double = {
            let lost = packetsLost ?? 0
            let received = packetsReceived ?? 0
            let total = lost + received
            guard total > 0 else { return 0 }
            return (Double(lost) / Double(total)) * 100
        }()
        let packetsLostDelta = monotonicDelta(current: packetsLost, previous: lastStatsPacketsLost)
        let packetsReceivedDelta = monotonicDelta(current: packetsReceived, previous: lastStatsPacketsReceived)
        let icePath = selectedIcePath(pair: selectedPairValues, candidates: candidateStats)
        let resolution = width.flatMap { w in height.map { "\(w)x\($0)" } } ?? "\(streamProfile.width)x\(streamProfile.height)"
        if (framesDecoded ?? 0) > 0 {
            handleDecodedVideoProgress(framesDecoded: framesDecoded ?? 0)
        }
        let now = ProcessInfo.processInfo.systemUptime
        if handleMediaLiveness(
            framesDecoded: framesDecoded,
            bytesReceived: bytesReceived,
            now: now
        ) {
            return
        }
        if packetLossRecoveryGate.observe(
            lostDelta: packetsLostDelta,
            receivedDelta: packetsReceivedDelta,
            recoveryEligible: mediaTransportConnected
                && transportWasStable
                && iceDisconnectWorkItem == nil
        ) {
            requestKeyframe(reason: "packet_loss_recovered", attempt: 1)
            log("Packet-loss burst cleared; requested one recovery keyframe")
        }
        handlePostStartRenderProgress(
            framesDecoded: framesDecoded,
            framesRendered: framesRendered,
            now: now
        )
        let decodedFPS = estimatedRate(current: framesDecoded, previous: lastStatsFramesDecoded, now: now)
        let receivedFPS = estimatedRate(current: framesReceived, previous: lastStatsFramesReceived, now: now)
        let derivedFPS = framesPerSecond ?? decodedFPS
        let derivedBitrate = estimatedBitrateKbps(bytesReceived: bytesReceived, now: now)
        statsText = [
            selectedCodec.rawValue,
            receivedColorMode,
            resolution,
            "decoded \(framesDecoded ?? 0)",
            decoderImplementation.map { "decoder \($0)" },
            receivedFPS.map { "receivedFps \($0)" },
            decodedFPS.map { "decodedFps \($0)" },
            "rendered \(framesRendered ?? renderedFrameCount)",
            localCodecDebugText.isEmpty ? nil : localCodecDebugText,
            "drop \(framesDropped ?? 0)",
            String(format: "loss %.1f%%", packetLossPercent),
            jitterMs.map { String(format: "jitter %.0fms", $0) },
            rttMs.map { String(format: "rtt %.0fms", $0) },
            "input r\(reliableInputPackets)/p\(partiallyReliableInputPackets)",
            negotiationDebugText,
            icePath
        ].compactMap { $0 }.joined(separator: "  ")
        // Per-frame decode latency for this window only. Cumulative totals divided by cumulative
        // frames would keep reporting the first thirty seconds forever.
        let decodeMs: Double? = {
            guard let total = totalDecodeTimeSeconds, let decoded = framesDecoded else { return nil }
            guard let previousTotal = lastStatsTotalDecodeTime,
                  let previousDecoded = lastStatsFramesDecoded else { return nil }
            let frameDelta = decoded - previousDecoded
            let timeDelta = total - previousTotal
            guard frameDelta > 0, timeDelta >= 0 else { return nil }
            return timeDelta / Double(frameDelta) * 1_000
        }()

        if decoderRecoveryGate.observe(
            receivedFPS: receivedFPS,
            decodedFPS: decodedFPS,
            decodeMs: decodeMs,
            requestedFPS: streamProfile.fps,
            advancedCodecActive: selectedCodec != .h264,
            recoveryEligible: mediaTransportConnected
                && transportWasStable
                && videoSinkAttached
                && iceDisconnectWorkItem == nil
        ) {
            let reason = "The decoder could not sustain \(streamProfile.fps) FPS; retrying the selected profile without changing it"
            log("Sustained decoder overload receivedFps=\(receivedFPS ?? 0) decodedFps=\(decodedFPS ?? 0) decodeMs=\(decodeMs ?? 0)")
            if requestSelectedVideoProfileRetry(reason) { return }
        }

        statsSnapshot = NativeStreamStatsSnapshot(
            codec: selectedCodec.rawValue.uppercased(),
            colorMode: receivedColorMode,
            resolution: resolution,
            fps: derivedFPS,
            bitrateKbps: derivedBitrate,
            pingMs: rttMs.map { Int($0.rounded()) },
            decoded: framesDecoded ?? 0,
            rendered: framesRendered ?? renderedFrameCount,
            dropped: framesDropped ?? 0,
            lossPercent: packetLossPercent,
            jitterMs: jitterMs.map { Int($0.rounded()) },
            decodeMs: decodeMs,
            serverLabel: session.zone.isEmpty ? nil : session.zone,
            gpuLabel: session.gpuType?.trimmingCharacters(in: .whitespacesAndNewlines),
            targetFps: streamProfile.fps,
            inputSummary: "r\(reliableInputPackets)/p\(partiallyReliableInputPackets)",
            detail: statsText
        )

        // A decoded frame is authoritative. CloudMatch can publish an intermediate monitor profile
        // before video arrives, and turning that provisional value into a user-facing notice is
        // how the Android build learned to gate this on real frames.
        statsSnapshot.requestedColor = "\(StreamSettingsResolver.colorQuality(for: settings).label) \(settings.hdrEnabled ? "HDR" : "SDR")"
        statsSnapshot.effects = renderer?.videoEffectsStatus ?? ""
        statsSnapshot.presentationRates = renderer?.presentationRates
        if (framesDecoded ?? 0) > 0 {
            raiseModeChangeNoticeIfNeeded(deliveredResolution: resolution)
        }

        let cadence = renderer?.drainFrameCadence()
        onRuntimeSample(
            StreamRuntimeSample(
                timestamp: now,
                pingMs: rttMs.map { Int($0.rounded()) },
                bitrateKbps: derivedBitrate,
                jitterMs: jitterMs,
                fps: derivedFPS,
                receivedFps: receivedFPS,
                decodedFps: decodedFPS,
                decodeMs: decodeMs,
                packetsLostDelta: packetsLostDelta,
                packetsReceivedDelta: packetsReceivedDelta,
                packetLossPercent: packetLossPercent,
                resolution: resolution,
                codec: selectedCodec.rawValue.uppercased(),
                networkKind: deviceStatus.networkTransport.sessionNetworkKind,
                displayedFps: statsSnapshot.presentationRates?.displayedFPS,
                freezeDelta: monotonicDelta(current: receiverCounters.freezes, previous: lastStatsReceiverCounters.freezes),
                keyframeRequestDelta: monotonicDelta(current: receiverCounters.keyframeRequests,
                                                     previous: lastStatsReceiverCounters.keyframeRequests),
                resendRequestDelta: monotonicDelta(current: receiverCounters.resendRequests,
                                                   previous: lastStatsReceiverCounters.resendRequests),
                framesDroppedDelta: monotonicDelta(current: framesDropped, previous: lastStatsReceiverCounters.framesDropped),
                renderer: "WebRTC · " + (decoderImplementation.map { "\($0) · \(statsSnapshot.effects)" } ?? statsSnapshot.effects),
                arrivedCadence: cadence?.arrived,
                shownCadence: cadence?.shown,
                receiveBufferMs: receiverCounters.bufferMs(since: lastStatsReceiverCounters),
                interruption: interruptionPhase,
                route: selectedIceRoute(pair: selectedPairValues, candidates: candidateStats),
                interfaces: drainInterfaceActivity(),
                keyboard: inputBridge.drainKeyboardDiagnostics()
            )
        )
        receiverCounters.framesDropped = framesDropped
        lastStatsReceiverCounters = receiverCounters

        lastStatsSampleAt = now
        lastStatsFramesReceived = framesReceived
        lastStatsFramesDecoded = framesDecoded
        lastStatsFramesRendered = framesRendered
        lastStatsBytesReceived = bytesReceived
        lastStatsTotalDecodeTime = totalDecodeTimeSeconds
        lastStatsPacketsLost = packetsLost
        lastStatsPacketsReceived = packetsReceived
    }

    private func raiseModeChangeNoticeIfNeeded(deliveredResolution: String) {
        guard let notice = StreamModeChangeNotice.between(
            requested: requestedProfile,
            deliveredResolution: deliveredResolution,
            reason: safeVideoRecoveryReason.map { .safeRecovery($0) } ?? .serverNegotiated
        ) else { return }
        // Once per distinct change. A stream that oscillates between two modes should not strobe
        // a banner at the player.
        guard reportedModeChangeKey != notice.id else { return }
        reportedModeChangeKey = notice.id
        modeChangeNotice = notice
        modeNoticeDismissTask?.cancel()
        modeNoticeDismissTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 8 * NSEC_PER_SEC)
            guard !Task.isCancelled else { return }
            self?.modeChangeNotice = nil
        }
    }

    // MARK: - Anti-AFK
    //
    // GFN ends an idle session, which is reasonable for them and infuriating during a cutscene or
    // a long load. The keepalive sends the smallest thing the host will count as activity — a
    // one-pixel mouse nudge and its inverse, so the cursor does not actually travel — and only
    // after a real idle stretch. The indicator is not optional while it runs: an input the player
    // did not make has to be attributable.

    private static let antiAfkIdleThreshold: TimeInterval = 120
    private static let antiAfkInterval: TimeInterval = 30

    func setAntiAfkEnabled(_ enabled: Bool) {
        antiAfkTimer?.invalidate()
        antiAfkTimer = nil
        antiAfkActive = false
        guard enabled else { return }
        antiAfkTimer = Timer.scheduledTimer(withTimeInterval: Self.antiAfkInterval, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.stepAntiAfk() }
        }
    }

    /// Marks the player as active. Called on the paste action, and inferred from packet counters
    /// everywhere else — hooking every input path individually would guarantee one gets missed.
    func noteUserInput() {
        lastUserInputAt = ProcessInfo.processInfo.systemUptime
        lastObservedInputPacketCount = totalInputPacketCount
        if antiAfkActive { antiAfkActive = false }
    }

    private var totalInputPacketCount: Int {
        reliableInputPackets + partiallyReliableInputPackets
    }

    private func stepAntiAfk() {
        guard !stopped, mediaTransportConnected else { return }

        // Any outgoing input at all — touch, controller, keyboard, virtual pad — bumps these
        // counters, so one check covers every path rather than one hook per call site. The
        // keepalive's own nudge is excluded because it is subtracted below.
        let observed = totalInputPacketCount - antiAfkGeneratedPacketCount
        if observed != lastObservedInputPacketCount {
            lastObservedInputPacketCount = observed
            lastUserInputAt = ProcessInfo.processInfo.systemUptime
            if antiAfkActive { antiAfkActive = false }
            return
        }

        let idleFor = ProcessInfo.processInfo.systemUptime - lastUserInputAt
        guard idleFor >= Self.antiAfkIdleThreshold else {
            if antiAfkActive { antiAfkActive = false }
            return
        }
        antiAfkActive = true
        // A nudge and its exact inverse: the host sees movement, the cursor ends where it began.
        inputBridge.sendTouchMouseMove(dx: 1, dy: 0)
        antiAfkGeneratedPacketCount += 1
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) { [weak self] in
            guard let self else { return }
            self.inputBridge.sendTouchMouseMove(dx: -1, dy: 0)
            self.antiAfkGeneratedPacketCount += 1
        }
    }

    /// Pastes text the Paste pill's system paste control handed over into the remote session as
    /// typed text, in place of any paste still being typed. The app never reads the clipboard
    /// itself.
    @discardableResult
    func pasteTextIntoStream(_ text: String) -> Int {
        inputBridge.notePastePillPaste()
        guard liveSettings.clipboardPasteEnabled, !text.isEmpty else { return 0 }
        return typePaste(text)
    }

    private func typePaste(_ text: String) -> Int {
        noteUserInput()
        return inputBridge.pasteUnicodeText(String(text.prefix(2_000)))
    }

    func dismissModeChangeNotice() {
        modeNoticeDismissTask?.cancel()
        modeNoticeDismissTask = nil
        modeChangeNotice = nil
    }

    private func handleMediaLiveness(
        framesDecoded: Int?,
        bytesReceived: Int?,
        now: TimeInterval
    ) -> Bool {
        let action = mediaLivenessWatchdog.observe(
            now: now,
            bytesReceived: bytesReceived,
            framesDecoded: framesDecoded,
            connected: mediaTransportConnected
        )
        if recoveryProgressTracker.observe(progressed: mediaLivenessWatchdog.latestObservationProgressed) {
            transportWasStable = true
            log("Media transport stable after three consecutive progress samples")
            onTransportStable()
        }
        switch action {
        case .none:
            return false
        case let .requestKeyframe(stalledFor, attempt):
            requestKeyframe(reason: "media_stall", attempt: attempt)
            updateStatus(
                "Recovering video",
                detail: String(format: "Media paused for %.1fs; requesting a fresh keyframe", stalledFor)
            )
            return false
        case let .restartTransport(stalledFor):
            let reason = String(format: "Media stalled for %.1fs", stalledFor)
            if !requestSelectedVideoProfileRetry(reason) { fail(reason) }
            return true
        }
    }

    private func handlePostStartRenderProgress(
        framesDecoded: Int?,
        framesRendered: Int?,
        now: TimeInterval
    ) {
        // Only arm this watchdog when WebRTC exposes a real framesRendered
        // counter. Sink delivery is not proof that Metal presented the frame.
        guard latestScenePhase == .active,
              let framesDecoded,
              let framesRendered,
              framesRendered > 0 else {
            return
        }

        if lastStatsFramesRendered == nil || framesRendered > (lastStatsFramesRendered ?? 0) {
            lastRenderedStatsProgressAt = now
            lastPostStartKeyframeRequestAt = nil
            postStartKeyframeAttempts = 0
            return
        }

        guard let previousDecoded = lastStatsFramesDecoded,
              framesDecoded > previousDecoded,
              let lastRenderedStatsProgressAt else {
            return
        }

        let stalledFor = now - lastRenderedStatsProgressAt
        let keyframeDue = lastPostStartKeyframeRequestAt.map { now - $0 >= 3 } ?? true
        if stalledFor >= 2, keyframeDue {
            postStartKeyframeAttempts += 1
            lastPostStartKeyframeRequestAt = now
            requestKeyframe(reason: "ios_renderer_stall", attempt: postStartKeyframeAttempts)
            updateStatus(
                "Recovering video",
                detail: "Video rendering paused; requesting a fresh keyframe"
            )
        }

        if stalledFor >= 14 {
            let reason = "Video renderer stalled after playback started"
            if !requestSelectedVideoProfileRetry(reason) { fail(reason) }
        }
    }

    private func estimatedRate(current: Int?, previous: Int?, now: TimeInterval) -> Int? {
        guard let current,
              let previous,
              let lastStatsSampleAt,
              now > lastStatsSampleAt else {
            return nil
        }
        let delta = current - previous
        guard delta >= 0 else { return nil }
        return Int((Double(delta) / (now - lastStatsSampleAt)).rounded())
    }

    private func monotonicDelta(current: Int?, previous: Int?) -> Int? {
        guard let current, let previous, current >= previous else { return nil }
        return current - previous
    }

    private func estimatedBitrateKbps(bytesReceived: Int?, now: TimeInterval) -> Int? {
        guard let bytesReceived,
              let lastStatsBytesReceived,
              let lastStatsSampleAt,
              now > lastStatsSampleAt else {
            return nil
        }
        let delta = bytesReceived - lastStatsBytesReceived
        guard delta >= 0 else { return nil }
        return Int((Double(delta) * 8.0 / (now - lastStatsSampleAt) / 1000.0).rounded())
    }

    private func selectedIcePath(pair: [String: NSObject]?, candidates: [String: [String: NSObject]]) -> String? {
        guard let pair else { return nil }
        let localID = pair["localCandidateId"] as? String
        let remoteID = pair["remoteCandidateId"] as? String
        let local = localID.flatMap { candidates[$0] }.flatMap(candidateEndpoint)
        let remote = remoteID.flatMap { candidates[$0] }.flatMap(candidateEndpoint)
        guard local != nil || remote != nil else { return nil }
        return "ice \(local ?? "?")->\(remote ?? "?")"
    }

    /// The kind of route the stream takes, without addresses: "wifi host/udp → srflx".
    private func selectedIceRoute(pair: [String: NSObject]?, candidates: [String: [String: NSObject]]) -> String? {
        guard let pair else { return nil }
        func kind(_ key: String, network: Bool) -> String? {
            guard let values = (pair[key] as? String).flatMap({ candidates[$0] }) else { return nil }
            return [network ? values["networkType"] as? String : nil,
                    (values["candidateType"] as? String)?.lowercased(),
                    network ? (values["protocol"] as? String)?.lowercased() : nil]
                .compactMap { $0 }.joined(separator: " ")
        }
        guard let local = kind("localCandidateId", network: true),
              let remote = kind("remoteCandidateId", network: false) else { return nil }
        return "\(local) → \(remote)"
    }

    private func candidateEndpoint(_ values: [String: NSObject]) -> String {
        let address = (values["address"] as? String)
            ?? (values["ip"] as? String)
            ?? (values["networkAdapterType"] as? String)
            ?? "?"
        let port = (values["port"] as? NSNumber)?.intValue
            ?? Int(values["port"] as? String ?? "")
        let proto = (values["protocol"] as? String)?.lowercased()
        let type = (values["candidateType"] as? String)?.lowercased()
        return [
            port.map { "\(address):\($0)" } ?? address,
            proto,
            type
        ].compactMap { $0 }.joined(separator: "/")
    }

    private func updateStatus(_ status: String, detail: String = "") {
        statusText = status
        detailText = detail
        showStatusOverlay = true
        logger.info("\(status, privacy: .public) \(detail, privacy: .public)")
    }

    private func markVideoActive() {
        let becameActive = !videoActive
        videoActive = true
        statusText = "Streaming"
        detailText = ""
        withAnimation(.easeOut(duration: 0.25)) {
            showStatusOverlay = false
        }
        if becameActive {
            scheduleGuidancePresentation()
        }
    }

    private func noteRenderedFrame(count: Int, size: CGSize, colorMode: String) {
        guard !stopped, !nativeNVSTFailed else { return }
        receivedColorMode = colorMode
        renderedFrameCount = count
        updateRenderedVideoSize(size)

        decodedWithoutRenderStartedAt = nil
        lastRenderKeyframeRequestAt = nil
        renderKeyframeAttempts = 0
        if !showStatusOverlay || count == 0 { return }
        markVideoActive()
    }

    private func handleDecodedVideoProgress(framesDecoded: Int) {
        guard renderedFrameCount == 0 else {
            markVideoActive()
            return
        }

        let now = ProcessInfo.processInfo.systemUptime
        if decodedWithoutRenderStartedAt == nil {
            decodedWithoutRenderStartedAt = now
            updateStatus("Recovering video", detail: "Decoded \(framesDecoded) frames; waiting for iOS renderer")
            return
        }

        let stalledFor = now - (decodedWithoutRenderStartedAt ?? now)
        if stalledFor >= 14 {
            let reason = "Video decoded but iOS renderer did not paint frames"
            if !requestSelectedVideoProfileRetry(reason) { fail(reason) }
            return
        }

        let keyframeDue = lastRenderKeyframeRequestAt.map { now - $0 >= 3 } ?? true
        if stalledFor >= 2, keyframeDue {
            renderKeyframeAttempts += 1
            lastRenderKeyframeRequestAt = now
            requestKeyframe(reason: "ios_renderer_startup", attempt: renderKeyframeAttempts)
        }

        updateStatus(
            "Recovering video",
            detail: "Decoded \(framesDecoded) frames; waiting for rendered frame \(renderKeyframeAttempts > 0 ? "(keyframe \(renderKeyframeAttempts))" : "")"
        )
    }

    private func requestKeyframe(reason: String, attempt: Int) {
        sendPeerMessage([
            "type": "request_keyframe",
            "reason": reason,
            "backlogFrames": 0,
            "attempt": attempt
        ])
        log("Requested keyframe reason=\(reason) attempt=\(attempt)")
    }

    private func fail(_ message: String) {
        if latestScenePhase != .active, isTransientStartupFailure(message) {
            needsForegroundReconnect = true
            statusText = "Reconnecting"
            detailText = "Connection paused while OpenNOW was in the background"
            showStatusOverlay = true
            logger.warning("Deferring transient stream failure until foreground: \(message, privacy: .public)")
            return
        }
        if scheduleAutoRetryIfNeeded(for: message) {
            return
        }
        statusText = "Stream failed"
        detailText = message
        showStatusOverlay = true
        retryAvailable = false
        logger.error("\(message, privacy: .public)")
    }

    private func scheduleAutoRetryIfNeeded(for message: String) -> Bool {
        guard let onRetry = autoRetry,
              !autoRetryScheduled,
              isTransientStartupFailure(message) else {
            return false
        }

        autoRetryScheduled = true
        retryAvailable = false
        updateStatus("Reconnecting", detail: message)
        logger.warning("Auto-retrying stream startup: \(message, privacy: .public)")

        DispatchQueue.main.asyncAfter(deadline: .now() + 0.85) { [weak self] in
            guard let self, !self.stopped else { return }
            self.stop()
            onRetry()
        }
        return true
    }

    private func isTransientStartupFailure(_ message: String) -> Bool {
        let value = message.lowercased()
        return value.contains("bad response")
            || value.contains("timed out waiting for webrtc offer")
            || value.contains("waiting for offer timed out")
            || value.contains("signaling failed")
            || value.contains("signaling closed")
            || value.contains("http=404")
            || value.contains("404 not found")
            || value.contains("http=410")
            || value.contains("410 gone")
            || value.contains("media stalled")
            || value.contains("video renderer stalled")
            || value.contains("ice connection failed")
            || value.contains("peer connection failed")
    }

    private func log(_ message: String) {
        logger.info("\(message, privacy: .public)")
    }

    private func observeAppState() {
        // Only real leaving and returning move the phase. Resigning active alone (Control Center,
        // a notification pulled down) is left out of the away-time measurement.
        let events: [(Notification.Name, String, ScenePhase?)] = [
            (UIApplication.willResignActiveNotification, "inactive", nil),
            (UIApplication.didEnterBackgroundNotification, "background", .background),
            (UIApplication.willEnterForegroundNotification, "foreground", nil),
            (UIApplication.didBecomeActiveNotification, "active", .active),
        ]
        appStateObservers = events.map { name, label, phase in
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self, logger] _ in
                logger.notice("App state \(label, privacy: .public) during stream")
                guard let self, let phase, phase != latestScenePhase else { return }
                handleScenePhase(phase)
            }
        }
    }

    private func markMediaTransportConnected() {
        mediaTransportConnected = true
        setAntiAfkEnabled(liveSettings.showAntiAfkIndicator)
        iceDisconnectWorkItem?.cancel()
        iceDisconnectWorkItem = nil
        mediaLivenessWatchdog.markConnected(now: ProcessInfo.processInfo.systemUptime)
    }

    private func markMediaTransportDisconnected() {
        mediaTransportConnected = false
        mediaLivenessWatchdog.reset()
    }

    private func scheduleIceDisconnectRecovery() {
        guard iceDisconnectWorkItem == nil else { return }
        let item = DispatchWorkItem { [weak self] in
            Task { @MainActor in
                guard let self, !self.stopped, !self.mediaTransportConnected else { return }
                self.iceDisconnectWorkItem = nil
                let reason = "ICE connection failed after disconnect"
                if !self.requestSelectedVideoProfileRetry(reason) { self.fail(reason) }
            }
        }
        iceDisconnectWorkItem = item
        workQueue.asyncAfter(
            deadline: .now() + NativeStreamTransportPolicy.iceDisconnectedGrace,
            execute: item
        )
    }

    private func reconnectAfterBackgroundIfNeeded() {
        guard needsForegroundReconnect else { return }
        needsForegroundReconnect = false
        guard let onRetry = autoRetry else { return }
        updateStatus("Reconnecting", detail: "App returned from background")
        logger.warning("Restarting native streamer after background interruption")
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { [weak self] in
            guard let self, !self.stopped else { return }
            self.stop()
            onRetry()
        }
    }

    private var allowsUnsafeCodecDiagnostics: Bool {
        ProcessInfo.processInfo.arguments.contains("--opennow-allow-unsafe-codecs")
            || ProcessInfo.processInfo.environment["OPENNOW_ALLOW_UNSAFE_CODECS"] == "1"
    }

    nonisolated static func effectiveProfile(for session: ActiveSession, settings: AppSettings, membershipTier: String? = nil) -> StreamVideoProfile {
        var profile = StreamSettingsResolver.profile(for: settings, membershipTier: membershipTier)
        if let resolution = session.negotiatedStreamProfile?.resolution,
           let parsed = parseResolution(resolution) {
            profile = StreamVideoProfile(
                width: parsed.width,
                height: parsed.height,
                fps: session.negotiatedStreamProfile?.fps ?? profile.fps,
                maxBitrateKbps: profile.maxBitrateKbps
            )
        }
        return profile
    }

    private nonisolated static func parseResolution(_ value: String) -> (width: Int, height: Int)? {
        let parts = value.split(separator: "x", maxSplits: 1).map(String.init)
        guard parts.count == 2,
              let width = Int(parts[0]),
              let height = Int(parts[1]),
              width > 0,
              height > 0 else {
            return nil
        }
        return (width, height)
    }

    private func setIdleTimerDisabled(_ disabled: Bool) {
        UIApplication.shared.isIdleTimerDisabled = disabled
    }

    private func parseHapticsMessage(_ data: Data) {
        guard let command = NativeStreamHapticsParser.parse(data) else { return }
        inputBridge.applyRumble(
            controllerId: command.controllerId,
            weakMagnitude: command.weakMagnitude,
            strongMagnitude: command.strongMagnitude
        )
    }

    private var nativeAudioDeviceAvailable: Bool {
        #if targetEnvironment(simulator)
        false
        #else
        true
        #endif
    }

    private var shouldPlayAudio: Bool {
        nativeAudioDeviceAvailable && !streamerPreferences.audioMuted
    }

    private func configureStreamAudioPlayback() {
        guard shouldPlayAudio else {
            playbackAudioDevice?.setPlaybackEnabled(false)
            streamAudioPlaybackConfigured = false
            log("WebRTC audio held disabled")
            return
        }
        playbackAudioDevice?.setPlaybackEnabled(true)
        streamAudioPlaybackConfigured = true
        log("WebRTC media playback enabled")
    }

    private func applyLiveAudioPreference() {
        if let nativeNVST {
            let muted = streamerPreferences.audioMuted
            Task { await nativeNVST.setAudioMuted(muted) }
            return
        }
        if mutedAudioDevice != nil {
            log("WebRTC audio held disabled until stream restart")
            return
        }

        guard shouldPlayAudio else {
            audioTrack?.isEnabled = false
            teardownStreamAudioPlayback()
            log("WebRTC audio held disabled")
            return
        }

        configureStreamAudioPlayback()
        audioTrack?.isEnabled = true
    }

    private func startAudioSessionObservation() {
        guard audioSessionObservers.isEmpty else { return }
        let center = NotificationCenter.default
        let names: [Notification.Name] = [
            AVAudioSession.routeChangeNotification,
            AVAudioSession.interruptionNotification,
            AVAudioSession.mediaServicesWereResetNotification
        ]
        audioSessionObservers = names.map { name in
            center.addObserver(forName: name, object: nil, queue: .main) { [weak self] notification in
                Task { @MainActor [weak self] in
                    self?.handleAudioSessionNotification(notification)
                }
            }
        }
    }

    private func stopAudioSessionObservation() {
        let center = NotificationCenter.default
        audioSessionObservers.forEach(center.removeObserver)
        audioSessionObservers.removeAll(keepingCapacity: false)
    }

    private func handleAudioSessionNotification(_ notification: Notification) {
        guard !stopped else { return }
        if notification.name == AVAudioSession.interruptionNotification,
           let rawType = notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
           AVAudioSession.InterruptionType(rawValue: rawType) == .began {
            log("Audio session interrupted")
            return
        }

        let reason: String
        switch notification.name {
        case AVAudioSession.routeChangeNotification: reason = "route changed"
        case AVAudioSession.mediaServicesWereResetNotification: reason = "media services reset"
        default: reason = "interruption ended"
        }
        // Setting a category or activating a route can itself emit route notifications. Coalesce
        // those callbacks instead of recursively rebuilding the audio unit on the main actor.
        audioSessionRecoveryTask?.cancel()
        audioSessionRecoveryTask = Task { @MainActor [weak self] in
            do {
                try await Task.sleep(nanoseconds: 120_000_000)
            } catch {
                return
            }
            guard let self, !self.stopped else { return }
            self.playbackAudioDevice?.recoverAudioOutput()
            self.configureStreamAudioPlayback()
            self.audioTrack?.isEnabled = self.shouldPlayAudio
            self.log("Audio session recovered after \(reason)")
        }
    }

    private func teardownStreamAudioPlayback() {
        guard streamAudioPlaybackConfigured else { return }
        playbackAudioDevice?.setPlaybackEnabled(false)
        streamAudioPlaybackConfigured = false
    }
}

extension NativeStreamCoordinator: NativeStreamInputSink {
    nonisolated func sendReliableInput(_ data: Data) {
        let enqueuedAt = ProcessInfo.processInfo.systemUptime
        Task { @MainActor in
            if let nativeNVST = self.nativeNVST {
                if await nativeNVST.send(data, enqueuedAt: enqueuedAt) { self.reliableInputPackets += 1 }
                return
            }
            guard self.reliableInputChannel?.readyState == .open else { return }
            if self.reliableInputChannel?.sendData(RTCDataBuffer(data: data, isBinary: true)) == true {
                self.reliableInputPackets += 1
            }
        }
    }

    nonisolated func sendPartiallyReliableInput(_ data: Data) {
        let enqueuedAt = ProcessInfo.processInfo.systemUptime
        Task { @MainActor in
            if let nativeNVST = self.nativeNVST {
                if await nativeNVST.send(data, enqueuedAt: enqueuedAt) { self.partiallyReliableInputPackets += 1 }
                return
            }
            if self.partiallyReliableInputChannel?.readyState == .open {
                if self.partiallyReliableInputChannel?.sendData(RTCDataBuffer(data: data, isBinary: true)) == true {
                    self.partiallyReliableInputPackets += 1
                }
            } else if self.reliableInputChannel?.readyState == .open {
                if self.reliableInputChannel?.sendData(RTCDataBuffer(data: data, isBinary: true)) == true {
                    self.reliableInputPackets += 1
                }
            }
        }
    }

    nonisolated func logInputEvent(_ message: String) {
        Task { @MainActor in
            self.log(message)
        }
    }
}

extension NativeStreamCoordinator: URLSessionWebSocketDelegate {
    nonisolated func urlSession(_ session: URLSession, task: URLSessionTask,
                               didFinishCollecting metrics: URLSessionTaskMetrics) {
        guard let rawID = task.taskDescription, let id = UUID(uuidString: rawID) else { return }
        let transaction = metrics.transactionMetrics.last
        func milliseconds(_ start: Date?, _ end: Date?) -> String {
            guard let start, let end else { return "unavailable" }
            return String(Int(clamping: Int64(max(0, min(3_600_000, end.timeIntervalSince(start) * 1000)))))
        }
        let timing = "dnsMs=\(milliseconds(transaction?.domainLookupStartDate, transaction?.domainLookupEndDate)) "
            + "connectMs=\(milliseconds(transaction?.connectStartDate, transaction?.connectEndDate)) "
            + "tlsMs=\(milliseconds(transaction?.secureConnectionStartDate, transaction?.secureConnectionEndDate))"
        let httpStatus = (transaction?.response as? HTTPURLResponse)?.statusCode
        Task { @MainActor in
            StreamConnectionDiagnostics.shared.update(id) { $0.timing = timing; $0.httpStatus = httpStatus }
        }
    }

    nonisolated func urlSession(
        _ session: URLSession,
        webSocketTask: URLSessionWebSocketTask,
        didOpenWithProtocol protocol: String?
    ) {
        Task { @MainActor in
            guard !self.stopped, self.webSocket === webSocketTask else { return }
            StreamConnectionDiagnostics.shared.update(self.connectionDiagnosticID) { $0.stage = "socket_open" }
            self.updateStatus("Signaling connected", detail: "Waiting for offer")
            self.sendPeerInfo()
            self.startSignalingHeartbeat()
        }
    }

    nonisolated func urlSession(
        _ session: URLSession,
        webSocketTask: URLSessionWebSocketTask,
        didCloseWith closeCode: URLSessionWebSocketTask.CloseCode,
        reason: Data?
    ) {
        Task { @MainActor in
            guard !self.stopped, self.webSocket === webSocketTask else { return }
            StreamConnectionDiagnostics.shared.update(self.connectionDiagnosticID) { $0.closeCode = closeCode.rawValue; $0.stage = "closed" }
            let reason = "Signaling closed: \(closeCode.rawValue)"
            self.handleSignalingFailure(reason, task: webSocketTask)
        }
    }
}

extension NativeStreamCoordinator: RTCPeerConnectionDelegate {
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didChange stateChanged: RTCSignalingState) {}
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didAdd stream: RTCMediaStream) {
        Task { @MainActor in
            guard self.peerConnection === peerConnection else { return }
            if let track = stream.videoTracks.first {
                self.setVideoTrack(track)
            }
            if let track = stream.audioTracks.first {
                self.setAudioTrack(track)
            }
        }
    }
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didRemove stream: RTCMediaStream) {}
    nonisolated func peerConnectionShouldNegotiate(_ peerConnection: RTCPeerConnection) {}
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didChange newState: RTCIceConnectionState) {
        Task { @MainActor in
            guard self.peerConnection === peerConnection else { return }
            switch newState {
            case .connected, .completed:
                self.markMediaTransportConnected()
                self.updateStatus("Media connected", detail: "Waiting for video")
            case .failed:
                self.markMediaTransportDisconnected()
                self.iceDisconnectWorkItem?.cancel()
                self.iceDisconnectWorkItem = nil
                if !self.requestSelectedVideoProfileRetry("ICE connection failed") {
                    self.fail("ICE connection failed")
                }
            case .disconnected:
                self.markMediaTransportDisconnected()
                self.updateStatus("Reconnecting", detail: "ICE disconnected")
                self.scheduleIceDisconnectRecovery()
            case .new, .checking, .closed:
                self.markMediaTransportDisconnected()
            default:
                break
            }
        }
    }
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didChange newState: RTCIceGatheringState) {}
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didGenerate candidate: RTCIceCandidate) {
        Task { @MainActor in
            guard self.peerConnection === peerConnection else { return }
            self.sendLocalIceCandidate(candidate)
        }
    }
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didRemove candidates: [RTCIceCandidate]) {}
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didOpen dataChannel: RTCDataChannel) {
        Task { @MainActor in
            guard self.peerConnection === peerConnection else { return }
            dataChannel.delegate = self
            if dataChannel.label == "control_channel" {
                self.controlChannel = dataChannel
            }
        }
    }
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didChange stateChanged: RTCPeerConnectionState) {
        Task { @MainActor in
            guard self.peerConnection === peerConnection else { return }
            switch stateChanged {
            case .connected:
                self.updateStatus("Peer connected", detail: "Waiting for video")
            case .failed:
                if !self.requestSelectedVideoProfileRetry("Peer connection failed") {
                    self.fail("Peer connection failed")
                }
            case .disconnected:
                self.updateStatus("Reconnecting", detail: "Peer connection disconnected")
            case .closed:
                break
            default:
                break
            }
        }
    }
    nonisolated func peerConnection(_ peerConnection: RTCPeerConnection, didAdd receiver: RTCRtpReceiver, streams mediaStreams: [RTCMediaStream]) {
        Task { @MainActor in
            guard self.peerConnection === peerConnection else { return }
            if let track = receiver.track as? RTCVideoTrack {
                self.setVideoTrack(track)
            } else if let track = receiver.track as? RTCAudioTrack {
                self.setAudioTrack(track)
            }
        }
    }
    nonisolated func peerConnection(
        _ peerConnection: RTCPeerConnection,
        didStartReceivingOn transceiver: RTCRtpTransceiver
    ) {
        Task { @MainActor in
            guard self.peerConnection === peerConnection else { return }
            if let track = transceiver.receiver.track as? RTCVideoTrack {
                self.setVideoTrack(track)
            } else if let track = transceiver.receiver.track as? RTCAudioTrack {
                self.setAudioTrack(track)
            }
        }
    }
}

extension NativeStreamCoordinator: RTCVideoViewDelegate {
    nonisolated func videoView(_ videoView: any RTCVideoRenderer, didChangeVideoSize size: CGSize) {
        Task { @MainActor in
            self.updateRenderedVideoSize(size)
            self.log("Native video size changed \(Int(size.width))x\(Int(size.height))")
        }
    }
}

extension NativeStreamCoordinator: RTCDataChannelDelegate {
    nonisolated func dataChannelDidChangeState(_ dataChannel: RTCDataChannel) {
        Task { @MainActor in
            if dataChannel.readyState == .open {
                if dataChannel === self.reliableInputChannel {
                    self.inputBridge.primeReliableChannel()
                    self.log("Reliable input channel open")
                    // One line per session recording the catalog signal and the decision it
                    // produced, so a "touch did not work" report can be answered without guessing.
                    self.log(
                        NativeTouchSupport.diagnostics(
                            game: self.session.game,
                            enabled: self.nativeTouchActive,
                            provisioned: self.session.touchProvisioned ?? true
                        )
                    )
                } else if dataChannel === self.partiallyReliableInputChannel {
                    self.log("Partially reliable input channel open")
                } else if dataChannel.label == "control_channel" {
                    self.log("Control channel open")
                }
            }
        }
    }

    nonisolated func dataChannel(_ dataChannel: RTCDataChannel, didReceiveMessageWith buffer: RTCDataBuffer) {
        Task { @MainActor in
            if buffer.isBinary {
                if dataChannel === self.reliableInputChannel,
                   let version = self.inputBridge.handleServerHandshake(buffer.data) {
                    self.log("Input handshake applied protocol=\(version) bytes=\(buffer.data.count)")
                    return
                }
                self.parseHapticsMessage(buffer.data)
            } else if let text = String(data: buffer.data, encoding: .utf8),
                      text.contains("request_keyframe") {
                self.log("Control channel requested keyframe")
            }
        }
    }
}

private final class NativeStreamVideoSink: NSObject, RTCVideoRenderer {
    var onFrame: ((Int, CGSize, String) -> Void)?

    private weak var renderView: NativeStreamRenderView?
    private let lock = NSLock()
    private var frameCount = 0
    private var lastSize: CGSize = .zero

    func attach(renderView: NativeStreamRenderView) {
        lock.lock()
        self.renderView = renderView
        frameCount = 0
        lastSize = .zero
        lock.unlock()
    }

    func detach() {
        lock.lock()
        renderView = nil
        frameCount = 0
        lastSize = .zero
        lock.unlock()
    }

    func setSize(_ size: CGSize) {
        lock.lock()
        lastSize = size
        let target = renderView
        lock.unlock()
        target?.setSize(size)
    }

    func renderFrame(_ frame: RTCVideoFrame?) {
        lock.lock()
        frameCount += 1
        let count = frameCount
        let size = CGSize(
            width: frame.map { CGFloat($0.width) } ?? lastSize.width,
            height: frame.map { CGFloat($0.height) } ?? lastSize.height
        )
        let target = renderView
        lock.unlock()

        target?.renderFrame(frame)
        if count <= 3 || count.isMultiple(of: 60) {
            let colorMode = (frame?.buffer as? RTCCVPixelBuffer).map { NativeStreamHDRTransfer.colorMode(in: $0.pixelBuffer) } ?? (frame == nil ? "--" : "8-bit SDR")
            onFrame?(count, size, colorMode)
        }
    }

}

private struct NativeStreamVideoView: UIViewRepresentable, Equatable {
    let coordinator: NativeStreamCoordinator

    static func == (lhs: Self, rhs: Self) -> Bool { lhs.coordinator === rhs.coordinator }

    func makeUIView(context: Context) -> NativeStreamRenderView {
        let view = NativeStreamRenderView(frame: .zero)
        coordinator.attachRenderer(view)
        return view
    }

    func updateUIView(_ uiView: NativeStreamRenderView, context: Context) {
        coordinator.attachRenderer(uiView)
    }
}

private final class NativeStreamRenderView: UIView {
    private let videoContainerView = UIView(frame: .zero)
    private let metalVideoView = RTCMTLVideoView(frame: .zero)
    private let rendererStateLock = NSLock()
    private var filteredMetalView: NativeStreamFilteredMetalView?
    private var filteredRendererActive = false
    private var stretchStreamToFill = false
    private var videoCodec: NativeStreamVideoCodec = .h264
    private var streamSharpeningEnabled = false
    private var streamSharpeningAmount = 0.25
    private var metal4Enabled = false
    private var upscalingEnabled = false
    private var evenFramePacing = true
    private var streamFPS = 60
    var videoEffectsStatus: String { filteredMetalView?.videoEffectsStatus ?? "" }
    var presentationRates: NativeStreamPresentationRates? {
        filteredRendererActive ? filteredMetalView?.presentationRates : nil
    }
    func drainFrameCadence() -> (arrived: NativeStreamFrameCadence, shown: NativeStreamFrameCadence)? {
        filteredRendererActive ? filteredMetalView?.drainFrameCadence() : nil
    }

    func drainLateFrames() -> (count: Int, longestMs: Double)? {
        filteredRendererActive ? filteredMetalView?.drainLateFrames() : nil
    }

    /// Holds frames back to smooth over pauses. Only the filtered renderer paces its own frames;
    /// returns false when it is not the one in use.
    @discardableResult
    func setPlayoutDelay(_ seconds: TimeInterval) -> Bool {
        rendererStateLock.lock()
        let active = filteredRendererActive
        let filtered = filteredMetalView
        rendererStateLock.unlock()
        filtered?.setPlayoutDelay(active ? seconds : 0)
        return active && filtered != nil
    }

    func setVideoCodec(_ codec: NativeStreamVideoCodec) {
        rendererStateLock.lock()
        videoCodec = codec
        rendererStateLock.unlock()
        if shouldRequestFilteredRenderer { ensureFilteredMetalView() }
        updateRendererVisibility()
    }

    func setStreamFrameRate(_ fps: Int) {
        streamFPS = fps
        filteredMetalView?.setStreamFrameRate(fps)
    }

    func setVideoEffects(upscaling: Bool, metal4: Bool) {
        metal4Enabled = metal4
        upscalingEnabled = upscaling
        if upscaling { ensureFilteredMetalView() }
        filteredMetalView?.setVideoEffects(upscaling: upscaling, metal4: metal4)
        updateRendererVisibility()
    }

    func setEvenFramePacing(_ enabled: Bool) {
        evenFramePacing = enabled
        filteredMetalView?.evenFramePacing = enabled
    }
    private var viewportTransformScale: CGFloat = 1
    private var viewportTransformOffset: CGSize = .zero
    private var filteredRendererCreationScheduled = false

    var metalDelegate: RTCVideoViewDelegate? {
        get { metalVideoView.delegate }
        set { metalVideoView.delegate = newValue }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .black
        isOpaque = true
        clipsToBounds = true
        videoContainerView.backgroundColor = .black
        videoContainerView.isUserInteractionEnabled = false
        addSubview(videoContainerView)
        metalVideoView.videoContentMode = .scaleAspectFit
        metalVideoView.backgroundColor = .black
        metalVideoView.isEnabled = true
        videoContainerView.addSubview(metalVideoView)
        #if targetEnvironment(simulator)
        ensureFilteredMetalView()
        #endif
        updateRendererVisibility()
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        videoContainerView.bounds = CGRect(origin: .zero, size: bounds.size)
        videoContainerView.center = CGPoint(x: bounds.midX, y: bounds.midY)
        metalVideoView.frame = videoContainerView.bounds
        filteredMetalView?.frame = videoContainerView.bounds
        applyViewportTransform()
    }

    func setSize(_ size: CGSize) {
        metalVideoView.setSize(size)
    }

    func renderFrame(_ frame: RTCVideoFrame?) {
        rendererStateLock.lock()
        let useFilteredRenderer = filteredRendererActive
        let filtered = filteredMetalView
        let shouldRetryFilteredRenderer = shouldRequestFilteredRenderer
            && filtered == nil
            && !filteredRendererCreationScheduled
        if shouldRetryFilteredRenderer {
            filteredRendererCreationScheduled = true
        }
        rendererStateLock.unlock()

        if useFilteredRenderer, let filtered {
            filtered.display(frame: frame)
        } else {
            metalVideoView.renderFrame(frame)
        }
        if shouldRetryFilteredRenderer {
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                self.ensureFilteredMetalView()
                self.rendererStateLock.lock()
                let rendererCreated = self.filteredMetalView != nil
                self.rendererStateLock.unlock()
                self.updateRendererVisibility()
                if rendererCreated {
                    self.rendererStateLock.lock()
                    self.filteredRendererCreationScheduled = false
                    self.rendererStateLock.unlock()
                } else {
                    // Avoid retrying once per decoded frame if Metal is briefly unavailable.
                    DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
                        guard let self else { return }
                        self.rendererStateLock.lock()
                        self.filteredRendererCreationScheduled = false
                        self.rendererStateLock.unlock()
                    }
                }
            }
        }
    }

    func setStretchStreamToFill(_ enabled: Bool) {
        stretchStreamToFill = enabled
        metalVideoView.videoContentMode = enabled ? .scaleToFill : .scaleAspectFit
        rendererStateLock.lock()
        let filtered = filteredMetalView
        rendererStateLock.unlock()
        filtered?.stretchToFill = enabled
    }

    func setStreamSharpening(enabled: Bool, amount: Double) {
        streamSharpeningEnabled = enabled
        streamSharpeningAmount = min(max(amount, 0), 1)
        if shouldRequestFilteredRenderer {
            ensureFilteredMetalView()
        }
        filteredMetalView?.sharpeningAmount = enabled ? streamSharpeningAmount : 0
        updateRendererVisibility()
    }

    func setViewportTransform(scale: CGFloat, offset: CGSize) {
        viewportTransformScale = min(max(scale, 1), 3)
        viewportTransformOffset = viewportTransformScale <= 1.001 ? .zero : offset
        applyViewportTransform()
    }

    private func applyViewportTransform() {
        videoContainerView.transform = CGAffineTransform(
            a: viewportTransformScale,
            b: 0,
            c: 0,
            d: viewportTransformScale,
            tx: viewportTransformOffset.width,
            ty: viewportTransformOffset.height
        )
    }

    private var shouldRequestFilteredRenderer: Bool {
        upscalingEnabled || nativeStreamShouldUseFilteredRenderer(
            osMajorVersion: ProcessInfo.processInfo.operatingSystemVersion.majorVersion,
            videoCodec: videoCodec,
            streamSharpeningEnabled: streamSharpeningEnabled,
            isSimulator: {
                #if targetEnvironment(simulator)
                true
                #else
                false
                #endif
            }()
        )
    }

    private func ensureFilteredMetalView() {
        guard filteredMetalView == nil,
              let filtered = NativeStreamFilteredMetalView.make() else {
            return
        }
        filtered.frame = videoContainerView.bounds
        filtered.stretchToFill = stretchStreamToFill
        filtered.sharpeningAmount = streamSharpeningEnabled ? streamSharpeningAmount : 0
        filtered.setStreamFrameRate(streamFPS)
        filtered.setVideoEffects(upscaling: upscalingEnabled, metal4: metal4Enabled)
        filtered.evenFramePacing = evenFramePacing
        filtered.isHidden = true
        videoContainerView.addSubview(filtered)
        rendererStateLock.lock()
        filteredMetalView = filtered
        rendererStateLock.unlock()
    }

    private func updateRendererVisibility() {
        let filteredActive = shouldRequestFilteredRenderer && filteredMetalView != nil
        rendererStateLock.lock()
        filteredRendererActive = filteredActive
        rendererStateLock.unlock()
        metalVideoView.isEnabled = !filteredActive
        metalVideoView.isHidden = filteredActive
        filteredMetalView?.isHidden = !filteredActive
    }
}

/// Core Image + Metal presents HEVC frames and provides the fallback for CoreSimulator,
/// iOS 26+ runtimes, and optional effects on older devices.
/// Bridge software-decoded WebRTC I420 frames to the NV12 IOSurface used by Core Image.
final class NativeStreamFramePixelBufferBridge {
    private let lock = NSLock()
    private var pool: CVPixelBufferPool?
    private var poolSize = CGSize.zero

    func pixelBuffer(for frame: RTCVideoFrame) -> CVPixelBuffer? {
        if let native = frame.buffer as? RTCCVPixelBuffer { return native.pixelBuffer }
        let i420 = frame.buffer.toI420()
        let width = Int(i420.width), height = Int(i420.height)
        guard width > 0, height > 0 else { return nil }
        lock.lock()
        defer { lock.unlock() }
        if pool == nil || poolSize != CGSize(width: width, height: height) {
            let attributes: [CFString: Any] = [
                kCVPixelBufferWidthKey: width, kCVPixelBufferHeightKey: height,
                kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                kCVPixelBufferMetalCompatibilityKey: true,
                kCVPixelBufferIOSurfacePropertiesKey: [:]
            ]
            var nextPool: CVPixelBufferPool?
            guard CVPixelBufferPoolCreate(nil, nil, attributes as CFDictionary, &nextPool) == kCVReturnSuccess else { return nil }
            pool = nextPool
            poolSize = CGSize(width: width, height: height)
        }
        guard let pool else { return nil }
        var buffer: CVPixelBuffer?
        // Bound buffers still owned by pending GPU work; drop a frame instead of growing indefinitely.
        let limits = [kCVPixelBufferPoolAllocationThresholdKey: 6] as CFDictionary
        guard CVPixelBufferPoolCreatePixelBufferWithAuxAttributes(nil, pool, limits, &buffer) == kCVReturnSuccess,
              let buffer, CVPixelBufferLockBaseAddress(buffer, []) == kCVReturnSuccess else { return nil }
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        guard let y = CVPixelBufferGetBaseAddressOfPlane(buffer, 0),
              let uv = CVPixelBufferGetBaseAddressOfPlane(buffer, 1) else { return nil }
        let yStride = CVPixelBufferGetBytesPerRowOfPlane(buffer, 0)
        for row in 0..<height {
            memcpy(y.advanced(by: row * yStride), i420.dataY.advanced(by: row * Int(i420.strideY)), width)
        }
        let chromaWidth = Int(i420.chromaWidth), chromaHeight = Int(i420.chromaHeight)
        var u = vImage_Buffer(data: UnsafeMutableRawPointer(mutating: i420.dataU), height: vImagePixelCount(chromaHeight), width: vImagePixelCount(chromaWidth), rowBytes: Int(i420.strideU))
        var v = vImage_Buffer(data: UnsafeMutableRawPointer(mutating: i420.dataV), height: vImagePixelCount(chromaHeight), width: vImagePixelCount(chromaWidth), rowBytes: Int(i420.strideV))
        let status = withUnsafePointer(to: &u) { uPointer in
            withUnsafePointer(to: &v) { vPointer in
                var sources: [UnsafePointer<vImage_Buffer>?] = [uPointer, vPointer]
                var channels: [UnsafeMutableRawPointer?] = [uv, uv.advanced(by: 1)]
                return sources.withUnsafeMutableBufferPointer { sourcePointers in
                    channels.withUnsafeMutableBufferPointer { destinationPointers in
                        vImageConvert_PlanarToChunky8(sourcePointers.baseAddress!, destinationPointers.baseAddress!, 2, 2,
                            vImagePixelCount(chromaWidth), vImagePixelCount(chromaHeight),
                            CVPixelBufferGetBytesPerRowOfPlane(buffer, 1), vImage_Flags(kvImageNoFlags))
                    }
                }
            }
        }
        guard status == kvImageNoError else { return nil }
        CVBufferSetAttachment(buffer, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2, .shouldPropagate)
        return buffer
    }
}

/// A bounded renderer mailbox: producers overwrite pending work while the GPU is busy.
/// Conversion is deferred until a display tick can submit the newest frame.
/// All mailbox state is lock-protected; producers must not mutate offered frames.
final class NativeStreamLatestFrameMailbox<Frame>: @unchecked Sendable {
    struct Entry {
        let frame: Frame
        /// When the frame may be shown, on the `CACurrentMediaTime` clock. Zero means at once.
        var due: TimeInterval = 0
        /// When the frame came out of the decoder, on the same clock.
        var arrival: TimeInterval = 0
    }

    /// While frames are held back, the most already-due frames kept waiting: a longer backlog is
    /// shown late anyway, so its oldest are dropped.
    private let dueBacklog = 2
    private let lock = NSLock()
    private let maximumInFlight: Int
    private var pending: [Entry] = []
    private var capacity = 1
    private var inFlight = 0

    init(maximumInFlight: Int = 2) {
        precondition(maximumInFlight > 0)
        self.maximumInFlight = maximumInFlight
    }

    /// How many frames may wait for a display tick. With one, a frame that arrives just behind
    /// another replaces it and is the only one shown. With two, both are shown, a tick apart.
    func setCapacity(_ capacity: Int) {
        lock.lock()
        defer { lock.unlock() }
        self.capacity = max(1, capacity)
        if pending.count > self.capacity { pending.removeFirst(pending.count - self.capacity) }
    }

    /// Whether the frame pushed out one that was still waiting to be shown.
    @discardableResult
    func offer(_ frame: Frame, due: TimeInterval = 0, arrival: TimeInterval = 0) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        pending.append(Entry(frame: frame, due: due, arrival: arrival))
        guard pending.count > capacity else { return false }
        pending.removeFirst(pending.count - capacity)
        return true
    }

    var hasPending: Bool {
        lock.lock(); defer { lock.unlock() }
        return !pending.isEmpty
    }

    /// How many frames are waiting and when the oldest of them arrived.
    var waiting: (count: Int, oldestArrival: TimeInterval) {
        lock.lock(); defer { lock.unlock() }
        return (pending.count, pending.first?.arrival ?? 0)
    }

    /// Whether the oldest waiting frame may be shown at `now`.
    func hasDue(at now: TimeInterval) -> Bool {
        lock.lock(); defer { lock.unlock() }
        return pending.first.map { $0.due <= now } ?? false
    }

    /// Lets every held frame be shown at once, for when holding stops.
    func releaseHeldFrames() {
        lock.lock(); defer { lock.unlock() }
        for index in pending.indices { pending[index].due = 0 }
    }

    /// The oldest waiting frame that may be shown at `now`.
    func take(now: TimeInterval = .infinity) -> Entry? {
        lock.lock()
        defer { lock.unlock() }
        guard inFlight < maximumInFlight, let first = pending.first, first.due <= now else { return nil }
        let dueCount = pending.prefix { $0.due <= now }.count
        if dueCount > dueBacklog { pending.removeFirst(dueCount - dueBacklog) }
        inFlight += 1
        return pending.removeFirst()
    }

    func complete() {
        lock.lock()
        precondition(inFlight > 0)
        inFlight -= 1
        lock.unlock()
    }
}

/// When to show a frame so that frames reaching the device in bursts are shown at the pace they
/// were captured.
///
/// A frame is due `delay` after the moment it would have arrived had it come as quickly as the
/// quickest frame lately: its capture time (the stream's 90 kHz timestamp) plus the shortest
/// capture-to-arrival time of the last two seconds. That is never later than `delay` after its
/// own arrival, and with no delay never later than its arrival, so it is then shown at once.
struct NativeStreamPlayoutSchedule {
    static let window: TimeInterval = 2
    static let clockRate = 90_000.0

    private var mediaTicks: Int64 = 0
    private var lastTimestamp: UInt32?
    /// How much later than the quickest frame of the window the last frame arrived.
    private(set) var lastLateness: TimeInterval = 0
    /// How long after the frame before it the last frame was captured; zero for the first.
    private(set) var lastCaptureGap: TimeInterval = 0
    /// Arrivals in the window whose capture-to-arrival time no later arrival has beaten, in order:
    /// the first is the window's shortest.
    private var transits: [(arrival: TimeInterval, transit: TimeInterval)] = []

    mutating func due(arrival: TimeInterval, timestamp: UInt32, delay: TimeInterval) -> TimeInterval {
        let step = lastTimestamp.map { Int64(Int32(bitPattern: timestamp &- $0)) } ?? 0
        mediaTicks += step
        lastCaptureGap = Double(max(0, step)) / Self.clockRate
        lastTimestamp = timestamp
        let media = Double(mediaTicks) / Self.clockRate
        let transit = arrival - media
        while let last = transits.last, last.transit >= transit { transits.removeLast() }
        transits.append((arrival, transit))
        while let first = transits.first, first.arrival < arrival - Self.window { transits.removeFirst() }
        lastLateness = transit - transits[0].transit
        return media + transits[0].transit + delay
    }
}

/// Keeps frames a steady number of refreshes apart on a screen that refreshes faster than the
/// stream.
///
/// Frames leave the decoder a few milliseconds early or late. Shown at the first refresh after
/// they arrive, a frame that lands just before a refresh and the next that lands just after are
/// three refreshes apart, and the one after that only one: on a 120 Hz screen a 60 fps stream
/// then alternates 25 ms and 8 ms frames instead of holding each for 17 ms. So a frame that is
/// ready a refresh early waits for its own refresh. A late frame is still shown at once, and
/// every frame after it then waits the same way, which is what keeps the pace even.
///
/// The wait costs up to one refresh of delay while it lasts. It ends by itself: a frame that has
/// already waited its share, or has another behind it, is shown without waiting, and when every
/// frame has been early for `recoverAfter` the schedule moves one refresh earlier.
struct NativeStreamFramePacer {
    static let recoverAfter: TimeInterval = 3

    private var lastShown: TimeInterval?
    /// Frames in a row that had to wait, and whether the frame now waiting already has.
    private var earlyRun = 0
    private var waited = false

    /// Whether the oldest waiting frame should be drawn for the refresh at `target`.
    /// `waiting` is how many frames are ready and `age` how long the oldest has been; `refresh`
    /// and `frame` are the screen's and the stream's intervals.
    mutating func shouldShow(target: TimeInterval, refresh: TimeInterval, frame: TimeInterval,
                             waiting: Int, age: TimeInterval) -> Bool {
        guard refresh > 0, frame >= refresh * 1.5, let lastShown, target > lastShown,
              target - lastShown < frame * 4 else { return true }
        let early = lastShown + frame - target
        // Within half a refresh of its turn, or past it.
        guard early > refresh / 2 else { return true }
        // A frame that queued behind another has waited already; holding it too would leave the
        // picture a whole frame behind.
        guard waiting < 2, age < frame - refresh else { return true }
        if Double(earlyRun) * frame >= Self.recoverAfter, early <= refresh * 1.5 {
            earlyRun = 0
            return true
        }
        waited = true
        return false
    }

    /// The frame was drawn for the refresh at `target`.
    mutating func shown(target: TimeInterval) {
        earlyRun = waited ? earlyRun + 1 : 0
        waited = false
        lastShown = target
    }

    mutating func reset() { self = NativeStreamFramePacer() }
}

/// Decides when to hold frames back to smooth over Wi-Fi pauses, and by how much.
///
/// Apple's peer-to-peer Wi-Fi, once something nearby starts it, takes the radio off the network's
/// channel about twice a second for ~100 ms, for a minute or so. Frames then arrive in bursts and
/// most of a burst is never shown. Holding frames back by a little more than the pauses shows
/// them evenly instead. That costs the same amount of latency, so it is only done while pauses
/// keep happening: from the second second in a row with one, until five quiet seconds.
struct NativeStreamWiFiPauseSmoothing {
    static let pauseMilliseconds = 80.0
    static let engageAfterSeconds = 2
    static let releaseAfterSeconds = 5
    static let marginMilliseconds = 15.0
    static let delayRange = 60.0...150.0

    private(set) var delayMilliseconds = 0.0
    private var secondsWithPauses = 0
    private var quietSeconds = 0
    private var longestPause = 0.0

    /// One second of readings: the longest stretch the socket received nothing. Returns the delay
    /// to hold frames by, in milliseconds; zero when not smoothing.
    mutating func record(longestSilenceMilliseconds: Double) -> Double {
        if longestSilenceMilliseconds >= Self.pauseMilliseconds {
            secondsWithPauses += 1
            quietSeconds = 0
            longestPause = max(longestPause, longestSilenceMilliseconds)
            if delayMilliseconds > 0 || secondsWithPauses >= Self.engageAfterSeconds {
                delayMilliseconds = min(max(longestPause + Self.marginMilliseconds, Self.delayRange.lowerBound),
                                        Self.delayRange.upperBound)
            }
        } else {
            quietSeconds += 1
            secondsWithPauses = 0
            if delayMilliseconds > 0, quietSeconds >= Self.releaseAfterSeconds { delayMilliseconds = 0 }
            if delayMilliseconds == 0 { longestPause = 0 }
        }
        return delayMilliseconds
    }
}

enum NativeStreamHDRTransfer {
    case sdr, pq, hlg

    static func colorMode(in buffer: CVPixelBuffer) -> String {
        let format = CVPixelBufferGetPixelFormatType(buffer)
        let chroma = NativeStreamTenBitSurface.chroma(format)
        let depth = chroma.map { $0 == "4:2:0" ? "10-bit" : "10-bit \($0)" } ?? "8-bit"
        switch detect(in: buffer) {
        case .pq: return "\(depth) HDR PQ"
        case .hlg: return "\(depth) HDR HLG"
        case .sdr: return "\(depth) SDR"
        }
    }

    static func detect(in buffer: CVPixelBuffer) -> Self {
        let transfer = CVBufferCopyAttachment(buffer, kCVImageBufferTransferFunctionKey, nil) as? String
        if transfer == kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ as String { return .pq }
        if transfer == kCVImageBufferTransferFunction_ITU_R_2100_HLG as String { return .hlg }
        return .sdr
    }
}

private final class NativeStreamFilteredMetalView: UIView, MTKViewDelegate {
    var stretchToFill = false
    var sharpeningAmount = 0.0

    private let commandQueue: MTLCommandQueue
    private let metal4Presentation: NativeStreamMetal4Presentation
    private let ciContext: CIContext
    private let directHDR: NativeStreamHDRMetalRenderer?
    private var metal4HDRStorage: AnyObject?
    private var metal4EffectsStorage: AnyObject?
    private var metal4Disabled = false
    private let submissionTimeline: NativeStreamMetalFrameTimeline?
    private var rendererBackend = "Metal / Core Image"
    private var metal4UpscalingStatus: String?
    private let spatialUpscaler: NativeStreamSpatialUpscaler
    private var metal4Enabled = false
    private var upscalingEnabled = false
    private var suspendUpscalingUntil: CFTimeInterval = 0
    private var effectsGeneration: UInt64 = 0
    private var lastSubmissionQueue: NativeStreamSubmissionQueue?
    var presentationRates: NativeStreamPresentationRates? {
        presentations.rates(now:CACurrentMediaTime())
    }

    var videoEffectsStatus: String {
        var parts: [String] = ["Renderer: " + rendererBackend]
        if upscalingEnabled {
            parts.append("MetalFX: " + (CACurrentMediaTime() < suspendUpscalingUntil
                ? "Paused: processing error" : (metal4UpscalingStatus ?? spatialUpscaler.status)))
        }
        parts.append(evenFramePacing ? "Pacing: even" : "Pacing: off")
        return parts.joined(separator: " · ")
    }

    func setVideoEffects(upscaling: Bool, metal4: Bool) {
        metal4Enabled = metal4
        if metal4 { prepareMetal4IfNeeded() }
        guard upscalingEnabled != upscaling else { return }
        if !upscaling { spatialUpscaler.reset() }
        upscalingEnabled = upscaling
        effectsGeneration &+= 1
    }
    private let sharpeningFilter = CIFilter(name: "CISharpenLuminance")
    private var colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    private var hdrTransfer = NativeStreamHDRTransfer.sdr
    private let mtkView: MTKView
    private let frameBridge = NativeStreamFramePixelBufferBridge()
    private let frames = NativeStreamLatestFrameMailbox<RTCVideoFrame>(maximumInFlight: 3)
    private let gpuAdmission = DispatchSemaphore(value: 3)
    private let presentations = NativeStreamPresentationTracker()
    private let arrivals = NativeStreamFrameCadenceMeter()
    private var streamFPS = 60
    private var displayLink: CADisplayLink?
    private lazy var displayClock = DisplayClock(owner: self)
    private let playoutLock = NSLock()
    private var playout = NativeStreamPlayoutSchedule()
    private var playoutDelay: TimeInterval = 0
    /// Frames out of the decoder at least one 120 Hz refresh later than the stream's own pace, and
    /// the latest of them, since the last drain.
    private var lateFrames = 0
    private var longestLateness: TimeInterval = 0
    /// When the frame drawn now will reach the screen; frames due by then may be drawn.
    private var nextPresentationTime: CFTimeInterval = 0
    private var refreshInterval: CFTimeInterval = 0
    private var pacer = NativeStreamFramePacer()
    /// Whether frames are kept a steady number of refreshes apart (see `NativeStreamFramePacer`).
    var evenFramePacing = true {
        didSet { if evenFramePacing != oldValue { pacer.reset() } }
    }

    /// Frames that came out of the decoder late against the stream's pace, since the last call.
    func drainLateFrames() -> (count: Int, longestMs: Double) {
        playoutLock.lock(); defer { playoutLock.unlock() }
        defer { lateFrames = 0; longestLateness = 0 }
        return (lateFrames, longestLateness * 1_000)
    }

    /// Holds each frame back by `seconds` behind its capture pace; zero shows frames at once.
    func setPlayoutDelay(_ seconds: TimeInterval) {
        playoutLock.lock()
        let wasHolding = playoutDelay > 0
        playoutDelay = max(0, seconds)
        playoutLock.unlock()
        if wasHolding, seconds <= 0 { frames.releaseHeldFrames() }
    }

    private final class DisplayClock: NSObject {
        weak var owner: NativeStreamFilteredMetalView?
        init(owner: NativeStreamFilteredMetalView) { self.owner = owner }
        @objc func tick(_ link: CADisplayLink) { owner?.displayTick(link) }
    }

    deinit { displayLink?.invalidate() }

    static func make() -> NativeStreamFilteredMetalView? {
        guard let device = MTLCreateSystemDefaultDevice(),
              let queue = device.makeCommandQueue() else {
            return nil
        }
        return NativeStreamFilteredMetalView(device: device, commandQueue: queue)
    }

    private init(device: MTLDevice, commandQueue: MTLCommandQueue) {
        self.commandQueue = commandQueue
        metal4Presentation = NativeStreamMetal4Presentation(queue: commandQueue)
        directHDR = NativeStreamHDRMetalRenderer(device: device)
        if #available(iOS 26.0, *), NativeStreamMetal4HDRRenderer.isSupported(device:device) {
            submissionTimeline = NativeStreamMetalFrameTimeline(device:device)
        } else { submissionTimeline = nil }
        spatialUpscaler = NativeStreamSpatialUpscaler(device: device)
        ciContext = CIContext(mtlDevice: device, options: [.cacheIntermediates: false])
        mtkView = MTKView(frame: .zero, device: device)
        if let layer = mtkView.layer as? CAMetalLayer {
            layer.maximumDrawableCount = 3
        }
        super.init(frame: .zero)
        isOpaque = true
        backgroundColor = .black
        mtkView.framebufferOnly = false
        mtkView.isPaused = true
        mtkView.enableSetNeedsDisplay = false
        mtkView.clearColor = MTLClearColor(red: 0, green: 0, blue: 0, alpha: 1)
        mtkView.backgroundColor = .black
        mtkView.delegate = self
        addSubview(mtkView)
    }

    private var metal4PreparationStarted = false
    private func prepareMetal4IfNeeded() {
        guard !metal4PreparationStarted, let device = mtkView.device else { return }
        metal4PreparationStarted = true
        if #available(iOS 26.0, *), submissionTimeline != nil {
            DispatchQueue.global(qos:.userInitiated).async { [weak self] in
                let renderer = NativeStreamMetal4HDRRenderer(device:device)
                let effects = NativeStreamMetal4EffectsRenderer(device:device)
                DispatchQueue.main.async { [weak self] in
                    guard let self else { return }
                    self.metal4HDRStorage = renderer; self.metal4EffectsStorage = effects
                }
            }
        }
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        mtkView.frame = bounds
        updateDisplayFrameRate()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        displayLink?.invalidate()
        displayLink = nil
        // Use one explicit display clock. MTKView's own timer remains paused.
        mtkView.isPaused = true
        guard window != nil else { return }
        let link = CADisplayLink(target: displayClock, selector: #selector(DisplayClock.tick(_:)))
        link.add(to: .main, forMode: .common)
        displayLink = link
        updateDisplayFrameRate()
    }

    private func updateDisplayFrameRate() {
        guard let displayLink, let screen = window?.windowScene?.screen else { return }
        let range = nativeStreamDisplayFrameRateRange(streamFPS: streamFPS,
            displayMaximumFPS: screen.maximumFramesPerSecond)
        let current = displayLink.preferredFrameRateRange
        if current.minimum != range.minimum || current.maximum != range.maximum || current.preferred != range.preferred {
            displayLink.preferredFrameRateRange = range
        }
    }

    func setStreamFrameRate(_ fps: Int) {
        arrivals.setStreamFrameRate(fps)
        presentations.cadence.setStreamFrameRate(fps)
        guard streamFPS != fps else { return }
        streamFPS = fps
        updateDisplayFrameRate()
    }

    private func displayTick(_ link: CADisplayLink) {
        let interval = link.targetTimestamp - link.timestamp
        let now = CACurrentMediaTime()
        presentations.cadence.noteTick(time: now, interval: interval, delay: now - link.timestamp)
        nextPresentationTime = link.targetTimestamp
        refreshInterval = interval
        playoutLock.lock()
        let delay = playoutDelay
        playoutLock.unlock()
        if delay > 0 {
            frames.setCapacity(nativeStreamHeldFrameCapacity(delay: delay, streamFPS: streamFPS))
        } else if interval > 0 {
            // From the rate the clock is really running at: the system can hold a 120 Hz panel
            // to 60 Hz (Low Power Mode, heat), and a second waiting frame would then only add delay.
            frames.setCapacity(nativeStreamWaitingFrameCapacity(
                streamFPS: streamFPS, displayMaximumFPS: Int((1 / interval).rounded())))
        }
        mtkView.draw()
    }

    func display(frame: RTCVideoFrame?) {
        guard let frame else { return }
        let now = CACurrentMediaTime()
        playoutLock.lock()
        let due = playout.due(arrival: now, timestamp: UInt32(bitPattern: frame.timeStamp), delay: playoutDelay)
        let holding = playoutDelay > 0
        if playout.lastLateness >= nativeStreamLateFrameSeconds { lateFrames += 1 }
        longestLateness = max(longestLateness, playout.lastLateness)
        let captureGap = playout.lastCaptureGap
        playoutLock.unlock()
        arrivals.noteSourceGap(seconds: captureGap)
        arrivals.observe(time: now, replacedPending: frames.offer(frame, due: holding ? due : 0, arrival: now))
    }

    /// Frame gaps since the last call: out of the decoder, and onto the screen.
    func drainFrameCadence() -> (arrived: NativeStreamFrameCadence, shown: NativeStreamFrameCadence) {
        (arrivals.drain(), presentations.cadence.drain())
    }

    func mtkView(_ view: MTKView, drawableSizeWillChange size: CGSize) {}

    func draw(in view: MTKView) {
        guard !isHidden, window != nil else { return }
        let drawStarted = CACurrentMediaTime()
        let target = nextPresentationTime
        // Frames being held back for a Wi-Fi pause already carry the time they are due.
        playoutLock.lock()
        let pacing = evenFramePacing && playoutDelay <= 0
        playoutLock.unlock()
        if pacing {
            let waiting = frames.waiting
            if waiting.count > 0, !pacer.shouldShow(
                target: target, refresh: refreshInterval, frame: 1 / Double(max(1, streamFPS)),
                waiting: waiting.count, age: drawStarted - waiting.oldestArrival) {
                presentations.cadence.notePaced()
                return
            }
        }
        guard gpuAdmission.wait(timeout: .now()) == .success else {
            if frames.hasDue(at: nextPresentationTime) { presentations.cadence.noteHeldBack() }
            return
        }
        var submitted = false
        defer {
            if submitted {
                presentations.cadence.noteDraw(milliseconds: (CACurrentMediaTime() - drawStarted) * 1_000)
                pacer.shown(target: target)
            } else {
                gpuAdmission.signal()
            }
        }
        guard let entry = frames.take(now: nextPresentationTime) else {
            if frames.hasDue(at: nextPresentationTime) { presentations.cadence.noteHeldBack() }
            return
        }
        defer {
            // Return the slot on conversion/drawable failures too.
            if !submitted { frames.complete() }
        }
        guard let pixelBuffer = frameBridge.pixelBuffer(for: entry.frame) else { return }
        configureColorOutput(for: pixelBuffer)
        let drawableAsked = CACurrentMediaTime()
        let currentDrawable = view.currentDrawable
        presentations.cadence.noteDrawableWait(milliseconds: (CACurrentMediaTime() - drawableAsked) * 1_000)
        guard let drawable = currentDrawable,
              let commandBuffer = commandQueue.makeCommandBuffer() else {
            return
        }
        let frameSize = CGSize(width: CGFloat(entry.frame.width), height: CGFloat(entry.frame.height))

        let bounds = CGRect(origin: .zero, size: view.drawableSize)
        let destination = stretchToFill ? bounds : Self.aspectFitRect(source: frameSize, target: bounds.size)
        let shouldUpscale = upscalingEnabled && drawStarted >= suspendUpscalingUntil
        let upscaleSize = shouldUpscale
            ? NativeStreamVideoEffectsPolicy.upscaleSize(source: frameSize, destination: destination.size)
            : nil
        let ticket = submissionTimeline?.next()
        let presentationTracker = presentations
        let mailbox = frames
        let presentationFrame = metal4Enabled && !metal4Disabled
            && (metal4HDRStorage != nil || metal4EffectsStorage != nil)
            ? ticket.flatMap { metal4Presentation.prepare(target: drawable.texture, ticket: $0) } : nil
        var queuedMetal4Presentation = false
        defer {
            if !queuedMetal4Presentation, let presentationFrame {
                metal4Presentation.discard(presentationFrame)
            }
        }
        let effectsToken = effectsGeneration
        func presentMetal4(_ frame: NativeStreamMetal4Presentation.Frame) {
            let admission = gpuAdmission
            metal4Presentation.present(frame, drawable: drawable, presented: { time in
                presentationTracker.recordPresentation(at: time, target: target)
            }, completion: { [weak self] error in
                presentationTracker.cadence.noteGPU(milliseconds: (CACurrentMediaTime() - drawStarted) * 1_000)
                admission.signal()
                mailbox.complete()
                if let error {
                    NSLog("[OpenNOW] Metal 4 presentation failed code=%ld", error.code)
                    DispatchQueue.main.async { [weak self] in
                        guard let self else { return }
                        self.metal4Disabled = true
                        if self.effectsGeneration == effectsToken { self.finishEffects(failed: true) }
                    }
                }
            })
            queuedMetal4Presentation = true
        }
        let useDirectHDRPath = NativeStreamVideoEffectsPolicy.canUseDirectHDRPath(
            upscalingEnabled: shouldUpscale, upscaleEligible: upscaleSize != nil,
            sharpeningAmount: sharpeningAmount
        )
        if #available(iOS 26.0, *), metal4Enabled && !metal4Disabled, hdrTransfer == .pq,
           useDirectHDRPath,
           let metal4 = metal4HDRStorage as? NativeStreamMetal4HDRRenderer,
           let presentationFrame {
            let waitForPrevious = NativeStreamSubmissionQueue.metal4HDR.requiresWait(from: lastSubmissionQueue)
            if metal4.submit(buffer:pixelBuffer,target:presentationFrame.texture,destination:destination,ticket:ticket,
                waitForPrevious: waitForPrevious, completion: { [weak self] _,error in
                    if let error {
                        NSLog("[OpenNOW] Metal 4 HDR failed code=%ld", error.code)
                        DispatchQueue.main.async { [weak self] in self?.metal4Disabled = true }
                    }
                }) {
                if let ticket { submissionTimeline?.accept(ticket) }
                lastSubmissionQueue = .metal4HDR
                presentMetal4(presentationFrame)
                rendererBackend = "Metal 4 · direct 10-bit HDR"
                if upscalingEnabled {
                    metal4UpscalingStatus = shouldUpscale
                        ? "No upscale: \(Int(frameSize.width))×\(Int(frameSize.height)) → \(Int(destination.width))×\(Int(destination.height))"
                        : nil
                }

                submitted = true
                return
            }
        }
        // The event orders renderer-queue switches. Same-queue submissions are
        // already ordered and must remain free to overlap across frames.
        let legacyWaitForPrevious = NativeStreamSubmissionQueue.metal3.requiresWait(from: lastSubmissionQueue)
        if legacyWaitForPrevious, let ticket, ticket.previous > 0 {
            commandBuffer.encodeWaitForEvent(ticket.event,value:ticket.previous)
        }
        let preferMetal4Effects: Bool
        if #available(iOS 26.0, *) {
            preferMetal4Effects = presentationFrame != nil && metal4EffectsStorage != nil
        } else { preferMetal4Effects = false }
        let direct = !preferMetal4Effects && hdrTransfer != .hlg && !shouldUpscale && sharpeningAmount <= 0.001 && view.currentRenderPassDescriptor.map {
            directHDR?.encode(buffer: pixelBuffer, commandBuffer: commandBuffer,
                descriptor: $0, destination: destination) == true
        } == true
        rendererBackend = direct ? "Metal · direct 10-bit HDR" : "Metal / Core Image"
        if !direct {
            #if !targetEnvironment(simulator)
            let completeMetal4: @Sendable (Double, NSError?) -> Void = { [weak self, pixelBuffer] _, error in
                _ = pixelBuffer
                if let error { NSLog("[OpenNOW] Metal 4 effects failed code=%ld", error.code) }
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.effectsGeneration == effectsToken else { return }
                    if error != nil { self.metal4Disabled = true }
                    if self.upscalingEnabled { self.finishEffects(failed: error != nil) }
                }
            }
            if #available(iOS 26.0, *), metal4Enabled && !metal4Disabled,
               let effects = metal4EffectsStorage as? NativeStreamMetal4EffectsRenderer,
               let presentationFrame,
               effects.submit(buffer: pixelBuffer, destination: destination, upscale: shouldUpscale,
                    target: presentationFrame.texture, sharpening:Float(sharpeningAmount), ticket: ticket,
                    waitForPrevious: NativeStreamSubmissionQueue.metal4Effects.requiresWait(from: lastSubmissionQueue),
                    completion: completeMetal4) {
                if let ticket { submissionTimeline?.accept(ticket) }
                lastSubmissionQueue = .metal4Effects
                presentMetal4(presentationFrame)
                rendererBackend = (hdrTransfer == .pq ? "Metal 4 · native PQ conversion"
                    : hdrTransfer == .hlg ? "Metal 4 · native HLG conversion" : "Metal 4 · native SDR conversion")
                metal4UpscalingStatus = shouldUpscale ? effects.status : nil

                submitted = true
                return
            }
            #endif
            if let descriptor = view.currentRenderPassDescriptor,
               let encoder = commandBuffer.makeRenderCommandEncoder(descriptor: descriptor) {
                encoder.endEncoding()
            }

            let sourceImage = CIImage(cvPixelBuffer: pixelBuffer)
            let sourceExtent = sourceImage.extent
            let filteredImage: CIImage = {
                let normalizedAmount = min(max(sharpeningAmount, 0), 1)
                guard normalizedAmount > 0.001,
                      let filter = sharpeningFilter else {
                    return sourceImage
                }
                filter.setValue(sourceImage, forKey: kCIInputImageKey)
                filter.setValue(normalizedAmount, forKey: kCIInputSharpnessKey)
                return (filter.outputImage ?? sourceImage).cropped(to: sourceExtent)
            }()
            let targetBounds = CGRect(origin: .zero, size: view.drawableSize)
            let destination = stretchToFill
                ? targetBounds
                : Self.aspectFitRect(
                    source: frameSize == .zero ? sourceExtent.size : frameSize,
                    target: targetBounds.size
                )
            #if !targetEnvironment(simulator)
            if #available(iOS 26.0, *), metal4Enabled && !metal4Disabled,
               let effects = metal4EffectsStorage as? NativeStreamMetal4EffectsRenderer,
               let presentationFrame {
                if effects.submit(image: filteredImage, destination: destination,
                    transfer: hdrTransfer == .pq ? 1 : hdrTransfer == .hlg ? 2 : 0,
                    upscale: shouldUpscale, context: ciContext, producer: commandBuffer,
                    target: presentationFrame.texture, ticket: ticket,
                    waitForPrevious: NativeStreamSubmissionQueue.metal4Effects.requiresWait(from: lastSubmissionQueue),
                    completion: completeMetal4) {
                    if let ticket { submissionTimeline?.accept(ticket) }
                    lastSubmissionQueue = .metal4Effects
                    presentMetal4(presentationFrame)
                    rendererBackend = "Metal 4 · effects"
                    if shouldUpscale { metal4UpscalingStatus = effects.status } else { metal4UpscalingStatus = nil }

                    submitted = true
                    return
                }
            }
            #endif
            metal4UpscalingStatus = nil
            let scaledImage: CIImage
            if shouldUpscale, let scaled = spatialUpscaler.encode(image: filteredImage,
                sourceSize: sourceExtent.size, destinationSize: destination.size, hdr: hdrTransfer != .sdr,
                context: ciContext, commandBuffer: commandBuffer) {
                scaledImage = scaled
            } else { scaledImage = filteredImage }
            let scaleX = destination.width / max(scaledImage.extent.width, 1)
            let scaleY = destination.height / max(scaledImage.extent.height, 1)
            let transform = CGAffineTransform(translationX: destination.minX, y: destination.minY)
                .scaledBy(x: scaleX, y: scaleY)
            let outputImage = scaledImage.transformed(by: transform)

            ciContext.render(
                outputImage,
                to: drawable.texture,
                commandBuffer: commandBuffer,
                bounds: targetBounds,
                colorSpace: colorSpace
            )
        }
        #if !targetEnvironment(simulator)
        // Presentation callbacks are available on the physical device, not CoreSimulator.
        drawable.addPresentedHandler { drawable in
            guard drawable.presentedTime > 0 else { return }
            presentationTracker.recordPresentation(at: drawable.presentedTime, target: target)
        }
        #endif
        let admission = gpuAdmission
        let checkEffectsFailure = upscalingEnabled
        commandBuffer.addCompletedHandler { [weak self, pixelBuffer] command in
            presentationTracker.cadence.noteGPU(milliseconds: (CACurrentMediaTime() - drawStarted) * 1_000)
            admission.signal()
            // Keep the pooled IOSurface alive until the GPU has finished reading it.
            _ = pixelBuffer
            if command.status == .error {
                ticket?.recoverAfterGPUFailure()
                if let error = command.error as NSError? { NSLog("[OpenNOW] Metal rendering failed code=%ld", error.code) }
            }
            mailbox.complete()
            guard checkEffectsFailure, command.status == .error else { return }
            DispatchQueue.main.async { [weak self] in
                guard let self, self.effectsGeneration == effectsToken else { return }
                self.finishEffects(failed: true)
            }
        }

        if let ticket { commandBuffer.encodeSignalEvent(ticket.event,value:ticket.value) }
        commandBuffer.present(drawable)
        submitted = true
        commandBuffer.commit()
        if let ticket { submissionTimeline?.accept(ticket) }
        lastSubmissionQueue = .metal3
    }

    private func finishEffects(failed: Bool) {
        guard failed else { return }
        suspendUpscalingUntil = CACurrentMediaTime() + 5
        spatialUpscaler.reset()
        effectsGeneration &+= 1
    }

    private func configureColorOutput(for buffer: CVPixelBuffer) {
        let transfer = NativeStreamHDRTransfer.detect(in: buffer)
        guard transfer != hdrTransfer else { return }
        hdrTransfer = transfer
        let hdr = transfer != .sdr
        // Normalize PQ/HLG sources into PQ display encoding with BT.2020 primaries
        // in a 10-bit drawable, with an EDR layer matching the rendered color space.
        colorSpace = hdr
            ? CGColorSpace(name: CGColorSpace.itur_2100_PQ)!
            : CGColorSpace(name: CGColorSpace.sRGB)!
        mtkView.colorPixelFormat = hdr ? .bgr10a2Unorm : .bgra8Unorm
        if let layer = mtkView.layer as? CAMetalLayer {
            layer.colorspace = colorSpace
            layer.wantsExtendedDynamicRangeContent = hdr
        }
    }

    private static func aspectFitRect(source: CGSize, target: CGSize) -> CGRect {
        guard source.width > 0, source.height > 0, target.width > 0, target.height > 0 else {
            return CGRect(origin: .zero, size: target)
        }
        let fitted = NativeStreamVideoEffectsPolicy.presentationSize(source: source, display: target, stretch: false)
        let width = fitted.width
        let height = fitted.height
        return CGRect(
            x: (target.width - width) / 2,
            y: (target.height - height) / 2,
            width: width,
            height: height
        )
    }
}

/// Keeps the visibility button outside the controller overlay so hiding the gamepad
/// never removes the control needed to show it again, including in immersive mode.
struct NativeStreamTouchControlsLayer: View {
    @ObservedObject var coordinator: NativeStreamCoordinator

    var body: some View {
        GeometryReader { proxy in
            ZStack {
                if coordinator.shouldShowVirtualController {
                    NativeStreamVirtualControllerOverlay(
                        inputBridge: coordinator.inputBridge,
                        layout: coordinator.touchLayout,
                        touchSettings: coordinator.liveSettings.touch,
                        editing: coordinator.touchLayoutEditing,
                        inputEnabled: coordinator.virtualControllerInputEnabled,
                        onPositionChange: coordinator.setTouchLayoutPosition,
                        onOpenHub: coordinator.toggleControlsPanel,
                        onReset: coordinator.resetTouchLayout,
                        onDoneEditing: coordinator.endTouchLayoutEditing
                    )
                    .padding(.horizontal, max(12, proxy.safeAreaInsets.leading + 12))
                    .padding(.bottom, max(10, proxy.safeAreaInsets.bottom + 8))
                    // Out of the way of the keyboard, but kept: removing it would unplug the
                    // controller from the game.
                    .opacity(coordinator.keyboardPresented ? 0 : 1)
                    .allowsHitTesting(!coordinator.keyboardPresented)
                    .accessibilityHidden(coordinator.keyboardPresented)
                    .transition(.opacity)
                }

                if !coordinator.steamControllerMenus.isEmpty || coordinator.steamControllerActionSet != nil {
                    SteamControllerMenuOverlay(menus: coordinator.steamControllerMenus,
                                               actionSet: coordinator.steamControllerActionSet)
                }

                if coordinator.shouldShowTouchControlsVisibilityButton, !coordinator.keyboardPresented {
                    Button {
                        coordinator.setTouchControllerVisible(!coordinator.streamerPreferences.touchControllerVisible)
                    } label: {
                        Label(coordinator.streamerPreferences.touchControllerVisible ? "Hide controls" : "Show controls",
                            systemImage: coordinator.streamerPreferences.touchControllerVisible ? "eye.slash" : "eye")
                            .font(.caption.weight(.semibold))
                            .padding(.horizontal, 12)
                            .frame(minHeight: 44)
                            .background(.ultraThinMaterial, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(.white)
                    .accessibilityIdentifier("touch-controls-visibility")
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
                    .padding(.bottom, max(8, proxy.safeAreaInsets.bottom + 4))
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height)
        }
        .padding(.top, coordinator.fold?.upperBound ?? 0)
    }
}

/// Below the fold of a half-open iPhone, fingers move the pointer as on a laptop's trackpad.
private struct NativeStreamFoldTrackpad: View {
    @ObservedObject var coordinator: NativeStreamCoordinator

    var body: some View {
        if let fold = coordinator.fold {
            NativeStreamTouchCaptureView(
                inputBridge: coordinator.inputBridge,
                inputEnabled: coordinator.foldTrackpadEnabled,
                nativeTouchEnabled: false,
                geometry: { [weak coordinator] in
                    coordinator?.currentTouchGeometry() ?? NativeStreamTouchGeometry()
                },
                onZoomGesture: coordinator.applyFingerMouseZoom,
                trackpadOnly: true
            )
            .padding(.top, fold.upperBound)
            .ignoresSafeArea()
        }
    }
}

private extension View {
    func trackingFold(of proxy: GeometryProxy, coordinator: NativeStreamCoordinator) -> some View {
        let fold = proxy.horizontalFold
        return onAppear { coordinator.fold = fold }
            .onChangeCompat(of: fold) { fold in
                withAnimation(.easeInOut(duration: 0.25)) { coordinator.fold = fold }
            }
    }
}

private extension GeometryProxy {
    /// Where a half-open iPhone folds across this view, or nil when it is flat, closed or folds
    /// like a book.
    var horizontalFold: ClosedRange<CGFloat>? {
        guard #available(iOS 27.1, *) else { return nil }
        return reservedRegions(kind: .division).map(\.frame).first { $0.width > $0.height }.map { $0.minY...$0.maxY }
    }
}

private enum NativeStreamTouchControlGroup: String, CaseIterable {
    case topLeft
    case topCenter
    case topRight
    case leftStick
    case rightCluster

    var label: String {
        switch self {
        case .topLeft: return "Left shoulder buttons"
        case .topCenter: return "View and Menu buttons"
        case .topRight: return "Right shoulder buttons"
        case .leftStick: return "Left stick and directional pad"
        case .rightCluster: return "Right stick and face buttons"
        }
    }
}

private struct NativeStreamVirtualControllerOverlay: View {
    let inputBridge: NativeStreamInputBridge
    let layout: TouchControlLayout
    /// Behaviour that is not geometry: dead zone, follow-finger, and the outline style.
    var touchSettings: TouchSettings = .default
    let editing: Bool
    let inputEnabled: Bool
    let onPositionChange: (String, TouchControlPoint) -> Void
    let onOpenHub: () -> Void
    let onReset: () -> Void
    let onDoneEditing: () -> Void

    var body: some View {
        GeometryReader { proxy in
            let compact = proxy.size.width < 600
            let buttonSize = (compact ? 34.0 : 42.0) * layout.buttonScale
            let stickSize = (compact ? 68.0 : 84.0) * layout.stickScale

            ZStack {
                if touchSettings.controllerPreset.supportsControlModeSelection && touchSettings.controlMode == .splitTouchpad, !editing {
                    NativeStreamSplitTouchpadSurface(
                        inputBridge: inputBridge,
                        sensitivity: touchSettings.touchpadSensitivity,
                        deadZone: touchSettings.joystickDeadZone
                    )
                    .ignoresSafeArea()
                    .accessibilityLabel("Split touchpad: left side moves, right side looks")
                }

                if touchSettings.controllerPreset.usesIndependentControls {
                    NativeStreamPresetControls(inputBridge: inputBridge, layout: layout,
                        settings: touchSettings, editing: editing, onPositionChange: onPositionChange,
                        onOpenHub: onOpenHub)
                    if editing {
                        NativeStreamTouchLayoutEditorToolbar(onReset: onReset, onDone: onDoneEditing)
                            .frame(maxWidth: min(max(proxy.size.width - 24, 1), 430))
                            .position(x: proxy.size.width / 2, y: proxy.size.height * 0.48)
                            .zIndex(100)
                    }
                } else {
                    controlGroup(
                        .topLeft,
                        point: layout.topLeft,
                        containerSize: proxy.size,
                        safeAreaInsets: proxy.safeAreaInsets
                    ) {
                        HStack(spacing: 8) {
                            NativeStreamVirtualHoldButton(
                                label: "L1",
                                size: buttonSize,
                                part: .shoulder,
                                pressed: { inputBridge.setVirtualButton(.leftShoulder, pressed: $0) }
                            )
                            NativeStreamVirtualHoldButton(
                                label: "L2",
                                size: buttonSize,
                                part: .shoulder,
                                pressed: { inputBridge.setVirtualTrigger(.left, value: $0 ? 1 : 0) }
                            )
                        }
                    }

                    controlGroup(
                        .topCenter,
                        point: layout.topCenter,
                        containerSize: proxy.size,
                        safeAreaInsets: proxy.safeAreaInsets
                    ) {
                        HStack(spacing: 8) {
                            NativeStreamVirtualHoldButton(
                                label: "View",
                                systemImage: "rectangle.on.rectangle",
                                size: buttonSize,
                                pressed: { inputBridge.setVirtualButton(.options, pressed: $0) }
                            )
                            NativeStreamVirtualHoldButton(
                                label: "Menu",
                                systemImage: "line.3.horizontal",
                                size: buttonSize,
                                pressed: { inputBridge.setVirtualButton(.menu, pressed: $0) }
                            )
                        }
                    }

                    controlGroup(
                        .topRight,
                        point: layout.topRight,
                        containerSize: proxy.size,
                        safeAreaInsets: proxy.safeAreaInsets
                    ) {
                        HStack(spacing: 8) {
                            NativeStreamVirtualHoldButton(
                                label: "R2",
                                size: buttonSize,
                                part: .shoulder,
                                pressed: { inputBridge.setVirtualTrigger(.right, value: $0 ? 1 : 0) }
                            )
                            NativeStreamVirtualHoldButton(
                                label: "R1",
                                size: buttonSize,
                                part: .shoulder,
                                pressed: { inputBridge.setVirtualButton(.rightShoulder, pressed: $0) }
                            )
                        }
                    }

                    controlGroup(
                        .leftStick,
                        point: layout.leftStick,
                        containerSize: proxy.size,
                        safeAreaInsets: proxy.safeAreaInsets
                    ) {
                        HStack(alignment: .bottom, spacing: compact ? 5 : 10) {
                            if touchSettings.controlMode == .virtualSticks {
                                NativeStreamVirtualStickView(
                                    label: "L",
                                    size: stickSize,
                                    deadZone: touchSettings.joystickDeadZone,
                                    followsFinger: touchSettings.joystickMode == .dynamic,
                                    changed: { x, y in inputBridge.setVirtualStick(.left, x: x, y: y) },
                                    pressed: { inputBridge.setVirtualButton(.leftStick, pressed: $0) }
                                )
                            }
                            NativeStreamVirtualDPad(size: buttonSize * 0.72, inputBridge: inputBridge)
                        }
                    }

                    controlGroup(
                        .rightCluster,
                        point: layout.rightCluster,
                        containerSize: proxy.size,
                        safeAreaInsets: proxy.safeAreaInsets
                    ) {
                        HStack(alignment: .bottom, spacing: compact ? 5 : 10) {
                            if touchSettings.controlMode == .virtualSticks {
                                NativeStreamVirtualStickView(
                                    label: "R",
                                    size: stickSize,
                                    deadZone: touchSettings.joystickDeadZone,
                                    followsFinger: touchSettings.joystickMode == .dynamic,
                                    changed: { x, y in inputBridge.setVirtualStick(.right, x: x, y: y) },
                                    pressed: { inputBridge.setVirtualButton(.rightStick, pressed: $0) }
                                )
                            }
                            NativeStreamVirtualFaceButtons(size: buttonSize, inputBridge: inputBridge)
                        }
                    }

                    if editing {
                        NativeStreamTouchLayoutEditorToolbar(
                            onReset: onReset,
                            onDone: onDoneEditing
                        )
                        .frame(maxWidth: min(max(proxy.size.width - 24, 1), 430))
                        .position(x: proxy.size.width / 2, y: proxy.size.height * 0.48)
                        .zIndex(100)
                    }
                }
            }
        }
        .environment(\.touchControllerSkin, NativeStreamControllerSkin(settings: touchSettings))
        .onAppear { inputBridge.setVirtualControllerEnabled(inputEnabled) }
        .onChangeCompat(of: inputEnabled) { inputBridge.setVirtualControllerEnabled($0) }
        .onDisappear { inputBridge.setVirtualControllerEnabled(false) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(editing ? "Edit touch controller layout" : "Touch controller")
    }

    private func controlGroup<Content: View>(
        _ group: NativeStreamTouchControlGroup,
        point: TouchControlPoint,
        containerSize: CGSize,
        safeAreaInsets: EdgeInsets,
        @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        NativeStreamPositionedControlGroup(
            label: group.label,
            point: point,
            containerSize: containerSize,
            safeAreaInsets: safeAreaInsets,
            scale: layout.scale,
            opacity: layout.opacity,
            edgePadding: touchSettings.edgePadding,
            bottomPadding: touchSettings.bottomPadding,
            sideOffset: touchSettings.sideOffset(for: point),
            editing: editing,
            onPositionChange: { onPositionChange(group.rawValue, $0) },
            content: content
        )
    }

}

private struct NativeStreamTouchLayoutEditorToolbar: View {
    let onReset: () -> Void
    let onDone: () -> Void

    var body: some View {
        VStack(spacing: 10) {
            Label("Drag the highlighted controls", systemImage: "hand.draw")
                .font(.subheadline.weight(.semibold))
                .multilineTextAlignment(.center)

            HStack(spacing: 10) {
                Button(role: .destructive) {
                    onReset()
                } label: {
                    Label("Reset", systemImage: "arrow.counterclockwise")
                }
                .buttonStyle(.bordered)

                Button {
                    onDone()
                } label: {
                    Label("Done", systemImage: "checkmark")
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .stroke(Color.accentColor.opacity(0.55), lineWidth: 1)
        )
        .shadow(color: .black.opacity(0.28), radius: 14, y: 7)
    }
}

struct NativeStreamPositionedControlGroup<Content: View>: View {
    let label: String
    let point: TouchControlPoint
    let containerSize: CGSize
    let safeAreaInsets: EdgeInsets
    let scale: Double
    let opacity: Double
    /// Extra inset beyond the safe area, for phones whose curved corners or case swallow the
    /// outermost few points.
    var edgePadding: Double = 0
    var bottomPadding: Double = 0
    /// Whole-side nudges, so a left-handed grip can shift both left controls without dragging
    /// each group individually.
    var sideOffset: CGSize = .zero
    let editing: Bool
    let onPositionChange: (TouchControlPoint) -> Void
    @ViewBuilder let content: () -> Content

    @State private var contentSize = CGSize.zero
    @GestureState private var dragTranslation = CGSize.zero

    var body: some View {
        positionedContent
        .onPreferenceChange(NativeStreamControlGroupSizePreferenceKey.self) { size in
            guard size.width > 0, size.height > 0 else { return }
            contentSize = size
        }
    }

    private var positionedContent: some View {
        content()
            .allowsHitTesting(!editing)
            .overlay {
                if editing {
                    // The overlay inherits the control's size; a background Color in a ZStack
                    // would expand every group to the viewport and swallow neighboring drags.
                    Color.clear.contentShape(Rectangle())
                }
            }
            .opacity(editing ? max(opacity, 0.82) : opacity)
            .padding(editing ? 7 : 0)
            .background {
                GeometryReader { proxy in
                    Color.clear.preference(
                        key: NativeStreamControlGroupSizePreferenceKey.self,
                        value: proxy.size
                    )
                }
            }
            .overlay {
                if editing {
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .strokeBorder(
                            Color.accentColor,
                            style: StrokeStyle(lineWidth: 2, dash: [6, 4])
                        )
                }
            }
            .overlay(alignment: .topLeading) {
                if editing {
                    Text(label)
                        .font(.caption2.weight(.bold))
                        .lineLimit(1)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .foregroundStyle(.white)
                        .background(Color.accentColor, in: Capsule())
                        .offset(y: -12)
                }
            }
            // Attach the gesture before position expands the group to the entire viewport.
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .global)
                    .updating($dragTranslation) { value, state, _ in state = value.translation }
                    .onEnded { value in onPositionChange(normalizedPoint(after: value.translation)) },
                including: editing ? .all : .subviews
            )
            .accessibilityHint(editing ? "Drag to move this control group" : "")
            .scaleEffect(scale)
            .position(basePosition)
            .offset(dragTranslation)
            .zIndex(editing ? 20 : 1)
            .accessibilityLabel(label)
    }

    private var safeRect: CGRect {
        let margin = CGFloat(8 + max(edgePadding, 0))
        let left = safeAreaInsets.leading + margin
        let top = safeAreaInsets.top + margin
        let right = safeAreaInsets.trailing + margin
        let bottom = safeAreaInsets.bottom + margin + CGFloat(max(bottomPadding, 0))
        return CGRect(
            x: left,
            y: top,
            width: max(1, containerSize.width - left - right),
            height: max(1, containerSize.height - top - bottom)
        )
    }

    private var scaledContentSize: CGSize {
        CGSize(
            width: contentSize.width * max(scale, 0.01),
            height: contentSize.height * max(scale, 0.01)
        )
    }

    private var basePosition: CGPoint {
        clampedPosition(
            CGPoint(
                x: safeRect.minX + safeRect.width * CGFloat(point.x) + sideOffset.width,
                y: safeRect.minY + safeRect.height * CGFloat(point.y) + sideOffset.height
            )
        )
    }

    private func normalizedPoint(after translation: CGSize) -> TouchControlPoint {
        let center = clampedPosition(
            CGPoint(
                x: basePosition.x + translation.width,
                y: basePosition.y + translation.height
            )
        )
        // Subtract the side nudge again, so dragging a group stores where it sits relative to the
        // layout rather than baking the current offset into the saved point.
        return TouchControlPoint(
            x: Double(min(max((center.x - sideOffset.width - safeRect.minX) / safeRect.width, 0), 1)),
            y: Double(min(max((center.y - sideOffset.height - safeRect.minY) / safeRect.height, 0), 1))
        )
    }

    private func clampedPosition(_ proposed: CGPoint) -> CGPoint {
        let halfWidth = scaledContentSize.width / 2
        let halfHeight = scaledContentSize.height / 2
        return CGPoint(
            x: clamped(proposed.x, lower: safeRect.minX + halfWidth, upper: safeRect.maxX - halfWidth),
            y: clamped(proposed.y, lower: safeRect.minY + halfHeight, upper: safeRect.maxY - halfHeight)
        )
    }

    private func clamped(_ value: CGFloat, lower: CGFloat, upper: CGFloat) -> CGFloat {
        guard lower <= upper else { return (lower + upper) / 2 }
        return min(max(value, lower), upper)
    }
}

private struct NativeStreamControlGroupSizePreferenceKey: PreferenceKey {
    static var defaultValue = CGSize.zero

    static func reduce(value: inout CGSize, nextValue: () -> CGSize) {
        let next = nextValue()
        if next.width > 0, next.height > 0 {
            value = next
        }
    }
}

private struct NativeStreamVirtualDPad: View {
    let size: CGFloat
    let inputBridge: NativeStreamInputBridge

    var body: some View {
        Grid(horizontalSpacing: 2, verticalSpacing: 2) {
            GridRow {
                Color.clear.frame(width: size, height: size)
                directionButton("chevron.up", .dpadUp)
                Color.clear.frame(width: size, height: size)
            }
            GridRow {
                directionButton("chevron.left", .dpadLeft)
                Color.clear.frame(width: size, height: size)
                directionButton("chevron.right", .dpadRight)
            }
            GridRow {
                Color.clear.frame(width: size, height: size)
                directionButton("chevron.down", .dpadDown)
                Color.clear.frame(width: size, height: size)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Directional pad")
    }

    private func directionButton(
        _ image: String,
        _ button: NativeStreamVirtualGamepadButton
    ) -> some View {
        NativeStreamVirtualHoldButton(
            label: image.replacingOccurrences(of: "chevron.", with: "D-pad "),
            systemImage: image,
            size: size,
            part: .direction,
            pressed: { inputBridge.setVirtualButton(button, pressed: $0) }
        )
    }
}

private struct NativeStreamVirtualFaceButtons: View {
    let size: CGFloat
    let inputBridge: NativeStreamInputBridge

    var body: some View {
        let size = max(size, 44)
        ZStack {
            faceButton("Y", .y, color: .yellow, size: size).offset(y: -size * 0.82)
            faceButton("B", .b, color: .red, size: size).offset(x: size * 0.82)
            faceButton("A", .a, color: .green, size: size).offset(y: size * 0.82)
            faceButton("X", .x, color: .blue, size: size).offset(x: -size * 0.82)
        }
        .frame(width: size * 2.7, height: size * 2.7)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Face buttons")
    }

    private func faceButton(
        _ label: String,
        _ button: NativeStreamVirtualGamepadButton,
        color: Color,
        size: CGFloat
    ) -> some View {
        NativeStreamVirtualHoldButton(
            label: label,
            size: size,
            tint: color,
            pressed: { inputBridge.setVirtualButton(button, pressed: $0) }
        )
    }
}

struct NativeStreamVirtualHoldButton: View {
    let label: String
    var systemImage: String? = nil
    let size: CGFloat
    var tint: Color = .white
    var width: CGFloat? = nil
    var height: CGFloat? = nil
    var part: NativeStreamControllerPart = .cap
    let pressed: (Bool) -> Void

    @State private var isPressed = false

    var body: some View {
        NativeStreamControllerCapArtwork(label: label, systemImage: systemImage, part: part,
                                         pressed: isPressed, fallbackTint: tint, glyphSize: size * 0.25)
        .frame(width: width ?? size, height: height ?? size)
        .scaleEffect(isPressed ? 0.91 : 1)
        .contentShape(Capsule())
        .overlay {
            NativeStreamVirtualButtonTouchSurface(pressed: setPressed)
                .accessibilityHidden(true)
        }
        .onDisappear { setPressed(false) }
        .accessibilityLabel(label)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction {
            setPressed(true)
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.06) {
                setPressed(false)
            }
        }
        .animation(.easeOut(duration: 0.08), value: isPressed)
    }

    private func setPressed(_ next: Bool) {
        guard isPressed != next else { return }
        isPressed = next
        pressed(next)
    }
}

/// UIKit delivers button-down before gesture recognition and gives cancellation
/// an explicit release path. Short taps must survive at least a few host polls.
final class NativeStreamVirtualButtonTouchControl: UIControl {
    var pressed: (Bool) -> Void = { _ in }
    private(set) var isPressed = false
    private var beganAt: CFTimeInterval = 0
    private var pendingRelease: DispatchWorkItem?
    private let minimumPressDuration: CFTimeInterval = 0.05

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isExclusiveTouch = false
        isMultipleTouchEnabled = false
        isAccessibilityElement = false
        addTarget(self, action: #selector(beginPress), for: .touchDown)
        addTarget(self, action: #selector(endPress), for: [.touchUpInside, .touchUpOutside])
        addTarget(self, action: #selector(cancelPress), for: .touchCancel)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    @objc private func beginPress() {
        guard isEnabled else { return }
        // A second tap cancels the previous delayed release; it must not release
        // this new press later, and the host still needs the new down edge.
        cancelPress()
        beganAt = CACurrentMediaTime()
        isPressed = true
        pressed(true)
    }

    @objc private func endPress() {
        guard isPressed else { return }
        let remaining = minimumPressDuration - (CACurrentMediaTime() - beganAt)
        guard remaining > 0 else { cancelPress(); return }
        pendingRelease?.cancel()
        let release = DispatchWorkItem { [weak self] in self?.cancelPress() }
        pendingRelease = release
        DispatchQueue.main.asyncAfter(deadline: .now() + remaining, execute: release)
    }

    @objc func cancelPress() {
        pendingRelease?.cancel()
        pendingRelease = nil
        guard isPressed else { return }
        isPressed = false
        pressed(false)
    }

    override var isEnabled: Bool {
        didSet { if !isEnabled { cancelPress() } }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil { cancelPress() }
    }
}

private struct NativeStreamVirtualButtonTouchSurface: UIViewRepresentable {
    let pressed: (Bool) -> Void

    func makeUIView(context: Context) -> NativeStreamVirtualButtonTouchControl {
        let control = NativeStreamVirtualButtonTouchControl(frame: .zero)
        control.pressed = pressed
        return control
    }

    func updateUIView(_ control: NativeStreamVirtualButtonTouchControl, context: Context) {
        control.pressed = pressed
    }

    static func dismantleUIView(_ control: NativeStreamVirtualButtonTouchControl, coordinator: ()) {
        control.cancelPress()
    }
}

private struct NativeStreamSplitTouchpadSurface: UIViewRepresentable {
    let inputBridge: NativeStreamInputBridge
    let sensitivity: Double
    let deadZone: Double

    func makeUIView(context: Context) -> NativeStreamSplitTouchpadView {
        let view = NativeStreamSplitTouchpadView(frame: .zero)
        view.inputBridge = inputBridge
        view.sensitivity = sensitivity
        view.deadZone = deadZone
        return view
    }

    func updateUIView(_ view: NativeStreamSplitTouchpadView, context: Context) {
        view.inputBridge = inputBridge
        view.sensitivity = sensitivity
        view.deadZone = deadZone
    }

    static func dismantleUIView(_ view: NativeStreamSplitTouchpadView, coordinator: ()) {
        view.cancelTouches()
    }
}

/// Independent per-finger left/right zones allow movement and camera look at the same time.
/// Touches begin wherever the thumb lands, so users do not need to find a small stick graphic.
private final class NativeStreamSplitTouchpadView: UIView {
    weak var inputBridge: NativeStreamInputBridge?
    var sensitivity = 1.0
    var deadZone = 0.0
    private var activeTouches: [ObjectIdentifier: (stick: NativeStreamVirtualGamepadStick, origin: CGPoint)] = [:]
    private var occupiedSticks: Set<NativeStreamVirtualGamepadStick> = []

    override init(frame: CGRect) {
        super.init(frame: frame)
        isMultipleTouchEnabled = true
        backgroundColor = .clear
        isOpaque = false
        isAccessibilityElement = false
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches {
            let point = touch.location(in: self)
            let stick: NativeStreamVirtualGamepadStick = point.x < bounds.midX ? .left : .right
            guard !occupiedSticks.contains(stick) else { continue }
            let id = ObjectIdentifier(touch)
            activeTouches[id] = (stick, point)
            occupiedSticks.insert(stick)
            inputBridge?.setVirtualStick(stick, x: 0, y: 0)
        }
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches {
            guard let active = activeTouches[ObjectIdentifier(touch)] else { continue }
            let point = touch.location(in: self)
            let vector = TouchpadStickMath.vector(
                dx: point.x - active.origin.x,
                dy: point.y - active.origin.y,
                travel: min(max(bounds.width * 0.085, 54), 96),
                sensitivity: sensitivity,
                deadZone: deadZone
            )
            inputBridge?.setVirtualStick(active.stick, x: vector.0, y: vector.1)
        }
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) { finish(touches) }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) { finish(touches) }

    func cancelTouches() {
        for active in activeTouches.values {
            inputBridge?.setVirtualStick(active.stick, x: 0, y: 0)
        }
        activeTouches.removeAll()
        occupiedSticks.removeAll()
    }

    private func finish(_ touches: Set<UITouch>) {
        for touch in touches {
            guard let active = activeTouches.removeValue(forKey: ObjectIdentifier(touch)) else { continue }
            occupiedSticks.remove(active.stick)
            inputBridge?.setVirtualStick(active.stick, x: 0, y: 0)
        }
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil { cancelTouches() }
    }
}

/// What the touch surface needs to turn a finger into a point on the picture.
///
/// Passed by value at touch time rather than held as view state: the zoom transform moves once per
/// frame during a pinch, and a published property for it would re-render the whole streamer.
struct NativeStreamTouchGeometry {
    var streamSize: CGSize = .zero
    var stretchToFill = false
    var zoomScale: CGFloat = 1
    var zoomOffset: CGSize = .zero
    var scrollScale: CGFloat = 1
    var jitterThreshold: CGFloat = 0
}

/// Reports the window safe area that overlaps this view in its own coordinates. A SwiftUI
/// proxy below an `.ignoresSafeArea()` reads zero insets, but UIKit still knows where the
/// Dynamic Island, the rounded corners and the home indicator are.
struct NativeStreamSafeAreaReader: UIViewRepresentable {
    @Binding var insets: EdgeInsets

    func makeUIView(context: Context) -> ReaderView {
        let view = ReaderView()
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: ReaderView, context: Context) {
        let insets = $insets
        view.onChange = { next in
            // Never from inside the layout pass that produced the value.
            DispatchQueue.main.async { if insets.wrappedValue != next { insets.wrappedValue = next } }
        }
        view.report(force: true)
    }

    final class ReaderView: UIView {
        var onChange: (EdgeInsets) -> Void = { _ in }
        private var last: EdgeInsets?

        override func didMoveToWindow() { super.didMoveToWindow(); report() }
        override func layoutSubviews() { super.layoutSubviews(); report() }
        override func safeAreaInsetsDidChange() { super.safeAreaInsetsDidChange(); report() }

        func report(force: Bool = false) {
            guard window != nil else { return }
            let raw = safeAreaInsets
            let rtl = effectiveUserInterfaceLayoutDirection == .rightToLeft
            let next = EdgeInsets(top: raw.top, leading: rtl ? raw.right : raw.left,
                                  bottom: raw.bottom, trailing: rtl ? raw.left : raw.right)
            guard force || next != last else { return }
            last = next
            onChange(next)
        }
    }
}

struct NativeStreamTouchCaptureView: UIViewRepresentable {
    let inputBridge: NativeStreamInputBridge
    let inputEnabled: Bool
    let nativeTouchEnabled: Bool
    var directClickEnabled = false
    let geometry: () -> NativeStreamTouchGeometry
    let onZoomGesture: (CGFloat, CGSize) -> Void
    var keyboardPresented = false
    var onPointed: (CGFloat?) -> Void = { _ in }
    var trackpadOnly = false

    func makeUIView(context: Context) -> NativeStreamTouchView {
        let view = NativeStreamTouchView()
        view.trackpadOnly = trackpadOnly
        view.inputBridge = inputBridge
        view.geometryProvider = geometry
        view.onZoomGesture = onZoomGesture
        view.nativeTouchEnabled = nativeTouchEnabled
        view.inputEnabled = inputEnabled
        view.directClickEnabled = directClickEnabled
        view.onPointed = onPointed
        return view
    }

    func updateUIView(_ uiView: NativeStreamTouchView, context: Context) {
        uiView.inputBridge = inputBridge
        uiView.geometryProvider = geometry
        uiView.onZoomGesture = onZoomGesture
        uiView.nativeTouchEnabled = nativeTouchEnabled
        uiView.inputEnabled = inputEnabled
        uiView.directClickEnabled = directClickEnabled
        uiView.onPointed = onPointed
        uiView.keyboardPresented = keyboardPresented
    }

    static func dismantleUIView(_ uiView: NativeStreamTouchView, coordinator: ()) {
        uiView.releaseAllTouches()
    }
}

private extension CGPoint {
    func distance(to other: CGPoint) -> CGFloat {
        hypot(x - other.x, y - other.y)
    }
}

/// A scroll gesture that remembers how much of its travel has already gone to the host.
private final class NativeStreamScrollRecognizer: UIPanGestureRecognizer {
    var sentTravel: CGFloat = 0
}

extension NativeStreamTouchView: UIGestureRecognizerDelegate {
    /// The in-game menu's own lists must keep scrolling under the same wheel.
    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                           shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }
}

final class NativeStreamTouchView: UIView {
    weak var inputBridge: NativeStreamInputBridge?
    var inputEnabled = true {
        didSet {
            guard inputEnabled != oldValue else { return }
            if !inputEnabled {
                cancelTouchInteraction()
            }
            updateAccessibilityPresentation()
        }
    }

    /// Every finger goes straight to the host as a digitizer contact. Mutually exclusive with the
    /// trackpad cursor above — the two would fight over the same fingers.
    var nativeTouchEnabled = false {
        didSet {
            guard nativeTouchEnabled != oldValue else { return }
            if nativeTouchEnabled {
                cancelTouchInteraction()
            } else {
                releaseAllNativeTouches()
            }
            updateAccessibilityPresentation()
        }
    }

    /// Tap clicks where the finger is, and a drag holds the button from where it started.
    var directClickEnabled = false {
        didSet {
            guard directClickEnabled != oldValue else { return }
            cancelTouchInteraction()
            updateAccessibilityPresentation()
        }
    }

    var geometryProvider: (() -> NativeStreamTouchGeometry)?
    var onZoomGesture: ((CGFloat, CGSize) -> Void)?
    /// Told how far down this view a finger landed, from 0 to 1, or nil when fingers only push
    /// the pointer around.
    var onPointed: (CGFloat?) -> Void = { _ in }

    /// Beside the main surface, which already takes the hardware keys and the scroll wheel.
    var trackpadOnly = false

    /// While the iOS keyboard is up, a tap on the game must not take it down.
    var keyboardPresented = false {
        didSet {
            guard oldValue, !keyboardPresented else { return }
            // Once the keyboard's field has let go, hardware keys come here again.
            DispatchQueue.main.async { [weak self] in self?.takeFirstResponder() }
        }
    }

    private func takeFirstResponder() {
        guard !keyboardPresented, !trackpadOnly else { return }
        becomeFirstResponder()
    }

    private static let tapMovementThreshold: CGFloat = 8
    private static let clickReleaseDelay: TimeInterval = 0.045
    /// Longest two-finger touch that still counts as a right-click tap rather than a pinch.
    private static let twoFingerTapMaxDuration: TimeInterval = 0.35

    private var touchSlots = NativeTouchSlotAllocator<ObjectIdentifier>()
    /// Where each finger landed, for the jitter dead zone and the scroll-scale pivot.
    private var nativeTouchOrigins: [ObjectIdentifier: CGPoint] = [:]

    private var activeTouch: UITouch?
    private var touchStartPoint: CGPoint?
    private var lastPoint: CGPoint?
    private var movedBeyondTapThreshold = false
    private var primaryButtonHeld = false
    private var releaseClickWork: DispatchWorkItem?
    private var pinchTouches: [UITouch] = []
    private var lastPinchDistance: CGFloat = 0
    private var lastPinchCentroid: CGPoint?
    private var pinchActive = false
    /// A two-finger touch that may still be a right-click tap: its fingers, where they landed,
    /// the farthest each has strayed, and when the first came down. Decided once both lift.
    private var twoFingerTap: (touches: [UITouch], origins: [CGPoint], travel: [CGFloat], start: TimeInterval)?
    private var suppressSingleTouchUntilAllEnded = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        isMultipleTouchEnabled = true
        backgroundColor = .clear
        isAccessibilityElement = true
        accessibilityLabel = "Stream input surface"
        accessibilityTraits = [.button, .allowsDirectInteraction]
        updateAccessibilityPresentation()
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override var canBecomeFirstResponder: Bool { true }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        installScrollRecognizers()
        if window != nil {
            takeFirstResponder()
        } else {
            releaseAllNativeTouches()
        }
    }

    private lazy var scrollRecognizers: [NativeStreamScrollRecognizer] = [UIScrollTypeMask.discrete, .continuous].map {
        let recognizer = NativeStreamScrollRecognizer(target: self, action: #selector(scrolled(_:)))
        recognizer.maximumNumberOfTouches = 0
        recognizer.allowedScrollTypesMask = $0
        recognizer.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.indirectPointer.rawValue)]
        recognizer.cancelsTouchesInView = false
        recognizer.delegate = self
        return recognizer
    }

    /// The recognizers sit on the stream's root view, not on this one: a scroll goes to whatever
    /// is under the pointer, and a locked pointer can be resting over a control drawn above.
    private func installScrollRecognizers() {
        scrollRecognizers.forEach { $0.view?.removeGestureRecognizer($0) }
        guard window != nil, !trackpadOnly else { return }
        let surface = sequence(first: self as UIResponder, next: \.next).lazy
            .compactMap { ($0 as? NativeStreamHostingController)?.view }.first ?? self
        scrollRecognizers.forEach(surface.addGestureRecognizer)
    }

    @objc private func scrolled(_ recognizer: NativeStreamScrollRecognizer) {
        guard recognizer.state == .began || recognizer.state == .changed, let surface = recognizer.view else {
            recognizer.sentTravel = 0
            return
        }
        let travel = recognizer.translation(in: surface).y
        let pending = travel - recognizer.sentTravel
        let wheelClick = recognizer.allowedScrollTypesMask == .discrete
        let delta = wheelClick
            ? NativeStreamScrollWheelPolicy.discreteDelta(travel: pending)
            : NativeStreamScrollWheelPolicy.continuousDelta(travel: pending, surfaceHeight: surface.bounds.height)
        guard delta != 0 else { return }
        recognizer.sentTravel = travel
        inputBridge?.sendHardwareMouseWheel(delta: delta)
    }

    private func updateAccessibilityPresentation() {
        isAccessibilityElement = inputEnabled || nativeTouchEnabled
        if nativeTouchEnabled {
            accessibilityHint = "Touch is sent to the game directly."
        } else if inputEnabled {
            accessibilityHint = directClickEnabled
                ? "Tap or drag where you want to click, tap with two fingers to right-click, or pinch with two fingers to zoom."
                : "Drag to move the pointer, tap to click, tap with two fingers to right-click, or pinch with two fingers to zoom."
        } else {
            accessibilityHint = nil
        }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        inputBridge?.noteStreamSurfaceTouches("began", touches)
        if let touch = touches.first, bounds.height > 0 {
            onPointed(nativeTouchEnabled || directClickEnabled ? touch.location(in: self).y / bounds.height : nil)
        }
        if nativeTouchEnabled {
            takeFirstResponder()
            dispatchNativeTouch(phase: NativeTouchPhase.down, touches: touches)
            return
        }
        guard inputEnabled else { return }
        takeFirstResponder()
        let liveTouches = activeTouches(in: event, fallback: touches)
        if liveTouches.count >= 2 {
            if pinchActive {
                updatePinch(using: liveTouches)
            } else {
                beginPinch(using: liveTouches)
            }
            return
        }
        guard !pinchActive,
              !suppressSingleTouchUntilAllEnded,
              activeTouch == nil,
              let touch = liveTouches.first ?? touches.first else { return }
        activeTouch = touch
        let point = touch.location(in: self)
        touchStartPoint = point
        lastPoint = point
        movedBeyondTapThreshold = false
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        if nativeTouchEnabled {
            dispatchNativeTouch(phase: NativeTouchPhase.move, touches: touches)
            return
        }
        trackTwoFingerTap(touches)
        guard inputEnabled else { return }
        let liveTouches = activeTouches(in: event, fallback: touches)
        if liveTouches.count >= 2 {
            if pinchActive {
                updatePinch(using: liveTouches)
            } else {
                beginPinch(using: liveTouches)
            }
            return
        }
        guard !pinchActive, !suppressSingleTouchUntilAllEnded else { return }
        guard let activeTouch, touches.contains(activeTouch), let lastPoint, let touchStartPoint else { return }
        let point = activeTouch.location(in: self)
        let wasDragging = movedBeyondTapThreshold
        if point.distance(to: touchStartPoint) > Self.tapMovementThreshold {
            movedBeyondTapThreshold = true
        }
        if !directClickEnabled {
            inputBridge?.sendTouchMouseMove(dx: point.x - lastPoint.x, dy: point.y - lastPoint.y)
        } else if movedBeyondTapThreshold {
            if !wasDragging { pressPrimary(at: touchStartPoint) }
            if primaryButtonHeld { movePointer(to: point) }
        }
        self.lastPoint = point
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        inputBridge?.noteStreamSurfaceTouches("ended", touches)
        if nativeTouchEnabled {
            dispatchNativeTouch(phase: NativeTouchPhase.up, touches: touches)
            return
        }
        trackTwoFingerTap(touches)
        let liveTouches = activeTouches(in: event, fallback: [])
        if liveTouches.isEmpty, finishTwoFingerTap(at: event?.timestamp ?? ProcessInfo.processInfo.systemUptime),
           inputEnabled {
            sendClick(button: 3)
        }
        if pinchActive {
            if liveTouches.count >= 2 {
                updatePinch(using: liveTouches)
            } else {
                endPinch(remainingTouches: liveTouches.count)
            }
            return
        }
        if suppressSingleTouchUntilAllEnded {
            if liveTouches.isEmpty {
                suppressSingleTouchUntilAllEnded = false
            }
            return
        }
        guard inputEnabled else { return }
        guard let activeTouch, touches.contains(activeTouch) else { return }
        let shouldClick = !movedBeyondTapThreshold
        let point = activeTouch.location(in: self)
        resetActiveTouch()
        if directClickEnabled {
            if shouldClick {
                sendPrimaryClick(at: point)
            } else if primaryButtonHeld {
                movePointer(to: point)
                releasePrimary()
            }
        } else if shouldClick {
            sendPrimaryClick()
        }
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        inputBridge?.noteStreamSurfaceTouches("cancelled", touches)
        if nativeTouchEnabled {
            dispatchNativeTouch(phase: NativeTouchPhase.cancel, touches: touches)
            return
        }
        twoFingerTap = nil
        let liveTouches = activeTouches(in: event, fallback: [])
        if pinchActive {
            endPinch(remainingTouches: liveTouches.count)
            return
        }
        if suppressSingleTouchUntilAllEnded {
            if liveTouches.isEmpty {
                suppressSingleTouchUntilAllEnded = false
            }
            return
        }
        guard let activeTouch, touches.contains(activeTouch) else { return }
        releasePrimary()
        resetActiveTouch()
    }

    /// Forwards fingers as native touch, so the host presents a digitizer and a touch-aware game
    /// switches to its own mobile UI.
    ///
    /// Unlike the cursor paths this keeps no per-gesture state beyond the finger-to-slot mapping
    /// and each finger's landing point. UIKit already delivers exactly the touches that changed,
    /// which is the split Android has to reconstruct from `MotionEvent.actionMasked`.
    private func dispatchNativeTouch(phase: UInt8, touches: Set<UITouch>) {
        guard let inputBridge, let geometry = geometryProvider?() else { return }
        let viewSize = bounds.size
        guard viewSize.width > 0, viewSize.height > 0,
              geometry.streamSize.width > 0, geometry.streamSize.height > 0 else {
            return
        }

        let scrollScale = min(max(geometry.scrollScale, 0.25), 2)
        let jitterThreshold = max(geometry.jitterThreshold, 0)
        let lifting = phase == NativeTouchPhase.up || phase == NativeTouchPhase.cancel

        var samples: [NativeTouchPointerSample<ObjectIdentifier>] = []
        samples.reserveCapacity(touches.count)

        for touch in touches {
            let identity = ObjectIdentifier(touch)
            let raw = touch.location(in: self)
            var location = raw

            switch phase {
            case NativeTouchPhase.down:
                nativeTouchOrigins[identity] = raw
            case NativeTouchPhase.move:
                let origin = nativeTouchOrigins[identity]
                if let origin, jitterThreshold > 0 {
                    // Hold the contact still until the finger has left a small dead zone around
                    // where it landed. Without this, sensor noise on a resting thumb reads as a
                    // micro-swipe and games treat it as a drag.
                    if hypot(raw.x - origin.x, raw.y - origin.y) < jitterThreshold { continue }
                }
                if let origin, scrollScale != 1 {
                    // Scale the apparent velocity of the gesture by moving the reported point
                    // further from where it started, rather than clamping coordinates.
                    location = CGPoint(
                        x: origin.x + (raw.x - origin.x) * scrollScale,
                        y: origin.y + (raw.y - origin.y) * scrollScale
                    )
                }
            default:
                nativeTouchOrigins.removeValue(forKey: identity)
            }

            let radius = touch.majorRadius.isFinite ? max(touch.majorRadius, 0) : 0
            samples.append(
                NativeTouchPointerSample(
                    pointer: identity,
                    location: location,
                    radiusX: radius,
                    radiusY: radius
                )
            )
        }

        guard !samples.isEmpty else { return }

        let records = NativeTouchGeometry.buildBatch(
            allocator: &touchSlots,
            phase: phase,
            pointers: samples,
            viewSize: viewSize,
            streamSize: geometry.streamSize,
            stretchToFill: geometry.stretchToFill,
            zoomScale: geometry.zoomScale,
            zoomOffset: geometry.zoomOffset
        )
        guard !records.isEmpty else { return }
        inputBridge.sendNativeTouch(records)

        if lifting, touchSlots.activeCount == 0 {
            nativeTouchOrigins.removeAll(keepingCapacity: true)
        }
    }

    /// Lifts every finger the host still believes is down. UIKit will not deliver the missing
    /// `touchesEnded` when the surface is torn down or the mode is switched mid-gesture.
    func releaseAllNativeTouches() {
        nativeTouchOrigins.removeAll(keepingCapacity: true)
        let records = NativeTouchGeometry.cancelAll(allocator: &touchSlots)
        guard !records.isEmpty else { return }
        inputBridge?.sendNativeTouch(records)
    }

    /// Lifts fingers and the held mouse button when the surface goes away.
    func releaseAllTouches() {
        releaseAllNativeTouches()
        cancelTouchInteraction()
    }

    private func activeTouches(in event: UIEvent?, fallback: Set<UITouch>) -> [UITouch] {
        let candidates = event?.touches(for: self) ?? fallback
        return candidates.filter { touch in
            touch.phase == .began || touch.phase == .moved || touch.phase == .stationary
        }
    }

    private func beginPinch(using touches: [UITouch]) {
        guard touches.count >= 2 else { return }
        releasePrimary()
        resetActiveTouch()
        pinchTouches = Array(touches.prefix(2))
        let points = pinchTouches.map { $0.location(in: self) }
        lastPinchDistance = points[0].distance(to: points[1])
        lastPinchCentroid = CGPoint(
            x: (points[0].x + points[1].x) / 2,
            y: (points[0].y + points[1].y) / 2
        )
        pinchActive = true
        // Only exactly two fresh fingers can be a right-click tap: not three, and not a new finger
        // joining one left over from an earlier gesture.
        twoFingerTap = touches.count == 2 && !suppressSingleTouchUntilAllEnded
            ? (pinchTouches, points, [0, 0], pinchTouches.map(\.timestamp).min() ?? ProcessInfo.processInfo.systemUptime)
            : nil
        suppressSingleTouchUntilAllEnded = true
    }

    /// Records how far each tap finger has strayed, so a pinch that goes out and comes back
    /// is not mistaken for a tap. Reads only the touches UIKit is delivering right now.
    private func trackTwoFingerTap(_ delivered: Set<UITouch>) {
        guard var tap = twoFingerTap else { return }
        for index in tap.touches.indices where delivered.contains(tap.touches[index]) {
            let distance = tap.touches[index].location(in: self).distance(to: tap.origins[index])
            tap.travel[index] = max(tap.travel[index], distance)
        }
        twoFingerTap = tap
    }

    /// Called once every finger is up: whether the two-finger touch was a right-click tap.
    private func finishTwoFingerTap(at time: TimeInterval) -> Bool {
        defer { twoFingerTap = nil }
        guard let tap = twoFingerTap else { return false }
        return Self.isTwoFingerTap(travel: tap.travel, duration: time - tap.start)
    }

    /// Both fingers stayed within the tap distance the whole time and lifted quickly.
    static func isTwoFingerTap(travel: [CGFloat], duration: TimeInterval) -> Bool {
        travel.count == 2 && duration <= twoFingerTapMaxDuration && travel.allSatisfy { $0 <= tapMovementThreshold }
    }

    private func updatePinch(using touches: [UITouch]) {
        guard touches.count >= 2 else { return }
        let liveTouchSet = Set(touches)
        if touches.count != 2 { twoFingerTap = nil }
        if pinchTouches.count != 2 || !pinchTouches.allSatisfy(liveTouchSet.contains) {
            twoFingerTap = nil
            pinchTouches = Array(touches.prefix(2))
            let points = pinchTouches.map { $0.location(in: self) }
            lastPinchDistance = points[0].distance(to: points[1])
            lastPinchCentroid = CGPoint(
                x: (points[0].x + points[1].x) / 2,
                y: (points[0].y + points[1].y) / 2
            )
            return
        }

        let firstPoint = pinchTouches[0].location(in: self)
        let secondPoint = pinchTouches[1].location(in: self)
        let distance = firstPoint.distance(to: secondPoint)
        let centroid = CGPoint(
            x: (firstPoint.x + secondPoint.x) / 2,
            y: (firstPoint.y + secondPoint.y) / 2
        )
        if let lastPinchCentroid, lastPinchDistance > 0, distance > 0 {
            let scaleChange = min(max(distance / lastPinchDistance, 0.82), 1.22)
            onZoomGesture?(
                scaleChange,
                CGSize(
                    width: centroid.x - lastPinchCentroid.x,
                    height: centroid.y - lastPinchCentroid.y
                )
            )
        }
        lastPinchDistance = distance
        lastPinchCentroid = centroid
    }

    private func endPinch(remainingTouches: Int) {
        pinchTouches.removeAll(keepingCapacity: true)
        lastPinchDistance = 0
        lastPinchCentroid = nil
        pinchActive = false
        suppressSingleTouchUntilAllEnded = remainingTouches > 0
    }

    private func cancelTouchInteraction() {
        releasePrimary()
        resetActiveTouch()
        pinchTouches.removeAll(keepingCapacity: true)
        lastPinchDistance = 0
        lastPinchCentroid = nil
        pinchActive = false
        twoFingerTap = nil
        suppressSingleTouchUntilAllEnded = false
    }

    private func resetActiveTouch() {
        activeTouch = nil
        touchStartPoint = nil
        lastPoint = nil
        movedBeyondTapThreshold = false
    }

    override func accessibilityActivate() -> Bool {
        guard inputEnabled else { return false }
        sendPrimaryClick()
        return true
    }

    /// The point of the picture under `point`, or nil on the letterbox bars when not clamping.
    private func streamPosition(at point: CGPoint, clamp: Bool) -> (point: CGPoint, streamSize: CGSize)? {
        guard let geometry = geometryProvider?(), bounds.width > 0, bounds.height > 0 else { return nil }
        let mapped = NativeTouchGeometry.streamPoint(
            touch: point, viewSize: bounds.size, streamSize: geometry.streamSize,
            stretchToFill: geometry.stretchToFill, zoomScale: geometry.zoomScale, zoomOffset: geometry.zoomOffset,
            clamp: clamp
        )
        guard (0...geometry.streamSize.width).contains(mapped.x),
              (0...geometry.streamSize.height).contains(mapped.y) else { return nil }
        return (mapped, geometry.streamSize)
    }

    private func movePointer(to point: CGPoint) {
        guard let position = streamPosition(at: point, clamp: true) else { return }
        inputBridge?.sendTouchMousePosition(position.point, streamSize: position.streamSize)
    }

    /// Holds the left button down where a finger landed. Nothing happens on the letterbox bars.
    private func pressPrimary(at point: CGPoint) {
        guard inputEnabled, let position = streamPosition(at: point, clamp: false) else { return }
        releasePrimary()
        primaryButtonHeld = true
        inputBridge?.sendTouchMousePosition(position.point, streamSize: position.streamSize, buttonDown: true)
    }

    private func releasePrimary() {
        releaseClickWork?.cancel()
        releaseClickWork = nil
        guard primaryButtonHeld else { return }
        primaryButtonHeld = false
        inputBridge?.sendMouseButton(1, pressed: false)
    }

    /// Clicks at `point` when given one, otherwise wherever the host's pointer is.
    private func sendPrimaryClick(at point: CGPoint? = nil) {
        guard inputEnabled else { return }
        releasePrimary()
        if let point {
            pressPrimary(at: point)
        } else {
            primaryButtonHeld = true
            inputBridge?.sendMouseButton(1, pressed: true)
        }
        guard primaryButtonHeld else { return }
        let work = DispatchWorkItem { [weak self] in self?.releasePrimary() }
        releaseClickWork = work
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.clickReleaseDelay, execute: work)
    }

    private func sendClick(button: Int) {
        guard inputEnabled else { return }
        inputBridge?.sendMouseButton(button, pressed: true)
        DispatchQueue.main.asyncAfter(deadline: .now() + Self.clickReleaseDelay) { [weak self] in
            self?.inputBridge?.sendMouseButton(button, pressed: false)
        }
    }

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        guard inputBridge?.forwardPresses(presses, pressed: true) == true else {
            super.pressesBegan(presses, with: event)
            return
        }
    }

    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        guard inputBridge?.forwardPresses(presses, pressed: false) == true else {
            super.pressesEnded(presses, with: event)
            return
        }
    }

    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        _ = inputBridge?.forwardPresses(presses, pressed: false)
        super.pressesCancelled(presses, with: event)
    }

}

extension NativeStreamInputBridge {
    /// Sends hardware keys that arrive through UIKit to the game. False when none has a mapping.
    func forwardPresses(_ presses: Set<UIPress>, pressed: Bool) -> Bool {
        var handled = false
        for press in presses {
            guard let key = press.key else { continue }
            noteUIKitKeyEvent(command: key.modifierFlags.contains(.command)
                || key.keyCode == .keyboardLeftGUI || key.keyCode == .keyboardRightGUI)
            guard let mapping = NativeStreamUIKitKeyboardMapper.mapping(for: key.keyCode) else { continue }
            sendKey(
                mapping: mapping,
                pressed: pressed,
                modifiers: NativeStreamUIKitKeyboardMapper.modifiers(for: key.modifierFlags)
            )
            handled = true
        }
        return handled
    }
}

enum NativeStreamUIKitKeyboardMapper {
    private static let mappingByHID: [Int: NativeStreamKeyboardMapping] = [
        0x04: .init(virtualKey: 0x41, scanCode: 0x001e),
        0x05: .init(virtualKey: 0x42, scanCode: 0x0030),
        0x06: .init(virtualKey: 0x43, scanCode: 0x002e),
        0x07: .init(virtualKey: 0x44, scanCode: 0x0020),
        0x08: .init(virtualKey: 0x45, scanCode: 0x0012),
        0x09: .init(virtualKey: 0x46, scanCode: 0x0021),
        0x0a: .init(virtualKey: 0x47, scanCode: 0x0022),
        0x0b: .init(virtualKey: 0x48, scanCode: 0x0023),
        0x0c: .init(virtualKey: 0x49, scanCode: 0x0017),
        0x0d: .init(virtualKey: 0x4a, scanCode: 0x0024),
        0x0e: .init(virtualKey: 0x4b, scanCode: 0x0025),
        0x0f: .init(virtualKey: 0x4c, scanCode: 0x0026),
        0x10: .init(virtualKey: 0x4d, scanCode: 0x0032),
        0x11: .init(virtualKey: 0x4e, scanCode: 0x0031),
        0x12: .init(virtualKey: 0x4f, scanCode: 0x0018),
        0x13: .init(virtualKey: 0x50, scanCode: 0x0019),
        0x14: .init(virtualKey: 0x51, scanCode: 0x0010),
        0x15: .init(virtualKey: 0x52, scanCode: 0x0013),
        0x16: .init(virtualKey: 0x53, scanCode: 0x001f),
        0x17: .init(virtualKey: 0x54, scanCode: 0x0014),
        0x18: .init(virtualKey: 0x55, scanCode: 0x0016),
        0x19: .init(virtualKey: 0x56, scanCode: 0x002f),
        0x1a: .init(virtualKey: 0x57, scanCode: 0x0011),
        0x1b: .init(virtualKey: 0x58, scanCode: 0x002d),
        0x1c: .init(virtualKey: 0x59, scanCode: 0x0015),
        0x1d: .init(virtualKey: 0x5a, scanCode: 0x002c),
        0x1e: .init(virtualKey: 0x31, scanCode: 0x0002),
        0x1f: .init(virtualKey: 0x32, scanCode: 0x0003),
        0x20: .init(virtualKey: 0x33, scanCode: 0x0004),
        0x21: .init(virtualKey: 0x34, scanCode: 0x0005),
        0x22: .init(virtualKey: 0x35, scanCode: 0x0006),
        0x23: .init(virtualKey: 0x36, scanCode: 0x0007),
        0x24: .init(virtualKey: 0x37, scanCode: 0x0008),
        0x25: .init(virtualKey: 0x38, scanCode: 0x0009),
        0x26: .init(virtualKey: 0x39, scanCode: 0x000a),
        0x27: .init(virtualKey: 0x30, scanCode: 0x000b),
        0x28: .init(virtualKey: 0x0d, scanCode: 0x001c),
        0x29: .init(virtualKey: 0x1b, scanCode: 0x0001),
        0x2a: .init(virtualKey: 0x08, scanCode: 0x000e),
        0x2b: .init(virtualKey: 0x09, scanCode: 0x000f),
        0x2c: .init(virtualKey: 0x20, scanCode: 0x0039),
        0x2d: .init(virtualKey: 0xbd, scanCode: 0x000c),
        0x2e: .init(virtualKey: 0xbb, scanCode: 0x000d),
        0x2f: .init(virtualKey: 0xdb, scanCode: 0x001a),
        0x30: .init(virtualKey: 0xdd, scanCode: 0x001b),
        0x31: .init(virtualKey: 0xdc, scanCode: 0x002b),
        0x33: .init(virtualKey: 0xba, scanCode: 0x0027),
        0x34: .init(virtualKey: 0xde, scanCode: 0x0028),
        0x35: .init(virtualKey: 0xc0, scanCode: 0x0029),
        0x36: .init(virtualKey: 0xbc, scanCode: 0x0033),
        0x37: .init(virtualKey: 0xbe, scanCode: 0x0034),
        0x38: .init(virtualKey: 0xbf, scanCode: 0x0035),
        0x39: .init(virtualKey: 0x14, scanCode: 0x003a),
        0x3a: .init(virtualKey: 0x70, scanCode: 0x003b),
        0x3b: .init(virtualKey: 0x71, scanCode: 0x003c),
        0x3c: .init(virtualKey: 0x72, scanCode: 0x003d),
        0x3d: .init(virtualKey: 0x73, scanCode: 0x003e),
        0x3e: .init(virtualKey: 0x74, scanCode: 0x003f),
        0x3f: .init(virtualKey: 0x75, scanCode: 0x0040),
        0x40: .init(virtualKey: 0x76, scanCode: 0x0041),
        0x41: .init(virtualKey: 0x77, scanCode: 0x0042),
        0x42: .init(virtualKey: 0x78, scanCode: 0x0043),
        0x43: .init(virtualKey: 0x79, scanCode: 0x0044),
        0x44: .init(virtualKey: 0x7a, scanCode: 0x0057),
        0x45: .init(virtualKey: 0x7b, scanCode: 0x0058),
        0x46: .init(virtualKey: 0x2c, scanCode: 0xe037),
        0x47: .init(virtualKey: 0x91, scanCode: 0x0046),
        0x48: .init(virtualKey: 0x13, scanCode: 0x0045),
        0x49: .init(virtualKey: 0x2d, scanCode: 0xe052),
        0x4a: .init(virtualKey: 0x24, scanCode: 0xe047),
        0x4b: .init(virtualKey: 0x21, scanCode: 0xe049),
        0x4c: .init(virtualKey: 0x2e, scanCode: 0xe053),
        0x4d: .init(virtualKey: 0x23, scanCode: 0xe04f),
        0x4e: .init(virtualKey: 0x22, scanCode: 0xe051),
        0x4f: .init(virtualKey: 0x27, scanCode: 0xe04d),
        0x50: .init(virtualKey: 0x25, scanCode: 0xe04b),
        0x51: .init(virtualKey: 0x28, scanCode: 0xe050),
        0x52: .init(virtualKey: 0x26, scanCode: 0xe048),
        0x58: .init(virtualKey: 0x0d, scanCode: 0xe01c),
        0x65: .init(virtualKey: 0x5d, scanCode: 0xe05d),
        // Command is Ctrl and Control is the Windows key, as in the Mac desktop app.
        0xe0: .init(virtualKey: 0x5b, scanCode: 0xe05b),
        0xe1: .init(virtualKey: 0xa0, scanCode: 0x002a),
        0xe2: .init(virtualKey: 0xa4, scanCode: 0x0038),
        0xe3: .init(virtualKey: 0xa2, scanCode: 0x001d),
        0xe4: .init(virtualKey: 0x5c, scanCode: 0xe05c),
        0xe5: .init(virtualKey: 0xa1, scanCode: 0x0036),
        0xe6: .init(virtualKey: 0xa5, scanCode: 0xe038),
        0xe7: .init(virtualKey: 0xa3, scanCode: 0xe01d)
    ]

    static func mapping(for keyCode: UIKeyboardHIDUsage) -> NativeStreamKeyboardMapping? {
        mappingByHID[Int(keyCode.rawValue)]
    }

    /// Command is sent as Ctrl and Control as the Windows key, as the Mac desktop app does.
    static func modifiers(for flags: UIKeyModifierFlags) -> UInt16 {
        NativeStreamKeyboardModifiers.flags(
            shift: flags.contains(.shift),
            control: flags.contains(.control),
            option: flags.contains(.alternate),
            command: flags.contains(.command),
            capsLock: flags.contains(.alphaShift),
            numLock: false
        )
    }
}

private struct NativeStreamRumbleCommand {
    let controllerId: Int
    let weakMagnitude: Int
    let strongMagnitude: Int
}

private enum NativeStreamHapticsParser {
    static func parse(_ data: Data) -> NativeStreamRumbleCommand? {
        let bytes = [UInt8](data)
        guard bytes.count >= 2 else { return nil }
        let firstWord = uint16LE(bytes, 0)
        if firstWord == 267 {
            return parseLegacy(bytes, offset: 2)
        }
        switch firstWord & 0xff {
        case 34:
            return parseSubMessage(bytes, offset: 1)
        case 32, 33, 35, 36, 255:
            return nil
        default:
            return parseLegacy(bytes, offset: 0)
        }
    }

    private static func parseSubMessage(_ bytes: [UInt8], offset: Int) -> NativeStreamRumbleCommand? {
        guard offset >= 0, offset + 4 <= bytes.count else { return nil }
        let type = uint32LE(bytes, offset)
        if type == 267 {
            return parseLegacy(bytes, offset: offset + 4)
        }
        if type == 17 {
            return parseOc(bytes, offset: offset + 4)
        }
        return nil
    }

    private static func parseLegacy(_ bytes: [UInt8], offset: Int) -> NativeStreamRumbleCommand? {
        guard offset >= 0, offset + 10 <= bytes.count else { return nil }
        guard uint16LE(bytes, offset) == 1 else { return nil }
        guard uint16LE(bytes, offset + 2) >= 6 else { return nil }
        return NativeStreamRumbleCommand(
            controllerId: Int(uint16LE(bytes, offset + 4)),
            weakMagnitude: Int(uint16LE(bytes, offset + 6)),
            strongMagnitude: Int(uint16LE(bytes, offset + 8))
        )
    }

    private static func parseOc(_ bytes: [UInt8], offset: Int) -> NativeStreamRumbleCommand? {
        guard offset >= 0, offset + 9 <= bytes.count else { return nil }
        let controllerByte = Int(bytes[offset])
        guard controllerByte >= 6, controllerByte < 10 else { return nil }
        let reportKind = bytes[offset + 3]
        let flags = bytes[offset + 4]
        guard reportKind == 5, (flags & 0xfe) == 0 else { return nil }
        return NativeStreamRumbleCommand(
            controllerId: controllerByte - 6,
            weakMagnitude: Int(bytes[offset + 7]) << 8,
            strongMagnitude: Int(bytes[offset + 8]) << 8
        )
    }

    private static func uint16LE(_ bytes: [UInt8], _ offset: Int) -> UInt16 {
        UInt16(bytes[offset]) | (UInt16(bytes[offset + 1]) << 8)
    }

    private static func uint32LE(_ bytes: [UInt8], _ offset: Int) -> UInt32 {
        UInt32(bytes[offset])
            | (UInt32(bytes[offset + 1]) << 8)
            | (UInt32(bytes[offset + 2]) << 16)
            | (UInt32(bytes[offset + 3]) << 24)
    }
}

private extension RTCRtpCodecCapability {
    func codecParameterInt(_ name: String) -> Int? {
        parameters[name].flatMap(Int.init)
    }
}
#endif
