import SwiftUI
import UIKit
import ImageIO
import GameController
import Combine
import CryptoKit

func catalogStableGameKey(_ game: CloudGame) -> String {
    if let uuid = game.uuid?.trimmingCharacters(in: .whitespacesAndNewlines), !uuid.isEmpty {
        return uuid.lowercased()
    }
    return game.id.lowercased()
}

/// Face buttons the catalog listens to while a controller drives touch mode.
enum CatalogControllerButton: CaseIterable {
    case a
    case x
    case y
}

/// Touch mode with a controller (§5.5): on the focused Home, Library or Store card, **Y** pins the
/// game to Home or removes it, and **A** opens it through the system focus engine that already
/// activates the focused card. X is unbound, and Y no longer plays.
///
/// The controller itself is read by `ConsoleControllerInput` (§5.3), which the shell routes: in
/// touch mode, while this coordinator is enabled, its Y presses arrive at `handle(_:)`. The type
/// stays as the cards' view of that routing (the focused card's actions and whether a controller
/// is connected), because the cards, the tests and the `--opennow-store-preview` path inject it.
@MainActor
final class CatalogControllerShortcutCoordinator: ObservableObject {
    @Published private(set) var isEnabled = false
    @Published private(set) var controllerConnected = false

    private struct FocusedActions {
        let owner: UUID
        let togglePin: () -> Void
    }

    private var focusedActions: FocusedActions?
    private var notificationObservers: [NSObjectProtocol] = []

    init() {
        let center = NotificationCenter.default
        notificationObservers = [NSNotification.Name.GCControllerDidConnect, .GCControllerDidDisconnect].map { name in
            center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor in self?.refreshConnection() }
            }
        }
    }

    deinit {
        notificationObservers.forEach(NotificationCenter.default.removeObserver)
    }

    func setEnabled(_ enabled: Bool) {
        guard isEnabled != enabled else { return }
        isEnabled = enabled
        if enabled {
            refreshConnection()
        } else {
            focusedActions = nil
            controllerConnected = false
        }
    }

    func updateFocusedActions(
        owner: UUID,
        isFocused: Bool,
        togglePin: @escaping () -> Void
    ) {
        if isFocused {
            focusedActions = FocusedActions(owner: owner, togglePin: togglePin)
        } else if focusedActions?.owner == owner {
            focusedActions = nil
        }
    }

    func clearFocusedActions(owner: UUID) {
        guard focusedActions?.owner == owner else { return }
        focusedActions = nil
    }

    /// What a face button does to the focused card. Only Y has a shortcut; A belongs to the
    /// focus engine and X does nothing.
    func handle(_ button: CatalogControllerButton) {
        switch button {
        case .y: focusedActions?.togglePin()
        case .a, .x: break
        }
    }

    private func refreshConnection() {
        guard isEnabled else { return }
        controllerConnected = GCController.controllers().contains { $0.extendedGamepad != nil }
    }
}

final class OpenNOWImageCache {
    static let shared = OpenNOWImageCache()

    private let cache = NSCache<NSString, UIImage>()

    private init() {
        cache.countLimit = 240
        cache.totalCostLimit = 96 * 1024 * 1024
    }

    static func configureURLCache() {
        URLCache.shared = URLCache(
            memoryCapacity: 64 * 1024 * 1024,
            diskCapacity: 256 * 1024 * 1024,
            diskPath: "OpenNOWURLCache"
        )
        Task(priority: .utility) {
            await OpenNOWImageDiskCache.prepare()
        }
    }

    func image(for url: URL, targetPixelSize: Int) -> UIImage? {
        cache.object(forKey: cacheKey(url: url, targetPixelSize: targetPixelSize))
    }

    func insert(_ image: UIImage, for url: URL, targetPixelSize: Int, cost: Int) {
        cache.setObject(image, forKey: cacheKey(url: url, targetPixelSize: targetPixelSize), cost: cost)
    }

    func removeAll() {
        cache.removeAllObjects()
    }

    static func removeAllPersistentImages() {
        Task(priority: .utility) {
            await OpenNOWImageDiskCache.removeAll()
        }
    }

    private func cacheKey(url: URL, targetPixelSize: Int) -> NSString {
        "\(url.absoluteString)#\(normalizedImageTargetPixelSize(targetPixelSize))" as NSString
    }
}

/// Artwork bytes on disk, keyed by URL.
///
/// Deliberately **not** an actor. Every method here is a file syscall against a path derived purely
/// from the URL, so there is no shared mutable state to protect — and an actor would have serialised
/// them: a screen of cards would queue its reads behind one another and behind every atomic write,
/// on one executor, while the six-wide network gate sat idle. The only thing that needs guarding is
/// how often the directory gets swept, which `OpenNOWImageDiskCachePruneClock` owns.
private enum OpenNOWImageDiskCache {
    private static let maximumAge: TimeInterval = 30 * 24 * 60 * 60
    private static let maximumBytes = 512 * 1024 * 1024

    private static let directoryURL: URL? = FileManager.default
        .urls(for: .cachesDirectory, in: .userDomainMask).first?
        .appendingPathComponent("OpenNOWArtwork", isDirectory: true)

    static func prepare() async {
        ensureDirectoryExists()
        guard await OpenNOWImageDiskCachePruneClock.shared.claim(force: true) else { return }
        prune()
    }

    /// The file holding this URL's bytes, if it exists and has not aged out. Callers decode from
    /// the file rather than from `Data`, so a cache hit never materialises the encoded image.
    static func freshFileURL(for url: URL) -> URL? {
        guard let fileURL = fileURL(for: url),
              let values = try? fileURL.resourceValues(
                forKeys: [.contentModificationDateKey, .fileSizeKey]
              ),
              (values.fileSize ?? 0) > 0,
              Date().timeIntervalSince(values.contentModificationDate ?? .distantPast) <= maximumAge else {
            return nil
        }
        return fileURL
    }

    static func store(_ data: Data, for url: URL) async {
        guard !data.isEmpty, let fileURL = fileURL(for: url) else { return }
        ensureDirectoryExists()
        do {
            try data.write(to: fileURL, options: .atomic)
        } catch {
            // Artwork can always be fetched again; cache writes must not block rendering.
            return
        }
        guard await OpenNOWImageDiskCachePruneClock.shared.claim(force: false) else { return }
        prune()
    }

    static func remove(for url: URL) {
        guard let fileURL = fileURL(for: url) else { return }
        try? FileManager.default.removeItem(at: fileURL)
    }

    static func removeAll() async {
        guard let directoryURL else { return }
        try? FileManager.default.removeItem(at: directoryURL)
        ensureDirectoryExists()
        await OpenNOWImageDiskCachePruneClock.shared.reset()
    }

    private static func ensureDirectoryExists() {
        guard let directoryURL else { return }
        try? FileManager.default.createDirectory(
            at: directoryURL,
            withIntermediateDirectories: true
        )
    }

    private static func fileURL(for url: URL) -> URL? {
        guard let directoryURL else { return nil }
        let digest = SHA256.hash(data: Data(url.absoluteString.utf8))
            .map { String(format: "%02x", $0) }
            .joined()
        return directoryURL.appendingPathComponent(digest).appendingPathExtension("image")
    }

    /// Only ever reached after the clock has granted a sweep, so the directory enumeration cannot
    /// land on the path that just wrote one file.
    private static func prune() {
        let now = Date()
        guard let directoryURL,
              let files = try? FileManager.default.contentsOfDirectory(
                at: directoryURL,
                includingPropertiesForKeys: [.contentModificationDateKey, .fileSizeKey],
                options: [.skipsHiddenFiles]
              ) else {
            return
        }

        var entries = files.compactMap { fileURL -> (url: URL, date: Date, bytes: Int)? in
            guard let values = try? fileURL.resourceValues(
                forKeys: [.contentModificationDateKey, .fileSizeKey]
            ) else {
                return nil
            }
            return (fileURL, values.contentModificationDate ?? .distantPast, values.fileSize ?? 0)
        }

        for entry in entries where now.timeIntervalSince(entry.date) > maximumAge {
            try? FileManager.default.removeItem(at: entry.url)
        }
        entries.removeAll { now.timeIntervalSince($0.date) > maximumAge }

        var totalBytes = entries.reduce(0) { $0 + $1.bytes }
        guard totalBytes > maximumBytes else { return }
        for entry in entries.sorted(by: { $0.date < $1.date }) where totalBytes > maximumBytes {
            try? FileManager.default.removeItem(at: entry.url)
            totalBytes -= entry.bytes
        }
    }
}

/// Decides when the artwork directory may be swept. Claiming is what makes a sweep exclusive, so a
/// hundred concurrent stores produce at most one enumeration an hour between them.
private actor OpenNOWImageDiskCachePruneClock {
    static let shared = OpenNOWImageDiskCachePruneClock()

    private static let interval: TimeInterval = 60 * 60
    private var lastPruneAt = Date.distantPast

    func claim(force: Bool) -> Bool {
        let now = Date()
        guard force || now.timeIntervalSince(lastPruneAt) >= Self.interval else { return false }
        lastPruneAt = now
        return true
    }

    func reset() {
        lastPruneAt = .distantPast
    }
}

private actor OpenNOWImageLoadGate {
    static let shared = OpenNOWImageLoadGate(limit: 6)

    private let limit: Int
    private var available: Int
    private var waiters: [(
        id: UUID,
        priority: TaskPriority,
        continuation: CheckedContinuation<Void, Error>
    )] = []

    init(limit: Int) {
        self.limit = limit
        self.available = limit
    }

    func acquire() async throws {
        if available > 0 {
            available -= 1
            return
        }

        let id = UUID()
        let priority = Task.currentPriority
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                waiters.append((id, priority, continuation))
            }
        } onCancel: {
            Task {
                await self.cancelWaiter(id)
            }
        }
    }

    func release() {
        guard !waiters.isEmpty else {
            available = min(available + 1, limit)
            return
        }

        let nextIndex = waiters.indices.max {
            waiters[$0].priority.rawValue < waiters[$1].priority.rawValue
        } ?? waiters.startIndex
        let next = waiters.remove(at: nextIndex)
        next.continuation.resume()
    }

    private func cancelWaiter(_ id: UUID) {
        guard let index = waiters.firstIndex(where: { $0.id == id }) else { return }
        let waiter = waiters.remove(at: index)
        waiter.continuation.resume(throwing: CancellationError())
    }
}

struct OpenNOWImageLoadRequest: Hashable, Sendable {
    let url: URL
    let targetPixelSize: Int
}

private struct OpenNOWLoadedImage {
    let image: UIImage
    let cost: Int
    let data: Data
}

enum OpenNOWImageDecoder {
    static func downsample(data: Data, targetPixelSize: Int) -> UIImage? {
        let options = [kCGImageSourceShouldCache: false] as CFDictionary
        guard let source = CGImageSourceCreateWithData(data as CFData, options) else {
            return UIImage(data: data)
        }
        return downsample(source: source, targetPixelSize: targetPixelSize)
            ?? UIImage(data: data)
    }

    static func downsample(fileURL: URL, targetPixelSize: Int) -> UIImage? {
        let options = [kCGImageSourceShouldCache: false] as CFDictionary
        guard let source = CGImageSourceCreateWithURL(fileURL as CFURL, options) else {
            return UIImage(contentsOfFile: fileURL.path)
        }
        return downsample(source: source, targetPixelSize: targetPixelSize)
            ?? UIImage(contentsOfFile: fileURL.path)
    }

    static func downsampledImage(data: Data, targetPixelSize: Int) async throws -> UIImage {
        try await Task.detached(priority: .utility) {
            try Task.checkCancellation()
            guard let decoded = downsample(data: data, targetPixelSize: targetPixelSize) else {
                throw URLError(.cannotDecodeContentData)
            }
            return decoded
        }.value
    }

    static func downsampledImage(fileURL: URL, targetPixelSize: Int) async throws -> UIImage {
        try await Task.detached(priority: .utility) {
            try Task.checkCancellation()
            guard let decoded = downsample(fileURL: fileURL, targetPixelSize: targetPixelSize) else {
                throw URLError(.cannotDecodeContentData)
            }
            return decoded
        }.value
    }

    private static func downsample(source: CGImageSource, targetPixelSize: Int) -> UIImage? {
        let maxPixelSize = max(160, targetPixelSize)
        let downsampleOptions = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixelSize
        ] as CFDictionary
        guard let cgImage = CGImageSourceCreateThumbnailAtIndex(source, 0, downsampleOptions) else {
            return nil
        }
        return UIImage(cgImage: cgImage, scale: UIScreen.main.scale, orientation: .up)
    }
}

private enum OpenNOWRemoteImageFetcher {
    /// Artwork gets its own session with no `URLCache`. `OpenNOWImageDiskCache` already holds every
    /// byte this fetcher returns, and is consulted before the fetcher runs at all, so the shared
    /// cache was writing a second copy of every image to disk and evicting real API responses to
    /// make room for it.
    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.default
        configuration.urlCache = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        configuration.networkServiceType = .responsiveData
        configuration.httpMaximumConnectionsPerHost = 6
        return URLSession(configuration: configuration)
    }()

    static func load(url: URL, targetPixelSize: Int) async throws -> OpenNOWLoadedImage {
        try Task.checkCancellation()
        try await OpenNOWImageLoadGate.shared.acquire()

        var request = URLRequest(url: url)
        request.timeoutInterval = 15

        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            await OpenNOWImageLoadGate.shared.release()
            throw error
        }
        // The gate protects scarce network work, not CPU decoding. Returning the slot here lets the
        // next visible card start downloading while ImageIO down-samples this response off-main.
        await OpenNOWImageLoadGate.shared.release()
        try Task.checkCancellation()

        if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            throw URLError(.badServerResponse)
        }

        let image = try await OpenNOWImageDecoder.downsampledImage(
            data: data,
            targetPixelSize: targetPixelSize
        )

        let cost = image.cgImage.map { $0.bytesPerRow * $0.height } ?? data.count
        return OpenNOWLoadedImage(image: image, cost: cost, data: data)
    }
}

