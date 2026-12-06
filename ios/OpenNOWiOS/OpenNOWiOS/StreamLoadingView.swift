import AVKit
import SwiftUI

struct StreamLoadingView: View {
  @EnvironmentObject private var store: OpenNOWStore
  @Environment(\.openNowAccent) private var accent
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @State private var isAdMuted = false
  @State private var pendingEnd: SessionEndTarget?
  var coversBottomBar = false

  var body: some View {
    let isPastQueue = store.activeSession.map(QueueSessionPhase.isPastQueue) ?? false
    let ad = store.activeQueueAd
    let adState = store.effectiveAdState
    let isPaused = !isPastQueue && (adState?.opportunity?.queuePaused == true || adState?.isQueuePaused == true)
    let needsAd = !isPastQueue && ad != nil && (adState?.sessionAdsRequired ?? adState?.isAdsRequired ?? false)
    let status = queueStatus(isPastQueue: isPastQueue, isPaused: isPaused)

    GeometryReader { proxy in
      let isWide = proxy.size.width >= 600 && !dynamicTypeSize.isAccessibilitySize
      ScrollView {
        queuePanel(ad: ad, adMessage: adState?.message, status: status, isPaused: isPaused,
                   needsAd: needsAd, isWide: isWide)
          .padding(OpenNOWSpacing.xl)
          .frame(maxWidth: .infinity)
          .frame(minHeight: proxy.size.height)
      }
      .scrollBounceBehavior(.basedOnSize)
    }
    .background {
      QueueBackdrop(accent: accent.color)
        .ignoresSafeArea(edges: coversBottomBar ? .all : [.top, .leading, .trailing])
    }
    .confirmationDialog(
      pendingEnd?.title ?? "Leave Queue?",
      isPresented: Binding(get: { pendingEnd != nil }, set: { if !$0 { pendingEnd = nil } }),
      titleVisibility: .visible,
      presenting: pendingEnd
    ) { target in
      Button(target.actionTitle, role: .destructive) {
        guard target.matches(activeSession: store.activeSession, remoteSessions: store.resumableSessions) else { return }
        Task { await store.endSession() }
      }
      Button("Keep Waiting", role: .cancel) {}
    } message: { target in
      Text(target.message)
    }
  }

  private func queueStatus(isPastQueue: Bool, isPaused: Bool) -> QueueStatus {
    if isPastQueue {
      return store.activeSession?.status == 1 ? .settingUp : .connecting
    }
    if let position = store.displayQueuePosition, position > 0 {
      return .position(position)
    }
    if isPaused { return .paused }
    if store.activeSession?.seatSetupStep == 1 { return .waitingForRig }
    return store.isLaunchingSession ? .starting : .waiting
  }

