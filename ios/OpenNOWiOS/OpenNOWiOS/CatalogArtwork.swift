import SwiftUI
import UIKit
import ImageIO
import CryptoKit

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
    private static let hexDigits = Array("0123456789abcdef".utf8)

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
        let hash = SHA256.hash(data: Data(url.absoluteString.utf8))
        let digest = String(decoding: hash.flatMap { byte in
            [hexDigits[Int(byte >> 4)], hexDigits[Int(byte & 0x0f)]]
        }, as: UTF8.self)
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
    static let download = OpenNOWImageLoadGate(limit: 6)
    static let decode = OpenNOWImageLoadGate(limit: 2)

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

    func withPermit<Value: Sendable>(
        _ operation: @Sendable () async throws -> Value
    ) async throws -> Value {
        try await acquire()
        defer { release() }
        try Task.checkCancellation()
        return try await operation()
    }

    private func acquire() async throws {
        try Task.checkCancellation()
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

    private func release() {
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

    init(url: URL, targetPixelSize: Int) {
        self.url = url
        self.targetPixelSize = normalizedImageTargetPixelSize(targetPixelSize)
    }
}

private struct OpenNOWLoadedImage: Sendable {
    let image: UIImage
    let data: Data
}

enum OpenNOWImageDecoder {
    static func wallpaperImage(filename: String, targetPixelSize: Int) async throws -> UIImage {
        guard let fileURL = CatalogWallpaperStorage.wallpaperURL(for: filename) else {
            throw URLError(.fileDoesNotExist)
        }
        if let cached = OpenNOWImageCache.shared.image(for: fileURL, targetPixelSize: targetPixelSize) {
            return cached
        }
        let image = try await downsampledImage(fileURL: fileURL, targetPixelSize: targetPixelSize)
        OpenNOWImageCache.shared.insert(image, for: fileURL, targetPixelSize: targetPixelSize,
                                       cost: image.cgImage.map { $0.bytesPerRow * $0.height } ?? 0)
        return image
    }

    fileprivate static func downsampledImage(data: Data, targetPixelSize: Int) async throws -> UIImage {
        try await decode(targetPixelSize: targetPixelSize) { options in
            CGImageSourceCreateWithData(data as CFData, options)
        } fallback: {
            UIImage(data: data)
        }
    }

    fileprivate static func downsampledImage(fileURL: URL, targetPixelSize: Int) async throws -> UIImage {
        try await decode(targetPixelSize: targetPixelSize) { options in
            CGImageSourceCreateWithURL(fileURL as CFURL, options)
        } fallback: {
            UIImage(contentsOfFile: fileURL.path)
        }
    }

    private static func decode(
        targetPixelSize: Int,
        source: @escaping @Sendable (CFDictionary) -> CGImageSource?,
        fallback: @escaping @Sendable () -> UIImage?
    ) async throws -> UIImage {
        try await OpenNOWImageLoadGate.decode.withPermit {
            let options = [kCGImageSourceShouldCache: false] as CFDictionary
            let thumbnail = source(options).flatMap { downsample(source: $0, targetPixelSize: targetPixelSize) }
            let fallbackImage = thumbnail == nil ? fallback() : nil
            try Task.checkCancellation()
            guard let image = thumbnail ?? fallbackImage?.preparingForDisplay() ?? fallbackImage else {
                throw URLError(.cannotDecodeContentData)
            }
            try Task.checkCancellation()
            return image
        }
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
        return UIImage(cgImage: cgImage)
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
        // Hold the permit through decoding so completed downloads cannot pile up in memory.
        try await OpenNOWImageLoadGate.download.withPermit {
            var request = URLRequest(url: url)
            request.timeoutInterval = 15
            let (data, response) = try await session.data(for: request)
            try Task.checkCancellation()
            if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                throw URLError(.badServerResponse)
            }
            let image = try await OpenNOWImageDecoder.downsampledImage(data: data, targetPixelSize: targetPixelSize)
            return OpenNOWLoadedImage(image: image, data: data)
        }
    }
}