actor OpenNOWRemoteImagePipeline {
    static let shared = OpenNOWRemoteImagePipeline()

    private struct Load {
        let id: UUID
        let task: Task<UIImage, Error>
        var subscribers: Set<UUID>
    }

    private let imageLoader: @Sendable (OpenNOWImageLoadRequest) async throws -> UIImage
    private var inFlight: [OpenNOWImageLoadRequest: Load] = [:]

    init(imageLoader: @escaping @Sendable (OpenNOWImageLoadRequest) async throws -> UIImage = {
        try await OpenNOWRemoteImagePipeline.fetchImage($0)
    }) {
        self.imageLoader = imageLoader
    }

    func load(_ request: OpenNOWImageLoadRequest) async throws -> UIImage {
        try Task.checkCancellation()
        if let cached = OpenNOWImageCache.shared.image(
            for: request.url,
            targetPixelSize: request.targetPixelSize
        ) {
            return cached
        }
        let subscriber = UUID()
        let load: Load
        if var existing = inFlight[request] {
            existing.subscribers.insert(subscriber)
            inFlight[request] = existing
            load = existing
        } else {
            let loader = imageLoader
            let task = Task(priority: Task.currentPriority) {
                try await loader(request)
            }
            load = Load(id: UUID(), task: task, subscribers: [subscriber])
            inFlight[request] = load
        }

        return try await withTaskCancellationHandler {
            do {
                let image = try await load.task.value
                unsubscribe(request, loadID: load.id, subscriber: subscriber)
                try Task.checkCancellation()
                return image
            } catch {
                unsubscribe(request, loadID: load.id, subscriber: subscriber)
                throw error
            }
        } onCancel: {
            Task { await self.unsubscribe(request, loadID: load.id, subscriber: subscriber) }
        }
    }

    private func unsubscribe(_ request: OpenNOWImageLoadRequest, loadID: UUID, subscriber: UUID) {
        guard var load = inFlight[request], load.id == loadID else { return }
        load.subscribers.remove(subscriber)
        if load.subscribers.isEmpty {
            inFlight[request] = nil
            load.task.cancel()
        } else {
            inFlight[request] = load
        }
    }

    nonisolated static func fetchImage(_ request: OpenNOWImageLoadRequest) async throws -> UIImage {
        if let diskFile = OpenNOWImageDiskCache.freshFileURL(for: request.url) {
            do {
                let diskImage = try await OpenNOWImageDecoder.downsampledImage(
                    fileURL: diskFile,
                    targetPixelSize: request.targetPixelSize
                )
                let cost = diskImage.cgImage.map { $0.bytesPerRow * $0.height } ?? 0
                OpenNOWImageCache.shared.insert(
                    diskImage,
                    for: request.url,
                    targetPixelSize: request.targetPixelSize,
                    cost: cost
                )
                return diskImage
            } catch {
                OpenNOWImageDiskCache.remove(for: request.url)
            }
        }

        let loaded = try await OpenNOWRemoteImageFetcher.load(
            url: request.url,
            targetPixelSize: request.targetPixelSize
        )
        OpenNOWImageCache.shared.insert(
            loaded.image,
            for: request.url,
            targetPixelSize: request.targetPixelSize,
            cost: loaded.cost
        )
        Task.detached(priority: .utility) {
            await OpenNOWImageDiskCache.store(loaded.data, for: request.url)
        }
        return loaded.image
    }
}

@MainActor
private final class CachedRemoteImageLoader: ObservableObject {
    @Published private(set) var image: UIImage?
    @Published private(set) var didFail = false

    private var loadedRequest: OpenNOWImageLoadRequest?

    func load(_ request: OpenNOWImageLoadRequest) async {
        if loadedRequest == request && image != nil { return }

        let previousRequest = loadedRequest
        loadedRequest = request
        didFail = false

        if let cached = OpenNOWImageCache.shared.image(for: request.url, targetPixelSize: request.targetPixelSize) {
            image = cached
            return
        }

        if previousRequest?.url != request.url {
            image = nil
        }

        do {
            let loaded = try await OpenNOWRemoteImagePipeline.shared.load(request)
            guard !Task.isCancelled, loadedRequest == request else { return }
            image = loaded
        } catch is CancellationError {
            if loadedRequest == request {
                didFail = false
            }
        } catch {
            if loadedRequest == request, image == nil {
                didFail = true
            }
        }
    }
}

struct CachedRemoteImage<Content: View, Placeholder: View, Failure: View>: View {
    let url: URL
    let targetPixelSize: Int
    // SwiftUI only creates these tasks for mounted views. Treat visible artwork as user-initiated so
    // it wins the load gate over speculative/off-screen work and appears with the surrounding card.
    var priority: TaskPriority = .userInitiated
    let content: (Image) -> Content
    let placeholder: () -> Placeholder
    let failure: () -> Failure

    @StateObject private var loader = CachedRemoteImageLoader()

    private var request: OpenNOWImageLoadRequest {
        OpenNOWImageLoadRequest(url: url, targetPixelSize: targetPixelSize)
    }

    var body: some View {
        Group {
            if let image = loader.image {
                content(Image(uiImage: image))
            } else if loader.didFail {
                failure()
            } else {
                placeholder()
            }
        }
        .task(id: request, priority: priority) {
            await loader.load(request)
        }
    }
}

extension OpenNOWStore {
    /// The artwork behind the catalog pages when the background is game art (§1.6): the first
    /// "Jump back in" game's, sized for a full screen. Nil (nothing played yet) shows the
    /// bundled wallpaper.
    var screenBackgroundArtURL: URL? {
        guard let game = catalogPresentation.recentGames.first(where: { !settings.isContinuePlayingDismissed($0) }),
              let raw = game.detailsArtworkUrl else { return nil }
        return URL(string: optimizedNvidiaArtworkURL(raw, targetPixelWidth: 1600))
    }
}

extension CatalogGameSort {
    var label: String {
        switch self {
        case .popular: return "Most Popular"
        case .title: return "Title A–Z"
        case .lastPlayed: return "Last Played"
        }
    }
}

/// Home (§6.1), in desktop order: the session strip while a session exists, the "New on
/// GeForce NOW" carousel, then the Jump back in, Favourites and Your library shelves. The full
/// catalog lives on the Store page, so Home has no grid, search or filters of its own.
struct HomeView: View {
    @Environment(\.openNowTheme) private var theme
    @Environment(\.openNowOpenTab) private var openTab
    @Environment(\.openNowTabReselection) private var reselection
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    @EnvironmentObject private var store: OpenNOWStore
    @State private var pendingLaunchRequest: GameLaunchRequest?
    @State private var selectedGameForDetails: CloudGame?
    @State private var selectedGameForLauncher: CloudGame?
    @ScaledMetric(relativeTo: .title) private var heroBaseHeight: CGFloat = 236

    private static let jumpBackInLimit = 12
    private static let shelfLimit = 30

    private var isRegular: Bool { horizontalSizeClass == .regular }
    private var gutter: CGFloat { OpenNOWSpacing.gutter(horizontalSizeClass) }

    private var posterWidth: CGFloat {
        OpenNOWPosterMetrics.shelfWidth(regular: isRegular, compact: store.settings.compactGameCards,
                                        scale: store.settings.posterSizeScale)
    }