  private func queuePanel(
    ad: SessionAdInfo?, adMessage: String?, status: QueueStatus, isPaused: Bool,
    needsAd: Bool, isWide: Bool
  ) -> some View {
    let layout = isWide
      ? AnyLayout(HStackLayout(spacing: OpenNOWSpacing.xxl))
      : AnyLayout(VStackLayout(spacing: OpenNOWSpacing.xl))
    return layout {
      if let ad {
        QueueAdPlayerCard(ad: ad, message: adMessage, isMuted: $isAdMuted)
          .id(ad.adId)
          .frame(maxWidth: 460)
      } else {
        queueGameArtwork
      }

      VStack(spacing: OpenNOWSpacing.lg) {
        VStack(spacing: OpenNOWSpacing.sm) {
          if let game = store.activeSession?.game {
            Text(verbatim: game.title)
              .font(.title2.weight(.bold))
              .accessibilityAddTraits(.isHeader)
          }
          QueueStatusLine(status: status, isPaused: isPaused)

          if needsAd {
            Text("Watch ad to continue")
              .foregroundStyle(OpenNOWPalette.statusNotice)
          } else if isPaused, status != .paused {
            Text("Queue paused")
              .foregroundStyle(OpenNOWPalette.statusNotice)
          } else if case .position = status {
            QueueTrendLine(trend: store.queueTrend)
          }
        }
        .font(.subheadline)
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)

        actionButtons
        queueError
      }
      .frame(maxWidth: isWide && ad != nil ? 280 : 400)
    }
    .frame(maxWidth: isWide ? 820 : 540)
  }

  private var queueGameArtwork: some View {
    ZStack {
      if let game = store.activeSession?.game {
        GameArtworkView(
          game: game,
          iconSize: 52,
          role: .queue
        )
      } else {
        BrandLogoView(size: 56)
          .frame(maxWidth: .infinity, maxHeight: .infinity)
          .background(OpenNOWPalette.surfaceRaised)
      }
    }
    .aspectRatio(16.0 / 9.0, contentMode: .fit)
    .frame(maxWidth: 240)
    .clipShape(RoundedRectangle(cornerRadius: OpenNOWRadius.lg))
    .overlay {
      RoundedRectangle(cornerRadius: OpenNOWRadius.lg)
        .strokeBorder(OpenNOWPalette.hairline, lineWidth: 1)
    }
    .accessibilityHidden(true)
  }

  private var actionButtons: some View {
    let layout = dynamicTypeSize.isAccessibilitySize
      ? AnyLayout(VStackLayout(spacing: OpenNOWSpacing.sm))
      : AnyLayout(HStackLayout(spacing: OpenNOWSpacing.sm))
    return layout {
      Button {
        Haptics.light()
        store.minimizeQueueOverlay()
      } label: {
        Text("Minimize")
      }
      .accessibilityHint("Keep waiting while browsing OpenNOW")

      Button(role: .destructive) {
        Haptics.medium()
        if let session = store.activeSession {
          pendingEnd = .current(session)
        } else {
          Task { await store.endSession() }
        }
      } label: {
        if let session = store.activeSession {
          Text(SessionEndTarget.current(session).actionTitle)
        } else {
          Text("Cancel Launch")
        }
      }
    }
    .buttonStyle(QueueActionButtonStyle())
  }

  @ViewBuilder private var queueError: some View {
    if let error = store.sessionError, !error.isEmpty {
      Text(error)
        .font(.footnote)
        .foregroundStyle(OpenNOWPalette.statusPoor)
        .multilineTextAlignment(.center)
    }
  }
}

struct QueueActionButtonStyle: ButtonStyle {
  @Environment(\.openNowAccent) private var accent

  func makeBody(configuration: Configuration) -> some View {
    let tint = configuration.role == .destructive ? Color.red : accent.color
    configuration.label
      .font(.subheadline.weight(.medium))
      .foregroundStyle(tint)
      .padding(.horizontal, 14)
      .padding(.vertical, 7)
      .background(tint.opacity(configuration.isPressed ? 0.24 : 0.12),
                  in: RoundedRectangle(cornerRadius: 10, style: .continuous))
      .frame(minWidth: OpenNOWSpacing.hitTarget, minHeight: OpenNOWSpacing.hitTarget)
      .contentShape(Rectangle())
  }
}

// Bare AVPlayerViewController wrapper — no system transport controls so only
// our custom play/pause button is visible (no ±10s skip buttons).
private struct AdVideoView: UIViewControllerRepresentable {
  let player: AVPlayer

  func makeUIViewController(context: Context) -> AVPlayerViewController {
    let vc = AVPlayerViewController()
    vc.player = player
    vc.showsPlaybackControls = false
    vc.videoGravity = .resizeAspect
    return vc
  }

  func updateUIViewController(_ vc: AVPlayerViewController, context: Context) {
    if vc.player !== player {
      vc.player = player
    }
  }
}

private struct QueueAdPlayerCard: View {
  private enum ReplacementRequest {
    case idle, sending, requested, failed
  }

  @EnvironmentObject private var store: OpenNOWStore
  @Environment(\.dynamicTypeSize) private var dynamicTypeSize
  @Environment(\.openURL) private var openURL
  let ad: SessionAdInfo
  let message: String?
  @Binding var isMuted: Bool