actor OpenNOWRemoteImagePipeline {
    static let shared = OpenNOWRemoteImagePipeline()

    private struct Load {
        let id: UUID
        let task: Task<Void, Never>
        var subscribers: [UUID: CheckedContinuation<UIImage, Error>]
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
        let image: UIImage = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                subscribe(request, subscriber: subscriber, continuation: continuation)
            }
        } onCancel: {
            Task { await self.unsubscribe(request, subscriber: subscriber) }
        }
        try Task.checkCancellation()
        return image
    }

    private func subscribe(
        _ request: OpenNOWImageLoadRequest,
        subscriber: UUID,
        continuation: CheckedContinuation<UIImage, Error>
    ) {
        if inFlight[request] != nil {
            inFlight[request]?.subscribers[subscriber] = continuation
            return
        }

        let id = UUID()
        let task = Task(priority: Task.currentPriority) {
            let result: Result<UIImage, Error>
            do {
                result = .success(try await imageLoader(request))
            } catch {
                result = .failure(error)
            }
            finish(request, loadID: id, result: result)
        }
        inFlight[request] = Load(id: id, task: task, subscribers: [subscriber: continuation])
    }

    private func unsubscribe(_ request: OpenNOWImageLoadRequest, subscriber: UUID) {
        guard var load = inFlight[request],
              let continuation = load.subscribers.removeValue(forKey: subscriber) else { return }
        if load.subscribers.isEmpty {
            inFlight[request] = nil
            load.task.cancel()
        } else {
            inFlight[request] = load
        }
        continuation.resume(throwing: CancellationError())
    }

    private func finish(_ request: OpenNOWImageLoadRequest, loadID: UUID, result: Result<UIImage, Error>) {
        guard let load = inFlight[request], load.id == loadID else { return }
        inFlight[request] = nil
        for continuation in load.subscribers.values {
            continuation.resume(with: result)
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
            } catch let error as URLError where error.code == .cannotDecodeContentData {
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
            cost: loaded.image.cgImage.map { $0.bytesPerRow * $0.height } ?? loaded.data.count
        )
        Task.detached(priority: .utility) {
            await OpenNOWImageDiskCache.store(loaded.data, for: request.url)
        }
        return loaded.image
    }
}

@MainActor
private final class CachedRemoteImageLoader: ObservableObject {
    private enum State {
        case loading
        case displayed(OpenNOWImageLoadRequest, UIImage)
        case failed(OpenNOWImageLoadRequest)
    }

    @Published private var state = State.loading
    private var loadedRequest: OpenNOWImageLoadRequest?

    func image(for url: URL) -> UIImage? {
        guard case let .displayed(request, image) = state, request.url == url else { return nil }
        return image
    }

    func didFail(_ request: OpenNOWImageLoadRequest) -> Bool {
        guard case let .failed(failedRequest) = state else { return false }
        return failedRequest == request
    }

    func load(_ request: OpenNOWImageLoadRequest) async {
        if case let .displayed(displayedRequest, _) = state, displayedRequest == request { return }
        guard !Task.isCancelled else { return }
        loadedRequest = request
        if didFail(request) {
            state = .loading
        }

        if let cached = OpenNOWImageCache.shared.image(for: request.url, targetPixelSize: request.targetPixelSize) {
            state = .displayed(request, cached)
            return
        }

        do {
            let loaded = try await OpenNOWRemoteImagePipeline.shared.load(request)
            guard !Task.isCancelled, loadedRequest == request else { return }
            state = .displayed(request, loaded)
        } catch {
            guard !Task.isCancelled, loadedRequest == request, image(for: request.url) == nil else { return }
            state = .failed(request)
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
            if let image = loader.image(for: url) {
                content(Image(uiImage: image))
            } else if loader.didFail(request) {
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