    var body: some View {
        NavigationStack {
            GeometryReader { geometry in
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 24) {
                            Color.clear.frame(height: 0).id(OpenNOWScrollTop.id).padding(.bottom, -24)
                            homeSections(viewport: geometry.size)
                        }
                        .padding(.top, 8)
                        .padding(.bottom, 24)
                    }
                    .onChangeCompat(of: reselection) { _ in OpenNOWScrollTop.scroll(proxy) }
                }
            }
            .refreshable { await store.refreshCatalog() }
            .openNowRootPageHeader("Home", subtitle: "Your library", showsSessionChip: false)
            .background {
                OpenNOWScreenBackground(settings: store.settings, art: store.screenBackgroundArtURL,
                                        tint: Color(hex: 0x15253A))
            }
        }
        .presentGameDetailsSheet(selectedGame: $selectedGameForDetails, store: store) { game, option in
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
        .launcherSelectionModalSheet(selectedGame: $selectedGameForLauncher, store: store) { game, option in
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
        .printedWasteLaunchSheet(pendingLaunchRequest: $pendingLaunchRequest)
    }

    @ViewBuilder
    private func homeSections(viewport: CGSize) -> some View {
        if let summary = SessionStatusSummary(store: store) {
            OpenNOWSessionStrip(summary: summary)
                .padding(.horizontal, gutter)
        }

        CatalogFailureNotice()
            .padding(.horizontal, gutter)

        let heroGames = newGamesHeroGames
        if !heroGames.isEmpty {
            OpenNOWHeroCarousel(
                label: "New on GeForce NOW",
                games: heroGames,
                isPaused: selectedGameForDetails != nil || selectedGameForLauncher != nil || pendingLaunchRequest != nil,
                height: heroHeight(viewport: viewport),
                canPlay: canPlay,
                onPlay: launchFromCard,
                onOpenDetails: { selectedGameForDetails = $0 }
            )
            .padding(.horizontal, gutter)
        }

        let jumpGames = jumpBackInGames
        if !jumpGames.isEmpty || !store.settings.dismissedContinuePlaying.isEmpty {
            shelf("Jump back in", seeAllLabel: "See all \(store.visibleLibraryGames.count)", games: jumpGames,
                  qaSource: "jump") {
                if !store.settings.dismissedContinuePlaying.isEmpty {
                    Menu {
                        Button("Show Hidden Games", systemImage: "arrow.uturn.backward") {
                            store.restoreContinuePlaying()
                        }
                    } label: {
                        Image(systemName: "ellipsis")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundStyle(theme.textMuted)
                            .frame(width: OpenNOWSpacing.hitTarget, height: OpenNOWSpacing.hitTarget)
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel("Jump Back In Options")
                }
            } extraActions: { game in
                [OpenNOWPosterAction(title: "Hide from Jump Back In", systemImage: "eye.slash") {
                    store.dismissContinuePlaying(game)
                }]
            }
        }

        let favorites = favoriteGames
        if !favorites.isEmpty {
            shelf("Favourites", games: favorites, qaSource: "favorites")
        }

        let library = libraryShelfGames
        if !library.isEmpty {
            shelf("Your library", games: library, qaSource: "library")
        } else if isLoadingLibrary {
            OpenNOWShelf("Your library", gutter: gutter, spacing: OpenNOWSpacing.shelfGap(horizontalSizeClass)) {
                ForEach(0..<6, id: \.self) { _ in
                    OpenNOWPosterSkeleton().frame(width: posterWidth)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Loading your library")
        }

        if heroGames.isEmpty && jumpGames.isEmpty && favorites.isEmpty && library.isEmpty && !isLoadingLibrary
            && store.catalogError == nil {
            OpenNOWEmptyState("No Games Yet", systemImage: "gamecontroller",
                              message: "Games you play, pin or add to your library show up here.",
                              actionTitle: "Browse the Store") { openTab(.store) }
        }
    }

    private func shelf(
        _ title: String,
        seeAllLabel: String = "See all",
        games: [CloudGame],
        qaSource: String,
        @ViewBuilder accessory: () -> some View = { EmptyView() },
        extraActions: @escaping (CloudGame) -> [OpenNOWPosterAction] = { _ in [] }
    ) -> some View {
        OpenNOWShelf(title, seeAllLabel: seeAllLabel, gutter: gutter, spacing: OpenNOWSpacing.shelfGap(horizontalSizeClass),
                     onSeeAll: { openTab(.library) }, accessory: accessory) {
            ForEach(games) { game in
                CatalogPosterCard(
                    game: game,
                    qaSource: qaSource,
                    onOpenDetails: { selectedGameForDetails = $0 },
                    onPlay: launchFromCard,
                    onChooseLauncher: { selectedGameForLauncher = $0 },
                    extraActions: extraActions(game)
                )
                .frame(width: posterWidth)
            }
        }
    }

    /// 236 pt on iPhone (desktop's 5:16 band, 260–344 pt, once the page is wide enough), grown
    /// with Dynamic Type, and in landscape never more than 55 % of the page above the pill (§4.4).
    /// There the carousel switches to its one-row layout, which fits the cap; only at
    /// accessibility text sizes does its own minimum win, so nothing is clipped.
    private func heroHeight(viewport: CGSize) -> CGFloat {
        let contentWidth = max(0, viewport.width - gutter * 2)
        let base: CGFloat = contentWidth >= 600 ? min(344, max(260, contentWidth * 5 / 16)) : 236
        let height = base * max(1, heroBaseHeight / 236)
        guard verticalSizeClass == .compact else { return height }
        // `viewport` already ends above the nav pill, which the shell keeps out of the safe area.
        return min(height, viewport.height * 0.55)
    }

    // MARK: Data

    private var isLoadingLibrary: Bool {
        store.isLoadingGames && store.visibleLibraryGames.isEmpty
    }

    private var newGamesHeroGames: [CloudGame] {
        newlyAddedStoreHeroGames(games: store.allGames, excludedGameKeys: newGamesExcludedGameKeys)
    }

    private var newGamesExcludedGameKeys: Set<String> {
        var keys = Set((jumpBackInGames + favoriteGames).map(catalogStableGameKey))
        if let activeGame = store.activeSession?.game {
            keys.insert(catalogStableGameKey(activeGame))
        }
        for candidate in store.resumableSessions {
            if let game = store.gameForRemoteSession(candidate) {
                keys.insert(catalogStableGameKey(game))
            }
        }
        return keys
    }

    /// Recently played games, newest first, minus the ones hidden from the shelf.
    private var jumpBackInGames: [CloudGame] {
        Array(store.catalogPresentation.recentGames
            .filter { !store.settings.isContinuePlayingDismissed($0) }
            .prefix(Self.jumpBackInLimit))
    }

    /// The pinned set, in `favoriteGameIds` order.
    private var favoriteGames: [CloudGame] {
        let byId = store.catalogPresentation.homeFavoriteGamesByID
        return Array(store.settings.favoriteGameIds.compactMap { byId[$0] }.prefix(Self.shelfLimit))
    }

    /// The library without the games the shelves above already show, as desktop does.
    private var libraryShelfGames: [CloudGame] {
        let shown = Set((jumpBackInGames + favoriteGames).map(catalogStableGameKey))
        return Array(store.visibleLibraryGames.filter { !shown.contains(catalogStableGameKey($0)) }
            .prefix(Self.shelfLimit))
    }

    private func canPlay(_ game: CloudGame) -> Bool {
        OpenNOWPlatform.supportsEmbeddedStreamer && !store.launchOptions(for: game).isEmpty
    }

    private func launchFromCard(_ game: CloudGame) {
        switch store.launchChoice(for: game) {
        case .chooseLauncher:
            selectedGameForLauncher = game
        case let .launch(option):
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
    }
}

/// Android's Store hero is the provider's weekly GFN Thursday section, in provider order. Keep
/// that exact contract here: section-title guesses can silently turn a named feed into unrelated
/// games, and alphabetical sorting destroys the weekly order users expect.
func newlyAddedStoreHeroGames(
    games: [CloudGame],
    excludedGameKeys: Set<String> = [],
    limit: Int = 6
) -> [CloudGame] {
    guard limit > 0 else { return [] }
    let sectionIDPrefix = "section-cbc43218-6ad6-4ff3-8538-bc84f90c796c-"
    var seen = Set<String>()
    let providerOrdered = games.filter { game in
        let isWeeklySection = game.catalogSectionTitle?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .localizedCaseInsensitiveCompare("GFN Thursday") == .orderedSame
        let isWeeklySectionID = game.catalogSectionId?.hasPrefix(sectionIDPrefix) == true
        guard isWeeklySection || isWeeklySectionID else { return false }
        return seen.insert(catalogStableGameKey(game)).inserted
    }
    let nonRepeating = providerOrdered.filter {
        !excludedGameKeys.contains(catalogStableGameKey($0))
    }
    return Array((nonRepeating.isEmpty ? providerOrdered : nonRepeating).prefix(limit))
}

/// The Store's poster grid (§6.3): the page's header content (search row and chips), then the
/// posters in the spec's columns, scaled by the Compact Cards and Card Size settings, or the
/// list at accessibility text sizes or when List is chosen. Skeletons stand in while the catalog
/// loads, a spinner while a search is still out, and an empty state otherwise.
struct GameCatalogGridView<Header: View, EmptyActions: View>: View {
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.openNowTabReselection) private var reselection
    @Environment(\.openNowSearchRequest) private var searchRequest
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.openNowTheme) private var theme
    let games: [CloudGame]
    let isLoading: Bool
    var isSearching: Bool = false
    var layout: CatalogLayout = .grid
    let emptyTitle: String
    let emptySystemImage: String
    /// One line under the empty-state title saying what actually happened. Optional because not
    /// every caller has a cause worth naming — but when there is one, it belongs here rather
    /// than being folded into the title.
    var emptyDescription: String? = nil
    let onOpenDetails: (CloudGame) -> Void
    let onPlay: (CloudGame) -> Void
    var onChooseLauncher: ((CloudGame) -> Void)? = nil
    @ViewBuilder let header: () -> Header
    @ViewBuilder let emptyActions: () -> EmptyActions

    private var gutter: CGFloat { OpenNOWSpacing.gutter(horizontalSizeClass) }
    private var effectiveLayout: CatalogLayout { dynamicTypeSize.isAccessibilitySize ? .list : layout }

    private var columns: [GridItem] {
        OpenNOWPosterMetrics.gridColumns(
            horizontal: horizontalSizeClass, vertical: verticalSizeClass,
            spacing: OpenNOWSpacing.shelfGap(horizontalSizeClass),
            scale: OpenNOWPosterMetrics.gridScale(compact: store.settings.compactGameCards,
                                                  scale: store.settings.posterSizeScale))
    }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 12) {
                    Color.clear.frame(height: 0).id(OpenNOWScrollTop.id).padding(.bottom, -12)
                    header()
                    content
                        .padding(.top, 4)
                }
                .padding(.horizontal, gutter)
                .padding(.top, 8)
                .padding(.bottom, 24)
                .frame(maxWidth: 1120)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)
            .onChangeCompat(of: reselection) { _ in OpenNOWScrollTop.scroll(proxy) }
            // The search row is at the top; the page focuses it once the scroll has started.
            .onChangeCompat(of: searchRequest) { _ in OpenNOWScrollTop.scroll(proxy) }
        }
    }

    @ViewBuilder
    private var content: some View {
        if isLoading && games.isEmpty {
            LazyVGrid(columns: columns, alignment: .leading, spacing: 16) {
                ForEach(0..<9, id: \.self) { _ in
                    OpenNOWPosterSkeleton()
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Loading games")
        } else if games.isEmpty && isSearching {
            VStack(spacing: 12) {
                ProgressView()
                    .tint(theme.textMuted)
                Text("Searching games…")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            }
            .frame(maxWidth: .infinity, minHeight: 160)
            .accessibilityElement(children: .combine)
        } else if games.isEmpty {
            OpenNOWEmptyState(emptyTitle, systemImage: emptySystemImage) {
                if let emptyDescription {
                    Text(emptyDescription)
                }
            } actions: {
                emptyActions()
            }
            .frame(minHeight: 300)
        } else if effectiveLayout == .grid {
            LazyVGrid(columns: columns, alignment: .leading, spacing: 16) {
                ForEach(games) { game in
                    CatalogPosterCard(
                        game: game,
                        onOpenDetails: onOpenDetails,
                        onPlay: onPlay,
                        onChooseLauncher: onChooseLauncher
                    )
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Games")
        } else {
            LazyVStack(spacing: 0) {
                ForEach(games) { game in
                    CatalogGameRow(
                        game: game,
                        subtitle: gameCatalogSubtitle(for: game),
                        isFavorite: store.isFavorite(game),
                        supportsTouch: NativeTouchSupport.catalogClaimsTouchSupport(game),
                        onDetails: { onOpenDetails(game) },
                        onPlay: { onPlay(game) },
                        onFavorite: { store.toggleFavorite(game) },
                        onChooseLauncher: { onChooseLauncher?(game) }
                    )
                    .equatable()
                    OpenNOWRowDivider()
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Games")
        }
    }
}

/// `OpenNOWPosterCard` wired to the store and the settings: titles, store labels, the pinned
/// badge, pinning, and the touch-mode controller shortcuts for the focused card (§5.5).
struct CatalogPosterCard: View {
    @EnvironmentObject private var store: OpenNOWStore
    @EnvironmentObject private var controllerShortcuts: CatalogControllerShortcutCoordinator
    @State private var controllerShortcutOwner = UUID()
    @State private var isFocused = false

    let game: CloudGame
    var qaSource = "grid"
    let onOpenDetails: (CloudGame) -> Void
    let onPlay: (CloudGame) -> Void
    var onChooseLauncher: ((CloudGame) -> Void)? = nil
    var extraActions: [OpenNOWPosterAction] = []

    private var canLaunch: Bool {
        OpenNOWPlatform.supportsEmbeddedStreamer && !store.launchOptions(for: game).isEmpty
    }

    var body: some View {
        let pinned = store.isFavorite(game)
        OpenNOWPosterCard(
            game: game,
            showsTitle: store.settings.showCardTitles,
            showsLaunchers: store.settings.showGameStoreLabels,
            isPinned: pinned,
            showsPinnedBadge: store.settings.showFavoriteIconOnGameCards,
            canPlay: canLaunch,
            qaSource: qaSource,
            onOpen: { onOpenDetails(game) },
            onPlay: { onPlay(game) },
            onTogglePin: togglePin,
            onChooseLauncher: onChooseLauncher.map { choose in { choose(game) } },
            extraActions: extraActions,
            onFocusChange: { focused in
                isFocused = focused
                registerControllerShortcuts(focused)
            }
        )
        .overlay(alignment: .topLeading) {
            if isFocused, controllerShortcuts.isEnabled, controllerShortcuts.controllerConnected {
                CatalogControllerShortcutHint(isPinned: pinned)
                    .padding(6)
                    .transition(.opacity)
            }
        }
        .onChangeCompat(of: controllerShortcuts.isEnabled) { enabled in
            registerControllerShortcuts(enabled && isFocused)
        }
        .onDisappear {
            controllerShortcuts.clearFocusedActions(owner: controllerShortcutOwner)
        }
    }

    private func togglePin() {
        store.toggleFavorite(game)
    }

    private func registerControllerShortcuts(_ focused: Bool) {
        controllerShortcuts.updateFocusedActions(
            owner: controllerShortcutOwner,
            isFocused: focused,
            togglePin: {
                Haptics.light()
                togglePin()
            }
        )
    }
}

/// The controller glyphs on the focused card in touch mode: Y pins or unpins, A opens.
struct CatalogControllerShortcutHint: View {
    let isPinned: Bool

    @Environment(\.openNowTheme) private var theme

    var body: some View {
        HStack(spacing: 6) {
            shortcut("Y") {
                if isPinned {
                    Image(systemName: "star.slash")
                        .font(.system(size: 11, weight: .bold))
                } else {
                    OpenNOWIcon(.star, size: 12, relativeTo: .caption2)
                }
            }
            shortcut("A") { OpenNOWIcon(.info, size: 12, relativeTo: .caption2) }
        }
        .padding(4)
        .background(OpenNOWThemeColor(0x0B0F1A, alpha: 0.85).color, in: Capsule())
        .overlay(Capsule().strokeBorder(Color.white.opacity(0.14), lineWidth: 1))
        .foregroundStyle(theme.mediaForeground)
        .dynamicTypeSize(...DynamicTypeSize.large)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func shortcut(_ button: String, @ViewBuilder glyph: () -> some View) -> some View {
        HStack(spacing: 3) {
            Text(verbatim: button)
                .font(OpenNOWFont.mono(11, relativeTo: .caption2))
                .frame(width: 17, height: 17)
                .background(Color.white.opacity(0.18), in: Circle())
            glyph()
        }
    }
}

/// The details hero: the game's widest artwork, cropped to fill. Decorative, never a button.
private struct GameLaunchDetailsArtwork: View {
    let game: CloudGame

    var body: some View {
        GeometryReader { proxy in
            let targetPixelSize = imageTargetPixelSize(for: proxy.size)
            ZStack {
                Rectangle()
                    .fill(gameColor(for: game.title).opacity(0.18))

                GameArtworkView(game: game, iconSize: 42, role: .catalog)
                    .frame(width: proxy.size.width, height: proxy.size.height)

                if let imageUrl = game.detailsArtworkUrl,
                   let url = URL(
                    string: optimizedNvidiaArtworkURL(
                        imageUrl,
                        targetPixelWidth: imageRequestWidth(for: proxy.size)
                    )
                   ) {
                    CachedRemoteImage(
                        url: url,
                        targetPixelSize: targetPixelSize,
                        priority: .userInitiated
                    ) { image in
                        image
                            .resizable()
                            .scaledToFill()
                            .frame(width: proxy.size.width, height: proxy.size.height)
                    } placeholder: {
                        Color.clear
                    } failure: {
                        Color.clear
                    }
                } else {
                    Color.clear
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height)
            .clipped()
        }
    }

}

private struct GameScreenshotGallery: View {
    @Environment(\.openNowTheme) private var theme
    let urls: [String]
    var inset: CGFloat = 16
    @State private var selectedIndex = 0
    @State private var showingViewer = false

    private var screenshotURLs: [URL] {
        var seen = Set<String>()
        return urls.compactMap { raw in
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty, seen.insert(trimmed).inserted else { return nil }
            return URL(string: optimizedNvidiaArtworkURL(trimmed, targetPixelWidth: 960))
        }
    }

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            LazyHStack(spacing: 10) {
                ForEach(Array(screenshotURLs.enumerated()), id: \.offset) { index, url in
                    Button {
                        selectedIndex = index
                        showingViewer = true
                    } label: {
                        screenshot(url: url, pixelSize: 960)
                            .frame(width: 288)
                            .aspectRatio(16.0 / 9.0, contentMode: .fit)
                            .background(Color.black)
                            .clipShape(RoundedRectangle(cornerRadius: OpenNOWRadius.tile, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: OpenNOWRadius.tile, style: .continuous)
                                    .strokeBorder(theme.seam, lineWidth: 1)
                            )
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Open screenshot \(index + 1) of \(screenshotURLs.count)")
                }
            }
            .padding(.horizontal, inset)
            .padding(.vertical, 4)
        }
        .accessibilityLabel("Game screenshots")
        .fullScreenCover(isPresented: $showingViewer) {
            screenshotViewer
        }
    }

    private func screenshot(url: URL, pixelSize: Int) -> some View {
        CachedRemoteImage(url: url, targetPixelSize: pixelSize, priority: .userInitiated) { image in
            image.resizable().scaledToFit()
        } placeholder: {
            GameScreenshotPlaceholder()
        } failure: {
            GameScreenshotPlaceholder(isFailure: true)
        }
    }

    private var screenshotViewer: some View {
        ZStack {
            Color.black.ignoresSafeArea()
            TabView(selection: $selectedIndex) {
                ForEach(Array(screenshotURLs.enumerated()), id: \.offset) { index, url in
                    GeometryReader { proxy in
                        screenshot(url: url, pixelSize: 1600)
                            .frame(width: proxy.size.width, height: proxy.size.height)
                    }
                    .tag(index)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .never))
        }
        .overlay(alignment: .top) {
            HStack {
                Button("Close", systemImage: "xmark") { showingViewer = false }
                    .labelStyle(.iconOnly)
                    .minimumHitTarget()
                Spacer()
                if screenshotURLs.count > 1 {
                    Button {
                        selectedIndex = max(0, selectedIndex - 1)
                    } label: {
                        Label("Previous screenshot", systemImage: "chevron.left")
                    }
                    .labelStyle(.iconOnly)
                    .minimumHitTarget()
                    .disabled(selectedIndex == 0)
                }
                Text("\(selectedIndex + 1) of \(screenshotURLs.count)")
                    .font(.subheadline.weight(.semibold))
                    .monospacedDigit()
                if screenshotURLs.count > 1 {
                    Button {
                        selectedIndex = min(screenshotURLs.count - 1, selectedIndex + 1)
                    } label: {
                        Label("Next screenshot", systemImage: "chevron.right")
                    }
                    .labelStyle(.iconOnly)
                    .minimumHitTarget()
                    .disabled(selectedIndex >= screenshotURLs.count - 1)
                }
            }
            .foregroundStyle(.white)
            .padding(14)
            .background(.black.opacity(0.45))
        }
        .preferredColorScheme(.dark)
    }
}

private struct GameScreenshotPlaceholder: View {
    var isFailure = false

    var body: some View {
        ZStack {
            Color.secondary.opacity(isFailure ? 0.10 : 0.16)
            Image(systemName: isFailure ? "photo.badge.exclamationmark" : "photo")
                .font(.title2.weight(.semibold))
                .foregroundStyle(.secondary)
        }
    }
}

struct GameListRowView: View {
    let game: CloudGame
    var subtitle: String?
    var trailingSystemImage: String?

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            GameArtworkView(game: game, iconSize: 30)
                .frame(maxWidth: .infinity)
                .frame(height: 96)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

            LinearGradient(
                colors: [.clear, .black.opacity(0.36), .black.opacity(0.86)],
                startPoint: .top,
                endPoint: .bottom
            )
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

            VStack(alignment: .leading, spacing: 3) {
                Text(game.title)
                    .font(.headline.weight(.semibold))
                    .foregroundStyle(.white)
                    .lineLimit(2)
                    .minimumScaleFactor(0.86)
                if let subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(Color.white.opacity(0.82))
                        .lineLimit(1)
                }
            }
            .padding(12)
            .padding(.trailing, trailingSystemImage == nil ? 0 : 42)

            if let trailingSystemImage {
                VStack {
                    HStack {
                        Spacer()
                        Image(systemName: trailingSystemImage)
                            .font(.body.weight(.semibold))
                            .foregroundStyle(trailingSystemImage == "heart.fill" ? Color.red : Color.white)
                            .artworkControlChip(diameter: 30)
                    }
                    Spacer()
                }
                .padding(10)
            }
        }
        .frame(minHeight: 96)
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }
}

/// An error the user can do something about.
///
/// The action is the point. "Session launch failed" on its own leaves someone tapping Play again
/// and getting the same result; "All rigs in this region are busy" next to a Change Server button
/// is a screen they can leave.
///
/// Drawn as a glass panel with a coral rule down its leading edge (§6.1).
struct CatalogFailureNotice: View {
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.openNowTheme) private var theme

    var body: some View {
        if let error = store.catalogError {
            let failure = store.lastFailure?.message == error ? store.lastFailure : nil
            VStack(alignment: .leading, spacing: OpenNOWSpacing.sm) {
                ErrorBannerView(
                    message: error,
                    failure: failure,
                    onRecover: { store.performRecovery($0) },
                    onDismiss: { store.clearCatalogError() },
                    isPlain: true
                )
                if failure?.recovery.label == nil {
                    Button {
                        Task { await store.refreshCatalog() }
                    } label: {
                        Label("Try Again", systemImage: "arrow.clockwise")
                    }
                    .buttonStyle(.openNowSecondary)
                    .disabled(store.isLoadingGames || store.isLoadingFullCatalog)
                }
            }
            .padding(.vertical, 12)
            .padding(.leading, 16)
            .padding(.trailing, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .leading) {
                Capsule().fill(theme.coral).frame(width: 3).padding(.vertical, 12).padding(.leading, 6)
            }
            .openNowGlass(radius: OpenNOWRadius.panel)
        }
    }
}

struct ErrorBannerView: View {
    let message: String
    var failure: OpenNOWFailure?
    var onRecover: ((OpenNOWFailure.Recovery) -> Void)?
    var onDismiss: (() -> Void)?
    /// No tinted ground of its own, for a container that draws one (`CatalogFailureNotice`).
    var isPlain = false

    @Environment(\.openNowTheme) private var theme

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: symbol)
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(theme.warningText)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 3) {
                Text(message)
                    .font(.openNow.caption)
                    .foregroundStyle(theme.label)
                    .fixedSize(horizontal: false, vertical: true)
                if let code = failure?.code {
                    // Selectable so it can be pasted into a report, small so it never competes
                    // with the sentence above it.
                    Text(code)
                        .font(OpenNOWFont.mono(11, bold: false, relativeTo: .caption2))
                        .foregroundStyle(theme.textMuted)
                        .textSelection(.enabled)
                }
            }

            Spacer(minLength: 8)

            if let failure, let label = failure.recovery.label, let onRecover {
                Button(label) { onRecover(failure.recovery) }
                    .font(OpenNOWFont.nunito(13, .extraBold, relativeTo: .footnote))
                    .foregroundStyle(theme.focus)
                    .buttonStyle(.borderless)
                    .minimumHitTarget()
            } else if let onDismiss {
                Button {
                    onDismiss()
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .bold))
                        .minimumHitTarget()
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(theme.textMuted)
                .accessibilityLabel("Dismiss")
            }
        }
        .padding(isPlain ? 0 : 12)
        .background(isPlain ? Color.clear : theme.warningText.opacity(0.12),
                    in: RoundedRectangle(cornerRadius: OpenNOWRadius.control, style: .continuous))
        .accessibilityElement(children: .contain)
    }

    private var symbol: String {
        switch failure?.kind {
        case .offline: return "wifi.slash"
        case .authExpired: return "person.crop.circle.badge.exclamationmark"
        case .capacity: return "server.rack"
        case .maintenance: return "wrench.and.screwdriver"
        case .notEntitled: return "lock"
        default: return "exclamationmark.triangle.fill"
        }
    }
}