  @State private var player = AVPlayer()
  @State private var adDurationObserver: Any?
  @State private var adEndObserver: NSObjectProtocol?
  @State private var adStatusObservation: NSKeyValueObservation?
  @State private var didSendFinish = false
  @State private var hasReportedPlaying = false
  @State private var isPaused = false
  @State private var isPlaying = false
  @State private var isShowingReportConfirmation = false
  @State private var playbackFailed = false
  @State private var replacementRequest = ReplacementRequest.idle

  private var mediaURL: URL? {
    let sources = ad.adMediaFiles.map(\.mediaFileUrl) + [ad.adUrl, ad.mediaUrl]
    return sources.compactMap { source -> URL? in
      guard let source, let url = URL(string: source), let scheme = url.scheme?.lowercased(),
            scheme == "https" || scheme == "http", url.host != nil else { return nil }
      return url
    }.first
  }

  var body: some View {
    if !didSendFinish {
      VStack(alignment: .leading, spacing: OpenNOWSpacing.sm) {
        adHeader

        Group {
          if let url = mediaURL {
            ZStack(alignment: .bottom) {
              AdVideoView(player: player)
                .aspectRatio(16.0 / 9.0, contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: 12))

              if !playbackFailed { adPlaybackControls }
            }
            .onAppear {
              configurePlayer(url: url)
            }
            .onChangeCompat(of: url) { updatedURL in
              configurePlayer(url: updatedURL)
            }
            .onDisappear {
              teardownPlayer()
            }
            .onReceive(NotificationCenter.default.publisher(for: .AVPlayerItemFailedToPlayToEndTime)) { note in
              guard let item = note.object as? AVPlayerItem, player.currentItem === item else { return }
              showPlaybackFailure()
            }
          }
          if playbackFailed || mediaURL == nil {
            adRecovery
          }
        }

        if let message, !message.isEmpty {
          Text(message)
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        }
      }
      .padding(OpenNOWSpacing.md)
      .background(OpenNOWPalette.surfaceRaised, in: RoundedRectangle(cornerRadius: OpenNOWRadius.lg))
      .frame(maxWidth: .infinity)
      .confirmationDialog(
        "Report this ad?",
        isPresented: $isShowingReportConfirmation,
        titleVisibility: .visible
      ) {
        Button("Open NVIDIA Support") {
          if let supportURL = URL(string: "https://www.nvidia.com/en-us/support/consumer/") {
            openURL(supportURL)
          }
        }
        Button("Cancel", role: .cancel) {}
      }
    }
  }

  private var adHeader: some View {
    let layout = dynamicTypeSize.isAccessibilitySize
      ? AnyLayout(VStackLayout(alignment: .leading))
      : AnyLayout(HStackLayout(spacing: OpenNOWSpacing.sm))
    return layout {
      Text("Advertisement")
        .font(.subheadline.weight(.semibold))
        .frame(maxWidth: .infinity, alignment: .leading)

      Button {
        isShowingReportConfirmation = true
      } label: {
        Label("Report Ad", systemImage: "exclamationmark.bubble")
      }
      .font(.subheadline)
      .minimumHitTarget()
      .accessibilityHint("Opens NVIDIA Support after confirmation")
    }
  }

  private var adPlaybackControls: some View {
    HStack {
      Button {
        if isPlaying {
          player.pause()
        } else {
          player.play()
        }
      } label: {
        Image(systemName: isPlaying ? "pause.fill" : "play.fill")
          .font(.caption.bold())
          .foregroundStyle(.white)
          .frame(width: OpenNOWSpacing.hitTarget, height: OpenNOWSpacing.hitTarget)
          .background(.ultraThinMaterial, in: Circle())
      }
      .accessibilityLabel(isPlaying ? "Pause ad" : "Play ad")

      Spacer()

      Button {
        toggleMute()
      } label: {
        Image(systemName: isMuted ? "speaker.slash.fill" : "speaker.wave.2.fill")
          .font(.caption.bold())
          .foregroundStyle(.white)
          .frame(width: OpenNOWSpacing.hitTarget, height: OpenNOWSpacing.hitTarget)
          .background(.ultraThinMaterial, in: Circle())
      }
      .accessibilityLabel(isMuted ? "Unmute ad" : "Mute ad")
    }
    .padding(8)
  }

  private var adRecovery: some View {
    VStack(alignment: .leading, spacing: 6) {
      if replacementRequest == .requested {
        Label("Waiting for a new ad", systemImage: "hourglass")
      } else {
        Label(replacementRequest == .failed ? "Couldn’t request another ad" : "Ad couldn’t play", systemImage: "video.slash")
        if let mediaURL, replacementRequest != .sending {
          Button("Retry Playback") { configurePlayer(url: mediaURL) }
            .buttonStyle(.borderedProminent)
        }
        Button {
          replacementRequest = .sending
          Task { @MainActor in
            replacementRequest = await store.requestReplacementQueueAd(adId: ad.adId) ? .requested : .failed
          }
        } label: {
          if replacementRequest == .sending {
            ProgressView().accessibilityLabel("Requesting another ad")
          } else {
            Text("Request Another Ad")
          }
        }
        .buttonStyle(.bordered)
        .disabled(replacementRequest == .sending)
      }
    }
    .font(.subheadline)
  }

  private func showPlaybackFailure() {
    guard !didSendFinish, !playbackFailed else { return }
    playbackFailed = true
    player.pause()
  }

  private func configurePlayer(url: URL) {
    teardownPlayer()
    hasReportedPlaying = false
    isPaused = false
    isPlaying = false
    playbackFailed = false
    replacementRequest = .idle

    let item = AVPlayerItem(url: url)
    player.replaceCurrentItem(with: item)
    adStatusObservation = item.observe(\.status, options: [.initial, .new]) { item, _ in
      guard item.status == .failed else { return }
      Task { @MainActor in
        guard player.currentItem === item else { return }
        showPlaybackFailure()
      }
    }
    player.isMuted = isMuted
    player.volume = 0.3
    player.play()

    adDurationObserver = player.addPeriodicTimeObserver(
      forInterval: CMTime(seconds: 0.25, preferredTimescale: 600),
      queue: .main
    ) { _ in
      guard player.currentItem === item, !playbackFailed else { return }
      let nowPlaying = player.rate > 0.01
      if isPlaying != nowPlaying { isPlaying = nowPlaying }
      if nowPlaying, !hasReportedPlaying {
        hasReportedPlaying = true
        isPaused = false
        Task { @MainActor in
          store.reportQueueAdStarted(adId: ad.adId)
        }
      } else if !nowPlaying, hasReportedPlaying, !didSendFinish, !isPaused {
        isPaused = true
        Task { @MainActor in
          store.reportQueueAdPaused(adId: ad.adId)
        }
      } else if nowPlaying {
        isPaused = false
      }
    }

    adEndObserver = NotificationCenter.default.addObserver(
      forName: .AVPlayerItemDidPlayToEndTime,
      object: item,
      queue: .main
    ) { _ in
      guard player.currentItem === item, !didSendFinish else { return }
      let watchedTimeMs = max(0, Int(exactly: (item.currentTime().seconds * 1000).rounded()) ?? 0)
      didSendFinish = true
      isPlaying = false
      Task { @MainActor in
        store.reportQueueAdFinished(adId: ad.adId, watchedTimeInMs: watchedTimeMs)
      }
    }
  }

  private func teardownPlayer() {
    player.pause()
    adStatusObservation = nil
    if let observer = adDurationObserver {
      player.removeTimeObserver(observer)
      adDurationObserver = nil
    }
    if let observer = adEndObserver {
      NotificationCenter.default.removeObserver(observer)
      adEndObserver = nil
    }
    player.replaceCurrentItem(with: nil)
  }

  private func toggleMute() {
    isMuted.toggle()
    player.isMuted = isMuted
  }

}