private struct GameCapabilityBadges: View {
    @Environment(\.openNowTheme) private var theme
    let labels: [String]
    var body: some View {
        if !labels.isEmpty {
            ViewThatFits(in: .horizontal) {
                badgeRow(labels)
                VStack(alignment: .leading, spacing: 4) {
                    badgeRow(Array(labels.prefix(2)))
                    badgeRow(Array(labels.dropFirst(2)))
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(labels.joined(separator: ", "))
        }
    }

    private func badgeRow(_ values: [String]) -> some View {
        HStack(spacing: 4) {
            ForEach(values, id: \.self) { label in
                Text(label == "RTX 5080 Ready" ? "5080 Ready" : label)
                    .font(OpenNOWFont.mono(11, relativeTo: .caption2))
                    .foregroundStyle(theme.mediaForeground)
                    .fixedSize()
                    .padding(.horizontal, 6).padding(.vertical, 3)
                    .background(OpenNOWThemeColor(0x0B0F1A, alpha: 0.85).color,
                                in: RoundedRectangle(cornerRadius: OpenNOWRadius.badge, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: OpenNOWRadius.badge, style: .continuous)
                        .strokeBorder(Color.white.opacity(0.14), lineWidth: 1))
            }
        }
    }
}

/// What the details facts row shows (§6.4): "LAST PLAYED" from the server's launch options, and
/// "HOURS" and "SESSIONS" only from this device's stream history. Each part is nil when there is
/// nothing to show, so no playtime is implied that the app doesn't have.
struct GameDetailsFacts: Equatable {
    var lastPlayed: String?
    var localHours: String?
    var localSessions: Int?

    init(game: CloudGame, localRecords: [StreamSessionRecord]) {
        lastPlayed = game.lastPlayedDate.map(Self.displayDate)
        guard !localRecords.isEmpty else { return }
        localHours = Self.hoursText(localRecords.reduce(0) { $0 + $1.duration })
        localSessions = localRecords.count
    }

    var showsLocalHistory: Bool { localSessions != nil }
    var isEmpty: Bool { lastPlayed == nil && !showsLocalHistory }

    static func displayDate(_ raw: String) -> String {
        guard let date = CloudGame.parseLastPlayedInstant(raw) else { return raw }
        return date.formatted(date: .abbreviated, time: .omitted)
    }

    /// One decimal under ten hours, whole hours from there.
    static func hoursText(_ seconds: TimeInterval) -> String {
        let hours = max(0, seconds) / 3_600
        if hours < 0.1 { return "<" + 0.1.formatted(.number.precision(.fractionLength(1))) }
        return hours.formatted(.number.precision(.fractionLength(hours < 10 ? 1 : 0)))
    }
}

/// The NEXT LAUNCH REQUESTS rows (`GameDetailScreen.qml:511-576`): what the next launch asks
/// for, from the stream settings (`OpenNOWStore.streamSettings(for:)`, with the game's own on
/// top). The rig decides the final stream.
struct GameDetailsLaunchRequests: Equatable {
    let picture: String
    let codec: String
    let bitrate: String
    let region: String

    init(settings: AppSettings, membershipTier: String?, regions: [StreamRegion]) {
        let profile = StreamSettingsResolver.profile(for: settings, membershipTier: membershipTier)
        let named = profile.height >= 2_160 ? "4K" : "\(profile.height)p"
        picture = profile.fps > 0 ? "\(named) · \(profile.fps) FPS" : named
        let quality = StreamColorQuality(rawValue: settings.preferredColorQuality) ?? .eightBit420
        let codecName = settings.preferredCodec.trimmingCharacters(in: .whitespaces).uppercased()
        codec = [codecName.isEmpty ? "AUTO" : codecName,
                 quality.bitDepth == 10 ? "10-bit" : "8-bit",
                 quality.chromaFormat == 2 ? "4:4:4" : "4:2:0"].joined(separator: " · ")
        bitrate = SettingsStreamQualityOptions.bitrateLabel(settings.maxBitrateMbps)
        region = StreamRegion.displayName(preferred: settings.preferredRegion, in: regions)
    }
}

/// A PLAY ON chip's ownership line, from existing library data only.
enum GameDetailsOwnership: Equatable {
    case owned
    case notInLibrary

    var label: String { self == .owned ? "Owned" : "Not in library" }

    /// A known library status decides. Without one, a game that has a single launcher and sits
    /// in the library is owned there; otherwise ownership is unknown and the line is left out.
    static func of(_ option: GameLaunchOption, launcherCount: Int, gameInLibrary: Bool) -> GameDetailsOwnership? {
        if option.isOwned { return .owned }
        if option.libraryStatus != nil { return .notInLibrary }
        return launcherCount == 1 && gameInLibrary ? .owned : nil
    }

    /// Whether the game is in the library: owned on a store, or among the library's games.
    @MainActor static func gameInLibrary(_ game: CloudGame, store: OpenNOWStore) -> Bool {
        !game.ownedStorefronts.isEmpty || store.visibleLibraryGames.contains {
            catalogStableGameKey($0) == catalogStableGameKey(game)
        }
    }
}

struct GameLaunchDetailsSheet: View {
    @Environment(\.openNowTheme) private var theme
    let game: CloudGame
    let onLaunch: (GameLaunchOption?) -> Void
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var selectedOption: GameLaunchOption?
    @State private var launchAlertMessage: String?
    @State private var showingRemoveConfirmation = false
    @State private var face: Face = .details

    /// What the sheet shows above its action bar. The game's stream settings replace the details
    /// in place, so the two are never on screen together.
    enum Face {
        case details
        case streamSettings
    }

    private var launcherOptions: [GameLaunchOption] { store.launchOptions(for: game) }
    private var savedDefault: GameLaunchOption? { store.defaultLaunchOption(for: game) }
    private var isInLibrary: Bool { GameDetailsOwnership.gameInLibrary(game, store: store) }
    private var importedGame: CloudGame? {
        store.importedGames.first { catalogStableGameKey($0) == catalogStableGameKey(game) }
    }
    private var launchUnavailableMessage: String? {
        if !OpenNOWPlatform.supportsEmbeddedStreamer { return OpenNOWPlatform.streamingUnavailableReason }
        if launcherOptions.isEmpty { return "This game doesn't expose launch targets yet." }
        return nil
    }
    private var currentOption: GameLaunchOption? { selectedOption ?? savedDefault ?? launcherOptions.first }
    private var gutter: CGFloat { OpenNOWSpacing.gutter(horizontalSizeClass) }

    var body: some View {
        GeometryReader { proxy in
            let horizontal = usesHorizontalLayout(width: proxy.size.width)
            ZStack(alignment: .top) {
                theme.shell.ignoresSafeArea()
                if horizontal {
                    horizontalArt.ignoresSafeArea()
                }
                // Each face has its own scroll view, so either one opens at its top.
                switch face {
                case .details:
                    if horizontal {
                        ScrollView { horizontalContent(width: proxy.size.width) }
                            .transition(.opacity)
                    } else {
                        ScrollView {
                            verticalContent(heroHeight: (proxy.size.height + proxy.safeAreaInsets.top) * 0.42)
                        }
                        .ignoresSafeArea(edges: .top)
                        .transition(.opacity)
                    }
                case .streamSettings:
                    ScrollView { streamSettingsContent(horizontal: horizontal) }
                        .transition(.opacity)
                }
                // Keeps the status bar readable once the copy scrolls under it (no-op in a sheet,
                // which has no top inset).
                LinearGradient(colors: [theme.shell.opacity(0.9), theme.shell.opacity(0)],
                               startPoint: .top, endPoint: .bottom)
                    .frame(height: proxy.safeAreaInsets.top + 12)
                    .frame(maxHeight: .infinity, alignment: .top)
                    .ignoresSafeArea(edges: .top)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
            .overlay(alignment: .top) { topControls }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) { actionBar }
        .alert("Launch Unavailable", isPresented: launchAlertPresented) {
            Button("OK", role: .cancel) { launchAlertMessage = nil }
        } message: {
            Text(launchAlertMessage ?? "")
        }
        .confirmationDialog("Remove Added Game?", isPresented: $showingRemoveConfirmation, titleVisibility: .visible) {
            if let importedGame {
                Button("Remove from Added Games", role: .destructive) {
                    store.removeImportedGame(importedGame)
                    dismiss()
                }
            }
            Button("Cancel", role: .cancel) { }
        } message: {
            Text("Remove \(game.title) from this account’s added games? This won’t change ownership in your game stores or end a cloud session.")
        }
        // VoiceOver moves to the face that replaced the other.
        .onChangeCompat(of: face) { _ in UIAccessibility.post(notification: .screenChanged, argument: nil) }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .modifier(GameDetailsPageSizing())
        .onAppear {
            selectedOption = savedDefault ?? launcherOptions.first(where: \.isOwned) ?? launcherOptions.first
        }
        #if DEBUG
        .task {
            if ProcessInfo.processInfo.arguments.contains("--opennow-details-stream-settings") {
                face = .streamSettings
            }
        }
        .task {
            guard ProcessInfo.processInfo.arguments.contains(where: { $0.hasPrefix("--opennow-zoom-qa-") }) else { return }
            guard !ProcessInfo.processInfo.arguments.contains("--opennow-zoom-qa-hold") else { return }
            try? await Task.sleep(for: .seconds(2))
            guard !Task.isCancelled else { return }
            dismiss()
        }
        #endif
    }

    /// Copy left and art right (§6.4) when the sheet is short (phone landscape) or wide (iPad).
    /// Accessibility sizes keep the single column, which has room for large text.
    private func usesHorizontalLayout(width: CGFloat) -> Bool {
        !dynamicTypeSize.isAccessibilitySize && (verticalSizeClass == .compact || width >= 600)
    }

    // MARK: Layouts

    private func verticalContent(heroHeight: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            GameLaunchDetailsArtwork(game: game)
                .frame(height: heroHeight)
                .frame(maxWidth: .infinity)
                .overlay {
                    LinearGradient(stops: [
                        .init(color: theme.shell.opacity(0), location: 0.4),
                        .init(color: theme.shell.opacity(0.72), location: 0.78),
                        .init(color: theme.shell, location: 1),
                    ], startPoint: .top, endPoint: .bottom)
                }
                .clipped()
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 22) {
                heading
                playOn
                notices
                GameDetailsFactsView(history: store.sessionHistory, game: game)
                requestsPanel
                descriptionSection
                screenshots
                detailsPanel
            }
            .padding(.horizontal, gutter)
            .padding(.top, -44)
            .padding(.bottom, 24)
            .frame(maxWidth: 720, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
    }

    /// The art from 34 % of the width to the edge, faded into `shell` on its left and bottom
    /// (`GameDetailScreen.qml`). It stays put while the copy scrolls over the faded part.
    private var horizontalArt: some View {
        GeometryReader { proxy in
            let leading = (proxy.size.width * 0.34).rounded()
            GameLaunchDetailsArtwork(game: game)
                .frame(width: proxy.size.width - leading, height: proxy.size.height)
                .overlay {
                    LinearGradient(stops: [
                        .init(color: theme.shell, location: 0),
                        .init(color: theme.shell.opacity(0.55), location: 0.32),
                        .init(color: theme.shell.opacity(0), location: 0.6),
                    ], startPoint: .leading, endPoint: .trailing)
                }
                .overlay {
                    LinearGradient(colors: [theme.shell.opacity(0), theme.shell.opacity(0.9)],
                                   startPoint: UnitPoint(x: 0.5, y: 0.55), endPoint: .bottom)
                }
                .clipped()
                .offset(x: leading)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func horizontalContent(width: CGFloat) -> some View {
        HStack(alignment: .top, spacing: 24) {
            VStack(alignment: .leading, spacing: 22) {
                heading
                playOn
                notices
                GameDetailsFactsView(history: store.sessionHistory, game: game)
                descriptionSection
                screenshots
            }
            .frame(maxWidth: 560, alignment: .leading)
            Spacer(minLength: 0)
            VStack(spacing: 16) {
                requestsPanel
                detailsPanel
            }
            .frame(width: min(380, max(260, width * 0.36)))
        }
        .padding(.horizontal, gutter)
        .padding(.top, 68)
        .padding(.bottom, 24)
    }

    /// The game's stream settings, clear of the top controls: beside the art in the horizontal
    /// layout, as the details' column in the vertical one.
    private func streamSettingsContent(horizontal: Bool) -> some View {
        GameStreamSettingsPanel(game: game, settingsLink: streamingSettingsLink)
            .frame(maxWidth: horizontal ? 560 : 720, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: horizontal ? .leading : .center)
            .padding(.horizontal, gutter)
            .padding(.top, 68)
            .padding(.bottom, 24)
    }

    private func show(_ newFace: Face) {
        withAnimation(OpenNOWMotionToken.pageEnter.animation(reduceMotion: reduceMotion)) {
            face = newFace
        }
    }

    // MARK: Parts

    /// 44 pt circles over the art; the nav bar is gone. Details: Close and the ⋯ menu. Stream
    /// settings: Back to the details, and Close.
    private var topControls: some View {
        HStack {
            if face == .streamSettings {
                Button { show(.details) } label: {
                    Label { Text("Back") } icon: { Image(systemName: "chevron.left") }
                }
                .buttonStyle(.openNowIconCircle)
                .accessibilityLabel("Back")
                Spacer()
                closeButton
            } else {
                closeButton
                Spacer()
                moreMenu
            }
        }
        .padding(.horizontal, gutter)
        .padding(.top, 10)
    }

    private var closeButton: some View {
        Button { dismiss() } label: {
            Label { Text("Close") } icon: { OpenNOWIcon(.close, size: 18) }
        }
        .buttonStyle(.openNowIconCircle)
        .accessibilityLabel("Close")
    }

    /// Only actions the sheet already had: share, default launcher, store pages, App ID and
    /// removing an added game.
    private var moreMenu: some View {
        let shareURL = GFNGameImportReference.shareURL(game: game, option: currentOption)
        let appID = game.launchAppId ?? game.uuid
        return Menu {
            if let shareURL {
                ShareLink(item: shareURL) { Label("Share", systemImage: "square.and.arrow.up") }
            }
            if let currentOption {
                let isDefault = currentOption.id == savedDefault?.id
                Button(isDefault ? "Clear Default Launcher" : "Set as Default Launcher",
                       systemImage: isDefault ? "pin.slash" : "pin") {
                    store.setDefaultGameVariant(game: game, option: isDefault ? nil : currentOption)
                }
            }
            ForEach(Array(externalStores.enumerated()), id: \.offset) { entry in
                Link(destination: entry.element.url) {
                    Label("View on \(entry.element.name)", systemImage: "arrow.up.right.square")
                }
            }
            if let appID {
                Button("Copy App ID", systemImage: "doc.on.doc") {
                    UIPasteboard.general.string = appID
                    Haptics.light()
                }
            }
            if importedGame != nil {
                Button(role: .destructive) { showingRemoveConfirmation = true } label: {
                    Label("Remove from Added Games", systemImage: "minus.circle")
                }
            }
        } label: {
            Image(systemName: "ellipsis")
                .openNowIconCircle()
        }
        .accessibilityLabel("More Options")
    }

    private var externalStores: [(name: String, url: URL)] {
        launcherOptions.compactMap { option -> (name: String, url: URL)? in
            guard let url = option.externalStoreURL else { return nil }
            return (storeDisplayName(option.storefront), url)
        }.reduce(into: []) { stores, entry in
            if !stores.contains(where: { $0.name == entry.name && $0.url == entry.url }) { stores.append(entry) }
        }
    }

    /// Overline (store · genre · year), the title once, and the publisher.
    private var heading: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !overline.isEmpty {
                // Allowed to wrap: at large sizes one line cuts the year.
                Text(overline)
                    .openNowOverline(lineLimit: nil)
                    .foregroundStyle(theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text(game.title)
                .font(.openNow.heroTitle)
                .tracking(OpenNOWTracking.heroTitle)
                .foregroundStyle(theme.label)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            if let maker = game.publisher ?? game.developer, !maker.isEmpty {
                Text(maker)
                    .font(OpenNOWFont.nunito(15, .bold, relativeTo: .subheadline))
                    .foregroundStyle(theme.textMuted)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var overline: String {
        let store = currentOption.map { storeDisplayName($0.storefront) }
        let genre = displayMetadataLabel(game.genre)
        let year = game.releaseDate.flatMap { raw -> String? in
            let digits = raw.prefix(4)
            return digits.count == 4 && digits.allSatisfy(\.isNumber) ? String(digits) : nil
        }
        return [store, genre, year].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    /// PLAY ON: one chip per launch option. Choosing one picks the launcher for Play.
    @ViewBuilder
    private var playOn: some View {
        if !launcherOptions.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text("PLAY ON")
                    .openNowOverline()
                    .foregroundStyle(theme.textMuted)
                    .accessibilityAddTraits(.isHeader)
                OpenNOWWrapLayout {
                    ForEach(launcherOptions) { option in
                        GameDetailsPlayOnChip(
                            option: option,
                            ownership: GameDetailsOwnership.of(option, launcherCount: launcherOptions.count,
                                                               gameInLibrary: isInLibrary),
                            isSelected: option.id == currentOption?.id,
                            isDefault: option.id == savedDefault?.id
                        ) { selectedOption = option }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var notices: some View {
        if let restriction = store.launchRestrictionMessage(for: game) {
            Label { Text(restriction) } icon: { OpenNOWIcon(.lock, size: 16, relativeTo: .subheadline) }
                .font(OpenNOWFont.nunito(15, .bold, relativeTo: .subheadline))
                .foregroundStyle(theme.warningText)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        if let launchUnavailableMessage {
            Label { Text(launchUnavailableMessage) } icon: { OpenNOWIcon(.info, size: 16, relativeTo: .subheadline) }
                .font(OpenNOWFont.nunito(15, .bold, relativeTo: .subheadline))
                .foregroundStyle(theme.textMuted)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var requestsPanel: some View {
        let requests = GameDetailsLaunchRequests(
            settings: store.streamSettings(for: game),
            membershipTier: store.streamMembershipTier,
            regions: store.availableRegions
        )
        let override = store.gameStreamOverride(for: game)
        let customPicture = GameStreamSettingsField.resolution.isSet(in: override)
            || GameStreamSettingsField.frameRate.isSet(in: override)
        return OpenNOWGlassPanel(radius: OpenNOWRadius.card, strong: true, padding: 16) {
            VStack(alignment: .leading, spacing: 10) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        requestsTitle
                        Spacer(minLength: 8)
                        streamingSettingsLink
                    }
                    VStack(alignment: .leading, spacing: 0) {
                        requestsTitle
                        streamingSettingsLink
                    }
                }
                // The link keeps its 44 pt height without pushing the title away from the edge.
                .padding(.vertical, -10)
                requestRow(String(localized: "Picture"), requests.picture, isCustom: customPicture)
                requestRow(String(localized: "Codec"), requests.codec)
                requestRow(String(localized: "Max Bitrate"), requests.bitrate,
                           isCustom: GameStreamSettingsField.maxBitrate.isSet(in: override))
                requestRow(String(localized: "Region"), requests.region, showsDot: true)
                Text("The rig decides the final stream. These are requests, shown before launch only.")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 2)
            }
        }
    }

    private var requestsTitle: some View {
        // Allowed to wrap: at accessibility sizes the heading is wider than the panel.
        HStack(spacing: 8) {
            Text("NEXT LAUNCH REQUESTS")
                .openNowOverline(lineLimit: nil)
                .foregroundStyle(theme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            if store.hasGameStreamOverride(for: game) {
                GameStreamCustomBadge()
            }
        }
    }

    /// Settings → Streaming: closes the sheet and asks the shell for Settings › Stream.
    private var streamingSettingsLink: some View {
        Button {
            dismiss()
            store.pendingSettingsRoute = .stream
        } label: {
            Text("Settings → Streaming")
                .font(OpenNOWFont.nunito(14, .extraBold, relativeTo: .subheadline))
                .foregroundStyle(theme.focus)
                .frame(minHeight: OpenNOWSpacing.hitTarget)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Open streaming settings")
    }

    /// `isCustom`: the game's own value, marked with a `focus` dot and "Custom".
    private func requestRow(_ label: String, _ value: String, showsDot: Bool = false,
                            isCustom: Bool = false) -> some View {
        let valueText = HStack(spacing: 6) {
            if showsDot || isCustom {
                Circle().fill(isCustom ? theme.focus : theme.mint).frame(width: 7, height: 7)
            }
            Text(value)
                .font(OpenNOWFont.nunito(15, .extraBold, relativeTo: .subheadline))
                .foregroundStyle(theme.label)
            if isCustom {
                Text("Custom")
                    .font(OpenNOWFont.nunito(13, .extraBold, relativeTo: .footnote))
                    .foregroundStyle(theme.focus)
            }
        }
        let labelText = Text(label)
            .font(OpenNOWFont.nunito(15, .bold, relativeTo: .subheadline))
            .foregroundStyle(theme.textMuted)
        return Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) { labelText; valueText }
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                HStack(alignment: .firstTextBaseline) {
                    labelText
                    Spacer(minLength: 12)
                    valueText.multilineTextAlignment(.trailing)
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(isCustom ? String(localized: "\(label), \(value), custom for this game") : "\(label), \(value)")
    }

    private var descriptionSection: some View {
        GameDetailsDescription(text: summaryText ?? "No description available.")
    }

    @ViewBuilder
    private var screenshots: some View {
        if let screenshots = game.screenshotUrls, !screenshots.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text("Screenshots")
                    .openNowOverline()
                    .foregroundStyle(theme.textMuted)
                    .accessibilityAddTraits(.isHeader)
                GameScreenshotGallery(urls: screenshots, inset: gutter)
                    .padding(.horizontal, -gutter)
            }
        }
    }

    private var detailsPanel: some View {
        // Strong like the requests panel: in the horizontal layout both sit over the art,
        // where the light glass turns grey and muted text drops below 4.5:1.
        OpenNOWGlassPanel(radius: OpenNOWRadius.card, strong: true, padding: 16) {
            VStack(alignment: .leading, spacing: 10) {
                Text("Details")
                    .openNowOverline()
                    .foregroundStyle(theme.textMuted)
                    .accessibilityAddTraits(.isHeader)
                if let publisher = game.publisher { detailRow("Publisher", publisher) }
                if let developer = game.developer { detailRow("Developer", developer) }
                if let releaseDate = game.releaseDate { detailRow("Release", releaseDate) }
                if let platform = displayMetadataLabel(game.platform) { detailRow("Platform", platform) }
                if let playType = displayMetadataLabel(game.playType) { detailRow("Play type", playType) }
                detailRow("Age rating", GFNContentRatingParser.ageBadge(from: game.contentRatings) ?? "Not rated")
                if let tier = displayMetadataLabel(game.membershipTierLabel) { detailRow("Membership", tier) }
                // The genre and tag chips the sheet used to show, now one row.
                let genres = gameMetadataDisplayLabels([game.genre] + (game.tags ?? []))
                if !genres.isEmpty { detailRow("Genres", Array(genres.prefix(6)).joined(separator: ", ")) }
                let controls = Array(Set(launcherOptions.flatMap { $0.supportedControls ?? [] })).sorted()
                if !controls.isEmpty {
                    detailRow("Controls", gameMetadataDisplayLabels(controls).joined(separator: ", "))
                }
                let features = gameMetadataDisplayLabels(game.featureLabels ?? [])
                if !features.isEmpty {
                    detailRow("Features", Array(features.prefix(8)).joined(separator: ", "))
                }
                if !game.capabilityBadges.isEmpty {
                    GameCapabilityBadges(labels: game.capabilityBadges)
                }
            }
        }
    }

    private func detailRow(_ label: String, _ value: String) -> some View {
        Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) {
                    Text(label).foregroundStyle(theme.textMuted)
                    Text(value).foregroundStyle(theme.label)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                HStack(alignment: .firstTextBaseline) {
                    Text(label).foregroundStyle(theme.textMuted)
                    Spacer(minLength: 12)
                    Text(value).foregroundStyle(theme.label).multilineTextAlignment(.trailing)
                }
            }
        }
        .font(OpenNOWFont.nunito(15, .bold, relativeTo: .subheadline))
        .accessibilityElement(children: .combine)
    }

    /// Play, Pin to Home and the game's stream settings, pinned above the home indicator.
    private var actionBar: some View {
        let pinned = store.isFavorite(game)
        return HStack(spacing: 10) {
            Button(action: primaryPlay) {
                Label {
                    Text(launchUnavailableMessage == nil ? "Play" : "Play Unavailable")
                } icon: {
                    OpenNOWIcon(.play, size: 18, relativeTo: .headline)
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(.openNowPrimary)
            // Flexible on a phone, but not a full-width bar across a landscape or iPad sheet.
            .frame(maxWidth: 480)
            .disabled(launchUnavailableMessage != nil)

            Button { store.toggleFavorite(game) } label: {
                Label {
                    Text(pinned ? "Remove from Home" : "Pin to Home")
                } icon: {
                    // Desktop's `accentColor("amber")`: the dark amber in light mode keeps 3:1 on the circle.
                    OpenNOWIcon(pinned ? .starFill : .star, size: 18)
                        .foregroundStyle(pinned ? ThemeAccent.amber.color : theme.label)
                }
            }
            .buttonStyle(.openNowIconCircle)
            .accessibilityLabel(pinned ? "Remove from Home" : "Pin to Home")

            streamSettingsButton
        }
        .padding(.horizontal, gutter)
        .padding(.top, 10)
        .padding(.bottom, 8)
        // Pinned chrome: capped like the nav pill so it never covers the page at large sizes.
        .openNowChromeText()
        .frame(maxWidth: 720)
        .frame(maxWidth: .infinity)
        .background {
            (reduceTransparency ? theme.panel : theme.glassStrong)
                .ignoresSafeArea(edges: [.bottom, .horizontal])
                .overlay(alignment: .top) { Rectangle().fill(theme.seam).frame(height: 1) }
        }
    }

    /// Swaps the details for the game's stream settings and back. A `focus` dot marks a game
    /// with its own settings; the circle fills while they show.
    private var streamSettingsButton: some View {
        let showing = face == .streamSettings
        let isCustom = store.hasGameStreamOverride(for: game)
        return Button { show(showing ? .details : .streamSettings) } label: {
            Label {
                Text("Stream Settings for This Game")
            } icon: {
                OpenNOWIcon(.sliders, size: 18)
            }
        }
        .buttonStyle(.openNowIconCircle(isSelected: showing))
        .overlay(alignment: .topTrailing) {
            if isCustom {
                // On the circle's edge, ringed so it reads on the filled circle too.
                Circle()
                    .fill(theme.focus)
                    .overlay(Circle().strokeBorder(theme.panel, lineWidth: 2))
                    .frame(width: 12, height: 12)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
        }
        .accessibilityLabel("Stream Settings for This Game")
        .accessibilityValue(isCustom ? Text("Custom") : Text("Using Defaults"))
        .accessibilityAddTraits(showing ? .isSelected : [])
    }

    private func primaryPlay() {
        if let restriction = store.launchRestrictionMessage(for: game) {
            launchAlertMessage = restriction
            return
        }
        guard launchUnavailableMessage == nil else { return }
        Haptics.medium()
        onLaunch(currentOption)
        dismiss()
    }

    private var summaryText: String? {
        [game.longDescription, game.summary]
            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first(where: { !$0.isEmpty })
    }

    private func displayMetadataLabel(_ value: String?) -> String? {
        guard let value else { return nil }
        let label = gameMetadataDisplayLabel(value)
        return label.isEmpty ? nil : label
    }

    private var launchAlertPresented: Binding<Bool> {
        Binding(
            get: { launchAlertMessage != nil },
            set: { if !$0 { launchAlertMessage = nil } }
        )
    }
}

/// On iPad the default form sheet is under 600 pt wide, too narrow for the two columns (§6.4);
/// page sizing gives the sheet room for them. iPhone sheets are unaffected.
private struct GameDetailsPageSizing: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content.presentationSizing(.page)
        } else {
            content
        }
    }
}

/// A PLAY ON chip: store mark, store name and its ownership line, with a check when it is the
/// launcher Play will use.
private struct GameDetailsPlayOnChip: View {
    @Environment(\.openNowTheme) private var theme
    @Environment(\.colorScheme) private var colorScheme
    let option: GameLaunchOption
    let ownership: GameDetailsOwnership?
    let isSelected: Bool
    let isDefault: Bool
    let action: () -> Void

    private var ownedInk: Color { colorScheme == .light ? theme.successText : theme.mint }

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                StoreGlyph(store: option.storefront)
                    .frame(width: 28, height: 28)
                VStack(alignment: .leading, spacing: 0) {
                    Text(storeDisplayName(option.storefront))
                        .font(OpenNOWFont.nunito(15, .black, relativeTo: .subheadline))
                        .foregroundStyle(theme.label)
                    if let ownership {
                        Text(ownership.label)
                            .font(OpenNOWFont.nunito(12, .bold, relativeTo: .caption))
                            .foregroundStyle(ownership == .owned ? ownedInk : theme.textMuted)
                    }
                }
                if isSelected {
                    OpenNOWIcon(.check, size: 16, relativeTo: .subheadline)
                        .foregroundStyle(ownedInk)
                }
            }
            .padding(.vertical, 6)
        }
        .buttonStyle(OpenNOWChipStyle(isSelected: isSelected))
        .accessibilityLabel(storeDisplayName(option.storefront))
        .accessibilityValue([ownership?.label, isDefault ? "Default launcher" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

/// LAST PLAYED, then HOURS and SESSIONS under ON THIS DEVICE. Draws nothing without facts.
private struct GameDetailsFactsView: View {
    @Environment(\.openNowTheme) private var theme
    @ObservedObject var history: StreamSessionHistoryStore
    let game: CloudGame

    var body: some View {
        let facts = GameDetailsFacts(game: game, localRecords: history.records(forGameTitle: game.title))
        if !facts.isEmpty {
            OpenNOWGlassPanel(radius: OpenNOWRadius.panel, padding: 14) {
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .bottom, spacing: 16) { cells(facts, divided: true) }
                    VStack(alignment: .leading, spacing: 12) { cells(facts, divided: false) }
                }
            }
        }
    }

    @ViewBuilder
    private func cells(_ facts: GameDetailsFacts, divided: Bool) -> some View {
        if let lastPlayed = facts.lastPlayed {
            fact("Last played", lastPlayed)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("Last played, \(lastPlayed)")
        }
        if facts.lastPlayed != nil, facts.showsLocalHistory, divided {
            Rectangle().fill(theme.seamSoft).frame(width: 1, height: 44)
        }
        if let hours = facts.localHours, let sessions = facts.localSessions {
            VStack(alignment: .leading, spacing: 6) {
                Text("On this device")
                    .openNowOverline()
                    .foregroundStyle(theme.textMuted)
                HStack(alignment: .bottom, spacing: 16) {
                    fact("Hours", hours)
                    fact("Sessions", sessions.formatted())
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("On this device, \(hours) hours, \(sessions) \(sessions == 1 ? "session" : "sessions")")
        }
    }

    private func fact(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .openNowOverline()
                .foregroundStyle(theme.textMuted)
            Text(value)
                .font(OpenNOWFont.nunito(19, .black, relativeTo: .title3))
                .foregroundStyle(theme.label)
                .openNowNumeric()
        }
        .fixedSize()
    }
}

/// The description, collapsed to three lines with "More" when it is longer than that.
private struct GameDetailsDescription: View {
    @Environment(\.openNowTheme) private var theme
    let text: String
    @State private var expanded = false
    @State private var truncated = false

    private var font: Font { OpenNOWFont.nunito(16, .semiBold, relativeTo: .body) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(text)
                .font(font)
                .foregroundStyle(theme.textMuted)
                .lineLimit(expanded ? nil : 3)
                .fixedSize(horizontal: false, vertical: true)
                .background {
                    // The full text, measured at the same width, says whether three lines cut it.
                    GeometryReader { limited in
                        Text(text)
                            .font(font)
                            .fixedSize(horizontal: false, vertical: true)
                            .hidden()
                            .background {
                                GeometryReader { full in
                                    Color.clear.preference(key: GameDetailsTruncationKey.self,
                                                           value: full.size.height > limited.size.height + 1)
                                }
                            }
                    }
                }
                .onPreferenceChange(GameDetailsTruncationKey.self) { if !expanded { truncated = $0 } }
            if truncated {
                Button(expanded ? "Less" : "More") { expanded.toggle() }
                    .font(OpenNOWFont.nunito(15, .extraBold, relativeTo: .subheadline))
                    .foregroundStyle(theme.label)
                    .frame(minHeight: OpenNOWSpacing.hitTarget)
                    .contentShape(Rectangle())
                    .buttonStyle(.plain)
                    .accessibilityLabel(expanded ? "Show less description" : "Show full description")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct GameDetailsTruncationKey: PreferenceKey {
    static let defaultValue = false
    static func reduce(value: inout Bool, nextValue: () -> Bool) { value = value || nextValue() }
}

struct GameLauncherSelectionSheet: View {
    @Environment(\.openNowTheme) private var theme
    let game: CloudGame
    let onLaunch: (GameLaunchOption) -> Void

    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.dismiss) private var dismiss
    @State private var selectedOptionId = ""
    @State private var rememberDefault = false

    private var launcherOptions: [GameLaunchOption] {
        store.launchOptions(for: game)
    }

    private var selectedOption: GameLaunchOption? {
        launcherOptions.first { $0.id == selectedOptionId } ?? launcherOptions.first
    }

    private var defaultOption: GameLaunchOption? {
        store.defaultLaunchOption(for: game)
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    HStack(spacing: 12) {
                        GameArtworkView(game: game, iconSize: 26, fit: true)
                            .frame(width: 58, height: 76)
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))

                        VStack(alignment: .leading, spacing: 4) {
                            Text(game.title)
                                .font(.headline)
                                .lineLimit(2)
                            Text("Choose a launcher")
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(.vertical, 2)
                }

                Section("Launcher") {
                    ForEach(launcherOptions) { option in
                        Button {
                            selectedOptionId = option.id
                        } label: {
                            LauncherOptionRow(
                                option: option,
                                selected: option.id == selectedOption?.id,
                                savedDefault: option.id == defaultOption?.id
                            )
                        }
                        .buttonStyle(.plain)
                    }
                }

                if !launcherOptions.isEmpty {
                    Section {
                        Toggle("Remember for this game", isOn: $rememberDefault)
                    } footer: {
                        Text("When remembered, the play button launches this game with the selected launcher. Use the launcher badge to change it later.")
                    }
                }
            }
            .navigationTitle("Launch")
            .navigationBarTitleDisplayMode(.inline)
            .scrollContentBackground(.hidden)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Cancel") {
                        dismiss()
                    }
                }
            }
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    Button {
                        guard let selectedOption else { return }
                        if rememberDefault || defaultOption != nil {
                            store.setDefaultGameVariant(game: game, option: rememberDefault ? selectedOption : nil)
                        }
                        Haptics.medium()
                        onLaunch(selectedOption)
                        dismiss()
                    } label: {
                        Text("Continue")
                            .font(.headline)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 12)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(theme.focus)
                    .disabled(selectedOption == nil)
                    .padding(.horizontal, 20)
                    .padding(.top, 12)
                    .padding(.bottom, 8)
                }
                .frame(maxWidth: .infinity)
                .bottomSheetFooterBackground()
            }
        }
        .onAppear {
            let defaultOption = defaultOption
            selectedOptionId = defaultOption?.id ?? launcherOptions.first?.id ?? ""
            rememberDefault = defaultOption != nil
        }
    }
}

private struct LauncherOptionRow: View {
    @Environment(\.openNowTheme) private var theme
    let option: GameLaunchOption
    let selected: Bool
    let savedDefault: Bool

    var body: some View {
        HStack(spacing: 12) {
            StoreGlyph(store: option.storefront)
                .frame(width: 24, height: 24)
                .frame(width: 42, height: 42)

            VStack(alignment: .leading, spacing: 3) {
                Text(storeDisplayName(option.storefront))
                    .font(.headline)
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                if !detailText.isEmpty {
                    Text(detailText)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }

            Spacer(minLength: 8)

            if selected {
                Image(systemName: "checkmark.circle.fill")
                    .font(.title3)
                    .foregroundStyle(theme.focus)
            }
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
    }

    private var detailText: String {
        var parts: [String] = []
        if savedDefault {
            parts.append("Default")
        }
        if let controls = option.supportedControls {
            let labels = gameMetadataDisplayLabels(controls).prefix(3)
            if !labels.isEmpty {
                parts.append(labels.joined(separator: ", "))
            }
        }
        if parts.isEmpty {
            parts.append("App \(option.appId)")
        }
        return parts.joined(separator: " - ")
    }
}

private struct GameArtworkCard: View {
    @EnvironmentObject private var store: OpenNOWStore
    let game: CloudGame
    let artworkHeight: CGFloat
    let titleFont: Font
    let subtitleFont: Font
    let storeBadgeLimit: Int

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            GameArtworkView(game: game, iconSize: 36)
                .frame(maxWidth: .infinity)
                .frame(height: artworkHeight)
                .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))

            LinearGradient(
                colors: [.clear, .black.opacity(0.36), .black.opacity(0.88)],
                startPoint: .top,
                endPoint: .bottom
            )
            .frame(height: min(artworkHeight * 0.74, 170))
            .frame(maxHeight: .infinity, alignment: .bottom)
            .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))

            VStack(alignment: .leading, spacing: 8) {
                Text(game.title)
                    .font(titleFont)
                    .foregroundStyle(Color.white)
                    .lineLimit(3)
                    .minimumScaleFactor(0.86)
                    .fixedSize(horizontal: false, vertical: true)

                Text("\(game.genre) · \(game.platform)")
                    .font(subtitleFont)
                    .foregroundStyle(Color.white.opacity(0.82))
                    .lineLimit(1)

                if !displayStores.isEmpty {
                    HStack(spacing: 8) {
                        ForEach(displayStores, id: \.self) { store in
                            StorePill(store: store, prominent: false)
                        }
                    }
                }
            }
            .padding(14)
            .padding(.top, 26)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background {
                Rectangle()
                    .fill(.ultraThinMaterial.opacity(0.86))
                    .mask(
                        LinearGradient(
                            colors: [.clear, Color.white.opacity(0.35), Color.white],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                    .allowsHitTesting(false)
            }
            .clipShape(RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
        .overlay(alignment: .topTrailing) {
            if store.isFavorite(game) {
                Image(systemName: "heart.fill")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(.white)
                    .padding(8)
                    .background(.red.opacity(0.88), in: Circle())
                    .padding(10)
            }
        }
        .overlay(
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .stroke(Color.white.opacity(0.08), lineWidth: 1)
        )
        .artworkCardShadow(cornerRadius: 18, opacity: 0.18, radius: 12, offsetY: 8)
    }

    private var displayStores: [String] {
        guard store.settings.showGameStoreLabels else { return [] }
        return Array(gameResolvedStores(game: game).prefix(storeBadgeLimit))
    }
}

private struct GameMetaCard: View {
    let label: String
    let value: String
    let icon: String

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label(label, systemImage: icon)
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
            Text(value)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, minHeight: 88, alignment: .topLeading)
        .padding(14)
        .glassCard()
    }
}

private struct StorePill: View {
    let store: String
    let prominent: Bool

    var body: some View {
        HStack(spacing: 8) {
            StoreGlyph(store: store)
                .frame(width: prominent ? 28 : 22, height: prominent ? 28 : 22)
            if prominent {
                Text(storeDisplayName(store))
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
            }
        }
        .foregroundColor(prominent ? .primary : .white)
        .padding(.horizontal, prominent ? 12 : 6)
        .padding(.vertical, prominent ? 10 : 6)
        .background(backgroundShape)
    }

    @ViewBuilder
    private var backgroundShape: some View {
        if prominent {
            Capsule()
                .fill(.regularMaterial)
                .overlay(Capsule().stroke(Color.white.opacity(0.12), lineWidth: 1))
        } else {
            Capsule()
                .fill(Color.white.opacity(0.12))
                .overlay(Capsule().stroke(Color.white.opacity(0.14), lineWidth: 1))
        }
    }
}

/// A store's mark on its cartridge colour (`Theme.qml`), from the imported store SVGs.
struct StoreGlyph: View {
    @Environment(\.openNowTheme) private var theme
    let store: String

    var body: some View {
        GeometryReader { proxy in
            let side = min(proxy.size.width, proxy.size.height)
            RoundedRectangle(cornerRadius: side * 0.3, style: .continuous)
                .fill(OpenNOWStoreMark.cartridge(for: store, theme: theme))
                .overlay {
                    StoreMark(store: store, size: side * 0.62)
                        .foregroundStyle(theme.mediaForeground)
                }
                .frame(width: side, height: side)
                .frame(width: proxy.size.width, height: proxy.size.height)
        }
        .accessibilityHidden(true)
    }
}

struct GameArtworkView: View {
    enum Role {
        case catalog
        case details
        case queue
    }

    let game: CloudGame
    let iconSize: CGFloat
    var fit = false
    var role: Role = .catalog

    var body: some View {
        GeometryReader { proxy in
            let targetPixelSize = imageTargetPixelSize(for: proxy.size)
            ZStack {
                gameColor(for: game.title).opacity(0.2)
                if let imageUrl = artworkUrl,
                   let url = URL(string: requestArtworkURL(imageUrl, size: proxy.size)) {
                    CachedRemoteImage(url: url, targetPixelSize: targetPixelSize) { image in
                        fittedImage(image, size: proxy.size)
                    } placeholder: {
                        GameArtworkLoadingPlaceholder(game: game, iconSize: iconSize, isFailure: false)
                            .frame(width: proxy.size.width, height: proxy.size.height)
                    } failure: {
                        iconFallback
                            .frame(width: proxy.size.width, height: proxy.size.height)
                    }
                } else {
                    iconFallback
                        .frame(width: proxy.size.width, height: proxy.size.height)
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height)
            .clipped()
        }
    }

    @ViewBuilder
    private func fittedImage(_ image: Image, size: CGSize) -> some View {
        if fit {
            image
                .resizable()
                .scaledToFit()
                .frame(width: size.width, height: size.height)
        } else {
            image
                .resizable()
                .scaledToFill()
                .frame(width: size.width, height: size.height)
        }
    }

    private var iconFallback: some View {
        GameArtworkLoadingPlaceholder(game: game, iconSize: iconSize, isFailure: true)
    }

    private var artworkUrl: String? {
        switch role {
        case .catalog:
            return game.catalogArtworkUrl
        case .details:
            return game.detailsArtworkUrl
        case .queue:
            return game.queueArtworkUrl
        }
    }

    /// Every role asks the CDN for the width it will draw. The catalog used to be exempt, on the
    /// theory that box art is small — but a page of cards is twenty of them, and each one was the
    /// full-size master. That is the single largest cost in filling a catalog screen.
    private func requestArtworkURL(_ source: String, size: CGSize) -> String {
        optimizedNvidiaArtworkURL(source, targetPixelWidth: imageRequestWidth(for: size))
    }
}

/// What fills a card before artwork arrives, or when it never does.
///
/// Two rules, both taken from how the system's own libraries behave:
///
/// 1. **A tile that is waiting does not perform.** Photos, Music and the App Store all show a plain
///    quiet fill while artwork loads — no sweep, no pulse. The previous version ran a shimmer here,
///    which meant a catalog page mid-load held twenty independent 30 fps timelines, each one
///    compositing offscreen, for decoration standing in for the very images it was delaying. The
///    screen-level skeleton already carries "something is happening" while the catalog itself is
///    empty; once cards exist, the honest signal is stillness.
/// 2. **Missing is not the same as loading.** A permanent absence shows the game's initials over
///    the same ground, with its category glyph beneath. A monogram is specific to the title and
///    recognisable at poster size; a generic photo symbol says nothing about which card you are
///    looking at. Both states share one ground, so a half-loaded grid reads as one surface rather
///    than a patchwork.
///
/// It draws in a single pass with no `GeometryReader` of its own — the caller already knows how big
/// the card is and passes `iconSize`, so measuring it again would add a layout pass to every cell.
struct GameArtworkLoadingPlaceholder: View {
    let game: CloudGame
    let iconSize: CGFloat
    let isFailure: Bool

    @Environment(\.openNowTheme) private var theme

    var body: some View {
        ground
            .overlay {
                if isFailure {
                    monogram
                }
            }
            .accessibilityHidden(true)
    }

    /// Tinted from the title so a grid of placeholders is not a wall of identical grey, but kept
    /// dark and low-contrast because it sits where box art will be.
    private var ground: some View {
        LinearGradient(
            colors: [
                gameColor(for: game.title).opacity(isFailure ? 0.22 : 0.16),
                theme.dark.panel.color
            ],
            startPoint: .topLeading,
            endPoint: .bottomTrailing
        )
    }

    /// Scaled from `iconSize`, which every call site already sizes against its own card, so a
    /// 26-point queue thumbnail and a 54-point detail hero both get proportionate lettering.
    private var monogram: some View {
        VStack(spacing: 3) {
            // Fixed sizes: the lettering is drawn to the card, which does not grow with Dynamic Type.
            Text(initials)
                .font(.custom(NunitoWeight.black.rawValue, fixedSize: max(17, iconSize * 0.62)))
                .foregroundStyle(theme.mediaForeground.opacity(0.32))
                .lineLimit(1)
                .minimumScaleFactor(0.5)
            Image(systemName: game.icon)
                .font(.system(size: max(9, iconSize * 0.22), weight: .semibold))
                .foregroundStyle(theme.mediaMuted.opacity(0.55))
        }
        .padding(6)
    }

    /// Up to two initials from the meaningful words in the title. Leading articles and short
    /// connectives are skipped so "The Last of Us" reads LU rather than TL.
    private var initials: String {
        let skipped: Set<String> = ["the", "a", "an", "of", "and", "de", "la", "le"]
        let words = game.title
            .components(separatedBy: CharacterSet.alphanumerics.inverted)
            .filter { !$0.isEmpty && !skipped.contains($0.lowercased()) }
        let letters = words.prefix(2).compactMap { $0.first }.map(String.init)
        if letters.isEmpty {
            return String(game.title.prefix(2)).uppercased()
        }
        return letters.joined().uppercased()
    }
}

func imageTargetPixelSize(for size: CGSize) -> Int {
    let points = max(size.width, size.height)
    let pixels = points * UIScreen.main.scale
    guard pixels.isFinite, pixels > 0 else { return 480 }
    return normalizedImageTargetPixelSize(Int(ceil(pixels)))
}

func normalizedImageTargetPixelSize(_ targetPixelSize: Int) -> Int {
    max(160, ((targetPixelSize + 159) / 160) * 160)
}

/// The width to request artwork at, in pixels, for a view of `size`.
///
/// Deliberately the view's **width** rather than its longest edge: box art is portrait, so sizing a
/// request by the longest edge asks the CDN for a third more pixels than the card can show. Rounded
/// up to the same 160-pixel step as the decode target so a poster-size slider does not invalidate
/// every cached image for a few points of travel.
func imageRequestWidth(for size: CGSize) -> Int {
    let pixels = size.width * UIScreen.main.scale
    guard pixels.isFinite, pixels > 0 else { return 480 }
    return normalizedImageTargetPixelSize(Int(ceil(pixels)))
}

/// The pixel width of the master NVIDIA stores for each kind of artwork, keyed by the marker its
/// filename carries.
///
/// These are measured, not assumed, and they are the whole reason this table exists: the CDN
/// happily serves `;w=` above the master and **upscales**, so a request sized from the screen alone
/// can cost more bytes than the untouched original. A 3x phone asking for a 640-pixel-wide poster
/// would have pulled an upscaled 628-pixel master; asking for 1920 pulls nearly three times the
/// original. Every request is clamped here instead.
///
/// An unrecognised path is left alone rather than guessed at — we only rewrite what we have
/// measured.
private let nvidiaArtworkMasterWidths: [(marker: String, width: Int)] = [
    ("/GAME_BOX_ART_", 628),
    ("/KEY_ART_", 600),
    ("/HERO_IMAGE_", 1_920),
    ("/TV_BANNER_", 1_920),
    ("/SCREENSHOT_", 1_920)
]

/// Rewrites an NVIDIA artwork URL to ask the CDN for a WebP re-encode no wider than we will draw.
///
/// Worth doing even when the width is already the master's: at native size WebP costs roughly a
/// quarter less than the stored JPEG for box art and half for a screenshot, so every artwork
/// request gets smaller, and a catalog card on a tablet gets a great deal smaller than that.
///
/// The sizing parameters are path parameters, not query items, so they have to go on the last path
/// segment — appending them after a query string would make the CDN serve the master again.
func optimizedNvidiaArtworkURL(_ raw: String, targetPixelWidth: Int) -> String {
    guard raw.localizedCaseInsensitiveContains("img.nvidiagrid.net") else { return raw }
    let queryStart = raw.firstIndex(of: "?")
    let path = queryStart.map { String(raw[..<$0]) } ?? raw
    let query = queryStart.map { String(raw[$0...]) } ?? ""
    let markers = [";f=", ";w=", ";h=", ";dpr="]
    let cutoff = markers.compactMap {
        path.range(of: $0, options: .caseInsensitive)?.lowerBound
    }.min()
    let base = cutoff.map { String(path[..<$0]) } ?? path
    guard let master = nvidiaArtworkMasterWidths.first(where: {
        base.range(of: $0.marker, options: .caseInsensitive) != nil
    })?.width else {
        return raw
    }
    let width = min(max(targetPixelWidth, 160), master)
    return "\(base);f=webp;w=\(width)\(query)"
}

func gameColor(for title: String) -> Color {
    let palette: [Color] = [
        Color(red: 0.46, green: 0.72, blue: 0.0),
        Color(red: 0.0, green: 0.72, blue: 0.55),
        Color(red: 0.2, green: 0.5, blue: 1.0),
        Color(red: 0.8, green: 0.3, blue: 0.9),
        Color(red: 1.0, green: 0.6, blue: 0.0),
        Color(red: 0.9, green: 0.2, blue: 0.3),
    ]
    let hash = abs(title.hashValue)
    return palette[hash % palette.count]
}

private final class LegacyControllerFocusButton: UIButton {
    var onActivate: () -> Void = {}
    var onFocusChange: (Bool) -> Void = { _ in }

    private var reportedFocus = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isAccessibilityElement = false
        addTarget(self, action: #selector(activate), for: .primaryActionTriggered)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        nil
    }

    override var canBecomeFocused: Bool {
        isEnabled
    }

    override func didUpdateFocus(
        in context: UIFocusUpdateContext,
        with coordinator: UIFocusAnimationCoordinator
    ) {
        super.didUpdateFocus(in: context, with: coordinator)
        reportFocusIfNeeded(isFocused)
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil {
            reportFocusIfNeeded(false)
        }
    }

    @objc private func activate() {
        onActivate()
    }

    private func reportFocusIfNeeded(_ focused: Bool) {
        guard reportedFocus != focused else { return }
        reportedFocus = focused
        onFocusChange(focused)
    }
}

private struct LegacyControllerFocusProxy: UIViewRepresentable {
    let isEnabled: Bool
    let onActivate: () -> Void
    let onFocusChange: (Bool) -> Void

    func makeUIView(context: Context) -> LegacyControllerFocusButton {
        let button = LegacyControllerFocusButton(type: .custom)
        configure(button)
        return button
    }

    func updateUIView(_ button: LegacyControllerFocusButton, context: Context) {
        configure(button)
    }

    private func configure(_ button: LegacyControllerFocusButton) {
        button.isEnabled = isEnabled
        button.isUserInteractionEnabled = isEnabled
        button.onActivate = onActivate
        button.onFocusChange = onFocusChange
    }
}

private struct ControllerFocusableCompatModifier: ViewModifier {
    @Environment(\.isEnabled) private var isEnabled

    let fallbackActivation: () -> Void
    let onLegacyFocusChange: (Bool) -> Void

    @ViewBuilder
    func body(content: Content) -> some View {
        if #available(iOS 17.0, *) {
            content.focusable()
        } else {
            content.overlay {
                LegacyControllerFocusProxy(
                    isEnabled: isEnabled,
                    onActivate: fallbackActivation,
                    onFocusChange: onLegacyFocusChange
                )
            }
        }
    }
}

extension View {
    func controllerFocusableCompat(
        fallbackActivation: @escaping () -> Void,
        onLegacyFocusChange: @escaping (Bool) -> Void = { _ in }
    ) -> some View {
        modifier(
            ControllerFocusableCompatModifier(
                fallbackActivation: fallbackActivation,
                onLegacyFocusChange: onLegacyFocusChange
            )
        )
    }

    func glassCard(cornerRadius: CGFloat = 16) -> some View {
        modifier(GlassCardModifier(cornerRadius: cornerRadius))
    }

    @ViewBuilder
    func gameBannerGridListRowStyle() -> some View {
        #if os(iOS)
        self
            .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
        #else
        self
            .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
            .listRowBackground(Color.clear)
        #endif
    }

    func shimmeringSkeleton() -> some View {
        modifier(SkeletonShimmerModifier())
    }

    func bottomSheetFooterBackground() -> some View {
        background {
            Rectangle()
                .fill(.regularMaterial)
                .ignoresSafeArea(edges: .bottom)
        }
    }

    func presentGameDetailsSheet(
        selectedGame: Binding<CloudGame?>,
        store: OpenNOWStore,
        onLaunch: @escaping (CloudGame, GameLaunchOption?) -> Void
    ) -> some View {
        modifier(GameDetailsPresentationModifier(selectedGame: selectedGame, store: store, onLaunch: onLaunch))
    }

    func launcherSelectionModalSheet(
        selectedGame: Binding<CloudGame?>,
        store: OpenNOWStore,
        onLaunch: @escaping (CloudGame, GameLaunchOption) -> Void
    ) -> some View {
        modifier(LauncherSelectionModifier(selectedGame: selectedGame, store: store, onLaunch: onLaunch))
    }
}

private struct LauncherSelectionModifier: ViewModifier {
    @Binding var selectedGame: CloudGame?
    let store: OpenNOWStore
    let onLaunch: (CloudGame, GameLaunchOption) -> Void
    @State private var selection: (game: CloudGame, option: GameLaunchOption)?

    func body(content: Content) -> some View {
        // Launch after the dismissal: a main-queue hop can still land inside UIKit's animation.
        content.sheet(item: $selectedGame, onDismiss: {
            guard let selection else { return }
            self.selection = nil
            onLaunch(selection.game, selection.option)
        }) { game in
            GameLauncherSelectionSheet(game: game) { option in
                selection = (game, option)
                selectedGame = nil
            }
            .environmentObject(store)
        }
    }
}

extension View {
    func opennowBottomSheet<Item: Identifiable, Sheet: View>(
        item: Binding<Item?>,
        heightFraction: CGFloat,
        maxHeight: CGFloat,
        onDismiss: (() -> Void)? = nil,
        @ViewBuilder content: @escaping (Item) -> Sheet
    ) -> some View {
        fullScreenCover(item: item, onDismiss: onDismiss) { value in
            OpenNOWBottomSheetHost(heightFraction: heightFraction, maxHeight: maxHeight) {
                content(value)
            }
            .presentationBackground(.clear)
        }
    }

}

private struct OpenNOWBottomSheetHost<Content: View>: View {
    @Environment(\.dismiss) private var dismiss
    let heightFraction: CGFloat
    let maxHeight: CGFloat
    let content: Content

    init(heightFraction: CGFloat, maxHeight: CGFloat, @ViewBuilder content: () -> Content) {
        self.heightFraction = heightFraction
        self.maxHeight = maxHeight
        self.content = content()
    }

    var body: some View {
        GeometryReader { proxy in
            ZStack(alignment: .bottom) {
                Color.black.opacity(0.28)
                    .ignoresSafeArea()
                    .onTapGesture { dismiss() }

                content
                    .frame(maxWidth: .infinity)
                    .frame(height: sheetFrameHeight(in: proxy))
                    .modifier(OpenNOWBottomSheetSurfaceModifier(cornerRadius: 28))
                    .shadow(color: .black.opacity(0.22), radius: 18, y: -4)
                    .ignoresSafeArea(edges: .bottom)
            }
        }
        .ignoresSafeArea()
        .background(Color.clear)
    }

    private func sheetFrameHeight(in proxy: GeometryProxy) -> CGFloat {
        min(proxy.size.height, sheetHeight(in: proxy) + proxy.safeAreaInsets.bottom)
    }

    private func sheetHeight(in proxy: GeometryProxy) -> CGFloat {
        min(maxHeight, max(360, proxy.size.height * heightFraction))
    }
}

/// The server picker's sheet: `shell` with a 1 pt seam, as desktop's queue selector dialog.
/// No material or glass effect (§1.5); the content draws over an opaque page.
private struct OpenNOWBottomSheetSurfaceModifier: ViewModifier {
    let cornerRadius: CGFloat

    @Environment(\.openNowTheme) private var theme

    func body(content: Content) -> some View {
        let shape = OpenNOWBottomSheetShape(cornerRadius: cornerRadius)
        content
            .background(theme.shell, in: shape)
            .clipShape(shape)
            .overlay(shape.stroke(theme.seam, lineWidth: 1).allowsHitTesting(false))
    }
}

private struct OpenNOWBottomSheetShape: Shape {
    let cornerRadius: CGFloat

    func path(in rect: CGRect) -> Path {
        let radius = min(cornerRadius, rect.width / 2, rect.height / 2)
        var path = Path()
        path.move(to: CGPoint(x: rect.minX, y: rect.maxY))
        path.addLine(to: CGPoint(x: rect.minX, y: rect.minY + radius))
        path.addQuadCurve(
            to: CGPoint(x: rect.minX + radius, y: rect.minY),
            control: CGPoint(x: rect.minX, y: rect.minY)
        )
        path.addLine(to: CGPoint(x: rect.maxX - radius, y: rect.minY))
        path.addQuadCurve(
            to: CGPoint(x: rect.maxX, y: rect.minY + radius),
            control: CGPoint(x: rect.maxX, y: rect.minY)
        )
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
        path.closeSubpath()
        return path
    }
}

private func storeNormalizedKey(_ store: String) -> String {
    normalizeGameStore(store)
}

func storeDisplayName(_ store: String) -> String {
    gameStoreDisplayName(store)
}

func gameResolvedStores(game: CloudGame) -> [String] {
    if let stores = game.stores, !stores.isEmpty {
        return stores
    }
    let derived = Array(Set(game.launchOptions.map(\.storefront))).sorted()
    return derived.isEmpty ? [game.platform] : derived
}

func gameCatalogSubtitle(for game: CloudGame, storeLimit: Int = 3) -> String {
    let stores = gameResolvedStores(game: game)
        .map(storeDisplayName)
        .prefix(storeLimit)
        .joined(separator: ", ")
    if !stores.isEmpty {
        return stores
    }
    return [game.genre, game.platform].filter { !$0.isEmpty }.joined(separator: " · ")
}
