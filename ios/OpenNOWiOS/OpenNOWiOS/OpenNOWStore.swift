import AuthenticationServices
import CryptoKit
import Foundation
import ImageIO
import Network
import OSLog
import Security
import SwiftUI
import UIKit

struct UserProfile: Codable, Equatable {
    let userId: String
    var displayName: String
    var email: String?
    var membershipTier: String
}

struct LoginProvider: Codable, Equatable, Identifiable {
    var id: String { idpId }
    let idpId: String
    let code: String
    let displayName: String
    let streamingServiceUrl: String
    let priority: Int
}

struct AuthTokens: Codable, Equatable {
    let accessToken: String
    let refreshToken: String?
    let idToken: String?
    let expiresAt: TimeInterval
    let clientToken: String?
    let clientTokenExpiresAt: TimeInterval?
    var authClientId: String? = nil
}

struct DeviceLoginPrompt: Equatable, Sendable {
    let userCode: String
    let verificationURL: URL
    let expiresAt: Date
}

struct DebugLifecycleEvent: Identifiable {
    let id = UUID()
    let timestamp: Date
    let category: String
    let message: String
}

struct AuthSession: Codable, Equatable {
    let provider: LoginProvider
    let tokens: AuthTokens
    let user: UserProfile
}

struct SavedAccount: Identifiable, Codable, Equatable {
    var id: String { userId }
    let userId: String
    let displayName: String
    let email: String?
    let membershipTier: String
    let providerCode: String

    init(
        userId: String,
        displayName: String,
        email: String?,
        membershipTier: String,
        providerCode: String
    ) {
        self.userId = userId
        self.displayName = displayName
        self.email = email
        self.membershipTier = membershipTier
        self.providerCode = providerCode
    }

    init(session: AuthSession) {
        userId = session.user.userId
        displayName = session.user.displayName
        email = session.user.email
        membershipTier = session.user.membershipTier
        providerCode = session.provider.code
    }
}

struct PersistedAuthState: Codable, Equatable {
    var sessions: [AuthSession] = []
    var activeUserId: String?
    var selectedProvider: LoginProvider?

    var activeSession: AuthSession? {
        if let activeUserId,
           let session = sessions.first(where: { $0.user.userId == activeUserId }) {
            return session
        }
        return sessions.first
    }

    var savedAccounts: [SavedAccount] {
        sessions.map(SavedAccount.init(session:))
    }
}

struct CachedCatalogSnapshot: Codable, Sendable {
    let schemaVersion: Int
    let cachedAt: TimeInterval
    let vpcId: String
    let allGames: [CloudGame]
    let featuredGames: [CloudGame]
    let libraryGames: [CloudGame]
}

actor CatalogSnapshotCodec {
    func encode(_ snapshot: CachedCatalogSnapshot) -> Data? {
        guard !Task.isCancelled else { return nil }
        return try? JSONEncoder().encode(snapshot)
    }

    func decode(_ data: Data) -> CachedCatalogSnapshot? {
        guard !Task.isCancelled else { return nil }
        return try? JSONDecoder().decode(CachedCatalogSnapshot.self, from: data)
    }

    func decodeLegacyLibrary(_ data: Data) -> [CloudGame] {
        guard !Task.isCancelled else { return [] }
        return (try? JSONDecoder().decode([CloudGame].self, from: data)) ?? []
    }
}

struct CloudGame: Identifiable, Codable, Equatable, Sendable {
    let id: String
    let title: String
    let genre: String
    let platform: String
    let icon: String
    let imageUrl: String?
    var boxArtUrl: String? = nil
    var heroImageUrl: String? = nil
    var tvBannerUrl: String? = nil
    let launchAppId: String?
    fileprivate(set) var launchOptions: [GameLaunchOption]
    let uuid: String?
    let summary: String?
    let longDescription: String?
    let publisher: String?
    let developer: String?
    let releaseDate: String?
    let featureLabels: [String]?
    let tags: [String]?
    let stores: [String]?
    let playType: String?
    let membershipTierLabel: String?
    let catalogSectionId: String?
    let catalogSectionTitle: String?
    let contentRatings: [String]?
    var screenshotUrls: [String]? = nil

    var lastPlayedDate: String? {
        launchOptions.compactMap { option -> String? in
            guard let date = option.lastPlayedDate?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !date.isEmpty else { return nil }
            return date
        }.max()
    }

    var lastPlayedInstant: Date? {
        launchOptions.compactMap { option in
            option.lastPlayedDate.flatMap(Self.parseLastPlayedInstant)
        }.max()
    }

    /// The service sends some timestamps without a time zone; those are UTC.
    static func parseLastPlayedInstant(_ value: String) -> Date? {
        let raw = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard raw.count >= 19 else { return nil }
        let hasZone = raw.dropFirst(10).contains { $0 == "Z" || $0 == "z" || $0 == "+" || $0 == "-" }
        let timestamp = hasZone ? raw : raw + "Z"
        let fractional = Date.ISO8601FormatStyle(includingFractionalSeconds: true)
        return (try? fractional.parse(timestamp)) ?? (try? Date.ISO8601FormatStyle().parse(timestamp))
    }

    var ownedStorefronts: [String] {
        var seen = Set<String>()
        return launchOptions.filter(\.isOwned).compactMap { option in
            seen.insert(option.storefront.uppercased()).inserted ? option.storefront : nil
        }
    }

    var capabilityBadges: [String] {
        let labels = Set(featureLabels ?? [])
        return ["RTX 5080 Ready", "RTX", "HDR", "Reflex"].filter { labels.contains($0) }
    }

    func fillingMissingMetadata(from fallback: CloudGame?, preservingLibraryStatus: Bool = true) -> CloudGame {
        guard let fallback else { return self }
        let mergedScreenshots = Self.mergingArtworkURLs(screenshotUrls, fallback.screenshotUrls)
        return CloudGame(
            id: id,
            title: title,
            genre: genre,
            platform: platform,
            icon: icon,
            imageUrl: imageUrl ?? fallback.imageUrl,
            boxArtUrl: boxArtUrl ?? fallback.boxArtUrl,
            heroImageUrl: heroImageUrl ?? fallback.heroImageUrl,
            tvBannerUrl: tvBannerUrl ?? fallback.tvBannerUrl,
            launchAppId: launchAppId,
            launchOptions: launchOptions.map { option in
                guard let previous = fallback.launchOptions.first(where: { $0.id == option.id }) else { return option }
                var merged = option
                if preservingLibraryStatus {
                    merged.libraryStatus = option.libraryStatus ?? previous.libraryStatus
                }
                merged.lastPlayedDate = option.lastPlayedDate ?? previous.lastPlayedDate
                merged.storeURL = option.storeURL ?? previous.storeURL
                return merged
            },
            uuid: uuid,
            summary: summary ?? fallback.summary,
            longDescription: longDescription ?? fallback.longDescription,
            publisher: publisher ?? fallback.publisher,
            developer: developer ?? fallback.developer,
            releaseDate: releaseDate ?? fallback.releaseDate,
            featureLabels: Array(Set((featureLabels ?? fallback.featureLabels ?? [])
                + (fallback.featureLabels ?? []).filter { $0 == "RTX 5080 Ready" })).sorted(),
            tags: tags ?? fallback.tags,
            stores: stores,
            playType: playType,
            membershipTierLabel: membershipTierLabel,
            catalogSectionId: catalogSectionId ?? fallback.catalogSectionId,
            catalogSectionTitle: catalogSectionTitle ?? fallback.catalogSectionTitle,
            contentRatings: GFNContentRatingParser.merging(contentRatings, fallback.contentRatings),
            screenshotUrls: mergedScreenshots
        )
    }

    var catalogArtworkUrl: String? {
        for candidate in [boxArtUrl, imageUrl] {
            guard let candidate = candidate?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !candidate.isEmpty else {
                continue
            }
            if candidate.localizedCaseInsensitiveContains("img.nvidiagrid.net"),
               !candidate.localizedCaseInsensitiveContains("GAME_BOX_ART") {
                continue
            }
            return candidate
        }
        return nil
    }

    var detailsArtworkUrl: String? {
        screenshotUrls?.first ?? heroImageUrl ?? tvBannerUrl ?? imageUrl ?? boxArtUrl
    }

    var queueArtworkUrl: String? {
        tvBannerUrl ?? heroImageUrl ?? imageUrl ?? boxArtUrl
    }

    private static func mergingArtworkURLs(_ primary: [String]?, _ fallback: [String]?) -> [String]? {
        var seen = Set<String>()
        let merged = ((primary ?? []) + (fallback ?? [])).compactMap { raw -> String? in
            let value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !value.isEmpty, seen.insert(value).inserted else { return nil }
            return value
        }
        return merged.isEmpty ? nil : merged
    }
}

func gameMatchesCatalogSearch(_ game: CloudGame, query: String) -> Bool {
    let terms = query
        .split(whereSeparator: { $0.isWhitespace })
        .map(String.init)
    return gameMatchesCatalogSearch(game, terms: terms)
}

private func gameMatchesCatalogSearch(_ game: CloudGame, terms: [String]) -> Bool {
    guard !terms.isEmpty else { return true }
    let searchableText = ([
        game.title,
        game.genre,
        game.platform,
        game.summary,
        game.longDescription,
        game.publisher,
        game.developer
    ].compactMap { $0 }
        + (game.featureLabels ?? [])
        + (game.tags ?? [])
        + (game.stores ?? [])
        + game.launchOptions.map(\.storefront))
        .joined(separator: " ")
    return terms.allSatisfy { searchableText.localizedCaseInsensitiveContains($0) }
}

enum CatalogGameSort: String, CaseIterable {
    case popular, title, lastPlayed
}

@MainActor
final class CatalogPresentation {
    private let allGames: [CloudGame]
    private let libraryGames: [CloudGame]
    private let importedGames: [CloudGame]
    private var gridCache: (query: String, remoteResults: [CloudGame], stores: Set<String>,
                            genres: Set<String>, sort: CatalogGameSort, games: [CloudGame])?

    init(allGames: [CloudGame], libraryGames: [CloudGame], importedGames: [CloudGame]) {
        self.allGames = allGames
        self.libraryGames = libraryGames
        self.importedGames = importedGames
    }

    private(set) lazy var catalogGames: [CloudGame] = {
        var seen = Set<String>()
        return (allGames + importedGames).filter { seen.insert(catalogStableGameKey($0)).inserted }
    }()

    private(set) lazy var visibleLibraryGames = LibraryGameCollection.games(
        synced: libraryGames, catalog: [], imported: importedGames
    )

    private(set) lazy var favoriteGamesByID = Dictionary(
        (allGames + libraryGames + importedGames).map { ($0.id, $0) },
        uniquingKeysWith: { _, last in last }
    )

    private(set) lazy var homeFavoriteGamesByID = Dictionary(
        (allGames + libraryGames).map { ($0.id, $0) },
        uniquingKeysWith: { first, _ in first }
    )

    private(set) lazy var recentGames: [CloudGame] = {
        let datedGames = (libraryGames + allGames)
            .enumerated().compactMap { index, game -> (index: Int, game: CloudGame, date: String)? in
                guard let date = game.lastPlayedDate else { return nil }
                return (index, game, date)
            }
        let sortedGames = datedGames.sorted { left, right in
            left.date == right.date ? left.index < right.index : left.date > right.date
        }
        var seen = Set<String>()
        return sortedGames.compactMap { entry in
            seen.insert(catalogStableGameKey(entry.game)).inserted ? entry.game : nil
        }
    }()

    private(set) lazy var storeFilters = Array(Set(allGames.flatMap {
        $0.launchOptions.map { $0.storefront.uppercased() }
    })).filter { !$0.isEmpty && $0 != "AUTO" }.sorted()

    private(set) lazy var genreFilters = Array(Set(allGames.map(\.genre)))
        .filter { !$0.isEmpty && $0 != "Cloud Game" }.sorted()

    func matchingGames(query: String, remoteResults: [CloudGame]) -> [CloudGame] {
        let terms = query.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard !terms.isEmpty else { return catalogGames }
        let local = catalogGames.filter { gameMatchesCatalogSearch($0, terms: terms) }
        guard !remoteResults.isEmpty else { return local }
        var seen = Set(local.map(catalogStableGameKey))
        return local + remoteResults.filter { seen.insert(catalogStableGameKey($0)).inserted }
    }

    func gridGames(query: String, remoteResults: [CloudGame], stores: Set<String>,
                   genres: Set<String>, sort: CatalogGameSort) -> [CloudGame] {
        let query = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if let cached = gridCache, cached.query == query, cached.remoteResults == remoteResults,
           cached.stores == stores, cached.genres == genres, cached.sort == sort {
            return cached.games
        }
        let source = query.isEmpty ? allGames : matchingGames(query: query, remoteResults: remoteResults)
        var games = source.filter { game in
            (stores.isEmpty || game.launchOptions.contains { stores.contains($0.storefront.uppercased()) })
                && (genres.isEmpty || genres.contains(game.genre))
        }
        switch sort {
        case .popular:
            break
        case .title:
            games.sort { $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending }
        case .lastPlayed:
            var datedGames: [(index: Int, game: CloudGame, date: String)] = games.enumerated().map {
                (index: $0.offset, game: $0.element, date: $0.element.lastPlayedDate ?? "")
            }
            datedGames.sort { left, right in
                left.date == right.date ? left.index < right.index : left.date > right.date
            }
            games = datedGames.map(\.game)
        }
        gridCache = (query, remoteResults, stores, genres, sort, games)
        return games
    }
}

struct GFNGameImportReference: Equatable {
    var catalogID: String?
    var launchID: String?
    var title: String?
    var store: String?
    var search: String?

    static func parse(_ raw: String) throws -> Self {
        let value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else { throw invalid("Enter a game name, GeForce NOW link, or GeForce NOW app ID.") }
        if UUID(uuidString: value) != nil { return Self(catalogID: value) }
        if value.allSatisfy(\.isNumber), let number = Int(value), number > 0 {
            return Self(launchID: value)
        }
        guard value.contains("://") else { return Self(search: value) }
        guard let url = URL(string: value), let scheme = url.scheme?.lowercased(),
              scheme == "opennowios" || scheme == "opennow"
                || (scheme == "https" && url.host?.lowercased() == "play.geforcenow.com") else {
            throw invalid("Use a GeForce NOW game link or app ID. Steam store IDs are different.")
        }
        var query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let fragment = url.fragment ?? ""
        if let fragmentURL = URLComponents(string: "https://play.geforcenow.com/" + fragment.trimmingCharacters(in: CharacterSet(charactersIn: "/"))) {
            query += fragmentURL.queryItems ?? []
        }
        func item(_ keys: [String]) -> String? {
            query.first { keys.contains($0.name.lowercased()) }?.value
        }
        let ids = query.filter { ["gameid", "game-id", "appid", "app-id", "id"].contains($0.name.lowercased()) }.map(\.value)
            + url.pathComponents.map(Optional.some) + fragment.components(separatedBy: CharacterSet(charactersIn: "/?&=")).map(Optional.some)
        let catalogID = ids.compactMap { $0 }.first { UUID(uuidString: $0) != nil }
        let launchID = item(["appid", "app-id", "launchoptionid", "gameid", "game-id", "id"])
            ?? (scheme.hasPrefix("opennow") ? url.pathComponents.last : nil)
        let numeric = launchID.flatMap { Int($0).map { $0 > 0 } == true ? $0 : nil }
        guard catalogID != nil || numeric != nil else {
            throw invalid("This link does not contain a GeForce NOW game ID.")
        }
        return Self(catalogID: catalogID, launchID: numeric,
                    title: item(["title", "name"]), store: item(["store", "launcher"]))
    }

    static func shareURL(game: CloudGame, option: GameLaunchOption?) -> URL? {
        guard let appID = option?.appId ?? game.launchAppId else { return nil }
        var url = URLComponents()
        url.scheme = "opennowios"
        url.host = "add"
        url.queryItems = [URLQueryItem(name: "appid", value: appID),
                          URLQueryItem(name: "title", value: game.title),
                          URLQueryItem(name: "store", value: option?.storefront ?? game.platform)]
        if let uuid = game.uuid { url.queryItems?.append(URLQueryItem(name: "gameid", value: uuid)) }
        return url.url
    }

    private static func invalid(_ message: String) -> NSError {
        NSError(domain: "OpenNOW.GameImport", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
    }
}

enum GFNCatalogFeatureParser {
    static func readyAppIDs(panels: [[String: Any]]) -> Set<String> {
        Set(panels.flatMap { $0["sections"] as? [[String: Any]] ?? [] }
            .filter { section in
                let title = (section["title"] as? String) ?? (section["name"] as? String) ?? ""
                return title.contains("5080") && title.localizedCaseInsensitiveContains("Ready")
            }.flatMap { $0["items"] as? [[String: Any]] ?? [] }
            .compactMap { ($0["app"] as? [String: Any])?["id"] as? String })
    }

    static func labels(variant: [String: Any]) -> [String] {
        let flags = (variant["gfn"] as? [String: Any])?["features"] as? [[String: Any]] ?? []
        var labels = Set<String>()
        for flag in flags {
            let key = (flag["key"] as? String ?? "").uppercased()
            let enabled = (flag["value"] as? Bool) == true
                || (flag["value"] as? String)?.lowercased() == "true"
            switch key {
            case "RTX_ENABLED": if enabled { labels.insert("RTX") }
            case "HDR_ENABLED": if enabled { labels.insert("HDR") }
            case "SUPPORTED_HDR_VERSION":
                if let values = flag["values"] as? [String], values.contains(where: { !$0.isEmpty }) {
                    labels.insert("HDR")
                }
            case "REFLEX_ENABLED": if enabled { labels.insert("Reflex") }
            default: break
            }
        }
        return ["RTX", "HDR", "Reflex"].filter { labels.contains($0) }
    }

    static func labels(app: [String: Any]) -> [String] {
        let variants = app["variants"] as? [[String: Any]] ?? []
        return Array(Set(variants.flatMap { labels(variant: $0) })).sorted()
    }
}

enum GFNCatalogLabelParser {
    static func labels(from value: Any?) -> [String]? {
        let rawLabels: [String]
        if let list = value as? [String] {
            rawLabels = list
        } else if let list = value as? [[String: Any]] {
            rawLabels = list.compactMap { item in
                ["name", "label", "title", "displayName"]
                    .compactMap { normalizedString(item[$0]) }
                    .first
            }
        } else {
            return nil
        }

        var seen = Set<String>()
        let cleaned = rawLabels.compactMap(normalizedString).filter { seen.insert($0).inserted }
        return cleaned.isEmpty ? nil : cleaned
    }

    private static func normalizedString(_ value: Any?) -> String? {
        guard let value = value as? String else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }
}

enum GFNContentRatingParser {
    static func merging(_ primary: [String]?, _ fallback: [String]?) -> [String]? {
        var seen = Set<String>()
        let merged = (primary ?? []) + (fallback ?? [])
        let unique = merged.filter { seen.insert($0).inserted }
        return unique.isEmpty ? nil : unique
    }

    static func ageBadge(from labels: [String]?) -> String? {
        let ages = (labels ?? []).compactMap(ageValue(from:))
        guard let highest = ages.max() else { return nil }
        return "\(highest)+"
    }

    private static func ageValue(from label: String) -> Int? {
        let normalized = label
            .uppercased()
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty else { return nil }

        if normalized.contains("ESRB") || normalized.contains("EVERYONE") ||
            normalized.contains("TEEN") || normalized.contains("MATURE") {
            if normalized.contains("MATURE") || normalized.contains("AO") { return 18 }
            if normalized.contains("TEEN") || normalized.range(of: #"\bT\b"#, options: .regularExpression) != nil { return 12 }
            if normalized.contains("E10") || normalized.contains("EVERYONE 10") { return 10 }
            if normalized.range(of: #"\bE\b"#, options: .regularExpression) != nil || normalized.contains("EVERYONE") { return 4 }
        }

        guard let range = normalized.range(of: #"\b([0-9]{1,2})\+?\b"#, options: .regularExpression) else {
            return nil
        }
        return Int(normalized[range].trimmingCharacters(in: CharacterSet(charactersIn: "+")))
    }

    static func labels(from value: Any?) -> [String]? {
        let entries: [Any]
        if let values = value as? [Any] {
            entries = values
        } else if let value {
            entries = [value]
        } else {
            return nil
        }

        var labels: [String] = []
        for entry in entries {
            if let text = normalizedString(entry) {
                labels.append(text)
                continue
            }
            guard let object = entry as? [String: Any] else { continue }

            let type = normalizedString(object["type"])
            let category = normalizedString(object["categoryKey"])
            let currentRating = [type, category].compactMap { $0 }.joined(separator: " ")
            if !currentRating.isEmpty {
                labels.append(currentRating)
            } else if let legacyLabel = ["name", "label", "title", "displayName"]
                .compactMap({ normalizedString(object[$0]) })
                .first {
                labels.append(legacyLabel)
            }

            for key in ["contentDescriptorKeys", "interactiveElementKeys"] {
                labels.append(contentsOf: (object[key] as? [String] ?? []).compactMap(humanizedKey))
            }
        }

        var seen = Set<String>()
        let unique = labels.filter { seen.insert($0).inserted }
        return unique.isEmpty ? nil : unique
    }

    private static func normalizedString(_ value: Any?) -> String? {
        guard let value = value as? String else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private static func humanizedKey(_ value: String) -> String? {
        normalizedString(value)?
            .lowercased()
            .split(separator: "_")
            .map { $0.prefix(1).uppercased() + $0.dropFirst() }
            .joined(separator: " ")
    }
}

struct StreamRegion: Identifiable, Codable, Equatable {
    var id: String { url }
    let name: String
    let url: String

    /// The preferred region's name as the chrome shows it (`AppChrome.qml:53`): "Automatic
    /// region" when none is chosen, the region's name when it is in the list, and "Saved region"
    /// for a saved one the list does not (yet) hold. Never a ping; iOS measures none for regions.
    static func displayName(preferred: String, in regions: [StreamRegion]) -> String {
        let saved = preferred.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !saved.isEmpty else { return "Automatic region" }
        return regions.first { $0.url == saved }?.name ?? "Saved region"
    }
}

struct GameLaunchOption: Identifiable, Codable, Equatable, Sendable {
    var id: String { "\(storefront)-\(appId)" }
    let storefront: String
    let appId: String
    let supportedControls: [String]?
    var featureLabels: [String]? = nil
    var libraryStatus: String? = nil
    var lastPlayedDate: String? = nil
    var storeURL: String? = nil

    var isOwned: Bool {
        ["MANUAL", "PLATFORM_SYNC", "IN_LIBRARY"].contains(libraryStatus?.uppercased() ?? "")
    }

    var externalStoreURL: URL? {
        guard let raw = storeURL?.trimmingCharacters(in: .whitespacesAndNewlines),
              let url = URL(string: raw), url.scheme?.lowercased() == "https",
              let host = url.host, !host.isEmpty else { return nil }
        return url
    }
}

enum GameLaunchChoice: Equatable {
    case chooseLauncher
    case launch(GameLaunchOption?)
}

struct SessionTelemetry: Codable, Equatable {
    var pingMs: Int
    var fps: Int
    var packetLossPercent: Double
    var bitrateMbps: Double
}

struct IceServerConfig: Codable, Equatable {
    let urls: [String]
    let username: String?
    let credential: String?
}

struct ActiveSession: Identifiable, Codable, Equatable {
    let id: String
    let game: CloudGame
    let startedAt: Date
    var status: Int
    var queuePosition: Int?
    var seatSetupStep: Int?
    var serverIp: String?
    var mediaIp: String?
    var mediaPort: Int
    var signalingServer: String?
    var signalingUrl: String?
    var iceServers: [IceServerConfig]
    let zone: String
    let streamingBaseUrl: String
    var sessionControlBaseUrl: String? = nil
    let clientId: String
    let deviceId: String
    var adState: SessionAdState?
    var gpuType: String? = nil
    var negotiatedStreamProfile: NegotiatedStreamProfile? = nil
    var requestedStreamingFeatures: StreamingFeatures? = nil
    var finalizedStreamingFeatures: StreamingFeatures? = nil
    /// Whether this session was requested with `appLaunchMode: touchFriendly`.
    /// This records the request, not host acknowledgment of a working digitizer.
    ///
    /// The host provisions its input devices when the session is created and never revisits them,
    /// so this cannot be recomputed later from the current settings — flipping the touch setting
    /// mid-session would otherwise produce a stream that sends well-formed touch packets into a
    /// session with nowhere to put them, with nothing on screen to explain the silence.
    ///
    /// `nil` means "created before this was recorded, or by something other than a launch or claim
    /// we performed"; those sessions keep the old behaviour of trusting the setting.
    var touchProvisioned: Bool? = nil
    var nativeRtspsEndpoints: [String]? = nil
    var nativeTransportRequired: Bool? = nil
    var allocatedAppId: String? = nil
}

struct RemoteSessionCandidate: Identifiable, Codable, Equatable {
    let id: String
    let appId: String?
    let status: Int
    let serverIp: String?
    let streamSettingsSignature: String?
    let resolution: String?
    let fps: Int?
    var colorQuality: StreamColorQuality? = nil
    var hdrEnabled: Bool? = nil
    var sessionControlBaseUrl: String? = nil

    func matchesStreamSettings(_ settings: AppSettings, profile: StreamVideoProfile) -> Bool {
        // Bitrate and codec are negotiated again on every connect, so they do not make a seat a
        // different allocation; everything else in the signature does.
        guard let remoteSignature = streamSettingsSignature?.trimmingCharacters(in: .whitespacesAndNewlines),
              StreamSettingsResolver.allocationSignature(remoteSignature)
                == StreamSettingsResolver.allocationSignature(
                    StreamSettingsResolver.sessionSignature(for: settings, profile: profile)) else { return false }
        if status != 1 || resolution != nil {
            guard resolution?.trimmingCharacters(in: .whitespacesAndNewlines)
                    == "\(profile.width)x\(profile.height)" else { return false }
        }
        if status != 1 || fps != nil {
            guard fps == profile.fps else { return false }
        }
        return StreamSettingsResolver.remoteColorMatches(color: colorQuality, hdr: hdrEnabled, settings: settings)
    }
}

struct CloudMatchSessionLimitError: LocalizedError {
    let sessions: [RemoteSessionCandidate]
    let code: String?

    var errorDescription: String? { "Another cloud session is already running or queued." }

    static func isSessionLimit(_ payload: [String: Any]) -> Bool {
        let status = payload["requestStatus"] as? [String: Any] ?? payload
        let description = status["statusDescription"] as? String ?? ""
        return SessionConnectionPolicy.integer(status["statusCode"]) == 11
            || SessionConnectionPolicy.integer(status["unifiedErrorCode"]) == 0x4AF1_201A
            || description.uppercased().hasPrefix("SESSION_LIMIT_EXCEEDED_STATUS")
    }

    static func code(in payload: [String: Any]) -> String? {
        let status = payload["requestStatus"] as? [String: Any] ?? payload
        if let value = SessionConnectionPolicy.integer(status["unifiedErrorCode"]),
           let code = UInt32(exactly: value), code != 0 {
            return String(format: "%08X", code)
        }
        return SessionConnectionPolicy.integer(status["statusCode"]).map(String.init)
    }
}

struct StorageAddon: Codable, Equatable {
    let type: String
    let sizeGb: Double?
    let usedGb: Double?
    let regionName: String?
    let regionCode: String?
    let status: String?
    let subType: String?
    let autoPayEnabled: Bool?

    var usageFraction: Double? {
        guard let sizeGb, let usedGb, sizeGb > 0 else { return nil }
        return min(max(usedGb / sizeGb, 0), 1)
    }
}

struct SubscriptionSnapshot: Codable, Equatable {
    let membershipTier: String
    let subscriptionType: String?
    let subscriptionSubType: String?
    let isGamePlayAllowed: Bool
    let isUnlimited: Bool
    let remainingHours: Double
    let totalHours: Double
    let storageAddon: StorageAddon?
    var dlssOverrideEntitlements: DLSSOverrideEntitlements? = nil
}

struct AccountConnector: Identifiable, Codable, Equatable {
    var id: String { store }
    let store: String
    let label: String
    let supported: Bool
    let required: Bool
    let userDisplayName: String?
    let userIdentifier: String?
    let expiresInSeconds: Int?
    let syncedGameCount: Int?
    let syncState: String?
    let syncDate: String?
    var librarySyncSupported: Bool? = nil
    var hasLinkedStoreEntry: Bool? = nil

    var canSyncLibrary: Bool {
        isLinked && (librarySyncSupported ?? (normalizeGameStore(store) == "STEAM"))
    }

    var isLinked: Bool {
        hasLinkedStoreEntry == true ||
            userDisplayName?.isEmpty == false ||
            userIdentifier?.isEmpty == false ||
            expiresInSeconds != nil ||
            syncedGameCount != nil ||
            syncState?.isEmpty == false ||
            syncDate?.isEmpty == false
    }

    func librarySyncFinished(since previous: AccountConnector) -> Bool {
        guard syncState == "SYNC_SUCCESS", let syncDate,
              let latest = Self.parseSyncDate(syncDate) else { return false }
        guard let old = previous.syncDate.flatMap(Self.parseSyncDate) else { return true }
        return latest > old
    }

    private static func parseSyncDate(_ value: String) -> Date? {
        (try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(value))
            ?? (try? Date.ISO8601FormatStyle().parse(value))
    }
}

struct AccountLibrarySyncFeedback {
    let message: String
    var failed = false
}

/// Carries what a fresh library says the player owns over to the catalog's copies of those games.
enum LibrarySyncOwnership {
    /// `syncedStore` is a store whose sync just completed: platform ownership it no longer
    /// reports is gone. Without it ownership is only ever added.
    static func applying(from library: [CloudGame], to catalog: [CloudGame],
                         syncedStore: String? = nil) -> [CloudGame] {
        let store = syncedStore.map(normalizeGameStore)
        var ownedVariantsByGame: [String: [String: String]] = [:]
        for game in library {
            let key = catalogStableGameKey(game)
            for option in game.launchOptions where option.isOwned {
                guard let status = option.libraryStatus else { continue }
                ownedVariantsByGame[key, default: [:]][option.id.uppercased()] = status
            }
        }
        return catalog.map { game in
            let ownedVariants = ownedVariantsByGame[catalogStableGameKey(game)]
            guard ownedVariants != nil || store != nil else { return game }
            var result = game
            result.launchOptions = game.launchOptions.map { option in
                let platformSynced = option.libraryStatus?.uppercased() == "PLATFORM_SYNC"
                if let store {
                    guard normalizeGameStore(option.storefront) == store else { return option }
                    // A completed store sync can drop platform ownership. Manual additions remain.
                    guard platformSynced || !option.isOwned else { return option }
                } else if option.isOwned {
                    return option
                }
                var updated = option
                if let status = ownedVariants?[option.id.uppercased()] {
                    updated.libraryStatus = status
                } else if platformSynced, store != nil {
                    updated.libraryStatus = "NOT_OWNED"
                }
                return updated
            }
            return result
        }
    }

    /// The library and catalog after a sync, with each library game listing the catalog's variants.
    static func afterSync(library: [CloudGame], catalog: [CloudGame], syncedStore: String?)
        -> (library: [CloudGame], catalog: [CloudGame]) {
        var updatedCatalog = applying(from: library, to: catalog, syncedStore: syncedStore)
        var games = library
        if let store = syncedStore.map(normalizeGameStore) {
            let variantsByGame = Dictionary(updatedCatalog.map { (catalogStableGameKey($0), $0.launchOptions) },
                                            uniquingKeysWith: { first, _ in first })
            games = library.map { game in
                guard let variants = variantsByGame[catalogStableGameKey(game)] else { return game }
                let byID = Dictionary(variants.map { ($0.id.uppercased(), $0) }, uniquingKeysWith: { first, _ in first })
                var unmatched = Set(byID.keys)
                var result = game
                result.launchOptions = game.launchOptions.map { option in
                    let id = option.id.uppercased()
                    unmatched.remove(id)
                    guard let variant = byID[id],
                          variant.isOwned || normalizeGameStore(option.storefront) == store else { return option }
                    var merged = option
                    merged.libraryStatus = variant.libraryStatus
                    return merged
                } + variants.filter { unmatched.contains($0.id.uppercased()) }
                return result
            }
        }
        // A purchase the catalog has not listed yet still shows up.
        var seen = Set(updatedCatalog.map(catalogStableGameKey))
        updatedCatalog += games.filter { game in
            game.launchOptions.contains(where: \.isOwned) && seen.insert(catalogStableGameKey(game)).inserted
        }
        return (LibraryGameCollection.games(synced: games, catalog: updatedCatalog, imported: []), updatedCatalog)
    }
}

enum StreamColorQuality: String, Codable, CaseIterable, Identifiable {
    case eightBit420 = "8bit_420"
    case eightBit444 = "8bit_444"
    case tenBit420 = "10bit_420"
    case tenBit444 = "10bit_444"

    var id: String { rawValue }

    var label: String {
        switch self {
        case .eightBit420: return "8-bit 4:2:0"
        case .eightBit444: return "8-bit 4:4:4"
        case .tenBit420: return "10-bit 4:2:0"
        case .tenBit444: return "10-bit 4:4:4"
        }
    }

    var bitDepth: Int {
        switch self {
        case .tenBit420, .tenBit444: return 10
        case .eightBit420, .eightBit444: return 0
        }
    }

    var chromaFormat: Int {
        switch self {
        case .eightBit444, .tenBit444: return 2
        case .eightBit420, .tenBit420: return 0
        }
    }
}

enum StreamPreset: String, Codable, CaseIterable, Identifiable {
    case recommended
    case lowDataSaver = "low_data_saver"
    case medium
    case high
    case custom

    var id: String { rawValue }

    var label: String {
        switch self {
        case .recommended: return "Recommended"
        case .lowDataSaver: return "Low Data Saver"
        case .medium: return "Medium"
        case .high: return "High"
        case .custom: return "Custom"
        }
    }

    var detail: String {
        switch self {
        case .recommended: return "Tuned to this device and connection"
        case .lowDataSaver: return "720p · 30 fps · 12 Mb/s"
        case .medium: return "1080p · 60 fps · 35 Mb/s"
        case .high: return "Highest your plan allows"
        case .custom: return "Your own settings below"
        }
    }
}

enum AppLaunchPage: String, Codable, CaseIterable, Identifiable {
    case store
    case library

    var id: String { rawValue }
    var label: String { self == .store ? "Home" : "Library" }
}

enum StreamStatsStyle: String, Codable, CaseIterable, Identifiable {
    case compact
    case detailed

    var id: String { rawValue }
    var label: String { self == .compact ? "Compact" : "Detailed" }
}

enum StreamStatsPosition: String, Codable, CaseIterable, Identifiable {
    case left
    case center
    case right

    var id: String { rawValue }

    var label: String {
        switch self {
        case .left: return "Left"
        case .center: return "Center"
        case .right: return "Right"
        }
    }

    var alignment: Alignment {
        switch self {
        case .left: return .topLeading
        case .center: return .top
        case .right: return .topTrailing
        }
    }
}

struct StreamingFeatures: Codable, Equatable {
    var reflex: Bool?
    var bitDepth: Int?
    var chromaFormat: Int?
    var enabledL4S: Bool?
    var trueHdr: Bool?
}

struct NegotiatedStreamProfile: Codable, Equatable {
    var resolution: String?
    var fps: Int?
    var codec: String?
    var colorQuality: StreamColorQuality?
    var enableL4S: Bool?
    var enableReflex: Bool?
}

struct SessionAdMediaFile: Codable, Equatable {
    let mediaFileUrl: String?
    let encodingProfile: String?
}

struct SessionOpportunityInfo: Codable, Equatable {
    let state: String?
    let queuePaused: Bool?
    let gracePeriodSeconds: Int?
    let message: String?
    let title: String?
    let description: String?
}

struct SessionAdInfo: Codable, Equatable, Identifiable {
    let adId: String
    let state: Int?
    let adState: Int?
    let adUrl: String?
    let mediaUrl: String?
    let adMediaFiles: [SessionAdMediaFile]
    let clickThroughUrl: String?
    let adLengthInSeconds: Double?
    let durationMs: Int?
    let title: String?
    let description: String?

    var id: String { adId }
}

struct SessionAdState: Codable, Equatable {
    let isAdsRequired: Bool
    let sessionAdsRequired: Bool?
    let isQueuePaused: Bool?
    let gracePeriodSeconds: Int?
    let message: String?
    let sessionAds: [SessionAdInfo]
    let ads: [SessionAdInfo]
    let opportunity: SessionOpportunityInfo?
    let serverSentEmptyAds: Bool?
}

func isSessionAdsRequired(_ adState: SessionAdState?) -> Bool {
    adState?.sessionAdsRequired ?? (adState?.isAdsRequired == true)
}

func sessionAdItems(_ adState: SessionAdState?) -> [SessionAdInfo] {
    if let sessionAds = adState?.sessionAds, !sessionAds.isEmpty {
        return sessionAds
    }
    return adState?.ads ?? []
}

func shouldWaitForQueueAdPlayback(_ adState: SessionAdState?) -> Bool {
    isSessionAdsRequired(adState) && !sessionAdItems(adState).isEmpty
}

func mergeQueueAdState(
    previous: SessionAdState?,
    next: SessionAdState?,
    preserveMissingAdState: Bool = true
) -> SessionAdState? {
    guard let next else {
        return preserveMissingAdState ? previous : nil
    }

    let shouldRestorePreviousAds =
        preserveMissingAdState &&
        isSessionAdsRequired(next) &&
        (next.serverSentEmptyAds ?? false) &&
        sessionAdItems(next).isEmpty &&
        !sessionAdItems(previous).isEmpty

    guard shouldRestorePreviousAds else {
        return next
    }

    let restored = sessionAdItems(previous)
    return SessionAdState(
        isAdsRequired: next.isAdsRequired,
        sessionAdsRequired: next.sessionAdsRequired,
        isQueuePaused: next.isQueuePaused,
        gracePeriodSeconds: next.gracePeriodSeconds,
        message: next.message,
        sessionAds: restored,
        ads: previous?.ads.isEmpty == false ? (previous?.ads ?? restored) : restored,
        opportunity: next.opportunity,
        serverSentEmptyAds: next.serverSentEmptyAds
    )
}

func mergeQueueSessionState(
    previous: ActiveSession,
    next: ActiveSession,
    preserveMissingAdState: Bool = true
) -> ActiveSession {
    guard previous.id == next.id else { return next }
    var merged = next
    merged.sessionControlBaseUrl = next.sessionControlBaseUrl ?? previous.sessionControlBaseUrl
    guard next.status != 2 && next.status != 3 else { return merged }
    merged.adState = mergeQueueAdState(
        previous: previous.adState,
        next: next.adState,
        preserveMissingAdState: preserveMissingAdState
    )
    if merged.mediaIp == nil {
        merged.mediaIp = previous.mediaIp
    }
    if merged.mediaPort <= 0 {
        merged.mediaPort = previous.mediaPort
    }
    return merged
}

func removeSessionAdItem(_ adState: SessionAdState?, adId: String) -> SessionAdState? {
    guard let adState else { return nil }
    return SessionAdState(
        isAdsRequired: adState.isAdsRequired,
        sessionAdsRequired: adState.sessionAdsRequired,
        isQueuePaused: adState.isQueuePaused,
        gracePeriodSeconds: adState.gracePeriodSeconds,
        message: adState.message,
        sessionAds: adState.sessionAds.filter { $0.adId != adId },
        ads: adState.ads.filter { $0.adId != adId },
        opportunity: adState.opportunity,
        serverSentEmptyAds: false
    )
}

/// Somewhere in Settings that another screen can ask to open.
enum SettingsRouteTarget: String, Equatable {
    case account
    case general
    case stream
    case input
    case interface
    /// Account › Session History.
    case sessionHistory
}

/// A launch the user asked for, held so it can be replayed after a confirmation.
struct PendingLaunchRequest: Equatable {
    let game: CloudGame
    let zoneUrl: String?
    let launchOption: GameLaunchOption?
}

struct PendingLaunchInputChoice: Identifiable, Sendable {
    let id: UUID
    let gameTitle: String
    let modes: [LaunchInputMode]
}

/// A launch that would end a session already running on another game.
struct LaunchConflict: Identifiable, Equatable {
    let runningGame: CloudGame
    let request: PendingLaunchRequest

    var id: String { "\(runningGame.id)->\(request.game.id)" }

    var title: String { "End your \(runningGame.title) session?" }

    var message: String {
        "\(request.game.title) needs the rig that \(runningGame.title) is using. "
            + "Any unsaved progress in \(runningGame.title) will be lost."
    }

    /// Pure so the rule can be tested without standing up a store.
    ///
    /// Statuses 1–3 are queued, setting up and ready — all of them hold a rig. Anything else has
    /// already released it, and re-confirming would be a dialog with nothing behind it. Relaunching
    /// the *same* game is not a conflict: the launch path claims the existing session instead.
    static func between(active: ActiveSession?, request: PendingLaunchRequest) -> LaunchConflict? {
        guard let active, (1...3).contains(active.status) else { return nil }
        guard active.game.id != request.game.id else { return nil }
        return LaunchConflict(runningGame: active.game, request: request)
    }
}

private let appSettingsSessionReportDefaultVersion = 1

/// A game's own stream settings, kept in `AppSettings.gameStreamOverrides` by
/// `catalogStableGameKey`. A field left nil follows the global stream settings. Aspect ratio and
/// resolution are one choice, set and cleared together, because a resolution is only valid for
/// its aspect ratio. Everything else (codec, colour, HDR, region, presets) stays global.
struct GameStreamOverride: Codable, Equatable {
    var aspectRatio: String?
    var resolution: String?
    var fps: Int?
    /// 0 is Auto, which sizes the bitrate from the global Quality.
    var maxBitrateMbps: Int?

    /// Games that can have their own settings at once; a new one past this is not saved.
    static let maxGames = 500
    var isEmpty: Bool { aspectRatio == nil && resolution == nil && fps == nil && maxBitrateMbps == nil }

    /// Only values the global settings could hold, normalized as the global settings are. A half
    /// resolution choice (aspect without resolution, or the reverse) is dropped whole.
    func sanitized() -> GameStreamOverride {
        var result = GameStreamOverride()
        if let aspectRatio, let resolution, StreamSettingsResolver.aspectRatioOptions.contains(aspectRatio) {
            result.aspectRatio = aspectRatio
            result.resolution = StreamSettingsResolver.normalizedResolution(resolution, aspectRatio: aspectRatio)
        }
        if let fps, SettingsStreamQualityOptions.allFrameRates.contains(fps) { result.fps = fps }
        if let maxBitrateMbps, maxBitrateMbps >= 0 {
            result.maxBitrateMbps = StreamSettingsResolver.normalizedBitratePreset(maxBitrateMbps)
        }
        return result
    }

    /// `sanitized`, then limited to what the Settings controls offer on `membershipTier`: its frame
    /// rates, and a resolution the plan can request (otherwise Auto, as Settings enforces).
    func validated(membershipTier: String?) -> GameStreamOverride {
        var result = sanitized()
        if let fps = result.fps, !SettingsStreamQualityOptions.frameRates(membershipTier: membershipTier).contains(fps) {
            result.fps = nil
        }
        if let aspect = result.aspectRatio, let resolution = result.resolution, resolution != "Auto" {
            let available = StreamSettingsResolver.resolutionChoice(value: resolution, aspectRatio: aspect)
                .map { StreamSettingsResolver.isResolutionAvailable($0, membershipTier: membershipTier) } ?? false
            if !available { result.resolution = "Auto" }
        }
        return result
    }

    /// `validated` for the fields that differ from `saved`; the rest only `sanitized`. Changing one
    /// field never drops another the plan no longer offers: a launch caps that (`profile`).
    func validated(membershipTier: String?, changedFrom saved: GameStreamOverride?) -> GameStreamOverride {
        let saved = (saved ?? GameStreamOverride()).sanitized()
        let checked = validated(membershipTier: membershipTier)
        var result = sanitized()
        if result.fps != saved.fps { result.fps = checked.fps }
        if result.aspectRatio != saved.aspectRatio || result.resolution != saved.resolution {
            result.aspectRatio = checked.aspectRatio
            result.resolution = checked.resolution
        }
        return result
    }

    static func isValidGameKey(_ key: String) -> Bool {
        !key.isEmpty && key.count <= 256
    }
}

/// The stream fields a launch link asks for (`codec`, `resolution`, `fps`, `bitrate`, `hdr`). They go on top
/// of the game's own settings, so a link's choice wins over both those and the global settings.
struct DeepLinkStreamOverride: Equatable {
    var codec: String?
    /// A known resolution choice or a custom size. Only a known choice carries an aspect ratio.
    var resolution: (value: String, aspectRatio: String?)?
    var fps: Int?
    var bitrate: Int?
    var hdr: Bool?

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.codec == rhs.codec && lhs.resolution?.value == rhs.resolution?.value
            && lhs.fps == rhs.fps && lhs.bitrate == rhs.bitrate && lhs.hdr == rhs.hdr
    }

    /// Nil when the link asks for nothing this understands.
    init?(query: [String: String]) {
        func value(_ key: String) -> String? {
            query[key]?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }

        codec = (value("codec") ?? value("videoCodec")).flatMap(NativeStreamVideoCodec.normalized)?.rawValue
        resolution = value("resolution").flatMap(StreamSettingsResolver.externalResolutionChoice)
        fps = value("fps").flatMap(Int.init).flatMap { (30...120).contains($0) ? $0 : nil }
        bitrate = value("bitrate").flatMap(Int.init).flatMap {
            StreamSettingsResolver.externalBitrateRangeMbps.contains($0) ? $0 : nil
        }
        switch value("hdr") {
        case "true", "1", "on": hdr = true
        case "false", "0", "off": hdr = false
        default: hdr = nil
        }
        guard codec != nil || resolution != nil || fps != nil || bitrate != nil || hdr != nil else { return nil }
    }

    func applied(to saved: AppSettings, hdrAvailable: Bool = false) -> AppSettings {
        var updated = saved
        if let resolution {
            updated.preferredAspectRatio = resolution.aspectRatio ?? updated.preferredAspectRatio
            updated.preferredResolution = resolution.value
        }
        if let fps { updated.preferredFPS = fps }
        if let bitrate { updated.maxBitrateMbps = bitrate }
        if let hdr {
            if !hdr {
                updated.hdrEnabled = false
            } else if hdrAvailable && (codec == nil || codec == "H265") {
                updated = StreamSettingsResolver.selectingHDR(true, in: updated, h265Available: true)
            }
        }
        if let codec {
            updated.preferredCodec = codec
            if codec == "H264" { updated.hdrEnabled = false }
        }
        if updated != saved { updated.streamPreset = .custom }
        updated.normalizeStreamDefaults()
        return updated
    }
}

struct AppSettings: Codable, Equatable {
    var preferredRegion: String
    var preferredAspectRatio: String = "16:9"
    var preferredResolution: String
    var streamPreset: StreamPreset = .custom
    var preferredFPS: Int
    var preferredQuality: String
    var preferredCodec: String
    var nativeStreamerEnabled: Bool = false
    var experimentalNativeNVSTEnabled: Bool = false
    var experimentalDesktop444TouchEnabled: Bool = false
    var preferredColorQuality: String = StreamColorQuality.eightBit420.rawValue
    var hdrEnabled: Bool = false
    var dlssOverrides = DLSSOverrides()
    var maxBitrateMbps: Int
    var keyboardLayout: String
    var gameLanguage: String
    var sessionProxyEnabled: Bool = false
    var sessionProxyUrl: String = ""
    var enableL4S: Bool
    var metal4Enabled: Bool = false
    /// Keeps stream frames a steady number of screen refreshes apart on a screen faster than the
    /// stream, at the cost of up to one refresh of delay (see `NativeStreamFramePacer`).
    var evenFramePacing: Bool = true
    var metalFXUpscalingEnabled: Bool = false
    var metalFXQualityPreset: MetalFXQualityPreset = .manual
    var streamSharpeningEnabled: Bool = false
    var streamSharpeningAmount: Double = 0.25
    var mouseSensitivity: Double = 1
    var mouseAcceleration: Int = 1
    var fingerMouseEnabled: Bool = true
    var phoneRumbleFallback: Bool = true
    var controllerRumbleStrength: Double = 1
    var controllerShortcuts = NativeStreamControllerShortcuts()
    var launchPage: AppLaunchPage = .store
    var posterSizeScale: Double = 1
    /// Console mode (§5.1, desktop's settings of the same names; `leaveConsoleOnTouch` is
    /// desktop's `leaveConsoleOnPointer`). `launchInConsoleMode` replaces the retired
    /// `consoleHomeEnabled`, which an install that had it on carries over.
    var launchInConsoleMode: Bool = false
    var switchToConsoleOnPad: Bool = false
    var leaveConsoleOnTouch: Bool = true
    var compactGameCards: Bool = true
    var showGameStoreLabels: Bool = true
    /// The custom background photo, used when `background` is `.custom`. Managed by
    /// `CatalogWallpaperStorage`; the name predates the background setting.
    var catalogWallpaperFilename: String? = nil
    var streamTutorialCompleted: Bool = false
    var controllerTouchPromptDismissed: Bool = false
    var sessionCounterEnabled: Bool = true
    var ageRequirementAccepted: Bool = false
    var keepMicEnabled: Bool
    var showStatsOverlay: Bool
    var hideServerSelector: Bool
    var nerdMode: Bool = false
    var queueLiveActivitiesEnabled: Bool
    var selectedProviderIdpId: String
    var fortnitePrefersNativeTouch: Bool
    var touchControlLayouts: [String: TouchControlLayout]
    var streamerPreferences: StreamerPreferences
    var favoriteGameIds: [String]
    /// Console Home's tile sizes (§1.4, desktop `homeTileSizes`): "square" or "wide" by
    /// `catalogStableGameKey`. A game without an entry is square.
    var homeTileSizes: [String: String] = [:]
    var dismissedContinuePlaying: [String: String] = [:]
    var defaultGameVariantIds: [String: String] = [:]
    /// Stream settings that apply to one game only, by `catalogStableGameKey`
    /// (`applyingGameStreamOverride(forGameKey:)`).
    var gameStreamOverrides: [String: GameStreamOverride] = [:]

    // MARK: Parity fields
    //
    // Everything below closes a gap against `AppSettings` in the Android build
    // (`android/app/src/main/java/com/opencloudgaming/opennow/Models.kt`). Each one decodes with a
    // default so existing installs migrate without touching stored JSON.

    // Appearance (desktop `appTheme`, `themePack`, `appAccentColor`, `themeAccentOverride`,
    // `translucentUI`, `desktopBackground`, `desktopBackgroundOpacity`).
    var appTheme: AppThemeMode = .auto
    var themePack: String = ThemePack.nocturne.id
    var themeAccent: ThemeAccent = .blue
    /// False uses the theme pack's own accent; true uses `themeAccent`.
    var themeAccentOverride: Bool = false
    var translucentUI: Bool = false
    var background: AppBackgroundStyle = .art
    /// 0…1. Desktop stores 0…100 and defaults to 30.
    var backgroundImageOpacity: Double = 0.30

    /// What the Theme pickers show and set. Choosing a pack also applies its appearance and its
    /// own accent, as desktop `SettingsState.settingValues`: `appTheme` becomes the pack's
    /// (Light for bone and cobalt, Dark for the rest) and `themeAccentOverride` goes off.
    var themePackChoice: String {
        get { themePack }
        set {
            themePack = newValue
            appTheme = ThemePack.pack(id: newValue).appearance
            themeAccentOverride = false
        }
    }

    /// What the accent pickers show and set.
    var accentChoice: ThemeAccentChoice {
        get { themeAccentOverride ? .accent(themeAccent) : .theme }
        set {
            switch newValue {
            case .theme:
                themeAccentOverride = false
            case .accent(let accent):
                themeAccent = accent
                themeAccentOverride = true
            }
        }
    }

    // Catalog presentation
    /// On for new installs; an install that already stored a choice keeps it.
    var showCardTitles: Bool = true
    /// "Pinned badge": a yellow star on posters of games pinned to Home. Off by default.
    var showFavoriteIconOnGameCards: Bool = false

    // Stream HUD
    /// Apple's own Metal performance HUD, drawn by the OS over the video layer. Off by default:
    /// it is a developer tool, it overlaps the game, and OpenNOW's own stats overlay already
    /// reports the numbers a player cares about. Kept as a setting because it reports things
    /// ours cannot — GPU time and the actual present rate — which is worth having when
    /// diagnosing a stutter.
    var streamStatsMetrics: StreamStatsMetrics = .default
    var hideStreamButtons: Bool = false
    var streamKeyboardButtonPosition: NormalizedPoint = .trailingCenter
    var streamKeyboardClearConfirmationDisabled: Bool = false
    var showAntiAfkIndicator: Bool = false

    // Sessions
    var showSessionReportAfterStream: Bool = false
    /// Sends each finished session's measurements to whoever built this app. Off unless chosen.
    var sendSessionReports: Bool = false
    var sessionReportDefaultVersion: Int = 0
    var sessionClockShowEveryMinutes: Int = 60
    var sessionClockShowDurationSeconds: Int = 30

    // Input
    var microphoneMode: MicrophoneMode = .disabled
    var mouseScrollSensitivity: Int = 30
    var controllerMouseEmulation: Bool = false
    /// Reads a Steam Controller over its own Bluetooth service, which is the only way to reach
    /// its trackpads, grip buttons and gyro. Off by default so nobody is asked for Bluetooth
    /// access they do not need.
    var steamControllerEnabled: Bool = false
    var steamControllerLayout = SteamControllerLayout()
    /// The imported layout in use; empty means the layout made in OpenNOW.
    var steamControllerActiveLayout: String = ""
    /// Layout choices that apply to one game only, by `SteamLayoutLibrary.gameKey`.
    var steamControllerGameLayouts: [String: String] = [:]
    var steamControllerTuning = SteamControllerTuning()
    /// Counts re-bindings of imported layouts, whose contents live outside these settings, so a
    /// running stream notices them.
    var steamControllerLayoutRevision: Int = 0
    var clipboardPasteEnabled: Bool = true
    var touch: TouchSettings = .default

    // Sound. Controller UI tones default off on iOS: the system already provides keyboard and
    // selection feedback, and a second sound layer reads as a bug rather than a feature.
    var controllerUISounds: Bool = false
    var streamIntroSound: Bool = false
    var queueReadySound: Bool = false

    // Privacy
    var analyticsOptOut: Bool = true
    var analyticsConsentAsked: Bool = false

    // Localization. Empty string means "follow the system".
    var appLanguage: String = AppLanguage.systemDefault

    var analyticsConsent: AnalyticsConsent {
        AnalyticsConsent(asked: analyticsConsentAsked, optOut: analyticsOptOut)
    }

    enum CodingKeys: String, CodingKey {
        case preferredRegion
        case preferredAspectRatio
        case preferredResolution
        case streamPreset
        case preferredFPS
        case preferredQuality
        case preferredCodec
        case nativeStreamerEnabled
        case experimentalNativeNVSTEnabled
        case experimentalDesktop444TouchEnabled
        case preferredColorQuality
        case hdrEnabled
        case dlssOverrides
        case maxBitrateMbps
        case keyboardLayout
        case gameLanguage
        case sessionProxyEnabled
        case sessionProxyUrl
        case enableL4S
        case metal4Enabled
        case evenFramePacing
        case metalFXUpscalingEnabled
        case metalFXQualityPreset
        case streamSharpeningEnabled
        case streamSharpeningAmount
        case mouseSensitivity
        case mouseAcceleration
        case fingerMouseEnabled
        case phoneRumbleFallback
        case controllerRumbleStrength
        case controllerShortcuts
        case launchPage
        case posterSizeScale
        case launchInConsoleMode
        case switchToConsoleOnPad
        case leaveConsoleOnTouch
        case compactGameCards
        case showGameStoreLabels
        case catalogWallpaperFilename
        case streamTutorialCompleted
        case controllerTouchPromptDismissed
        case sessionCounterEnabled
        case ageRequirementAccepted
        case keepMicEnabled
        case showStatsOverlay
        case hideServerSelector
        case nerdMode
        case queueLiveActivitiesEnabled
        case selectedProviderIdpId
        case fortnitePrefersNativeTouch
        case touchControlLayouts
        case streamerPreferences
        case favoriteGameIds
        case homeTileSizes
        case dismissedContinuePlaying
        case defaultGameVariantIds
        case gameStreamOverrides
        case appTheme
        case themePack
        case themeAccent
        case themeAccentOverride
        case translucentUI
        case background
        case backgroundImageOpacity
        case showCardTitles
        case showFavoriteIconOnGameCards
        case streamStatsMetrics
        case hideStreamButtons
        case streamKeyboardButtonPosition
        case streamKeyboardClearConfirmationDisabled
        case showAntiAfkIndicator
        case showSessionReportAfterStream
        case sendSessionReports
        case sessionReportDefaultVersion
        case sessionClockShowEveryMinutes
        case sessionClockShowDurationSeconds
        case microphoneMode
        case mouseScrollSensitivity
        case controllerMouseEmulation
        case steamControllerEnabled
        case steamControllerLayout
        case steamControllerActiveLayout
        case steamControllerGameLayouts
        case steamControllerTuning
        case steamControllerLayoutRevision
        case clipboardPasteEnabled
        case touch
        case controllerUISounds
        case streamIntroSound
        case queueReadySound
        case analyticsOptOut
        case analyticsConsentAsked
        case appLanguage
    }

    /// Keys this type no longer writes. They are read once, to migrate installs that stored them.
    private enum LegacyKeys: String, CodingKey {
        case uiAccent
        case expressiveUI
        case liveSelectedOutlines
        case catalogWallpaperEnabled
        case catalogWallpaperPreset
        case consoleHomeEnabled
    }

    init(
        preferredRegion: String,
        preferredResolution: String,
        preferredFPS: Int,
        preferredQuality: String,
        preferredCodec: String,
        nativeStreamerEnabled: Bool = false,
        maxBitrateMbps: Int,
        keyboardLayout: String,
        gameLanguage: String,
        enableL4S: Bool,
        keepMicEnabled: Bool,
        showStatsOverlay: Bool,
        hideServerSelector: Bool,
        queueLiveActivitiesEnabled: Bool,
        selectedProviderIdpId: String,
        fortnitePrefersNativeTouch: Bool,
        touchControlLayouts: [String: TouchControlLayout],
        streamerPreferences: StreamerPreferences,
        favoriteGameIds: [String]
    ) {
        self.preferredRegion = preferredRegion
        self.preferredResolution = preferredResolution
        self.preferredFPS = preferredFPS
        self.preferredQuality = preferredQuality
        self.preferredCodec = preferredCodec
        self.nativeStreamerEnabled = nativeStreamerEnabled
        self.maxBitrateMbps = maxBitrateMbps
        self.keyboardLayout = keyboardLayout
        self.gameLanguage = gameLanguage
        self.enableL4S = enableL4S
        self.keepMicEnabled = keepMicEnabled
        self.showStatsOverlay = showStatsOverlay
        self.hideServerSelector = hideServerSelector
        self.nerdMode = false
        self.queueLiveActivitiesEnabled = queueLiveActivitiesEnabled
        self.selectedProviderIdpId = selectedProviderIdpId
        self.fortnitePrefersNativeTouch = fortnitePrefersNativeTouch
        self.touchControlLayouts = touchControlLayouts
        self.streamerPreferences = streamerPreferences
        self.favoriteGameIds = favoriteGameIds
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        preferredRegion = try container.decodeIfPresent(String.self, forKey: .preferredRegion) ?? "Auto"
        preferredAspectRatio = try container.decodeIfPresent(String.self, forKey: .preferredAspectRatio) ?? "16:9"
        preferredResolution = try container.decodeIfPresent(String.self, forKey: .preferredResolution) ?? "Auto"
        streamPreset = try container.decodeIfPresent(StreamPreset.self, forKey: .streamPreset) ?? .custom
        preferredFPS = try container.decodeIfPresent(Int.self, forKey: .preferredFPS) ?? 60
        preferredQuality = try container.decodeIfPresent(String.self, forKey: .preferredQuality) ?? "Balanced"
        preferredCodec = try container.decodeIfPresent(String.self, forKey: .preferredCodec) ?? "Auto"
        nativeStreamerEnabled = try container.decodeIfPresent(Bool.self, forKey: .nativeStreamerEnabled) ?? false
        experimentalNativeNVSTEnabled = try container.decodeIfPresent(Bool.self, forKey: .experimentalNativeNVSTEnabled) ?? false
        experimentalDesktop444TouchEnabled = try container.decodeIfPresent(Bool.self, forKey: .experimentalDesktop444TouchEnabled) ?? false
        preferredColorQuality = try container.decodeIfPresent(String.self, forKey: .preferredColorQuality) ?? StreamColorQuality.eightBit420.rawValue
        hdrEnabled = try container.decodeIfPresent(Bool.self, forKey: .hdrEnabled) ?? false
        dlssOverrides = (try? container.decode(DLSSOverrides.self, forKey: .dlssOverrides)) ?? .init()
        maxBitrateMbps = try container.decodeIfPresent(Int.self, forKey: .maxBitrateMbps) ?? 0
        keyboardLayout = try container.decodeIfPresent(String.self, forKey: .keyboardLayout) ?? "en-US"
        gameLanguage = try container.decodeIfPresent(String.self, forKey: .gameLanguage) ?? "en_US"
        sessionProxyEnabled = try container.decodeIfPresent(Bool.self, forKey: .sessionProxyEnabled) ?? false
        sessionProxyUrl = try container.decodeIfPresent(String.self, forKey: .sessionProxyUrl) ?? ""
        enableL4S = try container.decodeIfPresent(Bool.self, forKey: .enableL4S) ?? false
        metal4Enabled = try container.decodeIfPresent(Bool.self, forKey: .metal4Enabled) ?? false
        evenFramePacing = try container.decodeIfPresent(Bool.self, forKey: .evenFramePacing) ?? true
        metalFXUpscalingEnabled = try container.decodeIfPresent(Bool.self, forKey: .metalFXUpscalingEnabled) ?? false
        metalFXQualityPreset = try container.decodeIfPresent(MetalFXQualityPreset.self, forKey: .metalFXQualityPreset) ?? .manual
        streamSharpeningEnabled = try container.decodeIfPresent(Bool.self, forKey: .streamSharpeningEnabled) ?? false
        streamSharpeningAmount = try container.decodeIfPresent(Double.self, forKey: .streamSharpeningAmount) ?? 0.25
        mouseSensitivity = try container.decodeIfPresent(Double.self, forKey: .mouseSensitivity) ?? 1
        mouseAcceleration = try container.decodeIfPresent(Int.self, forKey: .mouseAcceleration) ?? 1
        fingerMouseEnabled = try container.decodeIfPresent(Bool.self, forKey: .fingerMouseEnabled) ?? true
        phoneRumbleFallback = try container.decodeIfPresent(Bool.self, forKey: .phoneRumbleFallback) ?? true
        controllerRumbleStrength = try container.decodeIfPresent(Double.self, forKey: .controllerRumbleStrength) ?? 1
        controllerShortcuts = try container.decodeIfPresent(NativeStreamControllerShortcuts.self, forKey: .controllerShortcuts) ?? .init()
        launchPage = try container.decodeIfPresent(AppLaunchPage.self, forKey: .launchPage) ?? .store
        posterSizeScale = try container.decodeIfPresent(Double.self, forKey: .posterSizeScale) ?? 1
        compactGameCards = try container.decodeIfPresent(Bool.self, forKey: .compactGameCards) ?? true
        showGameStoreLabels = try container.decodeIfPresent(Bool.self, forKey: .showGameStoreLabels) ?? true
        catalogWallpaperFilename = try container.decodeIfPresent(String.self, forKey: .catalogWallpaperFilename)
        streamTutorialCompleted = try container.decodeIfPresent(Bool.self, forKey: .streamTutorialCompleted) ?? false
        controllerTouchPromptDismissed = try container.decodeIfPresent(Bool.self, forKey: .controllerTouchPromptDismissed) ?? false
        sessionCounterEnabled = try container.decodeIfPresent(Bool.self, forKey: .sessionCounterEnabled) ?? true
        ageRequirementAccepted = try container.decodeIfPresent(Bool.self, forKey: .ageRequirementAccepted) ?? false
        keepMicEnabled = try container.decodeIfPresent(Bool.self, forKey: .keepMicEnabled) ?? false
        showStatsOverlay = try container.decodeIfPresent(Bool.self, forKey: .showStatsOverlay) ?? true
        hideServerSelector = try container.decodeIfPresent(Bool.self, forKey: .hideServerSelector) ?? false
        nerdMode = try container.decodeIfPresent(Bool.self, forKey: .nerdMode) ?? false
        queueLiveActivitiesEnabled = try container.decodeIfPresent(Bool.self, forKey: .queueLiveActivitiesEnabled) ?? true
        selectedProviderIdpId = try container.decodeIfPresent(String.self, forKey: .selectedProviderIdpId)
            ?? "PDiAhv2kJTFeQ7WOPqiQ2tRZ7lGhR2X11dXvM4TZSxg"
        fortnitePrefersNativeTouch = try container.decodeIfPresent(Bool.self, forKey: .fortnitePrefersNativeTouch) ?? true
        touchControlLayouts = try container.decodeIfPresent([String: TouchControlLayout].self, forKey: .touchControlLayouts)
            ?? TouchControlLayout.defaultProfiles
        streamerPreferences = try container.decodeIfPresent(StreamerPreferences.self, forKey: .streamerPreferences)
            ?? .default
        favoriteGameIds = try container.decodeIfPresent([String].self, forKey: .favoriteGameIds) ?? []
        homeTileSizes = (try? container.decodeIfPresent([String: String].self, forKey: .homeTileSizes)) ?? [:]
        dismissedContinuePlaying = try container.decodeIfPresent([String: String].self, forKey: .dismissedContinuePlaying) ?? [:]
        defaultGameVariantIds = try container.decodeIfPresent([String: String].self, forKey: .defaultGameVariantIds) ?? [:]
        // Lenient: an unreadable map loses the per-game settings, never the rest of Settings.
        gameStreamOverrides = Self.sanitizedGameStreamOverrides(
            (try? container.decodeIfPresent([String: GameStreamOverride].self, forKey: .gameStreamOverrides)) ?? [:])

        let legacy = try decoder.container(keyedBy: LegacyKeys.self)
        appTheme = (try? container.decodeIfPresent(AppThemeMode.self, forKey: .appTheme)) ?? .auto
        themePack = (try? container.decodeIfPresent(String.self, forKey: .themePack)) ?? ThemePack.nocturne.id
        translucentUI = (try? container.decodeIfPresent(Bool.self, forKey: .translucentUI)) ?? false
        if container.contains(.themeAccentOverride) || container.contains(.themeAccent) {
            themeAccent = (try? container.decodeIfPresent(ThemeAccent.self, forKey: .themeAccent)) ?? .blue
            themeAccentOverride = (try? container.decodeIfPresent(Bool.self, forKey: .themeAccentOverride)) ?? false
        } else if let migrated = Self.migratedAccent(
            legacyAccent: try? legacy.decodeIfPresent(String.self, forKey: .uiAccent)
        ) {
            themeAccent = migrated
            themeAccentOverride = true
        }
        if container.contains(.background) {
            background = (try? container.decodeIfPresent(AppBackgroundStyle.self, forKey: .background)) ?? .art
        } else {
            background = Self.migratedBackground(
                wallpaperEnabled: (try? legacy.decodeIfPresent(Bool.self, forKey: .catalogWallpaperEnabled)) ?? false,
                filename: catalogWallpaperFilename,
                preset: try? legacy.decodeIfPresent(String.self, forKey: .catalogWallpaperPreset)
            )
        }
        if container.contains(.launchInConsoleMode) {
            launchInConsoleMode = (try? container.decodeIfPresent(Bool.self, forKey: .launchInConsoleMode)) ?? false
        } else {
            // Console Home was the old way to ask for the controller-first Home (§1.4).
            launchInConsoleMode = (try? legacy.decodeIfPresent(Bool.self, forKey: .consoleHomeEnabled)) ?? false
        }
        switchToConsoleOnPad = (try? container.decodeIfPresent(Bool.self, forKey: .switchToConsoleOnPad)) ?? false
        leaveConsoleOnTouch = (try? container.decodeIfPresent(Bool.self, forKey: .leaveConsoleOnTouch)) ?? true
        backgroundImageOpacity = min(max(
            (try? container.decodeIfPresent(Double.self, forKey: .backgroundImageOpacity)) ?? 0.30, 0), 1)
        showCardTitles = try container.decodeIfPresent(Bool.self, forKey: .showCardTitles) ?? true
        showFavoriteIconOnGameCards = try container.decodeIfPresent(Bool.self, forKey: .showFavoriteIconOnGameCards) ?? false
        streamStatsMetrics = try container.decodeIfPresent(StreamStatsMetrics.self, forKey: .streamStatsMetrics) ?? .default
        hideStreamButtons = try container.decodeIfPresent(Bool.self, forKey: .hideStreamButtons) ?? false
        streamKeyboardButtonPosition = try container.decodeIfPresent(NormalizedPoint.self, forKey: .streamKeyboardButtonPosition) ?? .trailingCenter
        streamKeyboardClearConfirmationDisabled = try container.decodeIfPresent(Bool.self, forKey: .streamKeyboardClearConfirmationDisabled) ?? false
        showAntiAfkIndicator = try container.decodeIfPresent(Bool.self, forKey: .showAntiAfkIndicator) ?? false
        showSessionReportAfterStream = try container.decodeIfPresent(Bool.self, forKey: .showSessionReportAfterStream) ?? false
        sendSessionReports = try container.decodeIfPresent(Bool.self, forKey: .sendSessionReports) ?? false
        sessionReportDefaultVersion = try container.decodeIfPresent(Int.self, forKey: .sessionReportDefaultVersion) ?? 0
        sessionClockShowEveryMinutes = try container.decodeIfPresent(Int.self, forKey: .sessionClockShowEveryMinutes) ?? 60
        sessionClockShowDurationSeconds = try container.decodeIfPresent(Int.self, forKey: .sessionClockShowDurationSeconds) ?? 30
        // `keepMicEnabled` predates the three-state mode. Carry a true value forward as
        // voice-activity rather than silently turning someone's microphone off on upgrade.
        microphoneMode = try container.decodeIfPresent(MicrophoneMode.self, forKey: .microphoneMode)
            ?? (keepMicEnabled ? .voiceActivity : .disabled)
        mouseScrollSensitivity = try container.decodeIfPresent(Int.self, forKey: .mouseScrollSensitivity) ?? 30
        controllerMouseEmulation = try container.decodeIfPresent(Bool.self, forKey: .controllerMouseEmulation) ?? false
        steamControllerEnabled = try container.decodeIfPresent(Bool.self, forKey: .steamControllerEnabled) ?? false
        steamControllerLayout = try container.decodeIfPresent(SteamControllerLayout.self, forKey: .steamControllerLayout) ?? .init()
        steamControllerActiveLayout = try container.decodeIfPresent(String.self, forKey: .steamControllerActiveLayout) ?? ""
        steamControllerGameLayouts = try container.decodeIfPresent([String: String].self, forKey: .steamControllerGameLayouts) ?? [:]
        steamControllerTuning = try container.decodeIfPresent(SteamControllerTuning.self, forKey: .steamControllerTuning) ?? .init()
        steamControllerLayoutRevision = try container.decodeIfPresent(Int.self, forKey: .steamControllerLayoutRevision) ?? 0
        clipboardPasteEnabled = try container.decodeIfPresent(Bool.self, forKey: .clipboardPasteEnabled) ?? true
        if let storedTouch = try container.decodeIfPresent(TouchSettings.self, forKey: .touch) {
            touch = storedTouch
        } else {
            // Installs that predate the touch-mode picker only had the Fortnite switch. Carry an
            // explicit "off" forward rather than silently re-enabling touch for someone who
            // turned it off on purpose.
            var seeded = TouchSettings.default
            if !fortnitePrefersNativeTouch { seeded.nativeTouchMode = .never }
            touch = seeded
        }
        controllerUISounds = try container.decodeIfPresent(Bool.self, forKey: .controllerUISounds) ?? false
        streamIntroSound = try container.decodeIfPresent(Bool.self, forKey: .streamIntroSound) ?? false
        queueReadySound = try container.decodeIfPresent(Bool.self, forKey: .queueReadySound) ?? false
        analyticsOptOut = try container.decodeIfPresent(Bool.self, forKey: .analyticsOptOut) ?? true
        analyticsConsentAsked = try container.decodeIfPresent(Bool.self, forKey: .analyticsConsentAsked) ?? false
        appLanguage = try container.decodeIfPresent(String.self, forKey: .appLanguage) ?? AppLanguage.systemDefault

        migrateLegacyTouchControlDefaults()
        normalizeStreamDefaults()
    }

    static let `default` = AppSettings(
        preferredRegion: "Auto",
        preferredResolution: "Auto",
        preferredFPS: 60,
        preferredQuality: "Balanced",
        preferredCodec: "Auto",
        maxBitrateMbps: 0,
        keyboardLayout: "en-US",
        gameLanguage: "en_US",
        enableL4S: false,
        keepMicEnabled: false,
        showStatsOverlay: true,
        hideServerSelector: false,
        queueLiveActivitiesEnabled: true,
        selectedProviderIdpId: "PDiAhv2kJTFeQ7WOPqiQ2tRZ7lGhR2X11dXvM4TZSxg",
        fortnitePrefersNativeTouch: true,
        touchControlLayouts: TouchControlLayout.defaultProfiles,
        streamerPreferences: .default,
        favoriteGameIds: []
    )

    /// The accent an install chose before theme accents existed. Nil keeps the theme's own
    /// accent: the old default (`openNow`), or a value this build does not know.
    static func migratedAccent(legacyAccent: String?) -> ThemeAccent? {
        switch legacyAccent {
        case "pixel": return .blue
        case "hotPink": return .rose
        case "lime": return .green
        case "coral": return .coral
        case "violet": return .violet
        // The olive iOS shipped with first (`#75B800`). Green is the nearest accent.
        case "classic": return .green
        default: return nil
        }
    }

    /// The background an install had before the background setting existed: the catalog
    /// wallpaper switch, its preset and the custom photo.
    static func migratedBackground(wallpaperEnabled: Bool, filename: String?, preset: String?) -> AppBackgroundStyle {
        guard wallpaperEnabled else { return .art }
        if filename != nil { return .custom }
        return preset == "absolute-cinema" ? .solid : .gradient
    }

    func isContinuePlayingDismissed(_ game: CloudGame) -> Bool {
        guard let lastPlayed = game.lastPlayedDate else { return false }
        return dismissedContinuePlaying[catalogStableGameKey(game)] == lastPlayed
    }

    mutating func dismissContinuePlaying(_ game: CloudGame) {
        guard let lastPlayed = game.lastPlayedDate else { return }
        let key = catalogStableGameKey(game)
        guard !key.isEmpty else { return }
        dismissedContinuePlaying.removeValue(forKey: key)
        if dismissedContinuePlaying.count >= 48 {
            let oldest = dismissedContinuePlaying.sorted {
                $0.value == $1.value ? $0.key < $1.key : $0.value < $1.value
            }.prefix(dismissedContinuePlaying.count - 47)
            for entry in oldest { dismissedContinuePlaying.removeValue(forKey: entry.key) }
        }
        dismissedContinuePlaying[key] = lastPlayed
    }

    // MARK: Per-game stream settings

    /// The settings a launch of the game with `key` streams with: these, with the game's own
    /// resolution, frame rate and bitrate on top. Nil, or a game without its own settings, is
    /// these settings unchanged. The plan's caps still apply after this (`profile`).
    func applyingGameStreamOverride(forGameKey key: String?) -> AppSettings {
        guard let key, let override = gameStreamOverrides[key]?.sanitized(), !override.isEmpty else { return self }
        var merged = self
        if let aspectRatio = override.aspectRatio, let resolution = override.resolution {
            merged.preferredAspectRatio = aspectRatio
            merged.preferredResolution = resolution
        }
        if let fps = override.fps { merged.preferredFPS = fps }
        if let maxBitrateMbps = override.maxBitrateMbps { merged.maxBitrateMbps = maxBitrateMbps }
        merged.streamPreset = .custom
        return merged
    }

    /// Saves `override` for the game with `key`; an empty one removes the game's entry. Returns
    /// false, saving nothing, for an unusable key or a new game past `GameStreamOverride.maxGames`.
    @discardableResult
    mutating func setGameStreamOverride(_ override: GameStreamOverride, forGameKey key: String) -> Bool {
        guard GameStreamOverride.isValidGameKey(key) else { return false }
        let sanitized = override.sanitized()
        guard !sanitized.isEmpty else {
            gameStreamOverrides.removeValue(forKey: key)
            return true
        }
        guard gameStreamOverrides[key] != nil || gameStreamOverrides.count < GameStreamOverride.maxGames else {
            return false
        }
        gameStreamOverrides[key] = sanitized
        return true
    }

    static func sanitizedGameStreamOverrides(_ stored: [String: GameStreamOverride]) -> [String: GameStreamOverride] {
        var result: [String: GameStreamOverride] = [:]
        for key in stored.keys.sorted() where GameStreamOverride.isValidGameKey(key) {
            guard result.count < GameStreamOverride.maxGames else { break }
            guard let override = stored[key]?.sanitized(), !override.isEmpty else { continue }
            result[key] = override
        }
        return result
    }

    func touchLayout(for profile: String) -> TouchControlLayout {
        touchControlLayouts[profile] ?? TouchControlLayout.preset(for: profile)
    }

    mutating func migrateLegacyTouchControlDefaults() {
        if touchControlLayouts["default"] == .legacyStandard || touchControlLayouts["default"] == .legacyShrunkStandard {
            touchControlLayouts["default"] = .standard
        }
        if touchControlLayouts["fortnite-mobile"] == .legacyFortniteMobile || touchControlLayouts["fortnite-mobile"] == .legacyShrunkFortniteMobile {
            touchControlLayouts["fortnite-mobile"] = .fortniteMobile
        }
    }

    mutating func normalizeStreamDefaults() {
        dlssOverrides.normalize()
        controllerRumbleStrength = NativeStreamControllerRumbleGain.normalize(controllerRumbleStrength)
        if sessionReportDefaultVersion < appSettingsSessionReportDefaultVersion {
            showSessionReportAfterStream = false
        }
        sessionReportDefaultVersion = appSettingsSessionReportDefaultVersion
        if !StreamSettingsResolver.aspectRatioOptions.contains(preferredAspectRatio) {
            preferredAspectRatio = "16:9"
        }
        preferredResolution = StreamSettingsResolver.normalizedResolution(
            preferredResolution,
            aspectRatio: preferredAspectRatio
        )
        if StreamColorQuality(rawValue: preferredColorQuality) == nil {
            preferredColorQuality = StreamColorQuality.eightBit420.rawValue
        }
        streamSharpeningAmount = min(max(streamSharpeningAmount, 0), 1)
        mouseSensitivity = min(max(mouseSensitivity, 0.25), 3)
        mouseAcceleration = min(max(mouseAcceleration, 0), 2)
        maxBitrateMbps = StreamSettingsResolver.normalizedBitratePreset(maxBitrateMbps)
        posterSizeScale = min(max(posterSizeScale, 0.75), 1.4)
        sessionProxyUrl = sessionProxyUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        mouseScrollSensitivity = min(max(mouseScrollSensitivity, 10), 100)
        sessionClockShowEveryMinutes = min(max(sessionClockShowEveryMinutes, 5), 240)
        sessionClockShowDurationSeconds = min(max(sessionClockShowDurationSeconds, 5), 120)
        touch.normalize()
        // Keep the legacy flag consistent with the picker so anything still reading it agrees.
        fortnitePrefersNativeTouch = touch.nativeTouchMode != .never
        // A HUD with every metric off cannot be recovered from inside the stream, so restore the
        // defaults rather than persisting an empty overlay.
        if !streamStatsMetrics.isMinimallyPopulated {
            streamStatsMetrics = .default
        }
        // Keep the legacy flag in step so any code still reading it stays correct.
        keepMicEnabled = microphoneMode.isEnabled
        if preferredRegion == "Auto" {
            preferredRegion = ""
        } else if !preferredRegion.isEmpty,
                  URL(string: preferredRegion)?.scheme?.lowercased() != "https" {
            // Older iOS builds stored display labels such as "US East" even
            // though launches require the server-provided region URL.
            preferredRegion = ""
        }
    }

    func safeVideoFallback() -> AppSettings {
        var fallback = self
        let capped = Self.cappedSafeVideoResolution(
            value: preferredResolution,
            aspectRatio: preferredAspectRatio
        )
        fallback.preferredResolution = capped.resolution
        fallback.preferredAspectRatio = capped.aspectRatio
        fallback.preferredFPS = min(preferredFPS, 60)
        if fallback.maxBitrateMbps > 0 {
            fallback.maxBitrateMbps = min(fallback.maxBitrateMbps, 75)
        }
        fallback.preferredCodec = "H264"
        fallback.preferredColorQuality = StreamColorQuality.eightBit420.rawValue
        fallback.hdrEnabled = false
        fallback.normalizeStreamDefaults()
        return fallback
    }

    private static func cappedSafeVideoResolution(value: String, aspectRatio: String) -> (resolution: String, aspectRatio: String) {
        let maxWidth = 1920
        let maxHeight = 1080
        let normalizedAspect = StreamSettingsResolver.normalizedAspectRatio(aspectRatio)
        let normalizedResolution = StreamSettingsResolver.normalizedResolution(
            value,
            aspectRatio: normalizedAspect
        )
        if let parsed = parseResolution(normalizedResolution),
           parsed.width <= maxWidth,
           parsed.height <= maxHeight {
            return (normalizedResolution, normalizedAspect)
        }

        let sameAspect = StreamSettingsResolver.resolutionChoices
            .filter { $0.aspectRatio == normalizedAspect && resolution($0.value, fitsWithinWidth: maxWidth, height: maxHeight) }
            .max { lhs, rhs in pixelCount(lhs.value) < pixelCount(rhs.value) }
        let fallback = StreamSettingsResolver.resolutionChoices
            .filter { resolution($0.value, fitsWithinWidth: maxWidth, height: maxHeight) }
            .max { lhs, rhs in
                let lhsPixels = pixelCount(lhs.value)
                let rhsPixels = pixelCount(rhs.value)
                if lhsPixels == rhsPixels {
                    return lhs.aspectRatio != "16:9" && rhs.aspectRatio == "16:9"
                }
                return lhsPixels < rhsPixels
            }
        let capped = sameAspect ?? fallback
        return (capped?.value ?? "1280x720", capped?.aspectRatio ?? "16:9")
    }

    private static func resolution(_ value: String, fitsWithinWidth maxWidth: Int, height maxHeight: Int) -> Bool {
        guard let parsed = parseResolution(value) else { return false }
        return parsed.width <= maxWidth && parsed.height <= maxHeight
    }

    private static func pixelCount(_ value: String) -> Int {
        guard let parsed = parseResolution(value) else { return 0 }
        return parsed.width * parsed.height
    }

    private static func parseResolution(_ value: String) -> (width: Int, height: Int)? {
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
}

enum CatalogWallpaperStorageError: LocalizedError {
    case invalidImage

    var errorDescription: String? {
        switch self {
        case .invalidImage:
            return "The selected file is not a supported image."
        }
    }
}

enum CatalogWallpaperStorage {
    private static let directoryName = "CatalogWallpapers"
    private static let managedFilenamePrefix = "catalog-wallpaper-"
    private static let maximumPixelDimension = 2_560

    static func storeSelectedImageData(_ data: Data) throws -> String {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else {
            throw CatalogWallpaperStorageError.invalidImage
        }
        let thumbnailOptions = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: maximumPixelDimension
        ] as CFDictionary
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, thumbnailOptions),
              let encoded = UIImage(cgImage: image).jpegData(compressionQuality: 0.88) else {
            throw CatalogWallpaperStorageError.invalidImage
        }

        let filename = "\(managedFilenamePrefix)\(UUID().uuidString).jpg"
        let targetURL = try storageDirectory().appendingPathComponent(filename, isDirectory: false)
        try encoded.write(to: targetURL, options: .atomic)
        try? FileManager.default.setAttributes(
            [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication],
            ofItemAtPath: targetURL.path
        )
        return filename
    }

    static func wallpaperURL(for filename: String?) -> URL? {
        guard let filename, isManagedFilename(filename),
              let directory = try? storageDirectory() else {
            return nil
        }
        let url = directory.appendingPathComponent(filename, isDirectory: false)
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        return url
    }

    static func pruneManagedWallpapers(keeping filename: String?) {
        guard let directory = try? storageDirectory(),
              let contents = try? FileManager.default.contentsOfDirectory(
                at: directory,
                includingPropertiesForKeys: nil,
                options: [.skipsHiddenFiles]
              ) else {
            return
        }
        for url in contents {
            let candidate = url.lastPathComponent
            guard isManagedFilename(candidate), candidate != filename else { continue }
            try? FileManager.default.removeItem(at: url)
        }
    }

    private static func storageDirectory() throws -> URL {
        let applicationSupport = try FileManager.default.url(
            for: .applicationSupportDirectory,
            in: .userDomainMask,
            appropriateFor: nil,
            create: true
        )
        let directory = applicationSupport
            .appendingPathComponent("OpenNOW", isDirectory: true)
            .appendingPathComponent(directoryName, isDirectory: true)
        try FileManager.default.createDirectory(
            at: directory,
            withIntermediateDirectories: true,
            attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication]
        )
        return directory
    }

    private static func isManagedFilename(_ filename: String) -> Bool {
        filename.hasPrefix(managedFilenamePrefix) &&
            filename.hasSuffix(".jpg") &&
            !filename.contains("/") &&
            !filename.contains("\\")
    }
}

struct StreamerPreferences: Codable, Equatable {
    var audioMuted: Bool
    var showStatsClock: Bool
    var showStatsBattery: Bool
    var showStatsCellular: Bool
    var touchControllerVisible: Bool
    var touchscreenModeEnabled: Bool
    var physicalControllerPassthrough: Bool
    var statsStyle: StreamStatsStyle
    var statsPosition: StreamStatsPosition
    var stretchStreamToFill: Bool

    enum CodingKeys: String, CodingKey {
        case audioMuted
        case showStatsClock
        case showStatsBattery
        case showStatsCellular
        case touchControllerVisible
        case touchscreenModeEnabled
        case physicalControllerPassthrough
        case statsStyle
        case statsPosition
        case stretchStreamToFill
    }

    init(
        audioMuted: Bool,
        showStatsClock: Bool,
        showStatsBattery: Bool,
        showStatsCellular: Bool,
        touchControllerVisible: Bool,
        touchscreenModeEnabled: Bool,
        physicalControllerPassthrough: Bool,
        statsStyle: StreamStatsStyle = .compact,
        statsPosition: StreamStatsPosition = .right,
        stretchStreamToFill: Bool = false
    ) {
        self.audioMuted = audioMuted
        self.showStatsClock = showStatsClock
        self.showStatsBattery = showStatsBattery
        self.showStatsCellular = showStatsCellular
        self.touchControllerVisible = touchControllerVisible
        self.touchscreenModeEnabled = touchscreenModeEnabled
        self.physicalControllerPassthrough = physicalControllerPassthrough
        self.statsStyle = statsStyle
        self.statsPosition = statsPosition
        self.stretchStreamToFill = stretchStreamToFill
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        audioMuted = try container.decodeIfPresent(Bool.self, forKey: .audioMuted) ?? Self.default.audioMuted
        showStatsClock = try container.decodeIfPresent(Bool.self, forKey: .showStatsClock) ?? Self.default.showStatsClock
        showStatsBattery = try container.decodeIfPresent(Bool.self, forKey: .showStatsBattery) ?? Self.default.showStatsBattery
        showStatsCellular = try container.decodeIfPresent(Bool.self, forKey: .showStatsCellular) ?? Self.default.showStatsCellular
        touchControllerVisible = try container.decodeIfPresent(Bool.self, forKey: .touchControllerVisible) ?? Self.default.touchControllerVisible
        touchscreenModeEnabled = try container.decodeIfPresent(Bool.self, forKey: .touchscreenModeEnabled) ?? Self.default.touchscreenModeEnabled
        physicalControllerPassthrough = try container.decodeIfPresent(Bool.self, forKey: .physicalControllerPassthrough) ?? Self.default.physicalControllerPassthrough
        statsStyle = try container.decodeIfPresent(StreamStatsStyle.self, forKey: .statsStyle) ?? Self.default.statsStyle
        statsPosition = try container.decodeIfPresent(StreamStatsPosition.self, forKey: .statsPosition) ?? Self.default.statsPosition
        stretchStreamToFill = try container.decodeIfPresent(Bool.self, forKey: .stretchStreamToFill) ?? Self.default.stretchStreamToFill
    }

    static let `default` = StreamerPreferences(
        audioMuted: false,
        showStatsClock: false,
        showStatsBattery: false,
        showStatsCellular: false,
        touchControllerVisible: false,
        touchscreenModeEnabled: false,
        physicalControllerPassthrough: true,
        statsStyle: .compact,
        statsPosition: .right,
        stretchStreamToFill: false
    )
}

struct TouchControlPoint: Codable, Equatable {
    var x: Double
    var y: Double

    enum CodingKeys: String, CodingKey {
        case x
        case y
    }

    init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        x = try container.decodeIfPresent(Double.self, forKey: .x) ?? 0.5
        y = try container.decodeIfPresent(Double.self, forKey: .y) ?? 0.5
    }
}

struct TouchControlLayout: Codable, Equatable {
    var scale: Double
    var opacity: Double
    var buttonScale: Double
    var stickScale: Double
    var topLeft: TouchControlPoint
    var topCenter: TouchControlPoint
    var topRight: TouchControlPoint
    var leftStick: TouchControlPoint
    var rightCluster: TouchControlPoint
    var bottomCenter: TouchControlPoint
    /// Optional per-control positions used by independent presets. Old group layouts omit
    /// these keys and continue using their existing grouped positions.
    var independentPositions: [String: TouchControlPoint]

    enum CodingKeys: String, CodingKey {
        case scale
        case opacity
        case buttonScale
        case stickScale
        case topLeft
        case topCenter
        case topRight
        case leftStick
        case rightCluster
        case bottomCenter
        case independentPositions
    }

    init(
        scale: Double,
        opacity: Double,
        buttonScale: Double,
        stickScale: Double,
        topLeft: TouchControlPoint,
        topCenter: TouchControlPoint,
        topRight: TouchControlPoint,
        leftStick: TouchControlPoint,
        rightCluster: TouchControlPoint,
        bottomCenter: TouchControlPoint,
        independentPositions: [String: TouchControlPoint] = [:]
    ) {
        self.scale = scale
        self.opacity = opacity
        self.buttonScale = buttonScale
        self.stickScale = stickScale
        self.topLeft = topLeft
        self.topCenter = topCenter
        self.topRight = topRight
        self.leftStick = leftStick
        self.rightCluster = rightCluster
        self.bottomCenter = bottomCenter
        self.independentPositions = independentPositions
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let fallback = Self.standard
        scale = try container.decodeIfPresent(Double.self, forKey: .scale) ?? fallback.scale
        opacity = try container.decodeIfPresent(Double.self, forKey: .opacity) ?? fallback.opacity
        buttonScale = try container.decodeIfPresent(Double.self, forKey: .buttonScale) ?? fallback.buttonScale
        stickScale = try container.decodeIfPresent(Double.self, forKey: .stickScale) ?? fallback.stickScale
        topLeft = try container.decodeIfPresent(TouchControlPoint.self, forKey: .topLeft) ?? fallback.topLeft
        topCenter = try container.decodeIfPresent(TouchControlPoint.self, forKey: .topCenter) ?? fallback.topCenter
        topRight = try container.decodeIfPresent(TouchControlPoint.self, forKey: .topRight) ?? fallback.topRight
        leftStick = try container.decodeIfPresent(TouchControlPoint.self, forKey: .leftStick) ?? fallback.leftStick
        rightCluster = try container.decodeIfPresent(TouchControlPoint.self, forKey: .rightCluster) ?? fallback.rightCluster
        bottomCenter = try container.decodeIfPresent(TouchControlPoint.self, forKey: .bottomCenter) ?? fallback.bottomCenter
        independentPositions = try container.decodeIfPresent([String: TouchControlPoint].self, forKey: .independentPositions) ?? [:]
    }

    static let standard = TouchControlLayout(
        scale: 1,
        opacity: 0.58,
        buttonScale: 1,
        stickScale: 1,
        topLeft: .init(x: 0.14, y: 0.12),
        topCenter: .init(x: 0.50, y: 0.12),
        topRight: .init(x: 0.86, y: 0.12),
        leftStick: .init(x: 0.18, y: 0.77),
        rightCluster: .init(x: 0.83, y: 0.76),
        bottomCenter: .init(x: 0.50, y: 0.88)
    )

    static let fortniteMobile = TouchControlLayout(
        scale: 1,
        opacity: 0.52,
        buttonScale: 1,
        stickScale: 1,
        topLeft: .init(x: 0.16, y: 0.11),
        topCenter: .init(x: 0.50, y: 0.11),
        topRight: .init(x: 0.84, y: 0.11),
        leftStick: .init(x: 0.17, y: 0.77),
        rightCluster: .init(x: 0.84, y: 0.75),
        bottomCenter: .init(x: 0.50, y: 0.86)
    )

    static let legacyStandard = TouchControlLayout(
        scale: 1,
        opacity: 0.58,
        buttonScale: 1,
        stickScale: 1,
        topLeft: .init(x: 0.14, y: 0.12),
        topCenter: .init(x: 0.50, y: 0.12),
        topRight: .init(x: 0.86, y: 0.12),
        leftStick: .init(x: 0.18, y: 0.80),
        rightCluster: .init(x: 0.83, y: 0.79),
        bottomCenter: .init(x: 0.50, y: 0.92)
    )

    static let legacyFortniteMobile = TouchControlLayout(
        scale: 1.05,
        opacity: 0.52,
        buttonScale: 1.05,
        stickScale: 1,
        topLeft: .init(x: 0.16, y: 0.11),
        topCenter: .init(x: 0.50, y: 0.11),
        topRight: .init(x: 0.84, y: 0.11),
        leftStick: .init(x: 0.17, y: 0.81),
        rightCluster: .init(x: 0.84, y: 0.78),
        bottomCenter: .init(x: 0.50, y: 0.91)
    )

    static let legacyShrunkStandard = TouchControlLayout(
        scale: 0.70,
        opacity: 0.58,
        buttonScale: 1,
        stickScale: 1,
        topLeft: .init(x: 0.14, y: 0.12),
        topCenter: .init(x: 0.50, y: 0.12),
        topRight: .init(x: 0.86, y: 0.12),
        leftStick: .init(x: 0.18, y: 0.77),
        rightCluster: .init(x: 0.83, y: 0.76),
        bottomCenter: .init(x: 0.50, y: 0.88)
    )

    static let legacyShrunkFortniteMobile = TouchControlLayout(
        scale: 0.70,
        opacity: 0.52,
        buttonScale: 1.05,
        stickScale: 1,
        topLeft: .init(x: 0.16, y: 0.11),
        topCenter: .init(x: 0.50, y: 0.11),
        topRight: .init(x: 0.84, y: 0.11),
        leftStick: .init(x: 0.17, y: 0.77),
        rightCluster: .init(x: 0.84, y: 0.75),
        bottomCenter: .init(x: 0.50, y: 0.86)
    )

    static let defaultProfiles: [String: TouchControlLayout] = [
        "default": .standard,
        "fortnite-mobile": .fortniteMobile
    ]

    static func preset(for profile: String) -> TouchControlLayout {
        defaultProfiles[profile] ?? .standard
    }
}

struct StreamVideoProfile: Equatable {
    let width: Int
    let height: Int
    let fps: Int
    let maxBitrateKbps: Int

    var resolutionString: String {
        "\(width)x\(height)"
    }
}

enum StreamSettingsResolver {
    enum StreamResolutionPlan: Int, Comparable {
        case free = 0
        case priority = 1
        case ultimate = 2

        static func < (lhs: StreamResolutionPlan, rhs: StreamResolutionPlan) -> Bool {
            lhs.rawValue < rhs.rawValue
        }

        var label: String? {
            switch self {
            case .free: return nil
            case .priority: return "Priority"
            case .ultimate: return "Ultimate"
            }
        }
    }

    struct StreamResolutionChoice: Identifiable, Equatable {
        let value: String
        let aspectRatio: String
        let tier: String
        let requiredPlan: StreamResolutionPlan

        var id: String { value }

        var label: String {
            value.replacingOccurrences(of: "x", with: " x ")
        }
    }

    static let aspectRatioOptions = ["16:9", "16:10", "4:3", "5:4", "20:9", "21:9", "24:10", "32:9"]

    static let resolutionChoices: [StreamResolutionChoice] = [
        .init(value: "1280x720", aspectRatio: "16:9", tier: "720", requiredPlan: .free),
        .init(value: "1366x768", aspectRatio: "16:9", tier: "768", requiredPlan: .free),
        .init(value: "1600x900", aspectRatio: "16:9", tier: "900", requiredPlan: .free),
        .init(value: "1280x800", aspectRatio: "16:10", tier: "720", requiredPlan: .free),
        .init(value: "1440x900", aspectRatio: "16:10", tier: "900", requiredPlan: .free),
        .init(value: "1680x1050", aspectRatio: "16:10", tier: "1050", requiredPlan: .free),
        .init(value: "1920x1080", aspectRatio: "16:9", tier: "1080", requiredPlan: .free),
        .init(value: "1920x1200", aspectRatio: "16:10", tier: "1080", requiredPlan: .free),
        .init(value: "1024x768", aspectRatio: "4:3", tier: "768", requiredPlan: .free),
        .init(value: "1112x834", aspectRatio: "4:3", tier: "834", requiredPlan: .free),
        .init(value: "1600x1200", aspectRatio: "4:3", tier: "1080", requiredPlan: .free),
        // 4:3 had nothing above 1200 lines, so an iPad's own shape could not get a 1440-class or
        // 4K-class picture. Fewer pixels than 2560x1440 and 3840x2160 respectively.
        .init(value: "1920x1440", aspectRatio: "4:3", tier: "1440", requiredPlan: .priority),
        .init(value: "2048x1536", aspectRatio: "4:3", tier: "1440", requiredPlan: .priority),
        .init(value: "2880x2160", aspectRatio: "4:3", tier: "2160", requiredPlan: .ultimate),
        .init(value: "1280x1024", aspectRatio: "5:4", tier: "1050", requiredPlan: .free),
        .init(value: "1600x720", aspectRatio: "20:9", tier: "720", requiredPlan: .free),
        .init(value: "1680x720", aspectRatio: "21:9", tier: "720", requiredPlan: .free),
        .init(value: "2400x1080", aspectRatio: "20:9", tier: "1080", requiredPlan: .priority),
        .init(value: "2560x1080", aspectRatio: "21:9", tier: "1080", requiredPlan: .priority),
        .init(value: "3840x1080", aspectRatio: "32:9", tier: "1080", requiredPlan: .priority),
        .init(value: "2560x1440", aspectRatio: "16:9", tier: "1440", requiredPlan: .priority),
        .init(value: "2560x1600", aspectRatio: "16:10", tier: "1440", requiredPlan: .priority),
        .init(value: "3200x1440", aspectRatio: "20:9", tier: "1440", requiredPlan: .priority),
        .init(value: "3440x1440", aspectRatio: "21:9", tier: "1440", requiredPlan: .priority),
        .init(value: "5120x1440", aspectRatio: "32:9", tier: "1440", requiredPlan: .priority),
        .init(value: "3840x1600", aspectRatio: "24:10", tier: "1440", requiredPlan: .priority),
        .init(value: "3840x2160", aspectRatio: "16:9", tier: "2160", requiredPlan: .ultimate),
        .init(value: "3456x2160", aspectRatio: "16:10", tier: "2160", requiredPlan: .ultimate),
        .init(value: "4800x2160", aspectRatio: "20:9", tier: "2160", requiredPlan: .ultimate),
        .init(value: "5120x2160", aspectRatio: "21:9", tier: "2160", requiredPlan: .ultimate),
        .init(value: "5120x2880", aspectRatio: "16:9", tier: "2880", requiredPlan: .ultimate)
    ]

    static let bitrateOptionsMbps = [0, 5, 10, 15, 20, 25, 30, 35, 40, 50, 60, 75, 100]

    static func normalizedBitratePreset(_ value: Int) -> Int {
        guard value > 0 else { return 0 }
        return bitrateOptionsMbps.dropFirst().min { left, right in
            abs(left - value) < abs(right - value)
        } ?? 100
    }

    static var resolutionOptions: [(value: String, label: String)] {
        resolutionOptions(for: "16:9")
    }

    static func choices(forAspectRatio aspectRatio: String) -> [StreamResolutionChoice] {
        let normalizedAspect = normalizedAspectRatio(aspectRatio)
        return resolutionChoices.filter { $0.aspectRatio == normalizedAspect }
    }

    static func metalFXResolution(preset: MetalFXQualityPreset, aspectRatio: String,
                                  displaySize: CGSize, stretch: Bool, membershipTier: String?) -> StreamResolutionChoice? {
        guard let scale = preset.inputScale else { return nil }
        return choices(forAspectRatio: aspectRatio).filter { choice in
            guard isResolutionAvailable(choice, membershipTier: membershipTier) else { return false }
            let source = pixelSize(choice.value)
            let target = NativeStreamVideoEffectsPolicy.presentationSize(source: source, display: displaySize, stretch: stretch)
            return NativeStreamVideoEffectsPolicy.canSelectUpscaleResolution(source: source, destination: target)
        }.min { left, right in
            func distance(_ choice: StreamResolutionChoice) -> CGFloat {
                let source = pixelSize(choice.value)
                let target = NativeStreamVideoEffectsPolicy.presentationSize(source: source, display: displaySize, stretch: stretch)
                return abs(source.width / target.width - scale) + abs(source.height / target.height - scale)
            }
            return distance(left) < distance(right)
        }
    }

    static func pixelSize(_ resolution: String) -> CGSize {
        let values = resolution.split(separator: "x").compactMap { Double($0) }
        guard values.count == 2 else { return .zero }
        return CGSize(width: values[0], height: values[1])
    }

    static func resolutionChoice(value: String, aspectRatio: String) -> StreamResolutionChoice? {
        let normalizedAspect = normalizedAspectRatio(aspectRatio)
        return resolutionChoices.first { $0.value == value && $0.aspectRatio == normalizedAspect }
    }

    static func isResolutionAvailable(_ choice: StreamResolutionChoice, membershipTier: String?) -> Bool {
        plan(for: membershipTier) >= choice.requiredPlan
    }

    static func resolutionOptions(for aspectRatio: String) -> [(value: String, label: String)] {
        let choices = choices(forAspectRatio: aspectRatio)
            .map { choice in
                let suffix = choice.requiredPlan.label.map { " (\($0))" } ?? ""
                return (choice.value, "\(choice.label)\(suffix)")
            }
        return [("Auto", "Auto")] + choices
    }

    static let keyboardLayoutOptions: [(value: String, label: String)] = [
        ("en-US", "English (US)"),
        ("en-GB", "English (UK)"),
        ("tr-TR", "Turkish Q"),
        ("de-DE", "German"),
        ("fr-FR", "French"),
        ("es-ES", "Spanish"),
        ("es-MX", "Spanish (Latin America)"),
        ("it-IT", "Italian"),
        ("pt-PT", "Portuguese (Portugal)"),
        ("pt-BR", "Portuguese (Brazil)"),
        ("pl-PL", "Polish"),
        ("ru-RU", "Russian"),
        ("ja-JP", "Japanese"),
        ("ko-KR", "Korean"),
        ("zh-CN", "Chinese (Simplified)"),
        ("zh-TW", "Chinese (Traditional)")
    ]

    static let gameLanguageOptions: [(value: String, label: String)] = [
        ("en_US", "English (US)"),
        ("en_GB", "English (UK)"),
        ("de_DE", "German"),
        ("fr_FR", "French"),
        ("es_ES", "Spanish"),
        ("es_MX", "Spanish (Latin America)"),
        ("it_IT", "Italian"),
        ("pt_PT", "Portuguese (Portugal)"),
        ("pt_BR", "Portuguese (Brazil)"),
        ("ru_RU", "Russian"),
        ("pl_PL", "Polish"),
        ("tr_TR", "Turkish"),
        ("ar_SA", "Arabic"),
        ("ja_JP", "Japanese"),
        ("ko_KR", "Korean"),
        ("zh_CN", "Chinese (Simplified)"),
        ("zh_TW", "Chinese (Traditional)"),
        ("th_TH", "Thai"),
        ("vi_VN", "Vietnamese"),
        ("id_ID", "Indonesian"),
        ("cs_CZ", "Czech"),
        ("el_GR", "Greek"),
        ("hu_HU", "Hungarian"),
        ("ro_RO", "Romanian"),
        ("uk_UA", "Ukrainian"),
        ("nl_NL", "Dutch"),
        ("sv_SE", "Swedish"),
        ("da_DK", "Danish"),
        ("fi_FI", "Finnish"),
        ("no_NO", "Norwegian")
    ]

    static func profile(for settings: AppSettings) -> StreamVideoProfile {
        profile(for: settings, membershipTier: nil)
    }

    static func profile(for settings: AppSettings, membershipTier: String?) -> StreamVideoProfile {
        #if os(tvOS)
        return profile(
            for: settings,
            nativeBounds: .zero,
            nativeScale: 1,
            userInterfaceIdiom: .tv,
            membershipTier: membershipTier
        )
        #else
        return profile(
            for: settings,
            nativeBounds: UIScreen.main.nativeBounds,
            nativeScale: UIScreen.main.nativeScale,
            userInterfaceIdiom: UIDevice.current.userInterfaceIdiom,
            membershipTier: membershipTier
        )
        #endif
    }

    static func settings(
        _ settings: AppSettings,
        applying preset: StreamPreset,
        membershipTier: String? = nil
    ) -> AppSettings {
        var updated = settings
        updated.streamPreset = preset
        guard preset != .custom else { return updated }

        let aspect = normalizedAspectRatio(settings.preferredAspectRatio)
        let maxHeight: Int
        switch preset {
        case .custom: maxHeight = .max
        case .lowDataSaver: maxHeight = 800
        case .recommended, .medium: maxHeight = 1_200
        case .high: maxHeight = 1_600
        }
        let maxPlan = profilePlanLimit(for: membershipTier)
        let choice = choices(forAspectRatio: aspect)
            .filter { $0.requiredPlan <= maxPlan }
            .filter { (parseResolution($0.value)?.height ?? .max) <= maxHeight }
            .max { lhs, rhs in
                let lhsPixels = parseResolution(lhs.value).map { $0.width * $0.height } ?? 0
                let rhsPixels = parseResolution(rhs.value).map { $0.width * $0.height } ?? 0
                return lhsPixels < rhsPixels
            }
            ?? choices(forAspectRatio: aspect).first
            ?? resolutionChoices[0]
        updated.preferredAspectRatio = choice.aspectRatio
        updated.preferredResolution = choice.value
        updated.preferredColorQuality = StreamColorQuality.eightBit420.rawValue
        updated.hdrEnabled = false
        switch preset {
        case .custom:
            break
        case .lowDataSaver:
            updated.preferredFPS = 30
            updated.maxBitrateMbps = 12
            updated.preferredQuality = "Data Saver"
        case .recommended, .medium:
            updated.preferredFPS = 60
            updated.maxBitrateMbps = 35
            updated.preferredQuality = "Balanced"
        case .high:
            // Apple displays currently top out at 120 Hz. Requesting 360 FPS
            // wastes bandwidth and decoder work without a visible benefit.
            updated.preferredFPS = maxPlan >= .ultimate ? 120 : 60
            updated.maxBitrateMbps = 75
            updated.preferredQuality = "Quality"
        }
        return updated
    }

    static func sessionSignature(for settings: AppSettings) -> String {
        sessionSignature(for: settings, profile: profile(for: settings, membershipTier: nil))
    }

    /// The part of a signature that describes the cloud allocation. Bitrate and codec are not
    /// part of the session request; each connection negotiates them. A session that differs only
    /// in those is still the same seat and must be resumed, not stopped and replaced.
    static func allocationSignature(_ signature: String) -> String {
        signature.split(separator: ";")
            .filter { !$0.hasPrefix("bitrate=") && !$0.hasPrefix("codec=") }
            .joined(separator: ";")
    }

    static func sessionSignature(for settings: AppSettings, profile: StreamVideoProfile) -> String {
        let color = colorQuality(for: settings).rawValue
        var signature = [
            "opennow-ios-stream-v2",
            "res=\(profile.width)x\(profile.height)",
            "fps=\(profile.fps)",
            "bitrate=\(profile.maxBitrateKbps / 1000)",
            "codec=\(settings.preferredCodec.uppercased())",
            "transport=\(settings.experimentalNativeNVSTEnabled ? "nvst" : "webrtc")",
            "color=\(color)",
            "hdr=\(settings.hdrEnabled ? 1 : 0)",
            "l4s=\(settings.enableL4S ? 1 : 0)",
            "keyboard=\(settings.keyboardLayout.trimmingCharacters(in: .whitespacesAndNewlines))",
            "language=\(settings.gameLanguage.trimmingCharacters(in: .whitespacesAndNewlines))"
        ]
        // Changing the allocation identity needs a new host session, even if
        // resolution, codec and the saved touch preference are unchanged.
        if requiresDesktopColorProvisioning(for: settings) {
            signature.append("provisioning=desktop-444-v3")
            signature.append("desktopTouch=\(settings.experimentalDesktop444TouchEnabled ? settings.touch.nativeTouchMode.rawValue : "off")")
        }
        return signature.joined(separator: ";")
    }

    static func profile(
        for settings: AppSettings,
        nativeBounds: CGRect,
        nativeScale: CGFloat,
        userInterfaceIdiom: UIUserInterfaceIdiom,
        membershipTier: String? = nil
    ) -> StreamVideoProfile {
        let aspectRatio = normalizedAspectRatio(settings.preferredAspectRatio)
        let maxPlan = profilePlanLimit(for: membershipTier)
        let fps = min(normalizedFPS(settings.preferredFPS), maxPlan >= .ultimate ? 120 : 60)
        let normalizedResolution = normalizedResolution(
            settings.preferredResolution,
            aspectRatio: aspectRatio,
            maxPlan: maxPlan
        )
        let requestedResolution = parseResolution(normalizedResolution)
        let base = requestedResolution ?? automaticResolution(
            settings: settings,
            aspectRatio: aspectRatio,
            nativeBounds: nativeBounds,
            nativeScale: nativeScale,
            userInterfaceIdiom: userInterfaceIdiom,
            maxPlan: maxPlan
        )
        let bitrateMbps = normalizedMaxBitrateMbps(settings.maxBitrateMbps)
            ?? automaticBitrateMbps(width: base.width, height: base.height, fps: fps, quality: settings.preferredQuality)
        return StreamVideoProfile(
            width: base.width,
            height: base.height,
            fps: fps,
            maxBitrateKbps: max(5_000, bitrateMbps * 1_000)
        )
    }

    static func normalizedKeyboardLayout(_ value: String) -> String {
        keyboardLayoutOptions.contains(where: { $0.value == value }) ? value : "en-US"
    }

    static func normalizedGameLanguage(_ value: String) -> String {
        gameLanguageOptions.contains(where: { $0.value == value }) ? value : "en_US"
    }

    static func normalizedAspectRatio(_ value: String) -> String {
        aspectRatioOptions.contains(value) ? value : "16:9"
    }

    /// The bitrates a link may ask for. `normalizeStreamDefaults` then snaps to a preset.
    static let externalBitrateRangeMbps = 5...150

    static func externalResolutionChoice(_ value: String) -> (value: String, aspectRatio: String?)? {
        guard let size = parseResolution(value) else { return nil }
        let resolution = "\(size.width)x\(size.height)"
        let known = resolutionChoices.first { $0.value == resolution }
        // Any app or web page can open a link, so a custom size must be one a stream can use.
        guard known != nil || (size.width >= 640 && size.height >= 360
            && size.width.isMultiple(of: 2) && size.height.isMultiple(of: 2)) else { return nil }
        return (resolution, known?.aspectRatio)
    }

    static func normalizedResolution(_ value: String, aspectRatio: String) -> String {
        normalizedResolution(value, aspectRatio: aspectRatio, maxPlan: .ultimate)
    }

    static func normalizedResolution(
        _ value: String,
        aspectRatio: String,
        maxPlan: StreamResolutionPlan
    ) -> String {
        guard value != "Auto" else { return "Auto" }
        let normalizedAspect = normalizedAspectRatio(aspectRatio)
        if let exact = resolutionChoices.first(where: { $0.value == value && $0.aspectRatio == normalizedAspect }),
           exact.requiredPlan <= maxPlan {
            return value
        }
        if resolutionChoices.allSatisfy({ $0.value != value }),
           let parsed = parseResolution(value),
           customResolutionIsAvailable(width: parsed.width, height: parsed.height, maxPlan: maxPlan) {
            return "\(parsed.width)x\(parsed.height)"
        }
        let requestedTier = resolutionChoices.first(where: { $0.value == value })?.tier
            ?? resolutionTier(forHeight: parseResolution(value)?.height ?? 1080)
        if let preferred = preferredResolutionByTierAndAspect[requestedTier]?[normalizedAspect],
           resolutionChoices.contains(where: { $0.value == preferred && $0.requiredPlan <= maxPlan }) {
            return preferred
        }
        let requestedPixels = parseResolution(value).map { $0.width * $0.height } ?? (1920 * 1080)
        return resolutionChoices
            .filter { $0.aspectRatio == normalizedAspect && $0.requiredPlan <= maxPlan }
            .min { lhs, rhs in
                let lhsPixels = parseResolution(lhs.value).map { $0.width * $0.height } ?? 0
                let rhsPixels = parseResolution(rhs.value).map { $0.width * $0.height } ?? 0
                let lhsDistance = abs(lhsPixels - requestedPixels)
                let rhsDistance = abs(rhsPixels - requestedPixels)
                return lhsDistance == rhsDistance ? lhsPixels < rhsPixels : lhsDistance < rhsDistance
            }?
            .value ?? "1920x1080"
    }

    static func customResolutionIsAvailable(
        width: Int,
        height: Int,
        membershipTier: String?
    ) -> Bool {
        customResolutionIsAvailable(width: width, height: height, maxPlan: plan(for: membershipTier))
    }

    private static func customResolutionIsAvailable(
        width: Int,
        height: Int,
        maxPlan: StreamResolutionPlan
    ) -> Bool {
        guard width > 0, height > 0 else { return false }
        let available = resolutionChoices.filter { $0.requiredPlan <= maxPlan }
        guard !available.isEmpty else { return false }
        let parsed = available.compactMap { parseResolution($0.value) }
        guard let maxWidth = parsed.map(\.width).max(),
              let maxHeight = parsed.map(\.height).max(),
              let maxPixels = parsed.map({ $0.width * $0.height }).max() else {
            return false
        }
        return width <= maxWidth && height <= maxHeight && width * height <= maxPixels
    }

    static func plan(for membershipTier: String?) -> StreamResolutionPlan {
        let normalized = normalizedMembershipKey(membershipTier)
        if normalized.contains("ULTIMATE") || normalized.contains("RTX3080") {
            return .ultimate
        }
        if normalized.contains("PREMIUM")
            || normalized.contains("PRIORITY")
            || normalized.contains("PERFORMANCE")
            || normalized.contains("FOUNDERS") {
            return .priority
        }
        return .free
    }

    static func isHDRAvailable(subscription: SubscriptionSnapshot?, fallbackMembershipTier: String?) -> Bool {
        plan(for: subscription?.membershipTier ?? fallbackMembershipTier) >= .ultimate
    }

    static func colorQuality(for settings: AppSettings) -> StreamColorQuality {
        let color = StreamColorQuality(rawValue: settings.preferredColorQuality) ?? .eightBit420
        guard settings.hdrEnabled, color.bitDepth < 10 else { return color }
        return color == .eightBit444 ? .tenBit444 : .tenBit420
    }

    /// An explicit picker choice takes priority over the preceding HDR preference.
    /// Keep legacy decoding/launch promotion separate from new user selections.
    static func selectingColor(_ color: StreamColorQuality, in settings: AppSettings) -> AppSettings {
        var updated = settings
        updated.preferredColorQuality = color.rawValue
        updated.streamPreset = .custom
        if color.bitDepth < 10 { updated.hdrEnabled = false }
        if color.chromaFormat == 2 && updated.experimentalNativeNVSTEnabled {
            updated.preferredCodec = "H265"
        }
        return updated
    }

    static func selectingHDR(_ enabled: Bool, in settings: AppSettings,
                             h265Available: Bool) -> AppSettings {
        var updated = settings
        updated.hdrEnabled = enabled
        updated.streamPreset = .custom
        if enabled {
            updated.preferredColorQuality = colorQuality(for: updated).rawValue
            if h265Available { updated.preferredCodec = "H265" }
        }
        return updated
    }

    static func remoteColorMatches(color: StreamColorQuality?, hdr: Bool?, settings: AppSettings) -> Bool {
        (color == nil || color == colorQuality(for: settings)) && (hdr == nil || hdr == settings.hdrEnabled)
    }

    static func requiresDesktopColorProvisioning(for settings: AppSettings) -> Bool {
        settings.experimentalNativeNVSTEnabled && colorQuality(for: settings).chromaFormat == 2
    }

    private static func profilePlanLimit(for membershipTier: String?) -> StreamResolutionPlan {
        guard let membershipTier,
              !membershipTier.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return .ultimate
        }
        return plan(for: membershipTier)
    }

    private static func normalizedFPS(_ value: Int) -> Int {
        min(max(value, 30), 120)
    }

    private static func parseResolution(_ value: String) -> (width: Int, height: Int)? {
        guard value != "Auto" else { return nil }
        let parts = value.split(separator: "x", maxSplits: 1).map(String.init)
        guard parts.count == 2,
              let width = Int(parts[0]),
              let height = Int(parts[1]),
              (1...16_384).contains(width),
              (1...16_384).contains(height) else {
            return nil
        }
        return (width, height)
    }

    private static func automaticResolution(
        settings: AppSettings,
        aspectRatio: String,
        nativeBounds: CGRect,
        nativeScale: CGFloat,
        userInterfaceIdiom: UIUserInterfaceIdiom,
        maxPlan: StreamResolutionPlan
    ) -> (width: Int, height: Int) {
        let longSide = max(nativeBounds.width, nativeBounds.height)
        let shortSide = min(nativeBounds.width, nativeBounds.height)
        let supports1440 = longSide >= 2500 || shortSide >= 1400 || nativeScale >= 3.0
        let prefersQuality = settings.preferredQuality.caseInsensitiveCompare("Quality") == .orderedSame

        let tier: String
        if maxPlan >= .priority, userInterfaceIdiom == .pad, prefersQuality, supports1440 {
            tier = "1440"
        } else if userInterfaceIdiom == .pad || userInterfaceIdiom == .tv {
            tier = "1080"
        } else {
            tier = "720"
        }
        let value = [tier, "1080", "900", "720"]
            .compactMap { preferredResolutionByTierAndAspect[$0]?[aspectRatio] }
            .first { candidate in
                resolutionChoices.contains { $0.value == candidate && $0.requiredPlan <= maxPlan }
            }
            ?? preferredResolutionByTierAndAspect["1080"]?["16:9"]
            ?? "1920x1080"
        return parseResolution(value) ?? (1920, 1080)
    }

    private static func automaticBitrateMbps(width: Int, height: Int, fps: Int, quality: String) -> Int {
        let pixels = width * height
        let qualityKey = quality.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let base: Int

        if pixels >= 3840 * 2160 {
            base = qualityKey == "data saver" ? 35 : (qualityKey == "quality" ? 75 : 50)
        } else if pixels >= 2560 * 1440 {
            base = qualityKey == "data saver" ? 18 : (qualityKey == "quality" ? 36 : 28)
        } else if pixels >= 1920 * 1080 {
            base = qualityKey == "data saver" ? 12 : (qualityKey == "quality" ? 24 : 18)
        } else {
            base = qualityKey == "data saver" ? 9 : (qualityKey == "quality" ? 18 : 13)
        }

        let fpsAdjusted = fps > 60 ? Int((Double(base) * 1.35).rounded()) : base
        return min(max(fpsAdjusted, 5), 100)
    }

    private static func normalizedMaxBitrateMbps(_ value: Int) -> Int? {
        guard value > 0 else { return nil }
        return min(max(value, 5), 150)
    }

    private static func resolutionTier(forHeight height: Int) -> String {
        switch height {
        case 2600...: return "2880"
        case 2000...: return "2160"
        case 1320...: return "1440"
        case 1120...: return "1080"
        case 975...: return "1050"
        case 850...: return "900"
        case 800...: return "834"
        case 740...: return "768"
        default: return "720"
        }
    }

    private static let preferredResolutionByTierAndAspect: [String: [String: String]] = [
        "720": ["16:9": "1280x720", "16:10": "1280x800", "4:3": "1024x768", "20:9": "1600x720", "21:9": "1680x720"],
        "768": ["16:9": "1366x768", "4:3": "1024x768"],
        "834": ["4:3": "1112x834"],
        "900": ["16:9": "1600x900", "16:10": "1440x900"],
        "1050": ["16:10": "1680x1050", "5:4": "1280x1024"],
        "1080": ["16:9": "1920x1080", "16:10": "1920x1200", "4:3": "1600x1200", "20:9": "2400x1080", "21:9": "2560x1080", "32:9": "3840x1080"],
        "1440": ["16:9": "2560x1440", "16:10": "2560x1600", "4:3": "2048x1536", "20:9": "3200x1440", "21:9": "3440x1440", "24:10": "3840x1600", "32:9": "5120x1440"],
        "2160": ["16:9": "3840x2160", "16:10": "3456x2160", "4:3": "2880x2160", "20:9": "4800x2160", "21:9": "5120x2160"],
        "2880": ["16:9": "5120x2880"]
    ]
}

enum OpenNOWPlatform {
    #if os(tvOS)
    static let supportsNativeOAuth = true
    static let supportsEmbeddedStreamer = true
    static let displayName = "tvOS"
    static let authUnavailableReason = ""
    static let streamingUnavailableReason = ""
    #else
    static let supportsNativeOAuth = true
    static let supportsEmbeddedStreamer = true
    static let displayName = "iOS"
    static let authUnavailableReason = ""
    static let streamingUnavailableReason = ""
    #endif

    /// Hardware identifier such as `iPhone16,1`. `UIDevice.model` only ever says "iPhone", which
    /// is useless in a bug report — decoder behaviour differs sharply between generations.
    static let modelIdentifier: String = {
        #if targetEnvironment(simulator)
        return ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] ?? "Simulator"
        #else
        var systemInfo = utsname()
        uname(&systemInfo)
        let identifier = withUnsafeBytes(of: &systemInfo.machine) { buffer -> String in
            let bytes = buffer.prefix { $0 != 0 }
            return String(decoding: bytes, as: UTF8.self)
        }
        return identifier.isEmpty ? "Unknown" : identifier
        #endif
    }()
}

private enum GFNConstants {
    static let serviceUrlsEndpoint = URL(string: "https://pcs.geforcenow.com/v1/serviceUrls")!
    static let tokenEndpoint = URL(string: "https://login.nvidia.com/token")!
    static let userInfoEndpoint = URL(string: "https://login.nvidia.com/userinfo")!
    static let authEndpoint = URL(string: "https://login.nvidia.com/authorize")!
    static let deviceAuthorizationEndpoint = URL(string: "https://login.nvidia.com/device/authorize")!
    static let clientTokenEndpoint = URL(string: "https://login.nvidia.com/client_token")!
    static let mesEndpoint = URL(string: "https://mes.geforcenow.com/v4/subscriptions")!
    static let graphQL = "https://games.geforce.com/graphql"
    static let accountLinkingBase = URL(string: "https://als.geforcenow.com/v1")!

    static let clientId = "ZU7sPN-miLujMD95LfOQ453IB0AtjM8sMyvgJ9wCXEQ"
    static let deviceCodeClientId = "q61ddeJrVt7O90Nl-P-N7I36yctih4Ml6FyXLrb6j-U"
    static let accountLinkingClientId = "gfn-pc"
    static let accountLinkingRedirectUri = "http://localhost:2259/"
    static let scopes = "openid consent email tk_client age"
    static let defaultProvider = LoginProvider(
        idpId: "PDiAhv2kJTFeQ7WOPqiQ2tRZ7lGhR2X11dXvM4TZSxg",
        code: "NVIDIA",
        displayName: "NVIDIA",
        streamingServiceUrl: "https://prod.cloudmatchbeta.nvidiagrid.net/",
        priority: 0
    )
    static let lcarsClientId = "ec7e38d4-03af-4b58-b131-cfb0495903ab"
    static let gfnClientVersion = "2.0.88.129"
    static let panelsQueryHash = "46ec15f267a056e7d5e46e629efa929529e5e7542a4850faece90b9f8fa5f810"
    static let appMetadataQueryHash = "39187e85b6dcf60b7279a5f233288b0a8b69a8b1dbcfb5b25555afdcb988f0d7"
    static let userAgent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36 NVIDIACEFClient/HEAD/debb5919f6 GFN-PC/2.0.88.129"
    /// The user agent the official GeForce NOW Android client sends for a touch session. It travels
    /// with the touch CloudMatch identity in `StreamDeviceProfile`; the two are one signal and must
    /// not be set independently.
    static let touchUserAgent = "GFN-PC/22.0 (Android-Generic-Touch 14) PGC/3.8 (6.36.38319306) okhttp/4.12.0"
    static let oauthRedirectUri = "http://localhost:2259"
    static let oauthCallbackScheme = "opennowios"
    static let oauthRedirectPort: UInt16 = 2259
    static let sessionModifyActionAdUpdate = 6
    static let streamSettingsMetadataKey = "OpenNOWStreamSettingsSignature"
    static let storageAddonType = "STORAGE"
    static let storageAddonSubType = "PERMANENT_STORAGE"
    static let totalStorageSizeAttribute = "TOTAL_STORAGE_SIZE_IN_GB"
    static let usedStorageSizeAttribute = "USED_STORAGE_SIZE_IN_GB"
    static let storageMetroRegionAttribute = "STORAGE_METRO_REGION"
    static let storageMetroRegionNameAttribute = "STORAGE_METRO_REGION_NAME"
    static let storageManagementURL = URL(string: "https://gfn.link/cloudstorage")!
    static let storageResetURL = URL(string: "https://gfn.link/resetstorage")!
    static let storageAddURL = URL(string: "https://gfn.link/addstorage")!
    static let accountHelpURL = URL(string: "https://gfn.link/5399")!
}

private enum TVAuthDiagnostics {
    static let notificationName = Notification.Name("OpenNOW.TVAuthDiagnostics")

    #if os(tvOS)
    private static let logger = Logger(subsystem: "OpenNOWiOS", category: "TVAuth")

    static func record(_ message: String) {
        logger.notice("\(message, privacy: .public)")
        NotificationCenter.default.post(
            name: notificationName,
            object: nil,
            userInfo: ["message": message]
        )
    }
    #else
    static func record(_ message: String) {}
    #endif
}

private func oauthCallbackQueryItems(from url: URL) -> [URLQueryItem] {
    URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
}

private func oauthCallbackHasResult(_ url: URL) -> Bool {
    let queryItems = oauthCallbackQueryItems(from: url)
    let hasCode = queryItems.contains(where: { $0.name == "code" && !($0.value ?? "").isEmpty })
    let hasError = queryItems.contains(where: { $0.name == "error" && !($0.value ?? "").isEmpty })
    return hasCode || hasError
}

private func summarizeOAuthCallback(_ url: URL) -> String {
    let components = URLComponents(url: url, resolvingAgainstBaseURL: false)
    let scheme = components?.scheme ?? url.scheme ?? "unknown"
    let host = components?.host ?? url.host ?? "-"
    let rawPath = components?.path ?? url.path
    let path = rawPath.isEmpty ? "/" : rawPath
    let queryKeys = (components?.queryItems ?? [])
        .map(\.name)
        .sorted()
        .joined(separator: ",")
    let querySummary = queryKeys.isEmpty ? "none" : queryKeys
    return "\(scheme)://\(host)\(path) queryKeys=[\(querySummary)]"
}

/// CloudMatch's control address is a queue endpoint, never a media/signaling address.
enum SessionControlRouting {
    static func baseURL(host rawHost: String?, port: Int?) -> String? {
        guard port == nil || port == 443 else { return nil }
        var host = rawHost?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        while host.hasSuffix(".") { host.removeLast() }
        let pattern = #"^np-[a-z0-9]+(?:-[a-z0-9]+)+\.(?:cloudmatchbeta|cloudmatch)\.nvidiagrid\.net$"#
        guard host.range(of: pattern, options: .regularExpression) != nil else { return nil }
        return "https://\(host)"
    }

    static func readyDetailsBase(for session: ActiveSession) -> String? {
        guard session.status == 2 || session.status == 3,
              let launchHost = URL(string: session.streamingBaseUrl)?.host,
              launchHost.hasSuffix(".cloudmatchbeta.nvidiagrid.net") || launchHost.hasSuffix(".cloudmatch.nvidiagrid.net"),
              let server = normalizedEndpointHost(from: session.serverIp),
              !server.contains("cloudmatchbeta.nvidiagrid.net"),
              !server.contains("cloudmatch.nvidiagrid.net"),
              let url = URL(string: "https://\(server)"), url.host != nil else { return nil }
        return url.absoluteString
    }

    static func pollBase(for session: ActiveSession) -> String {
        guard let launchHost = URL(string: session.streamingBaseUrl)?.host?.lowercased(),
              launchHost.hasSuffix(".cloudmatchbeta.nvidiagrid.net")
                || launchHost.hasSuffix(".cloudmatch.nvidiagrid.net"),
              let controlBase = session.sessionControlBaseUrl,
              let controlURL = URL(string: controlBase),
              controlURL.scheme == "https",
              controlURL.port == nil || controlURL.port == 443,
              controlURL.path.isEmpty || controlURL.path == "/",
              controlURL.query == nil,
              controlURL.fragment == nil,
              let validated = baseURL(host: controlURL.host, port: controlURL.port) else {
            return session.streamingBaseUrl
        }
        return validated
    }
}

enum CatalogQueryPolicy {
    static let libraryFilter: [String: Any] = ["variants": ["gfn": ["library": ["status": ["notEquals": "NOT_OWNED"]]]]]
    static func isRegistryMiss(_ message: String) -> Bool {
        message.localizedCaseInsensitiveContains("PersistedQueryNotFound")
            || message.localizedCaseInsensitiveContains("PERSISTED_QUERY_NOT_FOUND")
    }
}

enum LibraryGameCollection {
    /// The library query and full catalog can disagree during store sync. Retain owned variants
    /// returned by either response without treating every playable/free game as owned.
    static func games(synced: [CloudGame], catalog: [CloudGame], imported: [CloudGame]) -> [CloudGame] {
        var seen = Set<String>()
        let owned = catalog.filter { $0.launchOptions.contains(where: \.isOwned) }
        return (synced + owned + imported).filter { seen.insert(catalogStableGameKey($0)).inserted }
    }
}

enum QueueSessionPhase {
    static func isPastQueue(_ session: ActiveSession) -> Bool {
        session.status == 2 || session.status == 3 || isSettingUp(session)
    }
    static func isQueued(_ session: ActiveSession) -> Bool {
        guard session.status == 1 else { return false }
        if isSessionAdsRequired(session.adState) || session.seatSetupStep == 1 { return true }
        return (session.queuePosition ?? 0) > 1
            || ((session.queuePosition ?? 0) == 1 && (session.seatSetupStep ?? 0) < 3)
    }

    static func isSettingUp(_ session: ActiveSession) -> Bool {
        session.status == 1 && !isQueued(session) && (3...5).contains(session.seatSetupStep ?? 0)
    }
}

enum CloudMatchQueueStatus {
    static func isAbandoned(_ requestStatus: [String: Any]?) -> Bool {
        let code = requestStatus?["statusCode"] as? Int
        let description = (requestStatus?["statusDescription"] as? String)?.uppercased() ?? ""
        let unified = (requestStatus?["unifiedErrorCode"] as? String)?.uppercased() ?? ""
        return code == 69 || description.contains("SESSION_REQUEST_IN_QUEUE_ABANDONED") || unified == "4A8C300F"
    }
}

func normalizeGameStore(_ store: String) -> String {
    store
        .uppercased()
        .components(separatedBy: CharacterSet(charactersIn: " -"))
        .filter { !$0.isEmpty }
        .joined(separator: "_")
}

func gameStoreDisplayName(_ store: String) -> String {
    let parts = store
        .split(separator: ",")
        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        .filter { !$0.isEmpty }
    let normalizedParts = parts.isEmpty ? [store.trimmingCharacters(in: .whitespacesAndNewlines)] : parts
    let labels = normalizedParts.map { part -> String in
        switch normalizeGameStore(part) {
        case "EPIC", "EGS", "EPIC_GAMES_STORE":
            return "Epic"
        case "STEAM":
            return "Steam"
        case "XBOX", "XBOX_GAME_PASS", "GAME_PASS":
            return "Xbox"
        case "MICROSOFT", "MICROSOFT_STORE":
            return "Microsoft Store"
        case "UBISOFT", "UBISOFT_CONNECT":
            return "Ubisoft Connect"
        case "EA", "EA_APP", "ORIGIN":
            return "EA app"
        case "GOG", "GOG_COM":
            return "GOG"
        case "BATTLENET", "BATTLE_NET", "BLIZZARD":
            return "Battle.net"
        case "RIOT", "RIOT_CLIENT", "RIOT_GAMES":
            return "Riot"
        case "ROCKSTAR", "ROCKSTAR_GAMES", "ROCKSTAR_GAMES_LAUNCHER":
            return "Rockstar"
        case "GOOGLE_PLAY", "PLAY_STORE", "ANDROID":
            return "Google Play"
        case "AMAZON", "AMAZON_GAMES":
            return "Amazon Games"
        default:
            let words = part
                .replacingOccurrences(of: "_", with: " ")
                .lowercased()
                .split(separator: " ")
                .map { String($0.prefix(1)).uppercased() + String($0.dropFirst()) }
            return words.joined(separator: " ").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? "Unknown"
                : words.joined(separator: " ")
        }
    }
    return Array(Set(labels)).sorted().joined(separator: " / ")
}

func gameMetadataDisplayLabel(_ rawValue: String) -> String {
    let trimmed = rawValue.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return "" }

    var normalized = trimmed
    let uppercase = normalized.uppercased()
    if uppercase.hasPrefix("GFN_") || uppercase.hasPrefix("GAME_") {
        normalized = String(normalized.dropFirst(4))
    }

    normalized = normalized
        .replacingOccurrences(of: "_", with: " ")
        .replacingOccurrences(of: "-", with: " ")
    normalized = normalized
        .split(whereSeparator: { $0.isWhitespace })
        .map(String.init)
        .joined(separator: " ")
        .trimmingCharacters(in: .whitespacesAndNewlines)

    let key = normalized
        .lowercased()
        .components(separatedBy: CharacterSet.alphanumerics.inverted)
        .filter { !$0.isEmpty }
        .joined()
    if key.isEmpty || key == "na" || key == "unknown" || key == "none" {
        return ""
    }

    switch key {
    case "readytoplay":
        return "Ready to Play"
    case "installtoplay":
        return "Install to Play"
    case "fullgame":
        return "Full Game"
    case "singleplayer":
        return "Single-player"
    case "multiplayer":
        return "Multiplayer"
    case "mousekeyboard", "keyboardmouse":
        return "Mouse and Keyboard"
    case "gamepad":
        return "Gamepad"
    case "dualshock4", "dualshock4gamepad":
        return "DualShock 4"
    case "dualsense", "dualsensegamepad":
        return "DualSense"
    case "nvidia":
        return "NVIDIA"
    default:
        break
    }

    let alwaysUppercase: Set<String> = ["pc", "vr", "dlc", "hdr", "rtx", "fps", "pvp", "pve", "mmo", "rpg"]
    return normalized
        .split(separator: " ")
        .map { word -> String in
            let lower = word.lowercased()
            if alwaysUppercase.contains(lower) {
                return lower.uppercased()
            }
            if lower == "ios" {
                return "iOS"
            }
            if lower == "macos" {
                return "macOS"
            }
            return String(lower.prefix(1)).uppercased() + String(lower.dropFirst())
        }
        .joined(separator: " ")
}

func gameMetadataDisplayLabels(_ rawValues: [String]) -> [String] {
    var seen: Set<String> = []
    var labels: [String] = []
    for rawValue in rawValues {
        let parts = rawValue
            .split(separator: ",")
            .map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        for part in parts.isEmpty ? [rawValue] : parts {
            let label = gameMetadataDisplayLabel(part)
            guard !isNoisyGameMetadataLabel(label) else { continue }
            let key = label.lowercased()
            guard !seen.contains(key) else { continue }
            seen.insert(key)
            labels.append(label)
        }
    }
    return labels
}

private func isNoisyGameMetadataLabel(_ label: String) -> Bool {
    let normalized = label
        .trimmingCharacters(in: .whitespacesAndNewlines)
        .lowercased()
        .components(separatedBy: CharacterSet.alphanumerics.inverted)
        .filter { !$0.isEmpty }
        .joined()
    return normalized.isEmpty || normalized == "na" || normalized == "n/a" || normalized == "unknown" || normalized == "none"
}

private func normalizedMembershipKey(_ membershipTier: String?) -> String {
    (membershipTier ?? "")
        .uppercased()
        .components(separatedBy: CharacterSet.alphanumerics.inverted)
        .joined()
}

private func membershipTierIsFree(_ membershipTier: String?) -> Bool {
    let normalized = normalizedMembershipKey(membershipTier)
    return normalized.isEmpty || normalized == "FREE" || normalized.contains("FREETIER")
}

private func membershipTierRequiresPaid(_ membershipTier: String?) -> Bool {
    let normalized = normalizedMembershipKey(membershipTier)
    guard !normalized.isEmpty else { return false }
    return normalized.contains("PREMIUM")
        || normalized.contains("PRIORITY")
        || normalized.contains("PERFORMANCE")
        || normalized.contains("FOUNDERS")
        || normalized.contains("ULTIMATE")
        || normalized.contains("RTX3080")
}

typealias TVOSOAuthPresenter = @MainActor @Sendable (_ url: URL, _ callbackScheme: String) async throws -> URL

enum SessionAdAction: String, Codable {
    case start
    case pause
    case resume
    case finish
    case cancel
}

/// Checked continuations trap the process if a framework callback races a synchronous failure.
/// `ASWebAuthenticationSession.start()` can return false while its completion handler is still
/// delivered, so every exit goes through this one-shot gate.
final class OAuthCompletionGate: @unchecked Sendable {
    private let lock = NSLock()
    private var completed = false

    func claim() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard !completed else { return false }
        completed = true
        return true
    }
}

private final class OAuthWebAuthenticator: NSObject {
    private var session: ASWebAuthenticationSession?

    func authenticate(
        url: URL,
        callbackScheme: String,
        prefersEphemeralBrowserSession: Bool
    ) async throws -> URL {
        try await withCheckedThrowingContinuation { continuation in
            let completionGate = OAuthCompletionGate()
            let complete: @Sendable (Result<URL, Error>) -> Void = { result in
                guard completionGate.claim() else { return }
                continuation.resume(with: result)
            }
            TVAuthDiagnostics.record(
                "Preparing ASWebAuthenticationSession host=\(url.host ?? "unknown") callbackScheme=\(callbackScheme)"
            )
            let authSession: ASWebAuthenticationSession
            #if os(tvOS)
            authSession = ASWebAuthenticationSession(
                url: url,
                callbackURLScheme: nil
            ) { callbackURL, error in
                if let callbackURL {
                    TVAuthDiagnostics.record("Auth session completed with \(summarizeOAuthCallback(callbackURL))")
                    complete(.success(callbackURL))
                    return
                }
                let authError = error ?? NSError(
                    domain: "OpenNOWAuth", code: 1,
                    userInfo: [NSLocalizedDescriptionKey: "Authentication cancelled"]
                )
                TVAuthDiagnostics.record("Auth session ended with error: \(authError.localizedDescription)")
                complete(.failure(authError))
            }
            #else
            authSession = ASWebAuthenticationSession(
                url: url,
                callbackURLScheme: callbackScheme
            ) { callbackURL, error in
                if let callbackURL {
                    TVAuthDiagnostics.record("Auth session completed with \(summarizeOAuthCallback(callbackURL))")
                    complete(.success(callbackURL))
                    return
                }
                let authError = error ?? NSError(
                    domain: "OpenNOWAuth", code: 1,
                    userInfo: [NSLocalizedDescriptionKey: "Authentication cancelled"]
                )
                TVAuthDiagnostics.record("Auth session ended with error: \(authError.localizedDescription)")
                complete(.failure(authError))
            }
            authSession.presentationContextProvider = self
            authSession.prefersEphemeralWebBrowserSession = prefersEphemeralBrowserSession
            #endif
            self.session = authSession
            TVAuthDiagnostics.record("Starting ASWebAuthenticationSession canStart=\(authSession.canStart).")
            if !authSession.start() {
                TVAuthDiagnostics.record("ASWebAuthenticationSession failed to start.")
                complete(.failure(NSError(
                    domain: "OpenNOWAuth", code: 2,
                    userInfo: [NSLocalizedDescriptionKey: "Could not start sign-in session"])))
            }
        }
    }

    func cancel() {
        #if !os(tvOS)
        session?.cancel()
        #endif
        session = nil
    }
}

#if !os(tvOS)
extension OAuthWebAuthenticator: ASWebAuthenticationPresentationContextProviding {
    nonisolated func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        if Thread.isMainThread {
            return MainActor.assumeIsolated {
                Self.activePresentationAnchor()
            }
        }

        return DispatchQueue.main.sync {
            MainActor.assumeIsolated {
                Self.activePresentationAnchor()
            }
        }
    }

    @MainActor
    private static func activePresentationAnchor() -> ASPresentationAnchor {
        let foregroundScene = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }
        let scene = foregroundScene ?? UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first

        if let keyWindow = scene?.windows.first(where: { $0.isKeyWindow }) {
            return keyWindow
        }
        if let window = scene?.windows.first {
            return window
        }

        return ASPresentationAnchor()
    }
}
#endif

private final class OAuthLoopbackServer: @unchecked Sendable {
    private let queue = DispatchQueue(label: "OpenNOW.OAuthLoopback")
    private var listener: NWListener?
    private var continuation: CheckedContinuation<URL, Error>?
    private var didComplete = false

    func waitForCallback(port: UInt16, timeoutSeconds: TimeInterval = 300) async throws -> URL {
        try await withCheckedThrowingContinuation { continuation in
            queue.async { [weak self] in
                guard let self else {
                    continuation.resume(
                        throwing: NSError(
                            domain: "OpenNOW.Auth",
                            code: 10,
                            userInfo: [NSLocalizedDescriptionKey: "OAuth callback listener was released."]
                        )
                    )
                    return
                }

                guard !self.didComplete else {
                    continuation.resume(
                        throwing: NSError(
                            domain: "OpenNOW.Auth",
                            code: 10,
                            userInfo: [NSLocalizedDescriptionKey: "OAuth callback listener already completed."]
                        )
                    )
                    return
                }

                self.continuation = continuation
                do {
                    let listener = try NWListener(using: .tcp, on: NWEndpoint.Port(rawValue: port)!)
                    self.listener = listener

                    listener.stateUpdateHandler = { [weak self] state in
                        guard let self else { return }
                        if case .failed(let error) = state {
                            TVAuthDiagnostics.record("Loopback listener failed: \(error.localizedDescription)")
                            self.complete(with: .failure(error))
                        }
                    }

                    listener.newConnectionHandler = { [weak self] connection in
                        self?.handle(connection)
                    }

                    listener.start(queue: self.queue)
                    TVAuthDiagnostics.record("Loopback listener started on http://localhost:\(port)")

                    self.queue.asyncAfter(deadline: .now() + timeoutSeconds) { [weak self] in
                        self?.complete(
                            with: .failure(
                                NSError(
                                    domain: "OpenNOW.Auth",
                                    code: 11,
                                    userInfo: [NSLocalizedDescriptionKey: "Timed out waiting for OAuth callback."]
                                )
                            )
                        )
                    }
                } catch {
                    self.complete(with: .failure(error))
                }
            }
        }
    }

    private func handle(_ connection: NWConnection) {
        connection.start(queue: queue)
        connection.receive(minimumIncompleteLength: 1, maximumLength: 8192) { [weak self] data, _, _, _ in
            guard let self else { return }
            let requestText = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
            let firstLine = requestText
                .split(separator: "\n", maxSplits: 1)
                .first
                .map { String($0) } ?? ""
            let path = firstLine
                .split(separator: " ", omittingEmptySubsequences: true)
                .dropFirst()
                .first
                .map { String($0) } ?? "/"

            let callbackURL = URL(string: "http://localhost\(path)") ?? URL(string: GFNConstants.oauthRedirectUri)!
            let queryItems = URLComponents(url: callbackURL, resolvingAgainstBaseURL: false)?.queryItems ?? []
            let hasCode = queryItems.contains(where: { $0.name == "code" && !($0.value ?? "").isEmpty })
            let hasError = queryItems.contains(where: { $0.name == "error" && !($0.value ?? "").isEmpty })

            if hasCode || hasError {
                TVAuthDiagnostics.record("Loopback callback received \(summarizeOAuthCallback(callbackURL))")
                var redirectComponents = URLComponents()
                redirectComponents.scheme = "opennowios"
                redirectComponents.host = "callback"
                redirectComponents.queryItems = queryItems
                let redirectTarget = redirectComponents.url?.absoluteString ?? "opennowios://callback"

                let httpResponse = "HTTP/1.1 302 Found\r\nLocation: \(redirectTarget)\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                connection.send(content: Data(httpResponse.utf8), completion: .contentProcessed { _ in
                    connection.cancel()
                })
                self.complete(with: .success(callbackURL))
            } else {
                TVAuthDiagnostics.record("Loopback request ignored \(summarizeOAuthCallback(callbackURL))")
                let httpResponse = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                connection.send(content: Data(httpResponse.utf8), completion: .contentProcessed { _ in
                    connection.cancel()
                })
            }
        }
    }

    private func complete(with result: Result<URL, Error>) {
        guard !didComplete else { return }
        didComplete = true
        listener?.cancel()
        listener = nil
        guard let continuation else { return }
        self.continuation = nil
        continuation.resume(with: result)
    }

    func stop() {
        complete(
            with: .failure(
                NSError(
                    domain: "OpenNOW.Auth",
                    code: 12,
                    userInfo: [NSLocalizedDescriptionKey: "OAuth callback listener stopped."]
                )
            )
        )
    }
}

/// Server-side values, chosen when the session is created. They decide which virtual input devices
/// the host sets up, which is why the choice cannot be revisited once the game is running.
///
/// `touchFriendly` is what makes the host present a digitizer. The official client gates its whole
/// touch pipeline on it — `enableTouchInput: appLaunchMode === AppLaunchMode.TouchFriendly` — so a
/// session created under any other mode silently ignores well-formed touch packets.
///
/// Ported from `GfnAppLaunchMode` in the Android build.
enum GFNAppLaunchMode: Int {
    case `default` = 1
    case gamepadFriendly = 2
    case touchFriendly = 3
}

/// Owns the allocation identity and requested input-device envelope together.
///
/// The touch identity is the combination the Android build validated: the
/// desktop-native streamer and client type (`NVIDIA-CLASSIC` / `NATIVE`) with an Android OS and a
/// `TABLET` device type. It requests the host-side digitizer and desktop resolutions, but live
/// iOS tests found its finalized color profile downgraded to 4:2:0 with HDR off. Native 4:4:4
/// therefore keeps the desktop identity. A Windows TABLET touch experiment also downgraded
/// color in build 141. Desktop touch provisioning remains experimental, not a validated host
/// capability. An earlier iOS guess — `IOS` / `MOBILE` / `GFN-MOBILE` plus two
/// invented metadata keys — provisioned no digitizer at all.
enum StreamDeviceProfile: Equatable {
    case desktop
    case touch
    /// Experimental Windows desktop identity with a native digitizer request.
    /// Color delivery and actual host touch support require a live comparison.
    case desktopTouch

    /// A bounded diagnostic of the input envelope requested, not a host capability assertion.
    func recordInputRequest(settings: AppSettings, keyboardMouseConnected: Bool, action: String) {
        #if os(iOS) && canImport(WebRTC)
        #endif
    }

    static func resolve(game: CloudGame, settings: AppSettings,
                        keyboardMouseConnected: Bool, touchProvisionedOverride: Bool? = nil) -> Self {
        // A live 5080h/B40 comparison delivered 4:2:0 and HDR off under the
        // Android touch profile, then 4:4:4 HDR under the desktop profile.
        // Native Windows touch is an explicit experiment; the default keeps the
        // verified desktop 4:4:4 path and finger mouse/controller input.
        if StreamSettingsResolver.requiresDesktopColorProvisioning(for: settings) {
            let touchRequested = touchProvisionedOverride
                ?? NativeTouchSupport.shouldProvisionNativeTouch(mode: settings.touch.nativeTouchMode,
                    game: game, keyboardMouseConnected: keyboardMouseConnected)
            return settings.experimentalDesktop444TouchEnabled && touchRequested ? .desktopTouch : .desktop
        }
        if let touchProvisionedOverride { return touchProvisionedOverride ? .touch : .desktop }
        return NativeTouchSupport.shouldProvisionNativeTouch(mode: settings.touch.nativeTouchMode,
            game: game, keyboardMouseConnected: keyboardMouseConnected) ? .touch : .desktop
    }

    var appLaunchMode: GFNAppLaunchMode {
        switch self {
        case .desktop: return .gamepadFriendly
        case .touch, .desktopTouch: return .touchFriendly
        }
    }

    var remoteControllersBitmap: Int {
        self == .desktop ? 1 : 0
    }

    var availableSupportedControllers: [Int] {
        self == .desktop ? [2] : []
    }

    var nvDeviceOS: String {
        switch self {
        case .desktop, .desktopTouch: return "WINDOWS"
        case .touch: return "ANDROID"
        }
    }

    var nvDeviceType: String {
        switch self {
        case .desktop, .desktopTouch: return "DESKTOP"
        case .touch: return "TABLET"
        }
    }

    /// The touch identity has to look like the client whose user agent it borrows, so make and
    /// model go back to that identity's own values rather than naming the iPhone.
    var nvDeviceMake: String {
        switch self {
        case .desktop, .desktopTouch: return "APPLE"
        case .touch: return "UNKNOWN"
        }
    }

    var nvDeviceModel: String {
        switch self {
        case .desktop, .desktopTouch: return OpenNOWPlatform.displayName
        case .touch: return "UNKNOWN"
        }
    }

    var userAgent: String {
        switch self {
        case .desktop, .desktopTouch: return GFNConstants.userAgent
        case .touch: return GFNConstants.touchUserAgent
        }
    }

    var clientPlatformName: String {
        switch self {
        case .desktop, .desktopTouch: return "windows"
        case .touch: return "android"
        }
    }

    /// Only the desktop identity persists in-game settings server-side. The touch identity is a
    /// borrowed one and must not write a phone session's choices back over the desktop profile.
    var persistsInGameSettings: Bool {
        switch self {
        case .desktop, .desktopTouch: return true
        case .touch: return false
        }
    }

    /// Both identities present themselves as the PC client; only the device fields differ. Sending
    /// `GFN-MOBILE` here was part of the same guess that failed.
    var clientIdentification: String { "GFN-PC" }
}

// Keep the launch/resume feature envelope aligned with the desktop CloudMatch client.
// Request HDR explicitly in addition to monitor/display data; the desktop has no HDR toggle.
enum CloudMatchStreamingFeatureRequest {
    static func normalizedColorQuality(bitDepth: Int?, chromaFormat: Int?) -> StreamColorQuality? {
        guard let bitDepth, [0, 1, 8, 10].contains(bitDepth) else { return nil }
        let tenBit = bitDepth == 1 || bitDepth == 10
        let fullChroma = chromaFormat == 1 || chromaFormat == 2
        switch (tenBit, fullChroma) {
        case (true, true): return .tenBit444
        case (true, false): return .tenBit420
        case (false, true): return .eightBit444
        case (false, false): return .eightBit420
        }
    }

    static func build(settings: AppSettings, profile: StreamVideoProfile, bitDepth: Int, chromaFormat: Int,
                      dlssEntitlements: DLSSOverrideEntitlements? = nil) -> [String: Any] {
        var features: [String: Any] = [
            "reflex": profile.fps >= 120,
            // CloudMatch uses enums, unlike the literal bit count in the NVST SDP.
            "bitDepth": bitDepth == 10 ? 1 : 0,
            "trueHdr": settings.hdrEnabled,
            "enabledL4S": settings.enableL4S,
            "supportedHidDevices": 0,
            "profile": 0,
            "fallbackToLogicalResolution": false,
            "chromaFormat": chromaFormat == 2 ? 1 : 0,
            "prefilterMode": 0,
            "prefilterSharpness": 0,
            "prefilterNoiseReduction": 0,
            "hudStreamingMode": 0
        ]
        if let overrides = settings.dlssOverrides.sessionRequest(entitlements: dlssEntitlements) {
            features["dlssOverrides"] = overrides
        }
        return features
    }
}

actor GFNAPIClient {
    #if os(tvOS)
    private enum OAuthCallbackSource: String {
        case authSession = "ASWebAuthenticationSession"
        case loopbackServer = "localhost callback"
    }

    private actor OAuthCallbackCoordinator {
        private var didResolve = false
        private var failures: [String] = []
        private let continuation: CheckedContinuation<(source: OAuthCallbackSource, url: URL), Error>

        init(continuation: CheckedContinuation<(source: OAuthCallbackSource, url: URL), Error>) {
            self.continuation = continuation
        }

        func succeed(source: OAuthCallbackSource, url: URL) -> Bool {
            guard !didResolve else { return false }
            didResolve = true
            continuation.resume(returning: (source, url))
            return true
        }

        func fail(source: OAuthCallbackSource, error: Error) -> Bool {
            guard !didResolve else { return false }
            failures.append("\(source.rawValue): \(error.localizedDescription)")
            if failures.count == 2 {
                didResolve = true
                continuation.resume(
                    throwing: NSError(
                        domain: "OpenNOW.Auth",
                        code: 13,
                        userInfo: [NSLocalizedDescriptionKey: failures.joined(separator: " | ")]
                    )
                )
            }
            return true
        }
    }
    #endif

    private struct PendingOAuthLogin {
        let provider: LoginProvider
        let redirectUri: String
        let codeVerifier: String
        let authURL: URL
    }

    private let session: URLSession
    private var cachedProxySession: (proxy: SessionProxyConfiguration, session: URLSession)?

    init(session: URLSession? = nil) {
        if let session {
            self.session = session
            return
        }
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 30
        self.session = URLSession(configuration: config)
    }
    private let logger = Logger(subsystem: "OpenNOWiOS", category: "GFNAPI")

    private func request(
        url: URL,
        method: String = "GET",
        headers: [String: String],
        body: Data? = nil,
        sessionSettings: AppSettings? = nil,
        timeoutInterval: TimeInterval? = nil
    ) async throws -> (Data, HTTPURLResponse) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.httpBody = body
        if let timeoutInterval {
            req.timeoutInterval = max(0.1, timeoutInterval)
        }
        for (k, v) in headers {
            req.setValue(v, forHTTPHeaderField: k)
        }
        let urlSession: URLSession
        if let sessionSettings, sessionSettings.sessionProxyEnabled,
           let host = url.host, Self.isZoneHostname(host) {
            guard let proxy = SessionProxyConfiguration.parse(sessionSettings.sessionProxyUrl) else {
                throw NSError(domain: "OpenNOW.Network", code: 1, userInfo: [
                    NSLocalizedDescriptionKey: String(localized: "Enter a valid Session Proxy URL in Settings.")
                ])
            }
            urlSession = proxiedSession(proxy)
        } else {
            urlSession = session
        }
        let (data, response) = try await DiagnosticsHTTPRecorder.data(
            for: req,
            using: urlSession,
            source: "GFNAPI"
        )
        guard let http = response as? HTTPURLResponse else {
            throw NSError(domain: "OpenNOW.Network", code: -1, userInfo: [NSLocalizedDescriptionKey: "Invalid response"])
        }
        return (data, http)
    }

    private func proxiedSession(_ proxy: SessionProxyConfiguration) -> URLSession {
        if let cachedProxySession, cachedProxySession.proxy == proxy {
            return cachedProxySession.session
        }
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 30
        config.connectionProxyDictionary = [
            "HTTPEnable": true,
            "HTTPProxy": proxy.host,
            "HTTPPort": proxy.port,
            "HTTPSEnable": true,
            "HTTPSProxy": proxy.host,
            "HTTPSPort": proxy.port
        ]
        let session = URLSession(configuration: config)
        cachedProxySession?.session.finishTasksAndInvalidate()
        cachedProxySession = (proxy, session)
        return session
    }

    private func parseJSON(_ data: Data) throws -> [String: Any] {
        guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw NSError(domain: "OpenNOW.Network", code: -2, userInfo: [NSLocalizedDescriptionKey: "Invalid JSON object"])
        }
        return obj
    }

    private func responseError(
        domain: String,
        response: HTTPURLResponse,
        data: Data,
        fallback: String
    ) -> NSError {
        let rawBody = String(data: data, encoding: .utf8) ?? ""
        let rawError = NSError(
            domain: domain,
            code: response.statusCode,
            userInfo: [NSLocalizedDescriptionKey: rawBody.isEmpty ? fallback : rawBody]
        )
        return NSError(
            domain: domain,
            code: response.statusCode,
            userInfo: [NSLocalizedDescriptionKey: OpenNOWErrorPresenter.message(for: rawError, fallback: fallback)]
        )
    }

    private func headersForOAuth() -> [String: String] {
        [
            "Origin": "https://nvfile",
            "Referer": "https://nvfile/",
            "Accept": "application/json, text/plain, */*",
            "User-Agent": GFNConstants.userAgent
        ]
    }

    func fetchProviders() async throws -> [LoginProvider] {
        let (data, response) = try await request(
            url: GFNConstants.serviceUrlsEndpoint,
            headers: headersForOAuth()
        )
        guard (200..<300).contains(response.statusCode) else {
            throw responseError(domain: "OpenNOW.Providers", response: response, data: data,
                                fallback: "Providers could not be refreshed.")
        }
        let json = try parseJSON(data)
        let gfnInfo = json["gfnServiceInfo"] as? [String: Any]
        let endpoints = gfnInfo?["gfnServiceEndpoints"] as? [[String: Any]] ?? []
        let providers = endpoints.compactMap { item -> LoginProvider? in
            guard let idp = item["idpId"] as? String, !idp.isEmpty,
                  let rawURL = item["streamingServiceUrl"] as? String,
                  let parsedURL = URLComponents(string: rawURL.trimmingCharacters(in: .whitespacesAndNewlines)),
                  parsedURL.scheme?.lowercased() == "https",
                  let host = parsedURL.host, !host.isEmpty,
                  !host.hasPrefix("."), !host.contains("..") else {
                return nil
            }
            let rawCode = (item["loginProviderCode"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let code = rawCode.isEmpty ? "NVIDIA" : rawCode
            let rawName = (item["loginProviderDisplayName"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let name = rawName.isEmpty ? code : rawName
            let prio = item["loginProviderPriority"] as? Int ?? 0
            let display = (code == "BPC") ? "bro.game" : name
            let port = parsedURL.port.map { $0 == 443 ? "" : ":\($0)" } ?? ""
            let normalizedURL = "https://\(host)\(port)/"
            return LoginProvider(idpId: idp, code: code, displayName: display, streamingServiceUrl: normalizedURL, priority: prio)
        }.sorted { $0.priority == $1.priority ? $0.displayName < $1.displayName : $0.priority < $1.priority }
        guard !providers.isEmpty else { throw URLError(.cannotParseResponse) }
        return providers
    }

    func login(
        with provider: LoginProvider,
        deviceId: String,
        forceAccountSelection: Bool = false
    ) async throws -> AuthSession {
        let pending = makePendingOAuthLogin(with: provider, deviceId: deviceId)
        let callbackServer = OAuthLoopbackServer()
        let callbackURL: URL
        do {
            #if os(tvOS)
            let callbackResult = try await awaitTVOSOAuthCallback(
                authUrl: pending.authURL,
                callbackServer: callbackServer,
                authenticate: { url, callbackScheme in
                    try await Self.performOAuthSession(
                        url: url,
                        callbackScheme: callbackScheme,
                        prefersEphemeralBrowserSession: forceAccountSelection
                    )
                }
            )
            callbackURL = callbackResult.url
            TVAuthDiagnostics.record(
                "Continuing with \(callbackResult.source.rawValue) using \(summarizeOAuthCallback(callbackURL))"
            )
            if callbackResult.source == .loopbackServer {
                TVAuthDiagnostics.record(
                    "If the sign-in sheet stays open on Apple TV, dismiss it with Back or Menu after returning to OpenNOW."
                )
            }
            #else
            let serverTask = Task<URL, Error> {
                try await callbackServer.waitForCallback(port: GFNConstants.oauthRedirectPort)
            }
            callbackURL = try await Self.performOAuthSession(
                url: pending.authURL,
                callbackScheme: GFNConstants.oauthCallbackScheme,
                prefersEphemeralBrowserSession: forceAccountSelection
            )
            serverTask.cancel()
            #endif
        } catch {
            callbackServer.stop()
            TVAuthDiagnostics.record("Sign-in callback failed: \(error.localizedDescription)")
            throw error
        }
        return try await completeOAuthLogin(pending, callbackURL: callbackURL)
    }

    func loginWithDeviceCode(
        with provider: LoginProvider,
        deviceId: String,
        onPrompt: @escaping @MainActor @Sendable (DeviceLoginPrompt) -> Void,
        onAuthorized: @escaping @MainActor @Sendable () -> Void
    ) async throws -> AuthSession {
        guard provider.code.uppercased() == "NVIDIA" else {
            throw NSError(domain: "OpenNOW.Auth", code: 20, userInfo: [
                NSLocalizedDescriptionKey: "Code sign-in is only available for NVIDIA accounts."
            ])
        }
        let challengeBody = URLQueryItemEncoder.encode([
            "client_id": GFNConstants.deviceCodeClientId,
            "scope": GFNConstants.scopes,
            "device_id": deviceId,
            "display_name": "OpenNOW iOS",
            "idp_id": provider.idpId
        ])
        let formHeaders = [
            "Accept": "application/json, text/plain, */*",
            "Content-Type": "application/x-www-form-urlencoded; charset=UTF-8",
            "User-Agent": GFNConstants.userAgent
        ]
        let (challengeData, challengeResponse) = try await request(
            url: GFNConstants.deviceAuthorizationEndpoint,
            method: "POST",
            headers: formHeaders,
            body: challengeBody.data(using: .utf8)
        )
        guard (200..<300).contains(challengeResponse.statusCode) else {
            throw responseError(domain: "OpenNOW.Auth", response: challengeResponse, data: challengeData,
                fallback: "NVIDIA could not start code sign-in.")
        }
        let challenge = try parseJSON(challengeData)
        guard let deviceCode = challenge["device_code"] as? String, !deviceCode.isEmpty,
              let userCode = challenge["user_code"] as? String, !userCode.isEmpty,
              let verificationString = (challenge["verification_uri_complete"] as? String)
                ?? (challenge["verification_uri"] as? String)
                ?? (challenge["verification_url"] as? String),
              let verificationURL = URL(string: verificationString),
              verificationURL.scheme == "https" else {
            throw NSError(domain: "OpenNOW.Auth", code: 21, userInfo: [
                NSLocalizedDescriptionKey: "NVIDIA returned an incomplete sign-in code."
            ])
        }
        let expiresIn = max(1, (challenge["expires_in"] as? NSNumber)?.doubleValue ?? 600)
        let expiresAt = Date().addingTimeInterval(expiresIn)
        let prompt = DeviceLoginPrompt(userCode: userCode, verificationURL: verificationURL, expiresAt: expiresAt)
        await onPrompt(prompt)
        var interval = max(5, (challenge["interval"] as? NSNumber)?.intValue ?? 5)
        logger.info("Device code issued; waiting for user authorization.")

        while Date() < expiresAt {
            try Task.checkCancellation()
            try await Task.sleep(for: .seconds(interval))
            try Task.checkCancellation()
            let tokenBody = URLQueryItemEncoder.encode([
                "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
                "device_code": deviceCode,
                "client_id": GFNConstants.deviceCodeClientId
            ])
            let (data, response) = try await request(
                url: GFNConstants.tokenEndpoint,
                method: "POST",
                headers: formHeaders,
                body: tokenBody.data(using: .utf8)
            )
            let result = (try? parseJSON(data)) ?? [:]
            if (200..<300).contains(response.statusCode) {
                guard let accessToken = result["access_token"] as? String, !accessToken.isEmpty else {
                    throw NSError(domain: "OpenNOW.Auth", code: 22, userInfo: [
                        NSLocalizedDescriptionKey: "NVIDIA did not return an access token."
                    ])
                }
                var tokens = AuthTokens(
                    accessToken: accessToken,
                    refreshToken: result["refresh_token"] as? String,
                    idToken: result["id_token"] as? String,
                    expiresAt: Date().addingTimeInterval((result["expires_in"] as? NSNumber)?.doubleValue ?? 86400).timeIntervalSince1970,
                    clientToken: result["client_token"] as? String,
                    clientTokenExpiresAt: nil
                )
                tokens.authClientId = GFNConstants.deviceCodeClientId
                logger.info("Device code authorized; exchanging sign-in tokens.")
                await onAuthorized()
                return try await buildAuthSession(provider: provider, tokens: tokens)
            }
            switch result["error"] as? String {
            case "authorization_pending": continue
            case "slow_down": interval += 5
            case "access_denied":
                throw NSError(domain: "OpenNOW.Auth", code: 23, userInfo: [NSLocalizedDescriptionKey: "Device sign-in was cancelled."])
            case "expired_token":
                break
            default:
                throw responseError(domain: "OpenNOW.Auth", response: response, data: data,
                    fallback: "NVIDIA could not finish code sign-in.")
            }
            if result["error"] as? String == "expired_token" { break }
        }
        throw NSError(domain: "OpenNOW.Auth", code: 24, userInfo: [NSLocalizedDescriptionKey: "Device sign-in code expired."])
    }

    #if os(tvOS)
    func login(
        with provider: LoginProvider,
        deviceId: String,
        authenticate: @escaping TVOSOAuthPresenter
    ) async throws -> AuthSession {
        let pending = makePendingOAuthLogin(with: provider, deviceId: deviceId)
        let callbackServer = OAuthLoopbackServer()
        do {
            let callbackResult = try await awaitTVOSOAuthCallback(
                authUrl: pending.authURL,
                callbackServer: callbackServer,
                authenticate: authenticate
            )
            let callbackURL = callbackResult.url
            TVAuthDiagnostics.record(
                "Continuing with \(callbackResult.source.rawValue) using \(summarizeOAuthCallback(callbackURL))"
            )
            if callbackResult.source == .loopbackServer {
                TVAuthDiagnostics.record(
                    "If the sign-in sheet stays open on Apple TV, dismiss it with Back or Menu after returning to OpenNOW."
                )
            }
            return try await completeOAuthLogin(pending, callbackURL: callbackURL)
        } catch {
            callbackServer.stop()
            TVAuthDiagnostics.record("Sign-in callback failed: \(error.localizedDescription)")
            throw error
        }
    }
    #endif

    private func makePendingOAuthLogin(with provider: LoginProvider, deviceId: String) -> PendingOAuthLogin {
        let pkce = Self.generatePKCE()
        let nonce = UUID().uuidString.replacingOccurrences(of: "-", with: "")
        let redirectUri = GFNConstants.oauthRedirectUri
        TVAuthDiagnostics.record(
            "Starting sign-in provider=\(provider.displayName) redirect=\(redirectUri)"
        )
        var authComponents = URLComponents(url: GFNConstants.authEndpoint, resolvingAgainstBaseURL: false)!
        authComponents.queryItems = [
            .init(name: "response_type", value: "code"),
            .init(name: "device_id", value: deviceId),
            .init(name: "scope", value: GFNConstants.scopes),
            .init(name: "client_id", value: GFNConstants.clientId),
            .init(name: "redirect_uri", value: redirectUri),
            .init(name: "ui_locales", value: "en_US"),
            .init(name: "nonce", value: nonce),
            .init(name: "prompt", value: "select_account"),
            .init(name: "code_challenge", value: pkce.challenge),
            .init(name: "code_challenge_method", value: "S256"),
            .init(name: "idp_id", value: provider.idpId)
        ]

        return PendingOAuthLogin(
            provider: provider,
            redirectUri: redirectUri,
            codeVerifier: pkce.verifier,
            authURL: authComponents.url!
        )
    }

    private func completeOAuthLogin(_ pending: PendingOAuthLogin, callbackURL: URL) async throws -> AuthSession {
        let callbackQueryItems = oauthCallbackQueryItems(from: callbackURL)
        if let oauthError = callbackQueryItems.first(where: { $0.name == "error" })?.value {
            let oauthErrorDescription =
                callbackQueryItems.first(where: { $0.name == "error_description" })?.value ??
                "Authentication failed."
            TVAuthDiagnostics.record("OAuth provider returned error=\(oauthError)")
            throw NSError(
                domain: "OpenNOW.Auth",
                code: 8,
                userInfo: [NSLocalizedDescriptionKey: "\(oauthError): \(oauthErrorDescription)"]
            )
        }
        guard let authCode = callbackQueryItems.first(where: { $0.name == "code" })?.value else {
            TVAuthDiagnostics.record("Callback did not include an authorization code.")
            throw NSError(
                domain: "OpenNOW.Auth",
                code: 3,
                userInfo: [NSLocalizedDescriptionKey: "Sign-in callback did not include an authorization code"]
            )
        }

        let tokenBody = URLQueryItemEncoder.encode([
            "grant_type": "authorization_code",
            "code": authCode,
            "redirect_uri": pending.redirectUri,
            "code_verifier": pending.codeVerifier
        ])

        var tokenHeaders = headersForOAuth()
        tokenHeaders["Content-Type"] = "application/x-www-form-urlencoded; charset=UTF-8"
        TVAuthDiagnostics.record("Exchanging authorization code for tokens.")
        let (tokenData, tokenResponse) = try await request(
            url: GFNConstants.tokenEndpoint,
            method: "POST",
            headers: tokenHeaders,
            body: tokenBody.data(using: String.Encoding.utf8),
            timeoutInterval: 90
        )
        TVAuthDiagnostics.record("Token exchange returned HTTP \(tokenResponse.statusCode).")
        guard tokenResponse.statusCode == 200 else {
            throw responseError(
                domain: "OpenNOW.Auth",
                response: tokenResponse,
                data: tokenData,
                fallback: "NVIDIA could not finish the token exchange."
            )
        }

        let tokenJSON = try parseJSON(tokenData)
        guard let accessToken = tokenJSON["access_token"] as? String else {
            TVAuthDiagnostics.record("OAuth token response was missing access_token.")
            throw NSError(
                domain: "OpenNOW.Auth",
                code: 4,
                userInfo: [NSLocalizedDescriptionKey: "OAuth response missing access token"]
            )
        }
        let refreshToken = tokenJSON["refresh_token"] as? String
        let idToken = tokenJSON["id_token"] as? String
        let expiresIn = tokenJSON["expires_in"] as? Double ?? 86400
        var tokens = AuthTokens(
            accessToken: accessToken,
            refreshToken: refreshToken,
            idToken: idToken,
            expiresAt: Date().addingTimeInterval(expiresIn).timeIntervalSince1970,
            clientToken: nil,
            clientTokenExpiresAt: nil
        )
        tokens.authClientId = GFNConstants.clientId

        return try await buildAuthSession(provider: pending.provider, tokens: tokens)
    }

    private func buildAuthSession(provider: LoginProvider, tokens initialTokens: AuthTokens) async throws -> AuthSession {
        var tokens = initialTokens
        TVAuthDiagnostics.record("Loading NVIDIA user profile.")
        var user = try await fetchUser(tokens: tokens)
        TVAuthDiagnostics.record("User profile loaded.")
        if let freshClientToken = try? await requestClientToken(accessToken: tokens.accessToken),
           !freshClientToken.token.isEmpty {
            let authClientId = tokens.authClientId
            tokens = AuthTokens(
                accessToken: tokens.accessToken,
                refreshToken: tokens.refreshToken,
                idToken: tokens.idToken,
                expiresAt: tokens.expiresAt,
                clientToken: freshClientToken.token,
                clientTokenExpiresAt: freshClientToken.expiresAt
            )
            tokens.authClientId = authClientId
            TVAuthDiagnostics.record("Client token refreshed.")
        }
        if let tier = try? await fetchMembershipTier(
            token: tokens.idToken ?? tokens.accessToken,
            userId: user.userId,
            streamingBaseUrl: provider.streamingServiceUrl
        ) {
            user.membershipTier = tier
            TVAuthDiagnostics.record("Membership tier loaded.")
        }

        TVAuthDiagnostics.record("Sign-in finished successfully.")
        return AuthSession(provider: provider, tokens: tokens, user: user)
    }

    @MainActor
    private static func performOAuthSession(
        url: URL,
        callbackScheme: String,
        prefersEphemeralBrowserSession: Bool = false
    ) async throws -> URL {
        let authenticator = OAuthWebAuthenticator()
        return try await authenticator.authenticate(
            url: url,
            callbackScheme: callbackScheme,
            prefersEphemeralBrowserSession: prefersEphemeralBrowserSession
        )
    }

    #if os(tvOS)
    private func awaitTVOSOAuthCallback(
        authUrl: URL,
        callbackServer: OAuthLoopbackServer,
        authenticate: @escaping TVOSOAuthPresenter
    ) async throws -> (source: OAuthCallbackSource, url: URL) {
        try await withCheckedThrowingContinuation { continuation in
            let coordinator = OAuthCallbackCoordinator(continuation: continuation)

            Task {
                do {
                    let callbackURL = try await callbackServer.waitForCallback(port: GFNConstants.oauthRedirectPort)
                    guard oauthCallbackHasResult(callbackURL) else {
                        let error = NSError(
                            domain: "OpenNOW.Auth",
                            code: 14,
                            userInfo: [NSLocalizedDescriptionKey: "Loopback callback was missing expected OAuth parameters."]
                        )
                        if await coordinator.fail(source: .loopbackServer, error: error) {
                            TVAuthDiagnostics.record(
                                "Loopback callback missing OAuth parameters: \(summarizeOAuthCallback(callbackURL))"
                            )
                        }
                        return
                    }
                    if await coordinator.succeed(source: .loopbackServer, url: callbackURL) {
                        TVAuthDiagnostics.record("Loopback callback won the race.")
                    }
                } catch {
                    if await coordinator.fail(source: .loopbackServer, error: error) {
                        TVAuthDiagnostics.record("Loopback listener ended: \(error.localizedDescription)")
                    }
                }
            }

            Task { @MainActor in
                do {
                    TVAuthDiagnostics.record("Launching tvOS WebAuthenticationSession.")
                    let callbackURL = try await authenticate(authUrl, GFNConstants.oauthCallbackScheme)
                    guard oauthCallbackHasResult(callbackURL) else {
                        let error = NSError(
                            domain: "OpenNOW.Auth",
                            code: 15,
                            userInfo: [NSLocalizedDescriptionKey: "ASWebAuthenticationSession returned an unexpected callback URL."]
                        )
                        if await coordinator.fail(source: .authSession, error: error) {
                            TVAuthDiagnostics.record(
                                "Auth session callback missing OAuth parameters: \(summarizeOAuthCallback(callbackURL))"
                            )
                        }
                        return
                    }
                    if await coordinator.succeed(source: .authSession, url: callbackURL) {
                        TVAuthDiagnostics.record("ASWebAuthenticationSession won the race.")
                        callbackServer.stop()
                    }
                } catch {
                    if await coordinator.fail(source: .authSession, error: error) {
                        TVAuthDiagnostics.record("Auth session ended before localhost callback: \(error.localizedDescription)")
                    }
                }
            }
        }
    }
    #endif

    func refreshSession(_ session: AuthSession) async throws -> AuthSession {
        let nowEpoch = Date().timeIntervalSince1970
        guard nowEpoch >= session.tokens.expiresAt - (10 * 60) else {
            return session
        }

        if let clientToken = session.tokens.clientToken, !clientToken.isEmpty,
           session.tokens.clientTokenExpiresAt.map({ nowEpoch < $0 - (5 * 60) }) ?? true {
            if let refreshed = try? await refreshWithClientToken(clientToken, userId: session.user.userId, existing: session) {
                return refreshed
            }
        }

        if let refreshToken = session.tokens.refreshToken {
            return try await refreshWithOAuthToken(refreshToken, existing: session)
        }

        return session
    }

    private func refreshWithClientToken(_ clientToken: String, userId: String, existing: AuthSession) async throws -> AuthSession {
        let body = URLQueryItemEncoder.encode([
            "grant_type": "urn:ietf:params:oauth:grant-type:client_token",
            "client_token": clientToken,
            "client_id": existing.tokens.authClientId ?? GFNConstants.clientId,
            "sub": userId
        ])
        var headers = headersForOAuth()
        headers["Content-Type"] = "application/x-www-form-urlencoded; charset=UTF-8"
        let (data, response) = try await request(
            url: GFNConstants.tokenEndpoint,
            method: "POST",
            headers: headers,
            body: body.data(using: .utf8)
        )
        guard response.statusCode == 200 else {
            throw responseError(
                domain: "OpenNOW.Auth",
                response: response,
                data: data,
                fallback: "The saved account session could not be refreshed."
            )
        }
        let json = try parseJSON(data)
        guard let accessToken = json["access_token"] as? String else {
            throw NSError(domain: "OpenNOW.Auth", code: 4, userInfo: [NSLocalizedDescriptionKey: "client_token response missing access_token"])
        }
        let newRefresh = (json["refresh_token"] as? String) ?? existing.tokens.refreshToken
        let newIdToken = (json["id_token"] as? String) ?? existing.tokens.idToken
        let expiresIn = (json["expires_in"] as? Double) ?? 86400
        var newClientToken = existing.tokens.clientToken
        var newClientTokenExpiry = existing.tokens.clientTokenExpiresAt
        if let fresh = try? await requestClientToken(accessToken: accessToken) {
            newClientToken = fresh.token
            newClientTokenExpiry = fresh.expiresAt
        }
        let newTokens = AuthTokens(
            accessToken: accessToken,
            refreshToken: newRefresh,
            idToken: newIdToken,
            expiresAt: Date().addingTimeInterval(expiresIn).timeIntervalSince1970,
            clientToken: newClientToken,
            clientTokenExpiresAt: newClientTokenExpiry
        )
        var retainedTokens = newTokens
        retainedTokens.authClientId = existing.tokens.authClientId
        let user = (try? await fetchUser(tokens: retainedTokens)) ?? existing.user
        return AuthSession(provider: existing.provider, tokens: retainedTokens, user: user)
    }

    private func refreshWithOAuthToken(_ refreshToken: String, existing: AuthSession) async throws -> AuthSession {
        let body = URLQueryItemEncoder.encode([
            "grant_type": "refresh_token",
            "refresh_token": refreshToken,
            "client_id": existing.tokens.authClientId ?? GFNConstants.clientId
        ])
        var headers = headersForOAuth()
        headers["Content-Type"] = "application/x-www-form-urlencoded; charset=UTF-8"
        let (data, response) = try await request(
            url: GFNConstants.tokenEndpoint,
            method: "POST",
            headers: headers,
            body: body.data(using: .utf8)
        )
        guard response.statusCode == 200 else {
            throw responseError(
                domain: "OpenNOW.Auth",
                response: response,
                data: data,
                fallback: "The saved account session could not be refreshed."
            )
        }
        let json = try parseJSON(data)
        guard let accessToken = json["access_token"] as? String else {
            throw NSError(domain: "OpenNOW.Auth", code: 4, userInfo: [NSLocalizedDescriptionKey: "refresh_token response missing access_token"])
        }
        let newRefresh = (json["refresh_token"] as? String) ?? refreshToken
        let newIdToken = (json["id_token"] as? String) ?? existing.tokens.idToken
        let expiresIn = (json["expires_in"] as? Double) ?? 86400
        var newClientToken = existing.tokens.clientToken
        var newClientTokenExpiry = existing.tokens.clientTokenExpiresAt
        if let fresh = try? await requestClientToken(accessToken: accessToken) {
            newClientToken = fresh.token
            newClientTokenExpiry = fresh.expiresAt
        }
        let newTokens = AuthTokens(
            accessToken: accessToken,
            refreshToken: newRefresh,
            idToken: newIdToken,
            expiresAt: Date().addingTimeInterval(expiresIn).timeIntervalSince1970,
            clientToken: newClientToken,
            clientTokenExpiresAt: newClientTokenExpiry
        )
        var retainedTokens = newTokens
        retainedTokens.authClientId = existing.tokens.authClientId
        let user = (try? await fetchUser(tokens: retainedTokens)) ?? existing.user
        return AuthSession(provider: existing.provider, tokens: retainedTokens, user: user)
    }

    func fetchMainGames(session: AuthSession) async throws -> ([CloudGame], String, [StreamRegion], Bool) {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let serverInfo = try await fetchServerInfo(token: token, streamingBaseUrl: session.provider.streamingServiceUrl)
        let vpcId = serverInfo.vpcId ?? "GFN-PC"
        do {
            let payload = try await fetchPanels(token: token, panelNames: ["MAIN"], vpcId: vpcId)
            let games = Self.flattenPanels(payload: payload)
            let enrichedGames = (try? await enrichGamesWithMetadata(token: token, vpcId: vpcId, games: games)) ?? games
            return (enrichedGames, vpcId, serverInfo.regions, false)
        } catch where CatalogQueryPolicy.isRegistryMiss(error.localizedDescription) {
            let games = try await fetchCompleteCatalog(session: session, vpcId: vpcId)
            return (games, vpcId, serverInfo.regions, true)
        }
    }

    func fetchRegions(session: AuthSession) async throws -> [StreamRegion] {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        return try await fetchServerInfo(token: token, streamingBaseUrl: session.provider.streamingServiceUrl).regions
    }

    /// MAIN contains editorial collections, not the complete catalog. Follow every browse cursor.
    func fetchCompleteCatalog(session: AuthSession, vpcId: String, libraryOnly: Bool = false) async throws -> [CloudGame] {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let document = """
        query CompleteCatalog($vpcId: String!, $cursor: String!, $filters: AppFilterFields!, $sort: String!) {
          apps(vpcId: $vpcId, language: "en_US", orderBy: $sort, first: 250, after: $cursor, filters: $filters) {
            pageInfo { hasNextPage endCursor totalCount }
            items {
              id title shortDescription publisherName genres
              images { GAME_BOX_ART TV_BANNER HERO_IMAGE }
              variants { id appStore storeUrl supportedControls gfn { status library { status selected lastPlayedDate } features { __typename ... on GfnSubscriptionFeatureInterface { key } ... on GfnSubscriptionFeatureValue { value } ... on GfnSubscriptionFeatureValueList { values } } } }
              gfn { playType playabilityState minimumMembershipTierLabel }
            }
          }
        }
        """
        var cursor = ""
        var cursors = Set<String>()
        var seen = Set<String>()
        var games: [CloudGame] = []
        let deadline = Date().addingTimeInterval(90)
        for _ in 0..<100 {
            try Task.checkCancellation()
            guard Date() < deadline else { break }
            let body = try JSONSerialization.data(withJSONObject: ["query": document, "variables": [
                "vpcId": vpcId, "cursor": cursor,
                "filters": libraryOnly ? CatalogQueryPolicy.libraryFilter : [String: Any](),
                "sort": libraryOnly ? "variants.gfn.library.lastPlayedDate:DESC,computedValues.libraryAddedDate:DESC,sortName:ASC" : "itemMetadata.relevance:DESC,sortName:ASC"
            ]])
            let (data, response) = try await request(url: URL(string: GFNConstants.graphQL)!, method: "POST",
                headers: Self.desktopGraphQLHeaders(token: token, contentType: "application/json"),
                body: body, timeoutInterval: 20)
            let payload = try parseJSON(data)
            guard response.statusCode == 200, payload["errors"] == nil,
                  let apps = (payload["data"] as? [String: Any])?["apps"] as? [String: Any],
                  let items = apps["items"] as? [[String: Any]],
                  let page = apps["pageInfo"] as? [String: Any],
                  let hasNext = page["hasNextPage"] as? Bool else {
                throw NSError(domain: "OpenNOW.Catalog", code: 1,
                    userInfo: [NSLocalizedDescriptionKey: "The complete NVIDIA catalog could not be loaded. Pull to refresh and try again."])
            }
            games += Self.flattenPanels(payload: Self.searchResultsAsPanelPayload(items, sectionTitle: nil)).filter {
                seen.insert(catalogStableGameKey($0)).inserted
            }
            if !hasNext { return games }
            guard !items.isEmpty, let next = page["endCursor"] as? String,
                  !next.isEmpty, next != cursor, cursors.insert(next).inserted else { break }
            cursor = next
        }
        throw NSError(domain: "OpenNOW.Catalog", code: 2,
            userInfo: [NSLocalizedDescriptionKey: "NVIDIA returned an incomplete catalog. Pull to refresh and try again."])
    }

    func fetchLibraryGames(session: AuthSession, vpcId: String) async throws -> [CloudGame] {
        // Query the owned library directly, avoiding the optional last-played persisted hash
        // which can disappear from the provider registry and abort the entire account refresh.
        try await fetchCompleteCatalog(session: session, vpcId: vpcId, libraryOnly: true)
    }

    func fetchSubscription(session: AuthSession, vpcId: String) async throws -> SubscriptionSnapshot {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        var components = URLComponents(url: GFNConstants.mesEndpoint, resolvingAgainstBaseURL: false)!
        components.queryItems = [
            .init(name: "serviceName", value: "gfn_pc"),
            .init(name: "languageCode", value: "en_US"),
            .init(name: "vpcId", value: vpcId),
            .init(name: "userId", value: session.user.userId)
        ]
        let (data, response) = try await request(
            url: components.url!,
            headers: [
                "Authorization": "GFNJWT \(token)",
                "Accept": "application/json",
                "nv-client-id": GFNConstants.lcarsClientId,
                "nv-client-type": "NATIVE",
                "nv-client-version": GFNConstants.gfnClientVersion,
                "nv-client-streamer": "NVIDIA-CLASSIC",
                "nv-device-os": "WINDOWS",
                "nv-device-type": "DESKTOP"
            ]
        )
        guard response.statusCode == 200 else {
            throw responseError(
                domain: "OpenNOW.Subscription",
                response: response,
                data: data,
                fallback: "Subscription details could not be refreshed."
            )
        }
        let json = try parseJSON(data)
        let tier = (json["membershipTier"] as? String) ?? session.user.membershipTier
        let remaining = (json["remainingTimeInMinutes"] as? Double ?? 0) / 60.0
        let total = (json["totalTimeInMinutes"] as? Double ?? 0) / 60.0
        let state = json["currentSubscriptionState"] as? [String: Any]
        let allowed = state?["isGamePlayAllowed"] as? Bool ?? true
        let subscription = (json["subscription"] as? [String: Any]) ?? json
        let subscriptionType = json["type"] as? String
        let subscriptionSubType = json["subType"] as? String
        let isUnlimited = subscriptionSubType == "UNLIMITED"
        let storageAddon = ((subscription["addons"] as? [[String: Any]]) ?? [])
            .first(where: Self.isActivePersistentStorageAddon)
            .map(Self.parseStorageAddon)
        return SubscriptionSnapshot(
            membershipTier: tier,
            subscriptionType: subscriptionType,
            subscriptionSubType: subscriptionSubType,
            isGamePlayAllowed: allowed,
            isUnlimited: isUnlimited,
            remainingHours: remaining,
            totalHours: total,
            storageAddon: storageAddon,
            dlssOverrideEntitlements: DLSSOverrideEntitlements(subscription: json)
        )
    }

    private static func parseStorageAddon(_ addon: [String: Any]) -> StorageAddon {
        let attributes = ((addon["attributes"] as? [[String: Any]]) ?? [])
            .reduce(into: [String: String]()) { result, attribute in
                guard let key = attribute["key"] as? String else { return }
                if let text = attribute["textValue"] as? String {
                    result[key] = text
                } else if let number = attribute["numberValue"] {
                    result[key] = "\(number)"
                }
            }
        return StorageAddon(
            type: (addon["type"] as? String) ?? GFNConstants.storageAddonType,
            sizeGb: Double(attributes[GFNConstants.totalStorageSizeAttribute] ?? ""),
            usedGb: Double(attributes[GFNConstants.usedStorageSizeAttribute] ?? ""),
            regionName: attributes[GFNConstants.storageMetroRegionNameAttribute],
            regionCode: attributes[GFNConstants.storageMetroRegionAttribute],
            status: addon["status"] as? String,
            subType: addon["subType"] as? String,
            autoPayEnabled: addon["autoPayEnabled"] as? Bool
        )
    }

    private static func isActivePersistentStorageAddon(_ addon: [String: Any]) -> Bool {
        (addon["type"] as? String) == GFNConstants.storageAddonType &&
            (addon["subType"] as? String) == GFNConstants.storageAddonSubType &&
            (addon["status"] as? String) == "OK"
    }

    func fetchAccountConnectors(session: AuthSession, timeoutInterval: TimeInterval? = nil) async throws -> [AccountConnector] {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let query = """
        query GetAccountConnectors($locale: String!, $stringsKey: [String]!) {
          appStoreDefinitions(language: $locale) {
            store
            label
            sortOrder
            features {
              __typename
              ... on AccountLinkingSso {
                supported
              }
              ... on AccountGamesSyncing {
                supported
              }
            }
            accountLinkingMetadata {
              isSupported
              isRequired
              label
            }
          }
          userAccount {
            storesData {
              store
              accountLinkingData {
                userDisplayName
                expiresIn
                userIdentifier
                accountSyncingData {
                  totalNumberOfSyncedGfnGames
                  syncState
                  syncDate
                }
              }
            }
          }
          clientStrings(language: $locale, keys: $stringsKey)
        }
        """
        let payload: [String: Any] = [
            "query": query,
            "variables": [
                "locale": "en_US",
                "stringsKey": []
            ] as [String: Any]
        ]
        let body = try JSONSerialization.data(withJSONObject: payload)
        let (data, response) = try await request(
            url: URL(string: GFNConstants.graphQL)!,
            method: "POST",
            headers: Self.desktopGraphQLHeaders(token: token, contentType: "application/json; charset=utf-8"),
            body: body,
            timeoutInterval: timeoutInterval
        )
        guard response.statusCode == 200 else {
            let text = String(data: data, encoding: .utf8) ?? "unknown"
            throw NSError(domain: "OpenNOW.AccountConnectors", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: text])
        }
        let json = try parseJSON(data)
        if let errors = json["errors"] as? [[String: Any]], !errors.isEmpty {
            let message = errors.compactMap { $0["message"] as? String }.joined(separator: "\n")
            throw NSError(
                domain: "OpenNOW.AccountConnectors",
                code: 1,
                userInfo: [NSLocalizedDescriptionKey: message.isEmpty ? "Account connector query failed" : message]
            )
        }
        let dataObject = json["data"] as? [String: Any] ?? [:]
        let userStores = (((dataObject["userAccount"] as? [String: Any])?["storesData"] as? [[String: Any]]) ?? [])
            .reduce(into: [String: [String: Any]]()) { result, store in
                guard let storeId = store["store"] as? String else { return }
                result[normalizeGameStore(storeId)] = store
            }
        var connectors = (((dataObject["appStoreDefinitions"] as? [[String: Any]]) ?? []).compactMap { raw -> AccountConnector? in
            guard let storeId = raw["store"] as? String, !storeId.isEmpty else { return nil }
            let metadata = raw["accountLinkingMetadata"] as? [String: Any]
            let features = raw["features"] as? [[String: Any]] ?? []
            let librarySyncSupported = features.first { $0["__typename"] as? String == "AccountGamesSyncing" }?["supported"] as? Bool
            let featureSupported = features.contains { feature in
                (feature["supported"] as? Bool) == true &&
                    ((feature["__typename"] as? String) == "AccountLinkingSso" ||
                     (feature["__typename"] as? String) == "AccountGamesSyncing")
            }
            let supported = (metadata?["isSupported"] as? Bool) == true || featureSupported
            let normalizedStoreId = normalizeGameStore(storeId)
            guard supported || userStores[normalizedStoreId] != nil else { return nil }
            let linked = userStores[normalizedStoreId]?["accountLinkingData"] as? [String: Any]
            let sync = linked?["accountSyncingData"] as? [String: Any]
            return AccountConnector(
                store: storeId,
                label: (metadata?["label"] as? String) ?? (raw["label"] as? String) ?? gameStoreDisplayName(storeId),
                supported: supported,
                required: metadata?["isRequired"] as? Bool ?? false,
                userDisplayName: linked?["userDisplayName"] as? String,
                userIdentifier: linked?["userIdentifier"] as? String,
                expiresInSeconds: Self.toPositiveInt(linked?["expiresIn"]),
                syncedGameCount: Self.toPositiveInt(sync?["totalNumberOfSyncedGfnGames"]),
                syncState: sync?["syncState"] as? String,
                syncDate: sync?["syncDate"] as? String,
                librarySyncSupported: librarySyncSupported,
                hasLinkedStoreEntry: userStores[normalizedStoreId] != nil
            )
        })
        if !connectors.contains(where: { normalizeGameStore($0.store) == "STEAM" }) {
            let linked = userStores["STEAM"]?["accountLinkingData"] as? [String: Any]
            let sync = linked?["accountSyncingData"] as? [String: Any]
            connectors.append(
                AccountConnector(
                    store: "STEAM",
                    label: "Steam",
                    supported: true,
                    required: false,
                    userDisplayName: linked?["userDisplayName"] as? String,
                    userIdentifier: linked?["userIdentifier"] as? String,
                    expiresInSeconds: Self.toPositiveInt(linked?["expiresIn"]),
                    syncedGameCount: Self.toPositiveInt(sync?["totalNumberOfSyncedGfnGames"]),
                    syncState: sync?["syncState"] as? String,
                    syncDate: sync?["syncDate"] as? String,
                    hasLinkedStoreEntry: userStores["STEAM"] != nil
                )
            )
        }
        return connectors.sorted {
            if $0.isLinked != $1.isLinked { return $0.isLinked && !$1.isLinked }
            let lhsRank = Self.accountConnectorSortRank($0.store)
            let rhsRank = Self.accountConnectorSortRank($1.store)
            if lhsRank != rhsRank { return lhsRank < rhsRank }
            return $0.label.localizedCaseInsensitiveCompare($1.label) == .orderedAscending
        }
    }

    func accountConnectorLoginURL(store: String, session: AuthSession) async throws -> URL {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let platform = Self.accountLinkingPlatform(store)
        var components = URLComponents(url: GFNConstants.accountLinkingBase.appendingPathComponent("login_url"), resolvingAgainstBaseURL: false)!
        components.queryItems = [
            .init(name: "platform", value: platform),
            .init(name: "redirect_uri", value: GFNConstants.accountLinkingRedirectUri),
            .init(name: "client_id", value: GFNConstants.accountLinkingClientId)
        ]
        let (data, response) = try await request(
            url: components.url!,
            headers: Self.accountLinkingHeaders(token: token)
        )
        guard response.statusCode >= 200 && response.statusCode < 300 else {
            let text = String(data: data, encoding: .utf8) ?? "unknown"
            throw NSError(domain: "OpenNOW.AccountConnectors", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: text])
        }
        let json = try parseJSON(data)
        guard let rawURL = json["login_url"] as? String, let url = URL(string: rawURL) else {
            throw NSError(domain: "OpenNOW.AccountConnectors", code: 2, userInfo: [NSLocalizedDescriptionKey: "Store connection did not return a login URL"])
        }
        return url
    }

    func requestAccountLibrarySync(store: String, session: AuthSession) async throws {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let url = GFNConstants.accountLinkingBase
            .appendingPathComponent("sync")
            .appendingPathComponent(Self.accountLinkingPlatform(store))
        var headers = Self.accountLinkingHeaders(token: token)
        headers["Content-Type"] = "application/json"
        let (_, response) = try await request(url: url, method: "POST", headers: headers, body: Data("{}".utf8))
        guard response.statusCode == 202 else {
            throw NSError(domain: "OpenNOW.AccountConnectors", code: response.statusCode, userInfo: [
                NSLocalizedDescriptionKey: String(localized: "NVIDIA could not start the library sync (HTTP \(response.statusCode)).")
            ])
        }
    }

    func disconnectAccountConnector(store: String, session: AuthSession) async throws {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let platform = Self.accountLinkingPlatform(store)
        let url = GFNConstants.accountLinkingBase
            .appendingPathComponent("linking")
            .appendingPathComponent(platform)
        let (data, response) = try await request(
            url: url,
            method: "DELETE",
            headers: Self.accountLinkingHeaders(token: token)
        )
        guard response.statusCode >= 200 && response.statusCode < 300 else {
            let text = String(data: data, encoding: .utf8) ?? "unknown"
            throw NSError(domain: "OpenNOW.AccountConnectors", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: text])
        }
    }

    private static func desktopGraphQLHeaders(token: String, contentType: String) -> [String: String] {
        [
            "Accept": "application/json, text/plain, */*",
            "Content-Type": contentType,
            "Origin": "https://play.geforcenow.com",
            "Referer": "https://play.geforcenow.com/",
            "Authorization": "GFNJWT \(token)",
            "nv-client-id": GFNConstants.lcarsClientId,
            "nv-client-type": "NATIVE",
            "nv-client-version": GFNConstants.gfnClientVersion,
            "nv-client-streamer": "NVIDIA-CLASSIC",
            "nv-device-os": "WINDOWS",
            "nv-device-type": "DESKTOP",
            "nv-browser-type": "CHROME",
            "User-Agent": GFNConstants.userAgent
        ]
    }

    private static func accountLinkingHeaders(token: String) -> [String: String] {
        [
            "Accept": "application/json, text/plain, */*",
            "Authorization": "Bearer \(token)",
            "Origin": "https://play.geforcenow.com",
            "Referer": "https://play.geforcenow.com/",
            "User-Agent": GFNConstants.userAgent
        ]
    }

    private static func accountLinkingPlatform(_ store: String) -> String {
        switch normalizeGameStore(store) {
        case "UBISOFT", "UBISOFT_CONNECT":
            return "UPLAY"
        case "BATTLE_NET", "BLIZZARD":
            return "BATTLENET"
        case "EPIC_GAMES", "EPIC_GAMES_STORE":
            return "EPIC"
        default:
            return normalizeGameStore(store).isEmpty ? store.uppercased() : normalizeGameStore(store)
        }
    }

    private static func accountConnectorSortRank(_ store: String) -> Int {
        switch normalizeGameStore(store) {
        case "STEAM":
            return 0
        case "EPIC", "EGS", "EPIC_GAMES_STORE":
            return 1
        case "XBOX", "XBOX_GAME_PASS", "GAME_PASS":
            return 2
        case "UBISOFT", "UBISOFT_CONNECT":
            return 3
        default:
            return 10
        }
    }

    func startSession(
        session: AuthSession,
        game: CloudGame,
        vpcId: String,
        settings: AppSettings,
        streamProfile: StreamVideoProfile,
        streamingBaseUrl: String? = nil,
        launchAppIdOverride: String? = nil,
        launcherName: String = "Auto",
        deviceId: String,
        accountLinked: Bool = true,
        dlssEntitlements: DLSSOverrideEntitlements? = nil
    ) async throws -> ActiveSession {
        let resolvedLaunchAppId = launchAppIdOverride ?? game.launchAppId
        guard let launchAppId = resolvedLaunchAppId, !launchAppId.isEmpty else {
            throw NSError(domain: "OpenNOW.Session", code: 30, userInfo: [NSLocalizedDescriptionKey: "Selected game has no launch app ID"])
        }
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let baseSource = streamingBaseUrl ?? session.provider.streamingServiceUrl
        let base = baseSource.hasSuffix("/") ? String(baseSource.dropLast()) : baseSource
        let physicalInputConnected = NativeStreamPhysicalInput.keyboardOrMouseConnected
        let deviceProfile = StreamDeviceProfile.resolve(game: game, settings: settings,
            keyboardMouseConnected: physicalInputConnected)
        deviceProfile.recordInputRequest(settings: settings, keyboardMouseConnected: physicalInputConnected,
            action: "create")
        let sessionQuery = URLQueryItemEncoder.encode([
            "keyboardLayout": StreamSettingsResolver.normalizedKeyboardLayout(settings.keyboardLayout),
            "languageCode": StreamSettingsResolver.normalizedGameLanguage(settings.gameLanguage)
        ])
        let url = URL(string: "\(base)/v2/session?\(sessionQuery)")!
        let body = Self.buildSessionBody(
            appId: launchAppId,
            title: game.title,
            settings: settings,
            profile: streamProfile,
            launcherName: launcherName,
            deviceProfile: deviceProfile,
            deviceHashId: deviceId,
            accountLinked: accountLinked,
            streamingBaseURL: base,
            dlssEntitlements: dlssEntitlements
        )
        Logger(subsystem: "OpenNOWiOS", category: "GFNAPI").info(
            "Session create profile=\(streamProfile.width)x\(streamProfile.height) fps=\(streamProfile.fps) codec=\(settings.preferredCodec, privacy: .public) color=\(settings.preferredColorQuality, privacy: .public) hdr=\(settings.hdrEnabled) identity=\(deviceProfile.clientPlatformName, privacy: .public)"
        )
        let clientId = UUID().uuidString
        let (data, response) = try await request(
            url: url,
            method: "POST",
            headers: Self.cloudMatchHeaders(
                token: token,
                clientId: clientId,
                deviceId: deviceId,
                includeOrigin: true,
                deviceProfile: deviceProfile,
                settings: settings,
                streamingBaseURL: base
            ),
            body: body,
            sessionSettings: settings
        )
        if let payload = try? parseJSON(data), CloudMatchSessionLimitError.isSessionLimit(payload) {
            throw CloudMatchSessionLimitError(
                sessions: Self.remoteSessionCandidates(in: payload["otherUserSessions"] as? [[String: Any]] ?? []),
                code: CloudMatchSessionLimitError.code(in: payload)
            )
        }
        guard response.statusCode == 200 else {
            let text = String(data: data, encoding: .utf8) ?? "unknown"
            throw NSError(domain: "OpenNOW.Session", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: text])
        }
        let json = try parseJSON(data)
        let requestStatus = json["requestStatus"] as? [String: Any]
        let statusCode = requestStatus?["statusCode"] as? Int ?? 0
        guard statusCode == 1 else {
            let description = requestStatus?["statusDescription"] as? String ?? "Session create failed"
            throw NSError(domain: "OpenNOW.Session", code: statusCode, userInfo: [NSLocalizedDescriptionKey: description])
        }
        let sessionObj = json["session"] as? [String: Any] ?? [:]
        let sessionId = sessionObj["sessionId"] as? String ?? UUID().uuidString
        let status = sessionObj["status"] as? Int ?? 1
        let queue = Self.extractQueuePosition(sessionObj: sessionObj)
        let seatSetupStep = Self.extractSeatSetupStep(sessionObj: sessionObj)
        let control = sessionObj["sessionControlInfo"] as? [String: Any]
        let controlBase = SessionControlRouting.baseURL(host: control?["ip"] as? String, port: control?["port"] as? Int)
        let serverIp = Self.extractServerIp(sessionObj: sessionObj) ?? normalizedEndpointHost(from: control?["ip"])
        let mediaConnectionInfo = Self.extractMediaConnectionInfo(sessionObj: sessionObj)
        let signaling = Self.resolveSignaling(sessionObj: sessionObj, fallbackServerIp: serverIp)
        let iceServers = Self.extractIceServers(sessionObj: sessionObj)
        let adState = Self.extractAdState(sessionObj: sessionObj)
        var active = ActiveSession(
            id: sessionId,
            game: game,
            startedAt: .now,
            status: status,
            queuePosition: queue,
            seatSetupStep: seatSetupStep,
            serverIp: serverIp,
            mediaIp: mediaConnectionInfo.ip,
            mediaPort: mediaConnectionInfo.port,
            signalingServer: signaling?.server,
            signalingUrl: signaling?.url,
            iceServers: iceServers,
            zone: Self.extractZoneId(from: base, fallback: vpcId),
            streamingBaseUrl: base,
            clientId: clientId,
            deviceId: deviceId,
            adState: adState,
            gpuType: sessionObj["gpuType"] as? String,
            negotiatedStreamProfile: Self.extractNegotiatedStreamProfile(sessionObj: sessionObj),
            requestedStreamingFeatures: Self.extractStreamingFeatures(
                (sessionObj["sessionRequestData"] as? [String: Any])?["requestedStreamingFeatures"] as? [String: Any]
            ),
            finalizedStreamingFeatures: Self.extractStreamingFeatures(sessionObj["finalizedStreamingFeatures"] as? [String: Any]),
            touchProvisioned: deviceProfile.appLaunchMode == .touchFriendly,
            nativeRtspsEndpoints: NativeStreamNVSTConfiguration.endpoints(sessionObj: sessionObj, fallbackHost: serverIp),
            nativeTransportRequired: signaling?.requiresNativeTransport
        )
        active.sessionControlBaseUrl = controlBase
        active.allocatedAppId = SessionLifecyclePolicy.allocatedAppID(in: sessionObj, fallback: resolvedLaunchAppId)
        return active
    }

    func pollSession(
        session: AuthSession,
        activeSession: ActiveSession,
        settings: AppSettings? = nil
    ) async throws -> ActiveSession {
        let primaryBase = SessionControlRouting.pollBase(for: activeSession)
        let polled = try await pollSession(session: session, activeSession: activeSession,
                                          base: primaryBase, settings: settings)
        // Android hydrates ready allocations from the assigned server. Queue routing stays on
        // sessionControlInfo; a ready rig's connection metadata is owned by that rig.
        if let directBase = SessionControlRouting.readyDetailsBase(for: polled), directBase != primaryBase {
            do {
                return try await pollSession(session: session, activeSession: polled,
                                             base: directBase, settings: settings)
            } catch where OpenNOWErrorPresenter.isCancellation(error) {
                throw error
            } catch where (error as NSError).domain == "OpenNOW.Queue" {
                throw error
            } catch where error is RemoteSessionEndedError {
                throw error
            } catch {
                // The rig may still be warming up. Preserve the successful control snapshot and
                // retry hydration on the next poll without restarting or claiming the allocation.
                logger.info("Ready session details not yet available; retaining control snapshot")
            }
        }
        return polled
    }

    private func pollSession(
        session: AuthSession,
        activeSession: ActiveSession,
        base: String,
        settings: AppSettings?
    ) async throws -> ActiveSession {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let url = URL(string: "\(base)/v2/session/\(activeSession.id)")!
        let (data, response) = try await request(
            url: url,
            method: "GET",
            headers: Self.cloudMatchHeaders(
                token: token,
                clientId: activeSession.clientId,
                deviceId: activeSession.deviceId,
                includeOrigin: false,
                settings: settings,
                streamingBaseURL: activeSession.streamingBaseUrl
            ),
            sessionSettings: settings
        )
        let parsedResponse = try? parseJSON(data)
        let requestStatus = parsedResponse?["requestStatus"] as? [String: Any]
        if CloudMatchQueueStatus.isAbandoned(requestStatus) {
            throw NSError(domain: "OpenNOW.Queue", code: 69, userInfo: [
                NSLocalizedDescriptionKey: "The cloud provider ended this queue request. Start the game again to join a new queue."
            ])
        }
        guard response.statusCode == 200 else {
            let text = String(data: data, encoding: .utf8) ?? "unknown"
            throw NSError(domain: "OpenNOW.Session", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: text])
        }

        let json = try parsedResponse ?? parseJSON(data)
        let sessionObj = try SessionLifecyclePolicy.sessionObject(in: json, httpStatus: response.statusCode)
        let status = SessionConnectionPolicy.integer(sessionObj["status"]) ?? activeSession.status
        let queue = Self.extractQueuePosition(sessionObj: sessionObj)
        let seatSetupStep = Self.extractSeatSetupStep(sessionObj: sessionObj)
        let serverIp = Self.extractServerIp(sessionObj: sessionObj) ?? activeSession.serverIp
        let mediaConnectionInfo = Self.extractMediaConnectionInfo(sessionObj: sessionObj)
        let signaling = Self.resolveSignaling(sessionObj: sessionObj, fallbackServerIp: serverIp ?? activeSession.signalingServer)
        let iceServers = Self.extractIceServers(sessionObj: sessionObj)
        let adState = Self.extractAdState(sessionObj: sessionObj)

        var updated = activeSession
        updated.status = status
        updated.queuePosition = queue
        updated.seatSetupStep = seatSetupStep
        updated.serverIp = serverIp
        let control = sessionObj["sessionControlInfo"] as? [String: Any]
        updated.sessionControlBaseUrl = SessionControlRouting.baseURL(
            host: control?["ip"] as? String,
            port: control?["port"] as? Int
        )
        updated.mediaIp = mediaConnectionInfo.ip ?? updated.mediaIp
        updated.mediaPort = mediaConnectionInfo.port > 0 ? mediaConnectionInfo.port : updated.mediaPort
        let nativeEndpoints = NativeStreamNVSTConfiguration.endpoints(sessionObj: sessionObj, fallbackHost: serverIp)
        if !nativeEndpoints.isEmpty { updated.nativeRtspsEndpoints = nativeEndpoints }
        if let signaling { updated.nativeTransportRequired = signaling.requiresNativeTransport }
        updated.signalingServer = signaling?.server ?? updated.signalingServer
        updated.signalingUrl = signaling?.url ?? updated.signalingUrl
        if !iceServers.isEmpty {
            updated.iceServers = iceServers
        }
        updated.adState = adState
        updated.allocatedAppId = SessionLifecyclePolicy.allocatedAppID(in: sessionObj, fallback: activeSession.allocatedAppId)
        updated.gpuType = sessionObj["gpuType"] as? String ?? updated.gpuType
        updated.negotiatedStreamProfile = Self.extractNegotiatedStreamProfile(sessionObj: sessionObj) ?? updated.negotiatedStreamProfile
        updated.requestedStreamingFeatures = Self.extractStreamingFeatures(
            (sessionObj["sessionRequestData"] as? [String: Any])?["requestedStreamingFeatures"] as? [String: Any]
        ) ?? updated.requestedStreamingFeatures
        updated.finalizedStreamingFeatures = Self.extractStreamingFeatures(sessionObj["finalizedStreamingFeatures"] as? [String: Any]) ?? updated.finalizedStreamingFeatures
        return mergeQueueSessionState(previous: activeSession, next: updated)
    }

    func reportSessionAd(
        session: AuthSession,
        activeSession: ActiveSession,
        adId: String,
        action: SessionAdAction,
        watchedTimeInMs: Int? = nil,
        pausedTimeInMs: Int? = nil,
        cancelReason: String? = nil,
        errorInfo: String? = nil,
        settings: AppSettings? = nil
    ) async throws -> ActiveSession {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let base = SessionControlRouting.pollBase(for: activeSession)
        let url = URL(string: "\(base)/v2/session/\(activeSession.id)")!
        let actionCodes: [SessionAdAction: Int] = [
            .start: 1,
            .pause: 2,
            .resume: 3,
            .finish: 4,
            .cancel: 5
        ]
        var adUpdate: [String: Any] = [
            "adId": adId,
            "adAction": actionCodes[action] ?? 1,
            "clientTimestamp": Int(Date().timeIntervalSince1970)
        ]
        if let watchedTimeInMs {
            adUpdate["watchedTimeInMs"] = max(0, watchedTimeInMs)
        }
        if let pausedTimeInMs {
            adUpdate["pausedTimeInMs"] = max(0, pausedTimeInMs)
        }
        if let cancelReason, !cancelReason.isEmpty {
            adUpdate["cancelReason"] = cancelReason
        }
        if let errorInfo, !errorInfo.isEmpty {
            adUpdate["errorInfo"] = errorInfo
        }
        let requestBody: [String: Any] = [
            "action": GFNConstants.sessionModifyActionAdUpdate,
            "adUpdates": [adUpdate]
        ]
        let body = try JSONSerialization.data(withJSONObject: requestBody)
        let (data, response) = try await request(
            url: url,
            method: "PUT",
            headers: Self.cloudMatchHeaders(
                token: token,
                clientId: activeSession.clientId,
                deviceId: activeSession.deviceId,
                includeOrigin: true,
                settings: settings,
                streamingBaseURL: activeSession.streamingBaseUrl
            ),
            body: body,
            sessionSettings: settings
        )
        guard response.statusCode == 200 else {
            let text = String(data: data, encoding: .utf8) ?? "unknown"
            throw NSError(domain: "OpenNOW.SessionAd", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: text])
        }
        let json = try parseJSON(data)
        let requestStatus = json["requestStatus"] as? [String: Any]
        let statusCode = requestStatus?["statusCode"] as? Int ?? 0
        guard statusCode == 1 else {
            let description = requestStatus?["statusDescription"] as? String ?? "Ad update failed"
            throw NSError(domain: "OpenNOW.SessionAd", code: statusCode, userInfo: [NSLocalizedDescriptionKey: description])
        }
        let sessionObj = json["session"] as? [String: Any] ?? [:]
        var updated = activeSession
        updated.status = sessionObj["status"] as? Int ?? updated.status
        updated.queuePosition = Self.extractQueuePosition(sessionObj: sessionObj) ?? updated.queuePosition
        updated.seatSetupStep = Self.extractSeatSetupStep(sessionObj: sessionObj) ?? updated.seatSetupStep
        let adControl = sessionObj["sessionControlInfo"] as? [String: Any]
        updated.sessionControlBaseUrl = SessionControlRouting.baseURL(
            host: adControl?["ip"] as? String, port: adControl?["port"] as? Int
        ) ?? updated.sessionControlBaseUrl
        updated.adState = Self.extractAdState(sessionObj: sessionObj)
        updated.gpuType = sessionObj["gpuType"] as? String ?? updated.gpuType
        updated.negotiatedStreamProfile = Self.extractNegotiatedStreamProfile(sessionObj: sessionObj) ?? updated.negotiatedStreamProfile
        updated.requestedStreamingFeatures = Self.extractStreamingFeatures(
            (sessionObj["sessionRequestData"] as? [String: Any])?["requestedStreamingFeatures"] as? [String: Any]
        ) ?? updated.requestedStreamingFeatures
        updated.finalizedStreamingFeatures = Self.extractStreamingFeatures(sessionObj["finalizedStreamingFeatures"] as? [String: Any]) ?? updated.finalizedStreamingFeatures
        return updated
    }

    func stopSession(session: AuthSession, activeSession: ActiveSession) async throws {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let base = SessionControlRouting.pollBase(for: activeSession)
        let url = URL(string: "\(base)/v2/session/\(activeSession.id)")!
        let (_, response) = try await request(
            url: url,
            method: "DELETE",
            headers: Self.cloudMatchHeaders(
                token: token,
                clientId: activeSession.clientId,
                deviceId: activeSession.deviceId,
                includeOrigin: false
            )
        )
        guard response.statusCode == 200 || response.statusCode == 204 else {
            throw NSError(domain: "OpenNOW.Session", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: "Failed to stop session"])
        }
    }

    func stopRemoteSession(
        session: AuthSession,
        candidate: RemoteSessionCandidate,
        streamingBaseUrl: String,
        vpcId: String
    ) async throws {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let targetHost = Self.remoteSessionTargetHost(
            serverIp: candidate.serverIp,
            streamingBaseUrl: streamingBaseUrl,
            vpcId: vpcId
        )
        let base = candidate.sessionControlBaseUrl ?? "https://\(targetHost)"
        let url = URL(string: "\(base)/v2/session/\(candidate.id)")!
        let (_, response) = try await request(
            url: url,
            method: "DELETE",
            headers: Self.cloudMatchHeaders(
                token: token,
                clientId: UUID().uuidString,
                deviceId: UUID().uuidString,
                includeOrigin: false
            )
        )
        guard response.statusCode == 200 || response.statusCode == 204 else {
            throw NSError(domain: "OpenNOW.Session", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: "Failed to end remote session"])
        }
    }

    func fetchActiveSessions(
        session: AuthSession,
        streamingBaseUrl: String,
        vpcId: String,
        settings: AppSettings? = nil,
        deviceId: String? = nil
    ) async throws -> [RemoteSessionCandidate] {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let base = Self.normalizedStreamingBase(streamingBaseUrl, vpcId: vpcId)
        let requestDeviceId = deviceId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            ? deviceId!
            : UUID().uuidString
        let url = URL(string: "\(base)/v2/session")!
        let (data, response) = try await request(
            url: url,
            method: "GET",
            headers: Self.cloudMatchHeaders(
                token: token,
                clientId: UUID().uuidString,
                deviceId: requestDeviceId,
                includeOrigin: false,
                settings: settings,
                streamingBaseURL: base
            ),
            sessionSettings: settings
        )
        guard response.statusCode == 200 else {
            throw responseError(domain: "OpenNOW.SessionList", response: response, data: data,
                                fallback: "Active sessions could not be refreshed.")
        }
        let json = try parseJSON(data)
        let requestStatus = json["requestStatus"] as? [String: Any]
        guard SessionConnectionPolicy.integer(requestStatus?["statusCode"]) == 1 else {
            throw NSError(domain: "OpenNOW.SessionList", code: SessionConnectionPolicy.integer(requestStatus?["statusCode"]) ?? -1,
                          userInfo: [NSLocalizedDescriptionKey: requestStatus?["statusDescription"] as? String
                            ?? "Active sessions could not be refreshed."])
        }
        let sessions = json["sessions"] as? [[String: Any]] ?? []
        return Self.remoteSessionCandidates(in: sessions)
    }

    static func remoteSessionCandidates(in sessions: [[String: Any]]) -> [RemoteSessionCandidate] {
        sessions.compactMap { item in
            let status = SessionConnectionPolicy.integer(item["status"]) ?? 0
            guard status == 1 || status == 2 || status == 3 else { return nil }
            guard let sessionId = item["sessionId"] as? String else { return nil }
            let sessionRequestData = item["sessionRequestData"] as? [String: Any]
            let appId = SessionLifecyclePolicy.allocatedAppID(in: item)
            let serverIp = Self.extractServerIp(sessionObj: item)
            let streamSettingsSignature = Self.metadataValue(
                key: GFNConstants.streamSettingsMetadataKey,
                in: sessionRequestData?["metaData"] as? [[String: Any]]
            )
            let negotiatedProfile = Self.extractNegotiatedStreamProfile(sessionObj: item)
            let control = item["sessionControlInfo"] as? [String: Any]
            return RemoteSessionCandidate(
                id: sessionId,
                appId: appId,
                status: status,
                serverIp: serverIp,
                streamSettingsSignature: streamSettingsSignature,
                resolution: negotiatedProfile?.resolution,
                fps: negotiatedProfile?.fps,
                colorQuality: negotiatedProfile?.colorQuality,
                hdrEnabled: Self.toBoolean((item["finalizedStreamingFeatures"] as? [String: Any])?["trueHdr"]),
                sessionControlBaseUrl: SessionControlRouting.baseURL(
                    host: control?["ip"] as? String, port: SessionConnectionPolicy.integer(control?["port"])
                )
            )
        }
    }

    func resumeQueuedSession(
        session: AuthSession,
        candidate: RemoteSessionCandidate,
        game: CloudGame,
        streamingBaseUrl: String,
        vpcId: String,
        settings: AppSettings,
        deviceId: String,
        touchProvisioned: Bool? = nil
    ) async throws -> ActiveSession {
        var pending = ActiveSession(
            id: candidate.id, game: game, startedAt: .now, status: candidate.status,
            queuePosition: nil, seatSetupStep: nil, serverIp: candidate.serverIp,
            mediaIp: nil, mediaPort: 0, signalingServer: nil, signalingUrl: nil,
            iceServers: [], zone: vpcId, streamingBaseUrl: streamingBaseUrl,
            clientId: UUID().uuidString, deviceId: deviceId, adState: nil
        )
        pending.sessionControlBaseUrl = candidate.sessionControlBaseUrl
        pending.allocatedAppId = candidate.appId
        pending.touchProvisioned = touchProvisioned
        let hydrated = try await pollSession(session: session, activeSession: pending, settings: settings)
        return mergeQueueSessionState(previous: pending, next: hydrated)
    }

    func claimSession(
        session: AuthSession,
        candidate: RemoteSessionCandidate,
        game: CloudGame,
        streamingBaseUrl: String,
        vpcId: String,
        settings: AppSettings,
        deviceId: String,
        touchProvisionedOverride: Bool? = nil,
        membershipTier: String? = nil
    ) async throws -> ActiveSession {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        let clientId = UUID().uuidString
        let claimDeviceId = deviceId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? UUID().uuidString : deviceId
        // The caller passes the subscription's tier. The auth session's own tier can be stale or
        // "FREE" after a token refresh, which capped every reopen at 60 FPS on an Ultimate plan.
        let streamProfile = StreamSettingsResolver.profile(
            for: settings, membershipTier: membershipTier ?? session.user.membershipTier)
        // Claiming repeats the session request body. During recovery, retain the input device
        // profile chosen when this allocation was created instead of letting a transient hot-plug
        // silently change a touch session into a controller session (or vice versa).
        let physicalInputConnected = NativeStreamPhysicalInput.keyboardOrMouseConnected
        let deviceProfile = StreamDeviceProfile.resolve(game: game, settings: settings,
            keyboardMouseConnected: physicalInputConnected,
            touchProvisionedOverride: touchProvisionedOverride)
        deviceProfile.recordInputRequest(settings: settings, keyboardMouseConnected: physicalInputConnected,
            action: "claim")
        let zoneBase = Self.normalizedStreamingBase(streamingBaseUrl, vpcId: vpcId)
        var effectiveServerIp = Self.remoteSessionTargetHost(
            serverIp: candidate.serverIp,
            streamingBaseUrl: zoneBase,
            vpcId: vpcId
        )
        if Self.isZoneHostname(effectiveServerIp) {
            do {
                let preflightURL = URL(string: "https://\(effectiveServerIp)/v2/session/\(candidate.id)")!
                let (prefetchData, prefetchResponse) = try await request(
                    url: preflightURL,
                    method: "GET",
                    headers: Self.cloudMatchHeaders(
                        token: token,
                        clientId: clientId,
                        deviceId: claimDeviceId,
                        includeOrigin: false,
                        deviceProfile: deviceProfile,
                        settings: settings,
                        streamingBaseURL: zoneBase
                    ),
                    sessionSettings: settings
                )
                if prefetchResponse.statusCode == 200,
                   let prefetchJSON = try? parseJSON(prefetchData),
                   let prefetchSession = prefetchJSON["session"] as? [String: Any],
                   let realIp = Self.extractServerIp(sessionObj: prefetchSession),
                   !realIp.isEmpty {
                    effectiveServerIp = realIp
                }
            } catch {
            }
        }

        var validationSessionObj: [String: Any] = [:]
        var preClaimStatus: Int?
        do {
            let validationURL = URL(string: "https://\(effectiveServerIp)/v2/session/\(candidate.id)")!
            let (validationData, validationResponse) = try await request(
                url: validationURL,
                method: "GET",
                headers: Self.cloudMatchHeaders(
                    token: token,
                    clientId: clientId,
                    deviceId: claimDeviceId,
                    includeOrigin: false,
                    deviceProfile: deviceProfile,
                    settings: settings,
                    streamingBaseURL: zoneBase
                    ),
                    sessionSettings: settings
                )
            guard validationResponse.statusCode == 200 else {
                throw responseError(domain: "OpenNOW.Session", response: validationResponse, data: validationData,
                                    fallback: "The cloud session could not be checked before resuming.")
            }
            let validationJSON = try parseJSON(validationData)
            validationSessionObj = try SessionLifecyclePolicy.sessionObject(in: validationJSON, httpStatus: validationResponse.statusCode)
            preClaimStatus = SessionConnectionPolicy.integer(validationSessionObj["status"])
            guard let preClaimStatus, SessionLifecyclePolicy.isLaunchable(preClaimStatus) else {
                throw NSError(domain: "OpenNOW.Session", code: -1, userInfo: [
                    NSLocalizedDescriptionKey: "The cloud session is still cleaning up. Check again in a moment."
                ])
            }
        } catch {
            throw error
        }

        guard let allocatedAppID = SessionLifecyclePolicy.allocatedAppID(in: validationSessionObj, fallback: candidate.appId) else {
            throw NSError(domain: "OpenNOW.Session", code: -1, userInfo: [
                NSLocalizedDescriptionKey: "The launcher for this cloud session could not be verified. Refresh account sessions and try again."
            ])
        }
        var claimJSON: [String: Any] = [:]
        if preClaimStatus != 1 {
            let sessionQuery = URLQueryItemEncoder.encode([
                "keyboardLayout": StreamSettingsResolver.normalizedKeyboardLayout(settings.keyboardLayout),
                "languageCode": StreamSettingsResolver.normalizedGameLanguage(settings.gameLanguage)
            ])
            let claimURL = URL(string: "https://\(effectiveServerIp)/v2/session/\(candidate.id)?\(sessionQuery)")!
            let claimBody = Self.buildClaimBody(
                sessionId: candidate.id,
                appId: allocatedAppID,
                settings: settings,
                profile: streamProfile,
                deviceProfile: deviceProfile,
                deviceHashId: claimDeviceId,
                streamingBaseURL: zoneBase
            )

            let (claimData, claimResponse) = try await request(
                url: claimURL,
                method: "PUT",
                headers: Self.cloudMatchHeaders(
                    token: token,
                    clientId: clientId,
                    deviceId: claimDeviceId,
                    includeOrigin: true,
                    deviceProfile: deviceProfile,
                    settings: settings,
                    streamingBaseURL: zoneBase
                ),
                body: claimBody,
                sessionSettings: settings
            )
            guard claimResponse.statusCode == 200 else {
                let text = String(data: claimData, encoding: .utf8) ?? "unknown"
                throw NSError(domain: "OpenNOW.Session", code: claimResponse.statusCode, userInfo: [NSLocalizedDescriptionKey: text])
            }
            claimJSON = try parseJSON(claimData)
            if let claimedSession = claimJSON["session"] as? [String: Any],
               let status = SessionConnectionPolicy.integer(claimedSession["status"]),
               SessionLifecyclePolicy.isTerminal(status) {
                throw RemoteSessionEndedError(status: status)
            }
        }

        let claimSessionObj = claimJSON["session"] as? [String: Any] ?? [:]
        let resolvedSessionObj = claimSessionObj.isEmpty ? validationSessionObj : claimSessionObj
        let claimServerIp = Self.extractServerIp(sessionObj: claimSessionObj)
            ?? Self.extractServerIp(sessionObj: validationSessionObj)
            ?? candidate.serverIp
            ?? effectiveServerIp
        let mediaConnectionInfo = Self.extractMediaConnectionInfo(sessionObj: resolvedSessionObj)
        let signaling = Self.resolveSignaling(sessionObj: resolvedSessionObj, fallbackServerIp: claimServerIp)
        let iceServers = Self.extractIceServers(sessionObj: resolvedSessionObj)

        var active = ActiveSession(
            id: candidate.id,
            game: game,
            startedAt: .now,
            status: (resolvedSessionObj["status"] as? Int) ?? candidate.status,
            queuePosition: Self.extractQueuePosition(sessionObj: resolvedSessionObj),
            seatSetupStep: Self.extractSeatSetupStep(sessionObj: resolvedSessionObj),
            serverIp: claimServerIp,
            mediaIp: mediaConnectionInfo.ip,
            mediaPort: mediaConnectionInfo.port,
            signalingServer: signaling?.server ?? claimServerIp,
            signalingUrl: signaling?.url ?? "wss://\(claimServerIp):443/nvst/",
            iceServers: iceServers,
            zone: vpcId,
            streamingBaseUrl: zoneBase,
            clientId: clientId,
            deviceId: claimDeviceId,
            adState: Self.extractAdState(sessionObj: resolvedSessionObj),
            gpuType: resolvedSessionObj["gpuType"] as? String,
            negotiatedStreamProfile: Self.extractNegotiatedStreamProfile(sessionObj: resolvedSessionObj),
            requestedStreamingFeatures: Self.extractStreamingFeatures(
                (resolvedSessionObj["sessionRequestData"] as? [String: Any])?["requestedStreamingFeatures"] as? [String: Any]
            ),
            finalizedStreamingFeatures: Self.extractStreamingFeatures(resolvedSessionObj["finalizedStreamingFeatures"] as? [String: Any]),
            touchProvisioned: deviceProfile.appLaunchMode == .touchFriendly,
            nativeRtspsEndpoints: NativeStreamNVSTConfiguration.endpoints(sessionObj: resolvedSessionObj, fallbackHost: claimServerIp),
            nativeTransportRequired: signaling?.requiresNativeTransport
        )
        let claimedControl = (resolvedSessionObj["sessionControlInfo"] as? [String: Any])
            ?? (validationSessionObj["sessionControlInfo"] as? [String: Any])
        active.sessionControlBaseUrl = SessionControlRouting.baseURL(
            host: claimedControl?["ip"] as? String, port: claimedControl?["port"] as? Int
        )
        active.allocatedAppId = SessionLifecyclePolicy.allocatedAppID(in: resolvedSessionObj, fallback: allocatedAppID)

        for _ in 0..<45 {
            let polled = try await pollSession(session: session, activeSession: active, settings: settings)
            active = polled
            if active.status == 2 || active.status == 3 {
                return active
            }
            try? await Task.sleep(for: .seconds(1))
        }
        return active
    }

    private static func normalizedStreamingBase(_ streamingBaseUrl: String, vpcId: String) -> String {
        let trimmed = streamingBaseUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        if let host = URL(string: trimmed)?.host, !host.isEmpty {
            return trimmed.hasSuffix("/") ? String(trimmed.dropLast()) : trimmed
        }
        return "https://\(vpcId.lowercased()).cloudmatchbeta.nvidiagrid.net"
    }

    private static func remoteSessionTargetHost(serverIp: String?, streamingBaseUrl: String, vpcId: String) -> String {
        if let serverIp = normalizedEndpointHost(from: serverIp) {
            return serverIp
        }
        if let host = normalizedEndpointHost(from: URL(string: normalizedStreamingBase(streamingBaseUrl, vpcId: vpcId))?.host) {
            return host
        }
        return "\(vpcId.lowercased()).cloudmatchbeta.nvidiagrid.net"
    }

    private static func isZoneHostname(_ value: String) -> Bool {
        let normalized = value.lowercased()
        return normalized.contains("cloudmatchbeta.nvidiagrid.net") || normalized.contains("cloudmatch.nvidiagrid.net")
    }

    private static func extractZoneId(from streamingBaseUrl: String, fallback: String) -> String {
        guard let host = URL(string: streamingBaseUrl)?.host,
              let zoneId = host.split(separator: ".").first,
              !zoneId.isEmpty else {
            return fallback
        }
        return String(zoneId).uppercased()
    }

    private static func extractServerIp(sessionObj: [String: Any]) -> String? {
        if let route = SessionConnectionPolicy.resolve(session: sessionObj, fallbackHost: nil) { return route.allocationHost }
        if let connections = sessionObj["connectionInfo"] as? [[String: Any]] {
            if let usage14 = connections.first(where: { ($0["usage"] as? Int) == 14 }) {
                if let ip = normalizedEndpointHost(from: usage14["ip"]) {
                    return ip
                }
                if let resourceHost = normalizedEndpointHost(from: usage14["resourcePath"]) {
                    return resourceHost
                }
            }
            if let any = connections.first {
                if let ip = normalizedEndpointHost(from: any["ip"]) {
                    return ip
                }
            }
        }
        if let control = sessionObj["sessionControlInfo"] as? [String: Any] {
            if let ip = normalizedEndpointHost(from: control["ip"]) {
                return ip
            }
        }
        return nil
    }

    private static func metadataValue(key: String, in metadata: [[String: Any]]?) -> String? {
        guard let item = metadata?.first(where: {
            guard let itemKey = $0["key"] as? String else { return false }
            return itemKey.caseInsensitiveCompare(key) == .orderedSame
        }) else {
            return nil
        }
        guard let rawValue = item["value"], !(rawValue is NSNull) else {
            return nil
        }
        let value = String(describing: rawValue).trimmingCharacters(in: .whitespacesAndNewlines)
        return value.isEmpty ? nil : value
    }

    private static func extractMediaConnectionInfo(sessionObj: [String: Any]) -> (ip: String?, port: Int) {
        SessionConnectionPolicy.mediaEndpoint(session: sessionObj)
    }

    private static func extractSeatSetupStep(sessionObj: [String: Any]) -> Int? {
        let seatSetupInfo = sessionObj["seatSetupInfo"] as? [String: Any]
        return SessionConnectionPolicy.integer(seatSetupInfo?["seatSetupStep"])
    }

    private static func toPositiveInt(_ value: Any?) -> Int? {
        guard let number = SessionConnectionPolicy.integer(value), number > 0 else { return nil }
        return number
    }

    private static func toNonnegativeInt(_ value: Any?) -> Int? {
        guard let number = SessionConnectionPolicy.integer(value), number >= 0 else { return nil }
        return number
    }

    private static func toBoolean(_ value: Any?) -> Bool? {
        if let boolValue = value as? Bool {
            return boolValue
        }
        if let intValue = value as? Int {
            return intValue != 0
        }
        if let doubleValue = value as? Double {
            return doubleValue != 0
        }
        if let stringValue = value as? String {
            let normalized = stringValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if normalized == "true" || normalized == "1" {
                return true
            }
            if normalized == "false" || normalized == "0" {
                return false
            }
        }
        return nil
    }

    private static func toOptionalString(_ value: Any?) -> String? {
        guard let stringValue = value as? String else { return nil }
        let trimmed = stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private static func normalizeSessionAdInfo(ad: [String: Any], index: Int) -> SessionAdInfo? {
        let adId = toOptionalString(ad["adId"]) ?? "ad-\(index + 1)"
        let mediaFiles = (ad["adMediaFiles"] as? [[String: Any]] ?? []).compactMap { item -> SessionAdMediaFile? in
            let mediaFileUrl = toOptionalString(item["mediaFileUrl"])
            let encodingProfile = toOptionalString(item["encodingProfile"])
            guard mediaFileUrl != nil || encodingProfile != nil else { return nil }
            return SessionAdMediaFile(mediaFileUrl: mediaFileUrl, encodingProfile: encodingProfile)
        }
        let adLengthInSeconds = ad["adLengthInSeconds"] as? Double
        let durationMs = adLengthInSeconds.flatMap { toPositiveInt(($0 * 1000).rounded()) }
            ?? toPositiveInt(ad["durationMs"])
            ?? toPositiveInt(ad["durationInMs"])
        let state = ad["state"] as? Int
        let adState = ad["adState"] as? Int
        let adUrl = toOptionalString(ad["adUrl"])
        let mediaUrl = toOptionalString(ad["mediaUrl"]) ?? toOptionalString(ad["videoUrl"]) ?? toOptionalString(ad["url"])
        let clickThroughUrl = toOptionalString(ad["clickThroughUrl"])
        let title = toOptionalString(ad["title"])
        let description = toOptionalString(ad["description"])
        return SessionAdInfo(
            adId: adId,
            state: state,
            adState: adState,
            adUrl: adUrl,
            mediaUrl: mediaUrl,
            adMediaFiles: mediaFiles,
            clickThroughUrl: clickThroughUrl,
            adLengthInSeconds: adLengthInSeconds,
            durationMs: durationMs,
            title: title,
            description: description
        )
    }

    private static func extractAdState(sessionObj: [String: Any]) -> SessionAdState? {
        let sessionAdsRequired = toBoolean(sessionObj["sessionAdsRequired"])
            ?? toBoolean(sessionObj["isAdsRequired"])
            ?? toBoolean((sessionObj["sessionProgress"] as? [String: Any])?["isAdsRequired"])
            ?? toBoolean((sessionObj["progressInfo"] as? [String: Any])?["isAdsRequired"])
        let adsRaw = sessionObj["sessionAds"] as? [[String: Any]] ?? []
        let ads = adsRaw.enumerated().compactMap { normalizeSessionAdInfo(ad: $0.element, index: $0.offset) }
        let opportunityRaw = sessionObj["opportunity"] as? [String: Any]
        let opportunity = opportunityRaw.map {
            SessionOpportunityInfo(
                state: toOptionalString($0["state"]),
                queuePaused: toBoolean($0["queuePaused"]),
                gracePeriodSeconds: toPositiveInt($0["gracePeriodSeconds"]),
                message: toOptionalString($0["message"]),
                title: toOptionalString($0["title"]),
                description: toOptionalString($0["description"])
            )
        }
        let queuePaused = opportunity?.queuePaused ?? {
            guard let state = opportunity?.state else { return nil }
            return state.lowercased() == "graceperiodstart"
        }()
        let effectiveAdsRequired = sessionAdsRequired ?? !ads.isEmpty
        let message = opportunity?.message ?? opportunity?.description ?? (queuePaused == true ? "Resume ads to stay in queue." : nil)
        if !effectiveAdsRequired, ads.isEmpty, queuePaused != true, message == nil {
            return nil
        }
        return SessionAdState(
            isAdsRequired: effectiveAdsRequired,
            sessionAdsRequired: sessionAdsRequired,
            isQueuePaused: queuePaused,
            gracePeriodSeconds: opportunity?.gracePeriodSeconds,
            message: message,
            sessionAds: ads,
            ads: ads,
            opportunity: opportunity,
            serverSentEmptyAds: sessionObj["sessionAds"] == nil || sessionObj["sessionAds"] is NSNull
        )
    }

    private static func extractQueuePosition(sessionObj: [String: Any]) -> Int? {
        toPositiveInt(sessionObj["queuePosition"])
            ?? toPositiveInt((sessionObj["seatSetupInfo"] as? [String: Any])?["queuePosition"])
            ?? toPositiveInt((sessionObj["sessionProgress"] as? [String: Any])?["queuePosition"])
            ?? toPositiveInt((sessionObj["progressInfo"] as? [String: Any])?["queuePosition"])
    }

    private static func extractStreamingFeatures(_ features: [String: Any]?) -> StreamingFeatures? {
        guard let features else { return nil }
        let normalized = StreamingFeatures(
            reflex: toBoolean(features["reflex"]),
            bitDepth: toNonnegativeInt(features["bitDepth"]),
            chromaFormat: toNonnegativeInt(features["chromaFormat"]),
            enabledL4S: toBoolean(features["enabledL4S"]),
            trueHdr: toBoolean(features["trueHdr"])
        )
        if normalized.reflex == nil,
           normalized.bitDepth == nil,
           normalized.chromaFormat == nil,
           normalized.enabledL4S == nil,
           normalized.trueHdr == nil {
            return nil
        }
        return normalized
    }

    private static func extractNegotiatedStreamProfile(sessionObj: [String: Any]) -> NegotiatedStreamProfile? {
        let requested = (sessionObj["sessionRequestData"] as? [String: Any])?["requestedStreamingFeatures"] as? [String: Any]
        let finalized = sessionObj["finalizedStreamingFeatures"] as? [String: Any]
        let monitor = ((sessionObj["sessionRequestData"] as? [String: Any])?["clientRequestMonitorSettings"] as? [[String: Any]])?.first
            ?? (sessionObj["monitorSettings"] as? [[String: Any]])?.first
        let width = toPositiveInt(monitor?["widthInPixels"])
        let height = toPositiveInt(monitor?["heightInPixels"])
        let bitDepth = toNonnegativeInt(finalized?["bitDepth"]) ?? toNonnegativeInt(requested?["bitDepth"])
        let chromaFormat = toNonnegativeInt(finalized?["chromaFormat"]) ?? toNonnegativeInt(requested?["chromaFormat"])
        let colorQuality = CloudMatchStreamingFeatureRequest.normalizedColorQuality(
            bitDepth: bitDepth, chromaFormat: chromaFormat
        )
        let resolution = width.flatMap { width in
            height.map { "\(width)x\($0)" }
        }
        let normalized = NegotiatedStreamProfile(
            resolution: resolution,
            fps: toPositiveInt(monitor?["framesPerSecond"]),
            codec: toOptionalString(sessionObj["codec"]) ?? toOptionalString(finalized?["codec"]) ?? toOptionalString(requested?["codec"]),
            colorQuality: colorQuality,
            enableL4S: toBoolean(finalized?["enabledL4S"]) ?? toBoolean(requested?["enabledL4S"]),
            enableReflex: toBoolean(finalized?["reflex"]) ?? toBoolean(requested?["reflex"])
        )
        if normalized.resolution == nil,
           normalized.fps == nil,
           normalized.codec == nil,
           normalized.colorQuality == nil,
           normalized.enableL4S == nil,
           normalized.enableReflex == nil {
            return nil
        }
        return normalized
    }

    private static func resolveSignaling(sessionObj: [String: Any], fallbackServerIp: String?) -> SessionConnectionPolicy.Route? {
        SessionConnectionPolicy.resolve(session: sessionObj, fallbackHost: fallbackServerIp)
    }

    private static func extractIceServers(sessionObj: [String: Any]) -> [IceServerConfig] {
        let config = sessionObj["iceServerConfiguration"] as? [String: Any]
        let raw = config?["iceServers"] as? [[String: Any]] ?? []
        let servers = raw.compactMap { entry -> IceServerConfig? in
            let urlsValue = entry["urls"]
            let urls: [String]
            if let list = urlsValue as? [String] {
                urls = list
            } else if let single = urlsValue as? String {
                urls = [single]
            } else {
                urls = []
            }
            guard !urls.isEmpty else { return nil }
            return IceServerConfig(
                urls: urls,
                username: entry["username"] as? String,
                credential: entry["credential"] as? String
            )
        }
        if !servers.isEmpty {
            return servers
        }
        return [
            IceServerConfig(urls: ["stun:stun.l.google.com:19302"], username: nil, credential: nil),
            IceServerConfig(urls: ["stun:stun1.l.google.com:19302"], username: nil, credential: nil)
        ]
    }

    private func fetchServerInfo(token: String, streamingBaseUrl: String) async throws -> (vpcId: String?, regions: [StreamRegion]) {
        let normalized = streamingBaseUrl.hasSuffix("/") ? streamingBaseUrl : "\(streamingBaseUrl)/"
        let (data, response) = try await request(
            url: URL(string: "\(normalized)v2/serverInfo")!,
            headers: [
                "Accept": "application/json",
                "Authorization": "GFNJWT \(token)",
                "nv-client-id": GFNConstants.lcarsClientId,
                "nv-client-type": "BROWSER",
                "nv-client-version": GFNConstants.gfnClientVersion,
                "nv-client-streamer": "WEBRTC",
                "nv-device-os": "WINDOWS",
                "nv-device-type": "DESKTOP",
                "User-Agent": GFNConstants.userAgent
            ]
        )
        guard response.statusCode == 200 else {
            return (nil, [])
        }
        let json = try parseJSON(data)
        let requestStatus = json["requestStatus"] as? [String: Any]
        let vpcId = requestStatus?["serverId"] as? String
        let metadata = json["metaData"] as? [[String: Any]] ?? []
        let regions = metadata.compactMap { entry -> StreamRegion? in
            guard let key = entry["key"] as? String,
                  key != "gfn-regions",
                  !key.starts(with: "gfn-"),
                  let rawValue = entry["value"] as? String,
                  var components = URLComponents(string: rawValue),
                  components.scheme?.lowercased() == "https",
                  components.host != nil else {
                return nil
            }
            if components.path.isEmpty {
                components.path = "/"
            } else if !components.path.hasSuffix("/") {
                components.path += "/"
            }
            guard let normalizedURL = components.url?.absoluteString else { return nil }
            guard !StreamZonePolicy.isBlocked(key), !StreamZonePolicy.isBlocked(normalizedURL) else {
                return nil
            }
            return StreamRegion(name: key, url: normalizedURL)
        }
        .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        return (vpcId, regions)
    }

    private func fetchPanels(token: String, panelNames: [String], vpcId: String) async throws -> [String: Any] {
        let variablesData: [String: Any] = [
            "vpcId": vpcId,
            "locale": "en_US",
            "panelNames": panelNames
        ]
        let variables = String(data: try JSONSerialization.data(withJSONObject: variablesData), encoding: .utf8) ?? "{}"
        let panelHash = GFNConstants.panelsQueryHash
        let extensionsData: [String: Any] = ["persistedQuery": ["sha256Hash": panelHash]]
        let extensions = String(data: try JSONSerialization.data(withJSONObject: extensionsData), encoding: .utf8) ?? "{}"
        var components = URLComponents(string: GFNConstants.graphQL)!
        components.queryItems = [
            .init(name: "requestType", value: panelNames.contains("LIBRARY") ? "panels/Library" : "panels/MainV2"),
            .init(name: "extensions", value: extensions),
            .init(name: "huId", value: UUID().uuidString.replacingOccurrences(of: "-", with: "")),
            .init(name: "variables", value: variables)
        ]
        let (data, response) = try await request(
            url: components.url!,
            headers: [
                "Accept": "application/json, text/plain, */*",
                "Content-Type": "application/graphql",
                "Origin": "https://play.geforcenow.com",
                "Referer": "https://play.geforcenow.com/",
                "Authorization": "GFNJWT \(token)",
                "nv-client-id": GFNConstants.lcarsClientId,
                "nv-client-type": "NATIVE",
                "nv-client-version": GFNConstants.gfnClientVersion,
                "nv-client-streamer": "NVIDIA-CLASSIC",
                "nv-device-os": "WINDOWS",
                "nv-device-type": "DESKTOP",
                "nv-browser-type": "CHROME",
                "User-Agent": GFNConstants.userAgent
            ]
        )
        guard response.statusCode == 200 else {
            let text = String(data: data, encoding: .utf8) ?? "unknown"
            throw NSError(domain: "OpenNOW.Games", code: response.statusCode, userInfo: [NSLocalizedDescriptionKey: text])
        }
        let payload = try parseJSON(data)
        if let errors = payload["errors"] as? [[String: Any]], !errors.isEmpty {
            let message = errors.compactMap { $0["message"] as? String }.joined(separator: ", ")
            throw NSError(domain: "OpenNOW.Games", code: -1, userInfo: [NSLocalizedDescriptionKey: message])
        }
        return payload
    }

    private func fetchAppMetadata(
        token: String,
        appIds: [String],
        vpcId: String,
        timeoutInterval: TimeInterval? = nil
    ) async throws -> [String: Any] {
        let uniqueAppIds = Array(Set(appIds.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }))
        guard !uniqueAppIds.isEmpty else {
            return ["data": ["apps": ["items": []]]]
        }
        // Explicit selection includes NVIDIA's per-store capability flags and avoids a stale
        // persisted-query registry entry. Keep metadata in one bounded request per chunk.
        let document = """
        query AppMetadata($vpcId:String!,$appIds:[String!]!){apps(vpcId:$vpcId,appIds:$appIds,language:"en_US"){items{id title shortDescription longDescription publisherName developerName genres images{GAME_BOX_ART HERO_IMAGE TV_BANNER KEY_ART SCREENSHOTS} variants{id appStore storeUrl supportedControls streetDate gfn{status library{status selected lastPlayedDate} features{__typename ... on GfnSubscriptionFeatureInterface{key} ... on GfnSubscriptionFeatureValue{value} ... on GfnSubscriptionFeatureValueList{values}}}} gfn{playType playabilityState minimumMembershipTierLabel} contentRatings{type categoryKey contentDescriptorKeys interactiveElementKeys}}}}
        """
        let body = try JSONSerialization.data(withJSONObject: ["query": document,
            "variables": ["vpcId": vpcId, "appIds": uniqueAppIds]])
        let (data, response) = try await request(
            url: URL(string: GFNConstants.graphQL)!, method: "POST",
            headers: Self.desktopGraphQLHeaders(token: token, contentType: "application/json"),
            body: body, timeoutInterval: timeoutInterval)
        guard response.statusCode == 200 else {
            let text = String(data: data, encoding: .utf8) ?? "unknown"
            throw NSError(domain: "OpenNOW.GameMetadata", code: response.statusCode,
                          userInfo: [NSLocalizedDescriptionKey: text])
        }
        return try parseJSON(data)
    }

    private func fetchAppMetadataWithRegistryRetry(
        token: String,
        appIds: [String],
        vpcId: String,
        deadline: Date,
        allowSplit: Bool = true
    ) async throws -> [String: Any] {
        var lastPayload: [String: Any] = [:]
        var lastRegistryError: Error?
        for attempt in 0..<3 {
            let remainingTime = deadline.timeIntervalSinceNow
            guard remainingTime > 0 else {
                throw NSError(
                    domain: "OpenNOW.GameMetadata",
                    code: 2,
                    userInfo: [NSLocalizedDescriptionKey: "Catalog metadata refresh deadline exceeded"]
                )
            }
            let payload: [String: Any]
            do {
                payload = try await fetchAppMetadata(
                    token: token,
                    appIds: appIds,
                    vpcId: vpcId,
                    timeoutInterval: min(10, remainingTime)
                )
            } catch {
                guard error.localizedDescription.localizedCaseInsensitiveContains("PersistedQueryNotFound") ||
                        error.localizedDescription.localizedCaseInsensitiveContains("PERSISTED_QUERY_NOT_FOUND") else {
                    throw error
                }
                lastRegistryError = error
                if attempt < 2 {
                    try await Task.sleep(nanoseconds: UInt64(attempt + 1) * 150_000_000)
                }
                continue
            }
            lastPayload = payload
            let errors = payload["errors"] as? [[String: Any]] ?? []
            let registryMiss = errors.contains { error in
                let message = (error["message"] as? String) ?? ""
                let code = (error["extensions"] as? [String: Any])?["code"] as? String ?? ""
                return message.localizedCaseInsensitiveContains("PersistedQueryNotFound") ||
                    code.localizedCaseInsensitiveContains("PERSISTED_QUERY_NOT_FOUND")
            }
            guard registryMiss else { return payload }
            if attempt < 2 {
                try await Task.sleep(nanoseconds: UInt64(attempt + 1) * 150_000_000)
            }
        }

        if allowSplit, appIds.count > 1 {
            let midpoint = appIds.count / 2
            let subchunks = [Array(appIds[..<midpoint]), Array(appIds[midpoint...])]
            var combinedItems: [[String: Any]] = []
            var successfulSubchunks = 0
            for subchunk in subchunks where !subchunk.isEmpty {
                let payload: [String: Any]
                do {
                    payload = try await fetchAppMetadataWithRegistryRetry(
                        token: token,
                        appIds: subchunk,
                        vpcId: vpcId,
                        deadline: deadline,
                        allowSplit: false
                    )
                } catch {
                    logger.warning("Catalog metadata subchunk unavailable size=\(subchunk.count, privacy: .public)")
                    continue
                }
                let errors = payload["errors"] as? [[String: Any]] ?? []
                guard errors.isEmpty else {
                    logger.warning("Catalog metadata subchunk unavailable size=\(subchunk.count, privacy: .public)")
                    continue
                }
                successfulSubchunks += 1
                let data = payload["data"] as? [String: Any]
                let apps = data?["apps"] as? [String: Any]
                combinedItems.append(contentsOf: apps?["items"] as? [[String: Any]] ?? [])
            }
            if successfulSubchunks > 0 {
                return ["data": ["apps": ["items": combinedItems]]]
            }
        }
        if let lastRegistryError {
            throw lastRegistryError
        }
        return lastPayload
    }

    private func enrichGamesWithMetadata(token: String, vpcId: String, games: [CloudGame]) async throws -> [CloudGame] {
        let appIds = Array(Set(games.compactMap(\.uuid)))
        guard !appIds.isEmpty else { return games }

        var metadataById: [String: [String: Any]] = [:]
        var lastError: Error?
        let deadline = Date().addingTimeInterval(20)
        let chunkSize = 40
        for start in stride(from: 0, to: appIds.count, by: chunkSize) {
            guard Date() < deadline else {
                logger.warning("Catalog metadata enrichment stopped at its 20-second deadline")
                break
            }
            let chunk = Array(appIds[start..<min(start + chunkSize, appIds.count)])
            do {
                let payload = try await fetchAppMetadataWithRegistryRetry(
                    token: token,
                    appIds: chunk,
                    vpcId: vpcId,
                    deadline: deadline
                )
                if let errors = payload["errors"] as? [[String: Any]], !errors.isEmpty {
                    let message = errors.compactMap { $0["message"] as? String }.joined(separator: ", ")
                    throw NSError(domain: "OpenNOW.GameMetadata", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
                }
                let data = payload["data"] as? [String: Any]
                let apps = data?["apps"] as? [String: Any]
                let items = apps?["items"] as? [[String: Any]] ?? []
                for app in items {
                    if let id = app["id"] as? String {
                        metadataById[id] = app
                    }
                }
            } catch {
                lastError = error
                logger.warning(
                    "Catalog metadata chunk failed size=\(chunk.count, privacy: .public) error=\(error.localizedDescription, privacy: .public)"
                )
            }
        }

        if metadataById.isEmpty, let lastError {
            throw lastError
        }

        return games.map { game in
            guard let uuid = game.uuid, let app = metadataById[uuid] else { return game }
            return Self.mergeGameMetadata(game: game, app: app)
        }
    }

    private func fetchUser(tokens: AuthTokens) async throws -> UserProfile {
        let jwtPayload = Self.decodeJWTPayload(token: tokens.idToken ?? tokens.accessToken)
        if let sub = jwtPayload["sub"] as? String {
            let email = jwtPayload["email"] as? String
            let emailDisplayName = email?
                .split(separator: "@", maxSplits: 1)
                .first
                .map { String($0) }
            let displayName = (jwtPayload["preferred_username"] as? String) ?? emailDisplayName ?? "User"
            return UserProfile(userId: sub, displayName: displayName, email: email, membershipTier: (jwtPayload["gfn_tier"] as? String) ?? "FREE")
        }

        let (data, response) = try await request(
            url: GFNConstants.userInfoEndpoint,
            headers: [
                "Authorization": "Bearer \(tokens.accessToken)",
                "Origin": "https://nvfile",
                "Accept": "application/json",
                "User-Agent": GFNConstants.userAgent
            ]
        )
        guard response.statusCode == 200 else {
            throw NSError(domain: "OpenNOW.Auth", code: response.statusCode)
        }
        let json = try parseJSON(data)
        guard let sub = json["sub"] as? String else {
            throw NSError(domain: "OpenNOW.Auth", code: 7)
        }
        let email = json["email"] as? String
        let emailDisplayName = email?
            .split(separator: "@", maxSplits: 1)
            .first
            .map { String($0) }
        let displayName = (json["preferred_username"] as? String) ?? emailDisplayName ?? "User"
        return UserProfile(userId: sub, displayName: displayName, email: email, membershipTier: "FREE")
    }

    private func requestClientToken(accessToken: String) async throws -> (token: String, expiresAt: TimeInterval) {
        let (data, response) = try await request(
            url: GFNConstants.clientTokenEndpoint,
            headers: [
                "Authorization": "Bearer \(accessToken)",
                "Origin": "https://nvfile",
                "Accept": "application/json, text/plain, */*",
                "User-Agent": GFNConstants.userAgent
            ]
        )
        guard response.statusCode == 200 else {
            throw NSError(domain: "OpenNOW.Auth", code: response.statusCode)
        }
        let json = try parseJSON(data)
        let token = json["client_token"] as? String ?? ""
        let expiresIn = json["expires_in"] as? Double ?? 3600
        return (token, Date().addingTimeInterval(expiresIn).timeIntervalSince1970)
    }

    private func fetchMembershipTier(token: String, userId: String, streamingBaseUrl: String) async throws -> String {
        let serverInfo = try await fetchServerInfo(token: token, streamingBaseUrl: streamingBaseUrl)
        let vpcId = serverInfo.vpcId ?? "NP-AMS-08"
        var components = URLComponents(url: GFNConstants.mesEndpoint, resolvingAgainstBaseURL: false)!
        components.queryItems = [
            .init(name: "serviceName", value: "gfn_pc"),
            .init(name: "languageCode", value: "en_US"),
            .init(name: "vpcId", value: vpcId),
            .init(name: "userId", value: userId)
        ]
        let (data, response) = try await request(
            url: components.url!,
            headers: [
                "Authorization": "GFNJWT \(token)",
                "Accept": "application/json",
                "nv-client-id": GFNConstants.lcarsClientId,
                "nv-client-type": "NATIVE",
                "nv-client-version": GFNConstants.gfnClientVersion,
                "nv-client-streamer": "NVIDIA-CLASSIC",
                "nv-device-os": "WINDOWS",
                "nv-device-type": "DESKTOP"
            ]
        )
        guard response.statusCode == 200 else { return "FREE" }
        let json = try parseJSON(data)
        return (json["membershipTier"] as? String) ?? "FREE"
    }

    /// Searches the whole catalog server-side.
    ///
    /// The panels query only returns curated sections, so the local filter over `allGames` could
    /// never find a game NVIDIA had not put in a row — which is most of the catalog. Android has
    /// always searched server-side; this is the same `apps(searchQuery:)` query, posted as plain
    /// GraphQL rather than a persisted one because there is no published hash for it.
    ///
    /// The result is fed through `flattenPanels` by wrapping it in a one-section panel, so search
    /// results are parsed by exactly the same code as the catalog and cannot drift from it.
    func lookupImport(reference: GFNGameImportReference, session: AuthSession, vpcId: String) async throws -> [CloudGame] {
        let token = session.tokens.idToken ?? session.tokens.accessToken
        if let query = reference.search {
            return try await searchCatalog(token: token, vpcId: vpcId, query: query)
        }
        guard let catalogID = reference.catalogID else { return [] }
        let payload = try await fetchAppMetadata(token: token, appIds: [catalogID], vpcId: vpcId)
        let apps = ((payload["data"] as? [String: Any])?["apps"] as? [String: Any])?["items"] as? [[String: Any]] ?? []
        let wrapped: [String: Any] = ["data": ["panels": [["sections": [["title": "Added Games",
            "items": apps.map { ["__typename": "GameItem", "app": $0] }]]]]]]
        return Self.flattenPanels(payload: wrapped)
    }

    func searchCatalog(token: String, vpcId: String, query: String, limit: Int = 60) async throws -> [CloudGame] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }

        let document = """
        query GetSearchFilterResults($vpcId: String!, $locale: String!, $sortString: String!, $fetchCount: Int!, $cursor: String!, $searchString: String!, $filters: AppFilterFields!) {
          apps(vpcId: $vpcId, language: $locale, orderBy: $sortString, first: $fetchCount, after: $cursor, searchQuery: $searchString, filters: $filters) {
            numberReturned
            pageInfo { hasNextPage endCursor }
            items {
              id
              title
              shortDescription
              longDescription
              publisherName
              images { KEY_ART GAME_BOX_ART TV_BANNER HERO_IMAGE SCREENSHOTS }
              variants { id appStore storeUrl supportedControls gfn { status library { status selected lastPlayedDate } features { __typename ... on GfnSubscriptionFeatureInterface { key } ... on GfnSubscriptionFeatureValue { value } ... on GfnSubscriptionFeatureValueList { values } } } }
              gfn { playType playabilityState minimumMembershipTierLabel }
              genres
              contentRatings { type categoryKey contentDescriptorKeys interactiveElementKeys }
            }
          }
        }
        """

        let body: [String: Any] = [
            "query": document,
            "variables": [
                "vpcId": vpcId,
                "locale": "en_US",
                "sortString": "itemMetadata.relevance:DESC,sortName:ASC",
                "fetchCount": limit,
                "cursor": "",
                "searchString": trimmed,
                "filters": [String: Any]()
            ]
        ]

        var request = URLRequest(url: URL(string: GFNConstants.graphQL)!)
        request.httpMethod = "POST"
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        for (key, value) in [
            "Accept": "application/json, text/plain, */*",
            "Content-Type": "application/json",
            "Origin": "https://play.geforcenow.com",
            "Referer": "https://play.geforcenow.com/",
            "Authorization": "GFNJWT \(token)",
            "nv-client-id": GFNConstants.lcarsClientId,
            "nv-client-type": "NATIVE",
            "nv-client-version": GFNConstants.gfnClientVersion,
            "nv-client-streamer": "NVIDIA-CLASSIC",
            "nv-device-os": "WINDOWS",
            "nv-device-type": "DESKTOP",
            "nv-browser-type": "CHROME",
            "User-Agent": GFNConstants.userAgent
        ] {
            request.setValue(value, forHTTPHeaderField: key)
        }

        let (data, response) = try await DiagnosticsHTTPRecorder.data(
            for: request,
            using: URLSession.shared,
            source: "catalog.search"
        )
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            throw NSError(
                domain: "OpenNOW.Catalog",
                code: (response as? HTTPURLResponse)?.statusCode ?? -1,
                userInfo: [NSLocalizedDescriptionKey: "Catalog search failed."]
            )
        }

        let payload = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
        guard let items = ((payload["data"] as? [String: Any])?["apps"] as? [String: Any])?["items"] as? [[String: Any]] else {
            return []
        }
        return Self.flattenPanels(payload: Self.searchResultsAsPanelPayload(items))
    }

    /// Reshapes a flat `apps.items` array into the panel envelope `flattenPanels` expects, so one
    /// parser serves both paths.
    private static func searchResultsAsPanelPayload(_ items: [[String: Any]], sectionTitle: String? = "Search results") -> [String: Any] {
        var section: [String: Any] = ["items": items.map { ["__typename": "GameItem", "app": $0] }]
        if let sectionTitle {
            section["id"] = "SEARCH"
            section["title"] = sectionTitle
        }
        return ["data": ["panels": [["sections": [section]]]]]
    }

    private static func flattenPanels(payload: [String: Any]) -> [CloudGame] {
        guard let data = payload["data"] as? [String: Any],
              let panels = data["panels"] as? [[String: Any]] else {
            return []
        }
        // A positive 5080 badge requires membership in NVIDIA's own Ready collection.
        let readyIDs = GFNCatalogFeatureParser.readyAppIDs(panels: panels)
        var seen = Set<String>()
        var out: [CloudGame] = []
        for panel in panels {
            let sections = panel["sections"] as? [[String: Any]] ?? []
            for section in sections {
                let sectionId = toOptionalString(section["id"])
                let sectionTitle = toOptionalString(section["title"])
                    ?? toOptionalString(section["name"])
                let items = section["items"] as? [[String: Any]] ?? []
                for item in items {
                    guard let type = item["__typename"] as? String, type == "GameItem",
                          let app = item["app"] as? [String: Any] else { continue }
                    guard let appId = app["id"] as? String,
                          let title = app["title"] as? String else { continue }
                    let variants = app["variants"] as? [[String: Any]] ?? []
                    let selectedVariant = variants.first(where: { (($0["gfn"] as? [String: Any])?["library"] as? [String: Any])?["selected"] as? Bool == true }) ?? variants.first
                    let selectedVariantId = selectedVariant?["id"] as? String
                    let numericVariant = variants.compactMap { $0["id"] as? String }.first(where: { Int($0) != nil })
                    let launchAppId = [selectedVariantId, numericVariant, appId].compactMap { $0 }.first(where: { Int($0) != nil })
                    var launchOptions: [GameLaunchOption] = []
                    var seenLaunchOptionIds = Set<String>()
                    for variant in variants {
                        guard let variantId = variant["id"] as? String,
                              Int(variantId) != nil else {
                            continue
                        }
                        let storefront = ((variant["appStore"] as? String) ?? "Auto")
                            .trimmingCharacters(in: .whitespacesAndNewlines)
                        let option = GameLaunchOption(
                            storefront: storefront.isEmpty ? "Auto" : storefront,
                            appId: variantId,
                            supportedControls: toOptionalStringArray(variant["supportedControls"]),
                            featureLabels: GFNCatalogFeatureParser.labels(variant: variant),
                            libraryStatus: toOptionalString(((variant["gfn"] as? [String: Any])?["library"] as? [String: Any])?["status"]),
                            lastPlayedDate: toOptionalString(((variant["gfn"] as? [String: Any])?["library"] as? [String: Any])?["lastPlayedDate"]),
                            storeURL: toOptionalString(variant["storeUrl"])
                        )
                        if seenLaunchOptionIds.insert(option.id).inserted {
                            launchOptions.append(option)
                        }
                    }
                    if let launchAppId {
                        let selectedStore = ((selectedVariant?["appStore"] as? String) ?? "Auto")
                            .trimmingCharacters(in: .whitespacesAndNewlines)
                        let defaultOption = GameLaunchOption(
                            storefront: selectedStore.isEmpty ? "Auto" : selectedStore,
                            appId: launchAppId,
                            supportedControls: toOptionalStringArray(selectedVariant?["supportedControls"]),
                            libraryStatus: toOptionalString(((selectedVariant?["gfn"] as? [String: Any])?["library"] as? [String: Any])?["status"]),
                            lastPlayedDate: toOptionalString(((selectedVariant?["gfn"] as? [String: Any])?["library"] as? [String: Any])?["lastPlayedDate"]),
                            storeURL: toOptionalString(selectedVariant?["storeUrl"])
                        )
                        if seenLaunchOptionIds.insert(defaultOption.id).inserted {
                            launchOptions.insert(defaultOption, at: 0)
                        }
                    }
                    let store = launchOptions.first?.storefront ?? (selectedVariant?["appStore"] as? String) ?? "Unknown"
                    let id = "\(appId):\(selectedVariantId ?? "default")"
                    let images = app["images"] as? [String: Any]
                    let boxArtUrl = optimizedImageURL(
                        (images?["GAME_BOX_ART"] as? String)
                            ?? (images?["KEY_ART"] as? String)
                            ?? (images?["HERO_IMAGE"] as? String)
                            ?? (images?["TV_BANNER"] as? String)
                    )
                    let heroImageUrl = optimizedImageURL(
                        (images?["HERO_IMAGE"] as? String)
                            ?? (images?["TV_BANNER"] as? String)
                            ?? (images?["KEY_ART"] as? String)
                            ?? (images?["GAME_BOX_ART"] as? String)
                    )
                    let tvBannerUrl = optimizedImageURL(
                        (images?["TV_BANNER"] as? String)
                            ?? (images?["HERO_IMAGE"] as? String)
                            ?? (images?["KEY_ART"] as? String)
                            ?? (images?["GAME_BOX_ART"] as? String)
                    )
                    let screenshotUrls = imageURLs(from: images?["SCREENSHOTS"])
                    if seen.contains(id) { continue }
                    seen.insert(id)
                    let genre = (app["genres"] as? [String])?.first
                        ?? (((app["genres"] as? [[String: Any]])?.first)?["name"] as? String) ?? "Cloud Game"
                    let metadata = extractGameMetadata(
                        app: app,
                        selectedVariant: selectedVariant,
                        launchOptions: launchOptions
                    )
                    let icon: String = {
                        let lower = title.lowercased()
                        if lower.contains("fortnite") { return "bolt.fill" }
                        if lower.contains("apex") { return "scope" }
                        if lower.contains("cyberpunk") { return "sparkles.tv" }
                        if lower.contains("sky") { return "globe.americas.fill" }
                        if lower.contains("call of duty") { return "target" }
                        return "gamecontroller.fill"
                    }()
                    out.append(
                        CloudGame(
                            id: id,
                            title: title,
                            genre: genre,
                            platform: store,
                            icon: icon,
                            imageUrl: boxArtUrl,
                            boxArtUrl: boxArtUrl,
                            heroImageUrl: heroImageUrl,
                            tvBannerUrl: tvBannerUrl,
                            launchAppId: launchAppId,
                            launchOptions: launchOptions,
                            uuid: appId,
                            summary: metadata.summary,
                            longDescription: metadata.longDescription,
                            publisher: metadata.publisher,
                            developer: metadata.developer,
                            releaseDate: metadata.releaseDate,
                            featureLabels: (metadata.featureLabels ?? []) + (readyIDs.contains(appId) ? ["RTX 5080 Ready"] : []),
                            tags: metadata.tags,
                            stores: metadata.stores,
                            playType: metadata.playType,
                            membershipTierLabel: metadata.membershipTierLabel,
                            catalogSectionId: sectionId,
                            catalogSectionTitle: sectionTitle,
                            contentRatings: GFNContentRatingParser.labels(from: app["contentRatings"]),
                            screenshotUrls: screenshotUrls
                        )
                    )
                }
            }
        }
        return out
    }

    private static func extractGameMetadata(
        app: [String: Any],
        selectedVariant: [String: Any]?,
        launchOptions: [GameLaunchOption]
    ) -> (
        summary: String?,
        longDescription: String?,
        publisher: String?,
        developer: String?,
        releaseDate: String?,
        featureLabels: [String]?,
        tags: [String]?,
        stores: [String]?,
        playType: String?,
        membershipTierLabel: String?
    ) {
        let summary = toOptionalString(app["description"])
            ?? toOptionalString(app["shortDescription"])
            ?? toOptionalString(app["tagLine"])
            ?? toOptionalString(app["synopsis"])
        let longDescription = toOptionalString(app["longDescription"])
            ?? toOptionalString(app["fullDescription"])
            ?? toOptionalString(app["localizedDescription"])
        let publisher = toOptionalString(app["publisherName"])
            ?? toOptionalString(app["publisher"])
            ?? toOptionalString((app["publisherInfo"] as? [String: Any])?["name"])
            ?? toOptionalString((app["publisherInfo"] as? [String: Any])?["displayName"])
        let developer = toOptionalString(app["developer"])
            ?? toOptionalString((app["developerInfo"] as? [String: Any])?["name"])
            ?? toOptionalString((app["studio"] as? [String: Any])?["name"])
        let releaseDateRaw = toOptionalString(app["releaseDate"])
            ?? toOptionalString(app["releaseDateTime"])
            ?? toOptionalString(selectedVariant?["releaseDate"])
        let releaseDate = formatReleaseDate(releaseDateRaw)
        let genreNames = ((app["genres"] as? [[String: Any]]) ?? [])
            .compactMap { toOptionalString($0["name"]) }
        let tagNames = toOptionalStringArray(app["tags"])
            ?? toOptionalStringArray(app["keywords"])
        let featureLabels = extractFeatureLabels(app: app)
        let mergedTags = Array(Set((genreNames + (tagNames ?? [])))).sorted()
        let stores = Array(
            Set(launchOptions.map(\.storefront).filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty })
        )
        let gfn = app["gfn"] as? [String: Any]
        return (
            summary: summary,
            longDescription: longDescription,
            publisher: publisher,
            developer: developer,
            releaseDate: releaseDate,
            featureLabels: featureLabels.isEmpty
                && !(app["variants"] as? [[String: Any]] ?? []).contains(where: {
                    ($0["gfn"] as? [String: Any])?["features"] is [Any]
                }) ? nil : featureLabels,
            tags: mergedTags.isEmpty ? nil : mergedTags,
            stores: stores.isEmpty ? nil : stores.sorted(),
            playType: toOptionalString(gfn?["playType"]),
            membershipTierLabel: toOptionalString(gfn?["minimumMembershipTierLabel"])
        )
    }

    private static func mergeGameMetadata(game: CloudGame, app: [String: Any]) -> CloudGame {
        let metadata = extractGameMetadata(
            app: app,
            selectedVariant: selectedVariant(for: game, app: app),
            launchOptions: launchOptions(for: game, app: app)
        )
        let images = app["images"] as? [String: Any]
        let boxArtUrl = optimizedImageURL(
            (images?["GAME_BOX_ART"] as? String)
                ?? (images?["KEY_ART"] as? String)
                ?? (images?["HERO_IMAGE"] as? String)
                ?? (images?["TV_BANNER"] as? String)
        ) ?? game.boxArtUrl ?? game.imageUrl
        let heroImageUrl = optimizedImageURL(
            (images?["HERO_IMAGE"] as? String)
                ?? (images?["TV_BANNER"] as? String)
                ?? (images?["KEY_ART"] as? String)
                ?? (images?["GAME_BOX_ART"] as? String)
        ) ?? game.heroImageUrl
        let tvBannerUrl = optimizedImageURL(
            (images?["TV_BANNER"] as? String)
                ?? (images?["HERO_IMAGE"] as? String)
                ?? (images?["KEY_ART"] as? String)
                ?? (images?["GAME_BOX_ART"] as? String)
        ) ?? game.tvBannerUrl
        let screenshotUrls = mergedImageURLs(
            imageURLs(from: images?["SCREENSHOTS"]),
            game.screenshotUrls
        )

        return CloudGame(
            id: game.id,
            title: toOptionalString(app["title"]) ?? game.title,
            genre: game.genre,
            platform: game.platform,
            icon: game.icon,
            imageUrl: boxArtUrl,
            boxArtUrl: boxArtUrl,
            heroImageUrl: heroImageUrl,
            tvBannerUrl: tvBannerUrl,
            launchAppId: game.launchAppId,
            launchOptions: launchOptions(for: game, app: app).map { option in
                guard let previous = game.launchOptions.first(where: { $0.id == option.id }) else { return option }
                var merged = option
                merged.libraryStatus = option.libraryStatus ?? previous.libraryStatus
                merged.lastPlayedDate = option.lastPlayedDate ?? previous.lastPlayedDate
                merged.storeURL = option.storeURL ?? previous.storeURL
                return merged
            },
            uuid: game.uuid,
            summary: metadata.summary ?? game.summary,
            longDescription: metadata.longDescription ?? game.longDescription,
            publisher: metadata.publisher ?? game.publisher,
            developer: metadata.developer ?? game.developer,
            releaseDate: metadata.releaseDate ?? game.releaseDate,
            featureLabels: Array(Set((metadata.featureLabels ?? game.featureLabels ?? [])
                + (game.featureLabels ?? []).filter { $0 == "RTX 5080 Ready" })).sorted(),
            tags: metadata.tags ?? game.tags,
            stores: metadata.stores ?? game.stores,
            playType: metadata.playType ?? game.playType,
            membershipTierLabel: metadata.membershipTierLabel ?? game.membershipTierLabel,
            catalogSectionId: game.catalogSectionId,
            catalogSectionTitle: game.catalogSectionTitle,
            contentRatings: GFNContentRatingParser.merging(
                GFNContentRatingParser.labels(from: app["contentRatings"]),
                game.contentRatings
            ),
            screenshotUrls: screenshotUrls
        )
    }

    private static func selectedVariant(for game: CloudGame, app: [String: Any]) -> [String: Any]? {
        let variants = app["variants"] as? [[String: Any]] ?? []
        if let selected = variants.first(where: { (($0["gfn"] as? [String: Any])?["library"] as? [String: Any])?["selected"] as? Bool == true }) {
            return selected
        }
        if let launchAppId = game.launchAppId,
           let matching = variants.first(where: { ($0["id"] as? String) == launchAppId }) {
            return matching
        }
        return variants.first
    }

    private static func launchOptions(for game: CloudGame, app: [String: Any]) -> [GameLaunchOption] {
        let variants = app["variants"] as? [[String: Any]] ?? []
        guard !variants.isEmpty else { return game.launchOptions }
        var options: [GameLaunchOption] = []
        var seen = Set<String>()
        for variant in variants {
            guard let variantId = variant["id"] as? String,
                  Int(variantId) != nil else {
                continue
            }
            let storefront = ((variant["appStore"] as? String) ?? "Auto")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let option = GameLaunchOption(
                storefront: storefront.isEmpty ? "Auto" : storefront,
                appId: variantId,
                supportedControls: toOptionalStringArray(variant["supportedControls"]),
                featureLabels: GFNCatalogFeatureParser.labels(variant: variant),
                libraryStatus: toOptionalString(((variant["gfn"] as? [String: Any])?["library"] as? [String: Any])?["status"]),
                lastPlayedDate: toOptionalString(((variant["gfn"] as? [String: Any])?["library"] as? [String: Any])?["lastPlayedDate"]),
                storeURL: toOptionalString(variant["storeUrl"])
            )
            if seen.insert(option.id).inserted {
                options.append(option)
            }
        }
        return options.isEmpty ? game.launchOptions : options
    }

    private static func extractFeatureLabels(app: [String: Any]) -> [String] {
        let buckets = [
            app["features"],
            app["gameFeatures"],
            app["appFeatures"],
            app["tags"]
        ]
        let labels = buckets.flatMap { toOptionalStringArray($0) ?? [] }
        return Array(Set(labels + GFNCatalogFeatureParser.labels(app: app))).sorted()
    }

    private static func toOptionalStringArray(_ value: Any?) -> [String]? {
        GFNCatalogLabelParser.labels(from: value)
    }

    private static func imageURLs(from value: Any?) -> [String]? {
        let rawURLs: [String]
        if let urls = value as? [String] {
            rawURLs = urls
        } else if let items = value as? [[String: Any]] {
            rawURLs = items.compactMap { item in
                ["url", "imageUrl", "mediaUrl", "src"]
                    .compactMap { toOptionalString(item[$0]) }
                    .first
            }
        } else if let url = toOptionalString(value) {
            rawURLs = [url]
        } else {
            return nil
        }
        return mergedImageURLs(rawURLs, nil)
    }

    private static func mergedImageURLs(_ primary: [String]?, _ fallback: [String]?) -> [String]? {
        var seen = Set<String>()
        let merged = ((primary ?? []) + (fallback ?? [])).compactMap { raw -> String? in
            let value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !value.isEmpty, seen.insert(value).inserted else { return nil }
            return value
        }
        return merged.isEmpty ? nil : merged
    }

    private static func formatReleaseDate(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let iso = ISO8601DateFormatter()
        if let date = iso.date(from: raw) {
            let formatter = DateFormatter()
            formatter.locale = .autoupdatingCurrent
            formatter.dateStyle = .medium
            return formatter.string(from: date)
        }
        if let seconds = TimeInterval(raw) {
            let date = Date(timeIntervalSince1970: seconds > 1_000_000_000_000 ? seconds / 1000 : seconds)
            let formatter = DateFormatter()
            formatter.locale = .autoupdatingCurrent
            formatter.dateStyle = .medium
            return formatter.string(from: date)
        }
        return raw
    }

    private static func optimizedImageURL(_ raw: String?) -> String? {
        guard let raw, !raw.isEmpty else { return nil }
        guard raw.contains("img.nvidiagrid.net") else { return raw }
        return "\(raw)"
    }

    private static func cloudMatchHeaders(
        token: String,
        clientId: String,
        deviceId: String,
        includeOrigin: Bool,
        deviceProfile: StreamDeviceProfile = .desktop,
        settings: AppSettings? = nil,
        streamingBaseURL: String? = nil
    ) -> [String: String] {
        var headers: [String: String] = [
            "User-Agent": deviceProfile.userAgent,
            "Authorization": "GFNJWT \(token)",
            "Content-Type": "application/json",
            "nv-browser-type": "CHROME",
            "nv-client-id": clientId,
            "nv-client-streamer": "NVIDIA-CLASSIC",
            "nv-client-type": "NATIVE",
            "nv-client-version": GFNConstants.gfnClientVersion,
            "nv-device-make": deviceProfile.nvDeviceMake,
            "nv-device-model": deviceProfile.nvDeviceModel,
            "nv-device-os": deviceProfile.nvDeviceOS,
            "nv-device-type": deviceProfile.nvDeviceType,
            "x-device-id": deviceId
        ]
        if includeOrigin {
            headers["Origin"] = "https://play.geforcenow.com"
            headers["Referer"] = "https://play.geforcenow.com/"
        }
        guard let settings else { return headers }
        return NativeStreamNVSTConfiguration.requestHeaders(headers,
            enabled: settings.experimentalNativeNVSTEnabled, streamingBaseURL: streamingBaseURL)
    }

    private static func buildSessionBody(
        appId: String,
        title: String,
        settings: AppSettings,
        profile: StreamVideoProfile,
        launcherName: String,
        deviceProfile: StreamDeviceProfile,
        deviceHashId: String,
        accountLinked: Bool,
        streamingBaseURL: String,
        dlssEntitlements: DLSSOverrideEntitlements?
    ) -> Data {
        let hdrEnabled = settings.hdrEnabled
        let colorQuality = StreamSettingsResolver.colorQuality(for: settings)
        let bitDepth = hdrEnabled || colorQuality.bitDepth == 10 ? 10 : 0
        let chromaFormat = colorQuality.chromaFormat
        let hdrDisplayDataValue: Any = hdrEnabled ? hdrDisplayData() : NSNull()
        let hdrCapabilitiesValue: Any = hdrEnabled ? hdrCapabilities() : NSNull()
        let metadata: [[String: String]] = [
            ["key": "SubSessionId", "value": UUID().uuidString],
            ["key": "wssignaling", "value": "1"],
            ["key": "GSStreamerType", "value": "WebRTC"],
            ["key": "networkType", "value": "Unknown"],
            ["key": "ClientImeSupport", "value": "0"],
            ["key": "preferredLauncher", "value": launcherName],
            ["key": "clientPhysicalResolution", "value": "{\"horizontalPixels\":\(profile.width),\"verticalPixels\":\(profile.height)}"],
            ["key": GFNConstants.streamSettingsMetadataKey, "value": StreamSettingsResolver.sessionSignature(for: settings, profile: profile)],
            ["key": "surroundAudioInfo", "value": "2"]
        ]
        let body: [String: Any] = [
            "sessionRequestData": [
                "appId": appId,
                "internalTitle": title,
                "availableSupportedControllers": deviceProfile.availableSupportedControllers,
                "networkTestSessionId": NSNull(),
                "parentSessionId": NSNull(),
                "clientIdentification": deviceProfile.clientIdentification,
                "deviceHashId": deviceHashId,
                "clientVersion": "30.0",
                "sdkVersion": "1.0",
                "streamerVersion": 1,
                "clientPlatformName": deviceProfile.clientPlatformName,
                "clientRequestMonitorSettings": [[
                    "monitorId": 0,
                    "positionX": 0,
                    "positionY": 0,
                    "widthInPixels": profile.width,
                    "heightInPixels": profile.height,
                    "framesPerSecond": profile.fps,
                    "sdrHdrMode": hdrEnabled ? 1 : 0,
                    "displayData": hdrDisplayDataValue,
                    "hdr10PlusGamingData": NSNull(),
                    "dpi": 100
                ]],
                "useOps": true,
                "audioMode": 2,
                "metaData": metadata,
                "sdrHdrMode": hdrEnabled ? 1 : 0,
                "clientDisplayHdrCapabilities": hdrCapabilitiesValue,
                "surroundAudioInfo": 0,
                "remoteControllersBitmap": deviceProfile.remoteControllersBitmap,
                "clientTimezoneOffset": TimeZone.current.secondsFromGMT() * 1000,
                "enhancedStreamMode": 1,
                "appLaunchMode": deviceProfile.appLaunchMode.rawValue,
                "secureRTSPSupported": false,
                "partnerCustomData": "",
                "accountLinked": accountLinked,
                "enablePersistingInGameSettings": deviceProfile.persistsInGameSettings,
                "userAge": 26,
                "requestedStreamingFeatures": CloudMatchStreamingFeatureRequest.build(
                    settings: settings,
                    profile: profile,
                    bitDepth: bitDepth,
                    chromaFormat: chromaFormat,
                    dlssEntitlements: dlssEntitlements
                )
            ]
        ]
        return (try? JSONSerialization.data(withJSONObject: NativeStreamNVSTConfiguration.requestBody(body,
            enabled: settings.experimentalNativeNVSTEnabled, streamingBaseURL: streamingBaseURL))) ?? Data()
    }

    private static func buildClaimBody(
        sessionId: String,
        appId: String,
        settings: AppSettings,
        profile: StreamVideoProfile,
        deviceProfile: StreamDeviceProfile,
        deviceHashId: String,
        streamingBaseURL: String
    ) -> Data {
        let hdrEnabled = settings.hdrEnabled
        let colorQuality = StreamSettingsResolver.colorQuality(for: settings)
        let bitDepth = hdrEnabled || colorQuality.bitDepth == 10 ? 10 : 0
        let chromaFormat = colorQuality.chromaFormat
        let hdrDisplayDataValue: Any = hdrEnabled ? hdrDisplayData() : NSNull()
        let hdrCapabilitiesValue: Any = hdrEnabled ? hdrCapabilities() : NSNull()
        let metadata: [[String: String]] = [
            ["key": "SubSessionId", "value": UUID().uuidString],
            ["key": "wssignaling", "value": "1"],
            ["key": "GSStreamerType", "value": "WebRTC"],
            ["key": "networkType", "value": "Unknown"],
            ["key": "ClientImeSupport", "value": "0"],
            ["key": "clientPhysicalResolution", "value": "{\"horizontalPixels\":\(profile.width),\"verticalPixels\":\(profile.height)}"],
            ["key": GFNConstants.streamSettingsMetadataKey, "value": StreamSettingsResolver.sessionSignature(for: settings, profile: profile)],
            ["key": "surroundAudioInfo", "value": "2"]
        ]
        let body: [String: Any] = [
            "action": 2,
            "data": "RESUME",
            "sessionRequestData": [
                "audioMode": 2,
                "remoteControllersBitmap": deviceProfile.remoteControllersBitmap,
                "sdrHdrMode": hdrEnabled ? 1 : 0,
                "networkTestSessionId": NSNull(),
                "availableSupportedControllers": deviceProfile.availableSupportedControllers,
                "clientVersion": "30.0",
                "deviceHashId": deviceHashId,
                "internalTitle": NSNull(),
                "clientPlatformName": deviceProfile.clientPlatformName,
                "clientRequestMonitorSettings": [[
                    "monitorId": 0,
                    "positionX": 0,
                    "positionY": 0,
                    "widthInPixels": profile.width,
                    "heightInPixels": profile.height,
                    "framesPerSecond": profile.fps,
                    "sdrHdrMode": hdrEnabled ? 1 : 0,
                    "displayData": hdrDisplayDataValue,
                    "hdr10PlusGamingData": NSNull(),
                    "dpi": 100
                ]],
                "metaData": metadata,
                "surroundAudioInfo": 0,
                "clientTimezoneOffset": TimeZone.current.secondsFromGMT() * 1000,
                "clientIdentification": deviceProfile.clientIdentification,
                "parentSessionId": NSNull(),
                "appId": Int(appId) ?? 0,
                "streamerVersion": 1,
                "appLaunchMode": deviceProfile.appLaunchMode.rawValue,
                "sdkVersion": "1.0",
                "enhancedStreamMode": 1,
                "useOps": true,
                "clientDisplayHdrCapabilities": hdrCapabilitiesValue,
                "accountLinked": true,
                "partnerCustomData": "",
                "enablePersistingInGameSettings": deviceProfile.persistsInGameSettings,
                "secureRTSPSupported": false,
                "userAge": 26,
                // DLSS is configured by CREATE. Leave the allocation's settings intact on RESUME.
                "requestedStreamingFeatures": CloudMatchStreamingFeatureRequest.build(
                    settings: settings,
                    profile: profile,
                    bitDepth: bitDepth,
                    chromaFormat: chromaFormat
                )
            ],
            "metaData": []
        ]
        return (try? JSONSerialization.data(withJSONObject: NativeStreamNVSTConfiguration.requestBody(body,
            enabled: settings.experimentalNativeNVSTEnabled, streamingBaseURL: streamingBaseURL))) ?? Data()
    }

    private static func hdrDisplayData() -> [String: Any] {
        [
            "desiredContentMaxLuminance": 1000,
            "desiredContentMinLuminance": 0,
            "desiredContentMaxFrameAverageLuminance": 500
        ]
    }

    private static func hdrCapabilities() -> [String: Any] {
        [
            "version": 1,
            "hdrEdrSupportedFlagsInUint32": 1,
            "staticMetadataDescriptorId": 0
        ]
    }

    private static func generatePKCE() -> (verifier: String, challenge: String) {
        let verifier = (0..<64).map { _ in "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~".randomElement()! }
            .map(String.init).joined()
        let challengeData = Data(verifier.utf8)
        let hash = SHA256.hash(data: challengeData)
        let challenge = Data(hash).base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        return (verifier, challenge)
    }

    private static func decodeJWTPayload(token: String) -> [String: Any] {
        let parts = token.split(separator: ".")
        guard parts.count == 3 else { return [:] }
        var payload = String(parts[1])
        payload = payload.replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        while payload.count % 4 != 0 { payload.append("=") }
        guard let data = Data(base64Encoded: payload),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return [:]
        }
        return object
    }
}

private enum URLQueryItemEncoder {
    static func encode(_ values: [String: String]) -> String {
        var components = URLComponents()
        components.queryItems = values.map { URLQueryItem(name: $0.key, value: $0.value) }
        return components.percentEncodedQuery ?? ""
    }
}

private enum AuthKeychainStore {
    private static let service = "com.opencloudgaming.opennow.auth"
    private static let account = "OpenNOW.iOS.authState"

    static func load() -> Data? {
        let query: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: account,
            kSecReturnData: true,
            kSecMatchLimit: kSecMatchLimitOne
        ]
        var result: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess else {
            return nil
        }
        return result as? Data
    }

    @discardableResult
    static func save(_ data: Data) -> Bool {
        let query: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: account
        ]
        let attributes: [CFString: Any] = [
            kSecValueData: data,
            kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        ]
        let updateStatus = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if updateStatus == errSecSuccess {
            return true
        }
        guard updateStatus == errSecItemNotFound else { return false }
        var item = query
        attributes.forEach { item[$0.key] = $0.value }
        return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
    }

    static func delete() {
        let query: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: account
        ]
        SecItemDelete(query as CFDictionary)
    }
}

@MainActor
final class OpenNOWStore: ObservableObject {
    let sessionHistory = StreamSessionHistoryStore()
    @Published private(set) var user: UserProfile?
    @Published private(set) var providerRefreshFailed = false
    @Published private(set) var isRefreshingProviders = false
    @Published private(set) var providers: [LoginProvider] = []
    @Published private(set) var allGames: [CloudGame] = [] {
        didSet { invalidateCatalogPresentation() }
    }
    @Published private(set) var featuredGames: [CloudGame] = []
    @Published private(set) var libraryGames: [CloudGame] = [] {
        didSet { invalidateCatalogPresentation() }
    }
    @Published private(set) var activeSession: ActiveSession?
    @Published private(set) var sessionAvailability: SessionAvailability = .checking
    @Published private(set) var resumableSessions: [RemoteSessionCandidate] = []
    @Published var sessionManagementPresented = false
    @Published private(set) var telemetry = SessionTelemetry(pingMs: 0, fps: 0, packetLossPercent: 0, bitrateMbps: 0)
    @Published private(set) var subscription: SubscriptionSnapshot?
    @Published private(set) var savedAccounts: [SavedAccount] = []
    @Published private(set) var accountConnectors: [AccountConnector] = []
    @Published private(set) var availableRegions: [StreamRegion] = []
    @Published private(set) var loadingAccountConnectors = false
    @Published private(set) var connectorActionStore: String?
    @Published private(set) var connectorSyncFeedback: AccountLibrarySyncFeedback?
    @Published private(set) var switchingAccountUserId: String?
    @Published var settings: AppSettings
    @Published var searchText = "" {
        didSet {
            guard searchText.trimmingCharacters(in: .whitespacesAndNewlines)
                != oldValue.trimmingCharacters(in: .whitespacesAndNewlines) else { return }
            cachedFilteredCatalogGames = nil
            scheduleCatalogSearch()
        }
    }

    /// Games the server returned for the current query that are not in the local catalog.
    @Published private(set) var importedGames: [CloudGame] = [] {
        didSet { invalidateCatalogPresentation() }
    }
    @Published private(set) var remoteSearchResults: [CloudGame] = [] {
        didSet { cachedFilteredCatalogGames = nil }
    }
    @Published private(set) var isSearchingCatalog = false
    @Published var controllerConnected = true
    @Published var isAuthenticating = false
    @Published private(set) var deviceLoginPrompt: DeviceLoginPrompt?
    @Published private(set) var authenticationPhase: String?
    @Published private(set) var isLoadingFullCatalog = false
    @Published var isLoadingGames = false
    @Published var isLaunchingSession = false
    @Published private(set) var isEndingSession = false
    @Published var showStreamLoading: Bool = false
    @Published var queueOverlayVisible: Bool = false
    @Published var streamSession: ActiveSession? {
        didSet { streamPresentationGeneration = UUID() }
    }
    @Published var lastError: String?
    @Published private(set) var authError: String?
    @Published private(set) var accountError: String?
    @Published private(set) var catalogError: String?
    @Published private(set) var sessionError: String?
    @Published var isBootstrapping: Bool = true
    @Published private(set) var activeStreamSettings: AppSettings? {
        didSet { if activeStreamSettings == nil { activeStreamBitrateIsSessionOnly = false } }
    }
    /// The active stream was launched with its game's own bitrate, so an in-stream bitrate change
    /// is for this session only and never saved (neither to Settings nor to the game's own
    /// settings). Captured at launch and resume, so editing or resetting the game's settings while
    /// the session runs cannot send the session's bitrate to Settings.
    private(set) var activeStreamBitrateIsSessionOnly = false

    /// Set once a stream ends and cleared when the report sheet is dismissed. Nil the rest of the
    /// time, which is what the presentation binding keys off.
    @Published private(set) var sessionReport: SessionReport?

    /// Observed queue movement for the current launch. Drives the trend line and the estimated
    /// wait; both disappear when it has nothing honest to report.
    @Published private(set) var queueTrend = QueueTrendEstimator()
    @Published private(set) var displayQueuePosition: Int?

    /// A launch that is waiting on the user to confirm ending the session it would replace.
    @Published private(set) var pendingLaunchConflict: LaunchConflict?
    @Published private(set) var pendingLaunchInputChoice: PendingLaunchInputChoice?
    @Published private(set) var pendingTerminationConfirmation: SessionTerminationConfirmation?

    /// The last failure, classified. `lastError` still carries the same text for anything that
    /// only needs a string; this adds the recovery action, which is the part worth showing.
    @Published private(set) var lastFailure: OpenNOWFailure?

    /// Cross-tab navigation request, mirroring Android's `SettingsRouteTarget`. Set by anything
    /// that wants to send the user to a specific settings page — an empty state that knows the
    /// fix, a deep link, an error with a remedy — and consumed once by the settings screen.
    @Published var pendingSettingsRoute: SettingsRouteTarget?
    #if os(tvOS)
    @Published private(set) var tvAuthLogs: [String] = []
    #endif

    private let api = GFNAPIClient()
    private let logger = Logger(subsystem: "OpenNOWiOS", category: "Session")
    private var debugEvents: [DebugLifecycleEvent] = []
    private let defaults = UserDefaults.standard
    private var authSession: AuthSession?
    private var authGeneration = UUID()
    private var sessionOperationGeneration = UUID()
    private var streamPresentationGeneration = UUID()
    private var sessionPollTask: Task<Void, Never>?
    private var sessionPollID: UUID?
    private var launchInputReply: CheckedContinuation<LaunchInputMode?, Never>?
    private var sessionReconciliationTask: Task<Void, Never>?
    private var endedSessionIDs: [String] = []
    private var launchTask: Task<Void, Never>?
    private var sessionReportAccumulator: StreamSessionReportAccumulator?
    private var sessionReportSessionId: String?
    private var queueTrendSessionId: String?
    /// Mirrors the Keychain-backed auth state so a persist that would write identical bytes can
    /// be skipped. See `persistAuthState`.
    private var persistedAuthState: PersistedAuthState?
    private var catalogSearchTask: Task<Void, Never>?
    private var cachedCatalogPresentation: CatalogPresentation?
    private var cachedFilteredCatalogGames: [CloudGame]?
    private let catalogSnapshotCodec = CatalogSnapshotCodec()
    private var catalogCacheGeneration = UUID()
    private var catalogContentGeneration = UUID()
    private var catalogHydrationTask: Task<Void, Never>?
    /// The account generation whose catalog is being read, so a library sync can wait its turn.
    private var catalogRefreshScope: UUID?
    private var catalogRefreshWaiters: [CheckedContinuation<Void, Never>] = []
    private var accountRefreshTask: Task<Void, Never>?
    private var backgroundRefreshingAccountUserId: String?
    #if os(tvOS)
    private var sessionPollBackgroundTaskActive = false
    #else
    private var sessionPollBackgroundTaskId: UIBackgroundTaskIdentifier = .invalid
    #endif
    private var cachedVpcId: String = "GFN-PC"
    private var remoteSessionsSnapshotLoaded = false
    private var adReportStateById: [String: SessionAdAction] = [:]
    private var adStartedAtById: [String: Date] = [:]
    private var reopenToken: UUID = UUID()
    private var currentScenePhase: ScenePhase = .active
    private var sessionPollBackgroundAllowanceConsumed = false
    #if os(tvOS)
    private var tvAuthLogObserver: NSObjectProtocol?
    #endif

    private let settingsKey = "OpenNOW.iOS.settings"
    private let authStateKey = "OpenNOW.iOS.authState"
    private let authSessionKey = "OpenNOW.iOS.authSession"
    private let activeSessionSnapshotKey = "OpenNOW.iOS.activeSession"
    private let activeStreamSettingsKey = "OpenNOW.iOS.activeStreamSettings"
    private let activeStreamBitrateIsSessionOnlyKey = "OpenNOW.iOS.activeStreamBitrateIsSessionOnly"
    private let deviceIdKey = "OpenNOW.iOS.deviceId"
    private let catalogCacheKeyPrefix = "OpenNOW.iOS.catalog"
    private let accountCacheKeyPrefix = "OpenNOW.iOS.accountSnapshot"
    private let legacyLibraryGamesCacheKeyPrefix = "OpenNOW.iOS.libraryGames"
    private let setupPhaseTimeoutSeconds: TimeInterval = 90
    private let sessionRestoreMaxAgeSeconds: TimeInterval = 12 * 60 * 60

    init() {
        var loadedSettings = Self.loadSettings(from: defaults) ?? .default
        if loadedSettings.preferredCodec == "HEVC" {
            loadedSettings.preferredCodec = "H265"
        }
        let removedBlockedPreferredRegion = StreamZonePolicy.isBlocked(loadedSettings.preferredRegion)
        if removedBlockedPreferredRegion {
            loadedSettings.preferredRegion = ""
        }
        loadedSettings.normalizeStreamDefaults()
        settings = loadedSettings
        let retainedWallpaperFilename = loadedSettings.catalogWallpaperFilename
        Task.detached(priority: .utility) {
            CatalogWallpaperStorage.pruneManagedWallpapers(keeping: retainedWallpaperFilename)
        }
        let loadedAuthState = Self.loadAuthState(from: defaults)
        persistedAuthState = loadedAuthState
        authSession = loadedAuthState.activeSession
        hydrateImportedGames()
        savedAccounts = loadedAuthState.savedAccounts
        if let selectedProvider = loadedAuthState.selectedProvider {
            settings.selectedProviderIdpId = selectedProvider.idpId
        } else if let provider = authSession?.provider {
            settings.selectedProviderIdpId = provider.idpId
        }
        activeSession = Self.loadActiveSession(from: defaults)
        if let restoredSession = activeSession,
           StreamZonePolicy.isBlocked(restoredSession.streamingBaseUrl)
            || StreamZonePolicy.isBlocked(restoredSession.serverIp)
            || StreamZonePolicy.isBlocked(restoredSession.zone) {
            activeSession = nil
            defaults.removeObject(forKey: activeSessionSnapshotKey)
            defaults.removeObject(forKey: activeStreamSettingsKey)
            defaults.removeObject(forKey: activeStreamBitrateIsSessionOnlyKey)
        }
        #if DEBUG
        if activeSession?.id == "debug-queue-preview" || activeSession?.id == Self.debugActiveSessionPreviewID {
            activeSession = nil
            defaults.removeObject(forKey: activeSessionSnapshotKey)
            defaults.removeObject(forKey: activeStreamSettingsKey)
            defaults.removeObject(forKey: activeStreamBitrateIsSessionOnlyKey)
        }
        #endif
        activeStreamSettings = activeSession == nil ? nil : Self.loadActiveStreamSettings(from: defaults)
        activeStreamBitrateIsSessionOnly = activeStreamSettings != nil
            && defaults.bool(forKey: activeStreamBitrateIsSessionOnlyKey)
        user = authSession?.user
        if let authSession {
            scheduleCatalogHydration(for: authSession)
            hydrateCachedAccount(for: authSession)
        }
        showStreamLoading = activeSession != nil
        if removedBlockedPreferredRegion {
            persistSettings()
        }
        syncTrackedSessionSurface()
        #if os(tvOS)
        tvAuthLogObserver = NotificationCenter.default.addObserver(
            forName: TVAuthDiagnostics.notificationName,
            object: nil,
            queue: .main
        ) { [weak self] notification in
            guard let message = notification.userInfo?["message"] as? String else { return }
            Task { @MainActor [weak self] in
                self?.appendTVAuthLog(message)
            }
        }
        #endif
    }

    deinit {
        catalogHydrationTask?.cancel()
        launchTask?.cancel()
        sessionPollTask?.cancel()
        sessionReconciliationTask?.cancel()
        #if os(tvOS)
        if let tvAuthLogObserver {
            NotificationCenter.default.removeObserver(tvAuthLogObserver)
        }
        #endif
    }

    var supportsNativeOAuth: Bool { OpenNOWPlatform.supportsNativeOAuth }
    var supportsEmbeddedStreamer: Bool { OpenNOWPlatform.supportsEmbeddedStreamer }
    var currentStreamerSettings: AppSettings { activeStreamSettings ?? settings }

    var requestedReopenSettings: AppSettings {
        var requested = currentStreamerSettings
        requested.experimentalNativeNVSTEnabled = settings.experimentalNativeNVSTEnabled
        return requested
    }

    private func nativeLaunchSettings(for requestedSettings: AppSettings, context: String) -> AppSettings {
        let resolved = NativeStreamLaunchSettingsResolver.resolve(requestedSettings)
        if let reason = resolved.reason {
            logger.notice(
                "Adjusted native stream settings context=\(context, privacy: .public) reason=\(reason, privacy: .public) requestedCodec=\(requestedSettings.preferredCodec, privacy: .public) resolvedCodec=\(resolved.settings.preferredCodec, privacy: .public)"
            )
        }
        return resolved.settings
    }

    /// What a launch of `game` asks for: the global stream settings with the game's own on top,
    /// then a launch link's choices, normalized and resolved for this device.
    func launchStreamSettings(for game: CloudGame, streamOverride: DeepLinkStreamOverride? = nil) -> AppSettings {
        var launchSettings = settings.applyingGameStreamOverride(forGameKey: catalogStableGameKey(game))
        if let streamOverride {
            let hdrAvailable = StreamSettingsResolver.isHDRAvailable(
                subscription: subscription,
                fallbackMembershipTier: user?.membershipTier
            ) && UIScreen.main.potentialEDRHeadroom > 1
                && NativeStreamCodecProbe.report().capability(for: .h265)?.launchSafe == true
            launchSettings = streamOverride.applied(to: launchSettings, hdrAvailable: hdrAvailable)
        }
        launchSettings.normalizeStreamDefaults()
        return nativeLaunchSettings(for: launchSettings, context: "launch")
    }
    var cloudStorageManagementURL: URL { GFNConstants.storageManagementURL }
    var cloudStorageResetURL: URL { GFNConstants.storageResetURL }
    var cloudStorageAddURL: URL { GFNConstants.storageAddURL }
    var accountHelpURL: URL { GFNConstants.accountHelpURL }

    var diagnosticsReport: String {
        let profile = StreamSettingsResolver.profile(
            for: currentStreamerSettings,
            membershipTier: subscription?.membershipTier ?? user?.membershipTier
        )
        let codecReport = NativeStreamCodecProbe.report()
        let appVersion = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "unknown"
        let buildNumber = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "unknown"
        let provider = authSession?.provider.code ?? "signed-out"
        let tier = subscription?.membershipTier ?? user?.membershipTier ?? "unknown"
        let active = activeSession
        let negotiated = active?.negotiatedStreamProfile
        let process = ProcessInfo.processInfo
        let proxyHost = URL(string: settings.sessionProxyUrl)?.host ?? (settings.sessionProxyEnabled ? "configured" : "off")
        let adState = effectiveAdState
        let regionSummary = availableRegions
            .prefix(30)
            .map { "\($0.name)=\(URL(string: $0.url)?.host ?? $0.url)" }
            .joined(separator: ",")
        var lines = [
            "OpenNOW iOS diagnostics",
            "generatedAt=\(ISO8601DateFormatter().string(from: Date()))",
            "app.version=\(appVersion) build=\(buildNumber) bundle=\(Bundle.main.bundleIdentifier ?? "unknown")",
            "Distribution: App Store compatible build; no self-updater",
            "device.model=\(UIDevice.current.model) platform=\(OpenNOWPlatform.displayName) os=\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)",
            "device.locale=\(Locale.current.identifier) timezone=\(TimeZone.current.identifier) lowPower=\(process.isLowPowerModeEnabled) thermal=\(process.thermalState.rawValue)",
            "device.memoryBytes=\(process.physicalMemory) processors=\(process.processorCount) activeProcessors=\(process.activeProcessorCount)",
            "privacy.microphoneDescriptionPresent=\(Bundle.main.object(forInfoDictionaryKey: "NSMicrophoneUsageDescription") != nil) cameraDescriptionPresent=\(Bundle.main.object(forInfoDictionaryKey: "NSCameraUsageDescription") != nil)",
            "account.signedIn=\(authSession != nil) provider=\(provider) tier=\(tier) savedAccounts=\(savedAccounts.count)",
            "catalog.games=\(allGames.count) library=\(libraryGames.count) regions=\(availableRegions.count) connectors=\(accountConnectors.count)",
            "catalog.regionHosts=\(regionSummary.isEmpty ? "none" : regionSummary)",
            "ui.bootstrapping=\(isBootstrapping) loadingGames=\(isLoadingGames) launching=\(isLaunchingSession) queueOverlay=\(queueOverlayVisible) loadingSurface=\(showStreamLoading)",
            "session.present=\(active != nil) id=\(active?.id ?? "none") status=\(active?.status ?? -1) queue=\(active?.queuePosition ?? -1) seatSetup=\(active?.seatSetupStep ?? -1)",
            "session.game=\(active?.game.title ?? "none") zone=\(active?.zone ?? "none") base=\(active.flatMap { URL(string: $0.streamingBaseUrl)?.host } ?? "none")",
            "session.server=\(active?.serverIp ?? "none") media=\(active?.mediaIp ?? "none"):\(active?.mediaPort ?? 0) signaling=\(active?.signalingServer ?? "none")",
            "session.adsRequired=\(isSessionAdsRequired(adState)) ads=\(sessionAdItems(adState).count) queuePaused=\(adState?.isQueuePaused ?? false) activeAd=\(activeQueueAd?.adId ?? "none")",
            "requested.resolution=\(profile.width)x\(profile.height) fps=\(profile.fps) bitrateKbps=\(profile.maxBitrateKbps) codec=\(currentStreamerSettings.preferredCodec) quality=\(currentStreamerSettings.preferredQuality)",
            "requested.aspect=\(currentStreamerSettings.preferredAspectRatio) color=\(currentStreamerSettings.preferredColorQuality) hdr=\(currentStreamerSettings.hdrEnabled) l4s=\(currentStreamerSettings.enableL4S)",
            "transport.savedNativeEnabled=\(settings.experimentalNativeNVSTEnabled) activeNativeEnabled=\(currentStreamerSettings.experimentalNativeNVSTEnabled) allocationRequiresNative=\(active?.nativeTransportRequired.map(String.init) ?? "unknown") preferenceConflict=\(active?.transportPreferenceError(settings: currentStreamerSettings) != nil)",
            "requested.region=\(currentStreamerSettings.preferredRegion.isEmpty ? "automatic" : currentStreamerSettings.preferredRegion) proxy=\(proxyHost)",
            "negotiated.resolution=\(negotiated?.resolution ?? "unknown") fps=\(negotiated?.fps.map(String.init) ?? "unknown") codec=\(negotiated?.codec ?? "unknown") color=\(negotiated?.colorQuality?.rawValue ?? "unknown")",
            "input.keyboard=\(settings.keyboardLayout) language=\(settings.gameLanguage) fingerMouse=\(settings.fingerMouseEnabled) sensitivity=\(settings.mouseSensitivity) acceleration=\(settings.mouseAcceleration) phoneRumble=\(settings.phoneRumbleFallback)",
            "streamer.audioMuted=\(settings.streamerPreferences.audioMuted) stats=\(settings.showStatsOverlay) statsStyle=\(settings.streamerPreferences.statsStyle.rawValue) statsPosition=\(settings.streamerPreferences.statsPosition.rawValue)",
            "streamer.touchVisible=\(settings.streamerPreferences.touchControllerVisible) touchscreen=\(settings.streamerPreferences.touchscreenModeEnabled) controllerPassthrough=\(settings.streamerPreferences.physicalControllerPassthrough) stretch=\(settings.streamerPreferences.stretchStreamToFill)",
            "codec.summary=\(codecReport.summary)",
            String(format: "telemetry.fps=%d pingMs=%d packetLoss=%.2f bitrateMbps=%.1f", telemetry.fps, telemetry.pingMs, telemetry.packetLossPercent, telemetry.bitrateMbps),
            "lastError=\(lastError ?? "none")"
        ]
        for capability in codecReport.capabilities {
            lines.append(
                "codec.\(capability.codec.rawValue)=hardwareDecode:\(capability.videoToolboxHardwareDecode) webRTC:\(capability.webRTCSupported) launchSafe:\(capability.launchSafe) profiles:\(capability.webRTCProfileSummary.joined(separator: " | "))"
            )
        }
        return DiagnosticsSanitizer.sanitize(lines.joined(separator: "\n"))
    }

    func debugEventSnapshot() -> [DebugLifecycleEvent] { debugEvents }

    private func recordDebugEvent(_ category: String, _ message: String) {
        let oneLine = message.replacingOccurrences(of: "\n", with: " ")
        let redacted = String(DiagnosticsSanitizer.sanitize(oneLine).prefix(640))
        debugEvents.append(DebugLifecycleEvent(timestamp: .now, category: category, message: redacted))
        if debugEvents.count > 140 { debugEvents.removeFirst(debugEvents.count - 140) }
        logger.debug("[\(category, privacy: .public)] \(redacted, privacy: .public)")
    }

    var diagnosticsExportFileName: String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyyMMdd-HHmmss"
        return "opennow-ios-logs-\(formatter.string(from: Date()))"
    }

    func makeDiagnosticsExport() async -> String {
        let stateSnapshot = diagnosticsReport
        let eventFormatter = ISO8601DateFormatter()
        let eventTimeline = debugEvents.map {
            "\(eventFormatter.string(from: $0.timestamp)) [\($0.category)] \($0.message)"
        }.joined(separator: "\n")
        let unifiedLogs = await Task.detached(priority: .utility) {
            Self.currentProcessUnifiedLogs()
        }.value
        let apiTrace = await DiagnosticsHTTPTraceStore.shared.export()
        return DiagnosticsSanitizer.sanitize(
            """
            \(stateSnapshot)

            privacy
            strictRedaction=true
            redacted=credentials,tokens,cookies,oauthCodes,emailAddresses,userPaths,deviceIds,userIds,sessionIds,requestIds,ipAddresses,longOpaqueValues
            apiTraceRetention=boundedInMemoryOnly
            pasteRetention=7days

            apiTrace
            \(apiTrace)

            streamConnections
            \(StreamConnectionDiagnostics.shared.export())

            lifecycleEvents
            \(eventTimeline.isEmpty ? "entries=0" : eventTimeline)

            unifiedLogs
            \(unifiedLogs)
            """
        ) + "\n"
    }

    func uploadDiagnosticsPaste() async throws -> URL {
        try await DiagnosticsPasteClient.upload(await makeDiagnosticsExport())
    }

    func diagnosticsClipboardSummary(pasteURL: URL) -> String {
        let profile = StreamSettingsResolver.profile(
            for: currentStreamerSettings,
            membershipTier: subscription?.membershipTier ?? user?.membershipTier
        )
        let appVersion = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "unknown"
        let buildNumber = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "unknown"
        let provider = authSession?.provider.code ?? "signed-out"
        let tier = subscription?.membershipTier ?? user?.membershipTier ?? "unknown"
        let error = DiagnosticsSanitizer.sanitize(lastError ?? "none")
        let shortError = error.count > 240 ? String(error.prefix(240)) + "…" : error
        return """
        OpenNOW iOS \(appVersion) (\(buildNumber))
        Distribution: App Store compatible build; no self-updater
        Platform: \(OpenNOWPlatform.displayName) — \(UIDevice.current.systemName) \(UIDevice.current.systemVersion)
        Provider/Tier: \(provider) / \(tier)
        Requested: \(profile.width)x\(profile.height) @ \(profile.fps) FPS — \(currentStreamerSettings.preferredCodec) — \(currentStreamerSettings.preferredColorQuality)
        Session: status \(activeSession?.status ?? -1), queue \(activeSession?.queuePosition ?? -1), seat \(activeSession?.seatSetupStep ?? -1)
        Error: \(shortError)
        Redaction: strict; paste expires after 7 days
        Full redacted log paste:
        \(pasteURL.absoluteString)
        """
    }

    nonisolated private static func currentProcessUnifiedLogs() -> String {
        do {
            let store = try OSLogStore(scope: .currentProcessIdentifier)
            let position = store.position(date: Date().addingTimeInterval(-6 * 60 * 60))
            let logs = Array(try store.getEntries(at: position))
                .compactMap { $0 as? OSLogEntryLog }
                .filter { $0.subsystem == "OpenNOWiOS" }
                .suffix(800)
            guard !logs.isEmpty else { return "entries=0" }

            let formatter = ISO8601DateFormatter()
            formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            var lines = ["entries=\(logs.count) max=800 windowHours=6"]
            lines.append(contentsOf: logs.map { entry in
                "\(formatter.string(from: entry.date)) level=\(entry.level.rawValue) [\(entry.category)] \(DiagnosticsSanitizer.sanitize(entry.composedMessage))"
            })
            return lines.joined(separator: "\n")
        } catch {
            return "unavailable=\(error.localizedDescription)"
        }
    }

    func bootstrap() async {
        guard isBootstrapping else { return }

        if providers.isEmpty {
            providers = [GFNConstants.defaultProvider]
        }
        if settings.selectedProviderIdpId.isEmpty {
            settings.selectedProviderIdpId = providers.first?.idpId ?? GFNConstants.defaultProvider.idpId
            persistSettings()
        }

        syncTrackedSessionSurface()
        isBootstrapping = false

        Task {
            await refreshProviders()
        }
        if authSession != nil {
            if let userId = authSession?.user.userId {
                scheduleAccountRefresh(for: userId)
                Task {
                    restoreTrackedSessionIfNeeded()
                }
            } else {
                Task {
                    restoreTrackedSessionIfNeeded()
                }
            }
        }
    }

    func refreshProviders() async {
        guard !isRefreshingProviders else { return }
        isRefreshingProviders = true
        defer { isRefreshingProviders = false }
        do {
            let fetched = try await api.fetchProviders()
            try Task.checkCancellation()
            if providers != fetched { providers = fetched }
            providerRefreshFailed = false
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            if providers.isEmpty { providers = [GFNConstants.defaultProvider] }
            providerRefreshFailed = true
        }
        if settings.selectedProviderIdpId.isEmpty {
            settings.selectedProviderIdpId = providers.first?.idpId ?? GFNConstants.defaultProvider.idpId
            persistSettings()
        }
    }

    func queueRegions() async throws -> [StreamRegion] {
        if !availableRegions.isEmpty { return availableRegions }
        guard let session = authSession else { return [] }
        let generation = authGeneration
        let refreshed = try await api.refreshSession(session)
        try Task.checkCancellation()
        guard generation == authGeneration, authSession?.user.userId == session.user.userId else {
            throw CancellationError()
        }
        let regions = try await api.fetchRegions(session: refreshed).filter {
            !StreamZonePolicy.isBlocked($0.url) && !StreamZonePolicy.isBlocked($0.name)
        }
        try Task.checkCancellation()
        guard generation == authGeneration, authSession?.user.userId == session.user.userId else {
            throw CancellationError()
        }
        authSession = refreshed
        user = refreshed.user
        persistAuthSession(refreshed)
        availableRegions = regions
        return regions
    }

    func selectProvider(_ provider: LoginProvider) {
        settings.selectedProviderIdpId = provider.idpId
        persistSettings()
    }

    #if DEBUG
    static let debugActiveSessionPreviewID = "debug-active-session-preview"

    private static var debugQueuePreviewGame: CloudGame {
        let heroUrl = "https://cdn.cloudflare.steamstatic.com/steam/apps/714010/library_hero.jpg"
        let boxArtUrl = "https://cdn.cloudflare.steamstatic.com/steam/apps/714010/library_600x900.jpg"
        return CloudGame(
            id: "debug-aimlabs",
            title: "Aimlabs",
            genre: "Action",
            platform: "Steam",
            icon: "scope",
            imageUrl: boxArtUrl,
            boxArtUrl: boxArtUrl,
            heroImageUrl: heroUrl,
            tvBannerUrl: heroUrl,
            launchAppId: "714010",
            launchOptions: [GameLaunchOption(storefront: "STEAM", appId: "714010", supportedControls: ["GAMEPAD", "KEYBOARD_MOUSE"])],
            uuid: "debug-aimlabs",
            summary: "Training and warmup",
            longDescription: nil,
            publisher: "Statespace",
            developer: "Statespace",
            releaseDate: nil,
            featureLabels: ["Gamepad", "Keyboard & Mouse"],
            tags: ["Action"],
            stores: ["STEAM"],
            playType: "Single Player",
            membershipTierLabel: nil,
            catalogSectionId: nil,
            catalogSectionTitle: nil,
            contentRatings: ["ESRB T"]
        )
    }

    /// A running session for shell previews, with the queue overlay hidden so the header chip,
    /// the pill's Home dot and the sidebar card show it. Queue position 12, or ready to return.
    func installDebugActiveSessionPreview(ready: Bool) {
        sessionAvailability = .available
        activeSession = ActiveSession(
            id: Self.debugActiveSessionPreviewID,
            game: Self.debugQueuePreviewGame,
            startedAt: Date(),
            status: ready ? 3 : 1,
            queuePosition: ready ? nil : 12,
            seatSetupStep: ready ? nil : 1,
            serverIp: nil,
            mediaIp: nil,
            mediaPort: 0,
            signalingServer: nil,
            signalingUrl: nil,
            iceServers: [],
            zone: "NP-DAL-01",
            streamingBaseUrl: "https://preview.invalid",
            clientId: "preview",
            deviceId: "preview",
            adState: nil
        )
        showStreamLoading = false
        queueOverlayVisible = false
        isBootstrapping = false
    }

    func installDebugQueuePreview(position: Int, isSettingUp: Bool = false) {
        sessionAvailability = .available
        if activeSession?.id == "debug-queue-preview" {
            activeSession?.queuePosition = max(1, position)
            activeSession?.status = isSettingUp ? 2 : 1
            activeSession?.seatSetupStep = isSettingUp ? 4 : 1
            syncTrackedSessionSurface()
            return
        }
        let game = Self.debugQueuePreviewGame
        activeSession = ActiveSession(
            id: "debug-queue-preview",
            game: game,
            startedAt: Date(),
            status: isSettingUp ? 2 : 1,
            queuePosition: max(1, position),
            seatSetupStep: isSettingUp ? 4 : 1,
            serverIp: nil,
            mediaIp: nil,
            mediaPort: 0,
            signalingServer: nil,
            signalingUrl: nil,
            iceServers: [],
            zone: "NP-DAL-01",
            streamingBaseUrl: "https://preview.invalid",
            clientId: "preview",
            deviceId: "preview",
            adState: nil
        )
        updateQueueTrend(for: activeSession)
        activeStreamSettings = settings
        syncTrackedSessionSurface()
        settings.queueLiveActivitiesEnabled = true
        isBootstrapping = false
        showStreamLoading = true
        queueOverlayVisible = true
        defaults.removeObject(forKey: activeSessionSnapshotKey)
        defaults.removeObject(forKey: activeStreamSettingsKey)
        defaults.removeObject(forKey: activeStreamBitrateIsSessionOnlyKey)
        Task {
            await QueueLiveActivityManager.shared.sync(
                sessionId: "debug-queue-preview",
                gameTitle: game.title,
                storeName: "Steam",
                state: QueueActivityAttributes.ContentState(
                    phase: .queued,
                    headline: "In queue",
                    detail: position == 1 ? "A cloud rig is nearly ready" : "Queue #\(max(1, position))",
                    queueLabel: position == 1 ? "Soon" : "Q\(max(1, position))",
                    queuePosition: max(1, position),
                    focusHex: queueActivityFocusHex
                )
            )
        }
    }

    static var debugStorePreviewGames: [CloudGame] {
        let heroURL = "https://cdn.cloudflare.steamstatic.com/steam/apps/714010/library_hero.jpg"
        let boxURL = "https://cdn.cloudflare.steamstatic.com/steam/apps/714010/library_600x900.jpg"
        let titles = ["Aimlabs", "New Horizons", "Cloud City", "Night Drive", "Starfront", "Deep Blue"]
        return titles.enumerated().map { index, title in
            let steam = GameLaunchOption(
                storefront: "STEAM", appId: "\(714010 + index)",
                supportedControls: ["GAMEPAD", "KEYBOARD_MOUSE"],
                libraryStatus: index == 0 ? "PLATFORM_SYNC" : "NOT_OWNED",
                lastPlayedDate: index == 0 ? "2026-10-03T14:00:00Z" : nil,
                storeURL: "https://store.steampowered.com/app/714010"
            )
            let epic = GameLaunchOption(storefront: "EPIC", appId: "\(814010 + index)",
                supportedControls: ["GAMEPAD"], libraryStatus: "NOT_OWNED")
            return CloudGame(
                id: "debug-store-\(index)", title: title, genre: index.isMultiple(of: 2) ? "Action" : "Adventure",
                platform: "STEAM", icon: "gamecontroller.fill", imageUrl: boxURL,
                boxArtUrl: boxURL, heroImageUrl: heroURL,
                tvBannerUrl: heroURL, launchAppId: steam.appId,
                launchOptions: [steam, epic], uuid: "debug-store-\(index)",
                summary: "A preview of the new Store details layout.",
                longDescription: "OpenNOW brings your GeForce NOW games together. Choose a launcher, check ownership and streaming features, and play when you are ready.",
                publisher: "Preview Studio", developer: "Preview Studio", releaseDate: "2026",
                featureLabels: ["HDR", "RTX"], tags: ["Action", "Controller"],
                stores: ["STEAM", "EPIC"], playType: "Single Player", membershipTierLabel: nil,
                catalogSectionId: index < 3 ? "section-cbc43218-6ad6-4ff3-8538-bc84f90c796c-preview" : nil,
                catalogSectionTitle: index < 3 ? "GFN Thursday" : nil,
                contentRatings: ["ESRB T"], screenshotUrls: index == 0 ? [heroURL] : nil
            )
        }
    }

    func installDebugStorePreview() {
        allGames = Self.debugStorePreviewGames
        libraryGames = [allGames[0]]
        settings.showCardTitles = true
        settings.showFavoriteIconOnGameCards = false
        settings.favoriteGameIds = [allGames[3].id]
        if ProcessInfo.processInfo.arguments.contains("--opennow-zoom-qa-grid") {
            searchText = "New"
        }
        installDebugGameStreamOverridePreview()
        isLoadingGames = false
        isBootstrapping = false
    }

    /// A running stream of `game`, as a launch records it, without a session.
    func installDebugActiveStream(for game: CloudGame) {
        activeStreamSettings = launchStreamSettings(for: game)
        activeStreamBitrateIsSessionOnly = streamBitrateIsSessionOnly(for: game)
    }

    /// `--opennow-custom-stream-preview`: the first preview game has its own 1080p, 30 FPS and
    /// 50 Mbps stream settings, so Details shows its Custom markers. Set in memory only, but the
    /// next settings save in that run (any edit or reset) stores it with everything else; "Reset
    /// Stream Settings for This Game" removes it again.
    func installDebugGameStreamOverridePreview() {
        guard ProcessInfo.processInfo.arguments.contains("--opennow-custom-stream-preview"),
              let game = Self.debugStorePreviewGames.first else { return }
        settings.gameStreamOverrides[catalogStableGameKey(game)] = GameStreamOverride(
            aspectRatio: "16:9", resolution: "1920x1080", fps: 30, maxBitrateMbps: 50)
    }

    /// Made-up readings for a session that was left half way through and came back with raised
    /// latency and stutters, one a second.
    private func debugSessionReportSamples(profile: StreamVideoProfile) -> [StreamRuntimeSample] {
        (0..<300).map { second in
            let returned = second >= 150
            let stutter = returned && second.isMultiple(of: 4)
            var arrived = NativeStreamFrameCadence(frames: profile.fps, longestGapMs: stutter ? 70 : 17)
            arrived.longGaps = stutter ? 1 : 0
            arrived.replaced = stutter ? 2 : 0
            var shown = arrived
            shown.ticks = 120
            shown.draws = profile.fps
            shown.drawMs = 0.6 * Double(profile.fps)
            shown.longestDrawMs = 2
            return StreamRuntimeSample(
                timestamp: TimeInterval(second), pingMs: returned ? 95 : 25, bitrateKbps: 41_000, jitterMs: 0,
                fps: profile.fps, receivedFps: profile.fps, decodedFps: profile.fps, decodeMs: 2.8,
                packetsLostDelta: 0, packetsReceivedDelta: 4_000, resolution: profile.resolutionString, codec: "H264",
                networkKind: .wifi, displayedFps: Double(profile.fps), renderer: "Native NVST · Metal / Core Image",
                arrivedCadence: arrived, shownCadence: shown, interruption: returned ? .returned : .none,
                networkSilences: stutter ? 1 : 0, longestNetworkSilenceMs: stutter ? 64 : 0
            )
        }
    }

    /// The report sheet over the catalog, filled from made-up readings.
    func installDebugSessionReportPreview() {
        let profile = StreamSettingsResolver.profile(for: settings, membershipTier: nil)
        let start = Date().addingTimeInterval(-300)
        let accumulator = StreamSessionReportAccumulator(
            launchProfile: StreamReportLaunchProfile(
                gameTitle: allGames.first?.title ?? "Preview", selectedProfile: profile, eligibleProfile: profile,
                initialProfile: profile, requestedCodec: "H264", eligibleCodec: "H264", hdrRequested: false),
            startedAt: start)
        for (second, sample) in debugSessionReportSamples(profile: profile).enumerated() {
            accumulator.record(sample, at: start.addingTimeInterval(TimeInterval(second)))
        }
        sessionReport = accumulator.finish()
    }

    /// A stream that has readings to report, so that closing it by hand goes through the same
    /// steps as closing a real one: the streamer leaves and the report sheet arrives. With
    /// `--opennow-report-before-stream` the report is up first and the stream opens over it.
    func installDebugSessionReportAfterStreamPreview() {
        // The view's task runs again each time the catalog returns from behind a stream.
        guard activeSession == nil, sessionReport == nil, lastFinishedSessionReport == nil else { return }
        installDebugQueuePreview(position: 1)
        showStreamLoading = false
        queueOverlayVisible = false
        settings.showSessionReportAfterStream = true
        guard let session = activeSession else { return }
        beginSessionReport(for: session)
        let profile = StreamSettingsResolver.profile(for: settings, membershipTier: nil)
        debugSessionReportSamples(profile: profile).forEach { sessionReportAccumulator?.record($0) }
        if ProcessInfo.processInfo.arguments.contains("--opennow-report-before-stream") {
            installDebugSessionReportPreview()
            DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in
                self?.setStreamSession(session, reason: "debug preview")
            }
            return
        }
        setStreamSession(session, reason: "debug preview")
    }

    func installDebugLibraryPreview() {
        installDebugStorePreview()
        user = UserProfile(userId: "library-preview", displayName: "Preview", email: nil, membershipTier: "Free")
        libraryGames = allGames
    }

    /// `--opennow-login-preview=code` and `=failed`: the sign-in screen waiting on a device code,
    /// or after a failed attempt, without contacting NVIDIA.
    func installDebugLoginPreview(_ state: String) {
        switch state {
        case "code":
            isAuthenticating = true
            authenticationPhase = "Waiting for approval"
            deviceLoginPrompt = DeviceLoginPrompt(
                userCode: "KQ7M-X2PD",
                verificationURL: URL(string: "https://login.nvidia.com/device")!,
                expiresAt: Date().addingTimeInterval(600)
            )
        case "failed":
            authError = "Sign in failed: NVIDIA could not complete sign-in."
        default:
            break
        }
    }
    #endif

    func signIn(forceAccountSelection: Bool = false) async {
        guard !isAuthenticating else { return }
        lastError = nil
        authError = nil
        let generation = authGeneration
        isAuthenticating = true
        authenticationPhase = "Opening secure sign-in"
        recordDebugEvent("auth", "Opening browser sign-in")
        defer {
            if generation == authGeneration {
                isAuthenticating = false
                authenticationPhase = nil
            }
        }
        #if os(tvOS)
        clearTVAuthLogs()
        #endif

        guard supportsNativeOAuth else {
            lastError = OpenNOWPlatform.authUnavailableReason
            authError = lastError
            return
        }

        let provider = providers.first(where: { $0.idpId == settings.selectedProviderIdpId }) ?? GFNConstants.defaultProvider
        do {
            let session = try await api.login(
                with: provider,
                deviceId: persistentDeviceId(),
                forceAccountSelection: forceAccountSelection
            )
            guard generation == authGeneration else { return }
            persistAuthSession(session)
            activateAccount(session, hydrateCache: true)
            scheduleAccountRefresh(for: session.user.userId)
            recordDebugEvent("auth", "Browser sign-in completed")
        } catch {
            guard generation == authGeneration else { return }
            TVAuthDiagnostics.record("Store sign-in failed: \(error.localizedDescription)")
            lastError = "Sign in failed: \(OpenNOWErrorPresenter.message(for: error, fallback: "NVIDIA could not complete sign-in."))"
            authError = lastError
            recordDebugEvent("auth", "Browser sign-in failed: \(error.localizedDescription)")
        }
    }

    func signInWithCode() async {
        guard !isAuthenticating else { return }
        lastError = nil
        authError = nil
        let generation = authGeneration
        deviceLoginPrompt = nil
        isAuthenticating = true
        authenticationPhase = "Requesting sign-in code"
        recordDebugEvent("auth", "Requesting device sign-in code")
        defer {
            if generation == authGeneration {
                isAuthenticating = false
                deviceLoginPrompt = nil
                authenticationPhase = nil
            }
        }
        let provider = providers.first(where: { $0.idpId == settings.selectedProviderIdpId }) ?? GFNConstants.defaultProvider
        do {
            let session = try await api.loginWithDeviceCode(
                with: provider,
                deviceId: persistentDeviceId(),
                onPrompt: { [weak self] prompt in
                    guard self?.authGeneration == generation else { return }
                    self?.deviceLoginPrompt = prompt
                    self?.authenticationPhase = "Waiting for approval"
                    self?.recordDebugEvent("auth", "Device code shown; waiting for approval")
                },
                onAuthorized: { [weak self] in
                    guard self?.authGeneration == generation else { return }
                    self?.authenticationPhase = "Getting sign-in tokens"
                    self?.recordDebugEvent("auth", "Device code approved; getting sign-in tokens")
                }
            )
            guard generation == authGeneration else { return }
            persistAuthSession(session)
            activateAccount(session, hydrateCache: true)
            scheduleAccountRefresh(for: session.user.userId)
            recordDebugEvent("auth", "Device sign-in completed")
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            guard generation == authGeneration else { return }
            logger.error("Device sign-in failed: \(error.localizedDescription, privacy: .private)")
            lastError = "Sign in failed: \(OpenNOWErrorPresenter.message(for: error, fallback: "NVIDIA could not complete code sign-in."))"
            authError = lastError
            recordDebugEvent("auth", "Device sign-in failed: \(error.localizedDescription)")
        }
    }

    #if os(tvOS)
    func signInOnTVOS(authenticate: @escaping TVOSOAuthPresenter) async {
        lastError = nil
        authError = nil
        let generation = authGeneration
        isAuthenticating = true
        defer { if generation == authGeneration { isAuthenticating = false } }
        clearTVAuthLogs()

        let provider = providers.first(where: { $0.idpId == settings.selectedProviderIdpId }) ?? GFNConstants.defaultProvider
        do {
            let session = try await api.login(
                with: provider,
                deviceId: persistentDeviceId(),
                authenticate: authenticate
            )
            guard generation == authGeneration else { return }
            persistAuthSession(session)
            activateAccount(session, hydrateCache: true)
            scheduleAccountRefresh(for: session.user.userId)
        } catch {
            guard generation == authGeneration else { return }
            TVAuthDiagnostics.record("Store sign-in failed: \(error.localizedDescription)")
            lastError = "Sign in failed: \(OpenNOWErrorPresenter.message(for: error, fallback: "NVIDIA could not complete sign-in."))"
            authError = lastError
        }
    }
    #endif

    func signOut() {
        let currentUserId = authSession?.user.userId
        Task { await NotificationManager.shared.cancelSessionNotifications() }
        var state = currentAuthState()
        if let currentUserId {
            state.sessions.removeAll { $0.user.userId == currentUserId }
            removeCachedCatalog(forUserId: currentUserId)
            removeCachedAccount(forUserId: currentUserId)
        } else {
            state.sessions.removeAll()
            removeAllCachedCatalog()
            removeAllCachedAccounts()
        }
        state.activeUserId = state.sessions.first?.user.userId
        state.selectedProvider = state.sessions.first?.provider ?? state.selectedProvider
        persistAuthState(state)
        if let nextSession = state.activeSession {
            activateAccount(nextSession, hydrateCache: true)
            scheduleAccountRefresh(for: nextSession.user.userId)
        } else {
            cancelAccountRefresh()
            clearAccountScopedState()
            user = nil
            authSession = nil
        }
    }

    func signOutAll() {
        authGeneration = UUID()
        isAuthenticating = false
        deviceLoginPrompt = nil
        authenticationPhase = nil
        launchTask?.cancel()
        launchTask = nil
        catalogSearchTask?.cancel()
        catalogSearchTask = nil
        cancelAccountRefresh()
        sessionPollTask?.cancel()
        sessionPollTask = nil
        Task { await NotificationManager.shared.cancelSessionNotifications() }
        persistAuthState(PersistedAuthState())
        defaults.removeObject(forKey: authStateKey)
        defaults.removeObject(forKey: authSessionKey)
        removeAllCachedCatalog()
        removeAllCachedAccounts()
        clearAccountScopedState()
        user = nil
        authSession = nil
        lastError = nil
        authError = nil
        accountError = nil
        catalogError = nil
        sessionError = nil
        lastFailure = nil
    }

    func switchAccount(to userId: String) async {
        guard authSession?.user.userId != userId else {
            scheduleAccountRefresh(for: userId)
            return
        }
        switchingAccountUserId = userId
        defer {
            if switchingAccountUserId == userId {
                switchingAccountUserId = nil
            }
        }
        await Task.yield()
        var state = currentAuthState()
        guard let nextSession = state.sessions.first(where: { $0.user.userId == userId }) else { return }
        state.activeUserId = nextSession.user.userId
        state.selectedProvider = nextSession.provider
        persistAuthState(state)
        activateAccount(nextSession, hydrateCache: true)
        scheduleAccountRefresh(for: nextSession.user.userId)
    }

    private func activateAccount(_ session: AuthSession, hydrateCache: Bool) {
        cancelAccountRefresh()
        clearAccountScopedState()
        authSession = session
        hydrateImportedGames()
        user = session.user
        settings.selectedProviderIdpId = session.provider.idpId
        persistSettings()
        if hydrateCache {
            scheduleCatalogHydration(for: session)
            hydrateCachedAccount(for: session)
        }
        lastError = nil
    }

    private func scheduleAccountRefresh(for userId: String) {
        accountRefreshTask?.cancel()
        backgroundRefreshingAccountUserId = userId
        accountRefreshTask = Task { [weak self] in
            guard let self else { return }
            await self.refreshCatalog()
            guard self.backgroundRefreshingAccountUserId == userId else { return }
            self.backgroundRefreshingAccountUserId = nil
            self.accountRefreshTask = nil
        }
    }

    private func cancelAccountRefresh() {
        accountRefreshTask?.cancel()
        accountRefreshTask = nil
        backgroundRefreshingAccountUserId = nil
    }

    private func clearAccountScopedState() {
        if let catalogRefreshScope { finishCatalogRefresh(for: catalogRefreshScope) }
        connectorSyncFeedback = nil
        catalogCacheGeneration = UUID()
        catalogHydrationTask?.cancel()
        catalogHydrationTask = nil
        sessionOperationGeneration = UUID()
        cancelLaunchInputChoice()
        reopenToken = UUID()
        catalogSearchTask?.cancel()
        catalogSearchTask = nil
        searchText = ""
        if !remoteSearchResults.isEmpty { remoteSearchResults = [] }
        if isSearchingCatalog { isSearchingCatalog = false }
        isLaunchingSession = false
        isLoadingFullCatalog = false
        isLoadingGames = false
        allGames = []
        featuredGames = []
        libraryGames = []
        importedGames = []
        resumableSessions = []
        sessionManagementPresented = false
        endedSessionIDs = []
        activeSession = nil
        activeStreamSettings = nil
        remoteSessionsSnapshotLoaded = false
        setStreamSession(nil, reason: "signOut")
        subscription = nil
        sessionPollTask?.cancel()
        endSessionPollBackgroundTask()
        showStreamLoading = false
        queueOverlayVisible = false
        adReportStateById = [:]
        adStartedAtById = [:]
        accountConnectors = []
        availableRegions = []
        cachedVpcId = "GFN-PC"
        loadingAccountConnectors = false
        connectorActionStore = nil
        lastError = nil
        authError = nil
        accountError = nil
        catalogError = nil
        sessionError = nil
        lastFailure = nil
        syncTrackedSessionSurface()
    }

    func refreshCatalog() async {
        guard !isLoadingGames, !isLoadingFullCatalog, catalogRefreshScope != catalogCacheGeneration,
              let session = authSession else { return }
        catalogError = nil
        let requestedUserId = session.user.userId
        let requestedGeneration = authGeneration
        let requestedCacheGeneration = catalogCacheGeneration
        catalogRefreshScope = requestedCacheGeneration
        isLoadingGames = true
        defer {
            finishCatalogRefresh(for: requestedCacheGeneration)
            if accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) {
                isLoadingGames = false
                isLoadingFullCatalog = false
            }
        }

        do {
            let refreshed = try await api.refreshSession(session)
            guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
            if allGames.isEmpty || libraryGames.isEmpty {
                await hydrateCachedCatalog(for: refreshed)
                guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
            }

            let (fetchedMainGames, vpcId, regions, loadedCompleteCatalog) = try await api.fetchMainGames(session: refreshed)
            var mainGames = preservingCatalogMetadata(in: fetchedMainGames, from: allGames)
            var libraryWarning: String?
            let fetchedLibrary: [CloudGame]
            do {
                fetchedLibrary = try await api.fetchLibraryGames(session: refreshed, vpcId: vpcId)
            } catch where OpenNOWErrorPresenter.isCancellation(error) {
                throw error
            } catch {
                // An optional library failure must not discard the successfully loaded Store.
                fetchedLibrary = libraryGames
                libraryWarning = OpenNOWErrorPresenter.message(for: error, fallback: "The library could not be refreshed.")
            }
            let library = preservingCatalogMetadata(in: fetchedLibrary, from: libraryGames + allGames)
            let filteredRegions = regions.filter {
                !StreamZonePolicy.isBlocked($0.url) && !StreamZonePolicy.isBlocked($0.name)
            }
            // A library that could not be read says nothing about what is owned now.
            if libraryWarning == nil {
                mainGames = LibrarySyncOwnership.applying(from: fetchedLibrary, to: mainGames)
            }

            guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
            let catalogSession = AuthSession(
                provider: refreshed.provider,
                tokens: refreshed.tokens,
                user: refreshed.user
            )
            authSession = catalogSession
            user = refreshed.user
            persistAuthSession(catalogSession)
            cachedVpcId = vpcId
            availableRegions = filteredRegions
            if allGames.isEmpty { allGames = mainGames }
            featuredGames = Array(mainGames.prefix(8))
            libraryGames = LibraryGameCollection.games(synced: library, catalog: mainGames, imported: [])
            await persistCachedCatalog(
                allGames: allGames,
                featuredGames: featuredGames,
                libraryGames: libraryGames,
                vpcId: vpcId,
                for: catalogSession
            )
            guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
            isLoadingGames = false
            lastError = nil

            var accountWarnings: [String] = libraryWarning.map { [$0] } ?? []
            var catalogWarning: String?
            isLoadingFullCatalog = true
            do {
                let catalog = loadedCompleteCatalog ? fetchedMainGames : try await api.fetchCompleteCatalog(session: refreshed, vpcId: vpcId)
                guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
                let merged = preservingCatalogMetadata(in: catalog, from: mainGames + allGames + library)
                var seen = Set(merged.map { catalogStableGameKey($0) })
                let combined = merged + (mainGames + library).filter { seen.insert(catalogStableGameKey($0)).inserted }
                allGames = libraryWarning == nil
                    ? LibrarySyncOwnership.applying(from: fetchedLibrary, to: combined) : combined
                libraryGames = LibraryGameCollection.games(synced: library, catalog: allGames, imported: [])
                await persistCachedCatalog(allGames: allGames, featuredGames: featuredGames,
                    libraryGames: libraryGames, vpcId: vpcId, for: catalogSession)
                guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
            } catch {
                guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
                if OpenNOWErrorPresenter.isCancellation(error) { throw error }
                let warning = OpenNOWErrorPresenter.message(for: error,
                    fallback: "The complete catalog could not be refreshed.")
                catalogWarning = warning
                accountWarnings.append(warning)
            }
            isLoadingFullCatalog = false
            var refreshedSubscription = subscription
            do {
                refreshedSubscription = try await api.fetchSubscription(session: refreshed, vpcId: vpcId)
            } catch {
                accountWarnings.append(
                    OpenNOWErrorPresenter.message(for: error, fallback: "Subscription details could not be refreshed.")
                )
            }
            var refreshedConnectors = accountConnectors
            do {
                refreshedConnectors = try await api.fetchAccountConnectors(session: refreshed)
            } catch {
                accountWarnings.append(
                    OpenNOWErrorPresenter.message(for: error, fallback: "Store connections could not be refreshed.")
                )
            }

            let streamSettings = nativeLaunchSettings(for: activeStreamSettings ?? settings, context: "refreshCatalog")
            var refreshedRemoteSessions: [RemoteSessionCandidate]?
            do {
                refreshedRemoteSessions = try await api.fetchActiveSessions(
                    session: refreshed,
                    streamingBaseUrl: refreshed.provider.streamingServiceUrl,
                    vpcId: vpcId,
                    settings: streamSettings,
                    deviceId: persistentDeviceId()
                )
            } catch {
                logger.warning("Could not refresh remote sessions during catalog refresh error=\(error.localizedDescription, privacy: .public)")
            }

            guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
            var updatedUser = refreshed.user
            if let refreshedSubscription {
                updatedUser.membershipTier = refreshedSubscription.membershipTier
            }
            let updatedSession = AuthSession(provider: refreshed.provider, tokens: refreshed.tokens, user: updatedUser)
            authSession = updatedSession
            user = updatedUser
            persistAuthSession(updatedSession)

            subscription = refreshedSubscription
            if connectorActionStore == nil { accountConnectors = refreshedConnectors }
            persistCachedAccount(for: updatedSession)
            if let refreshedRemoteSessions {
                resumableSessions = refreshedRemoteSessions.filter {
                    remoteSessionIsLaunchable($0) && remoteSessionIsAllowed($0)
                }
                remoteSessionsSnapshotLoaded = true
            } else {
                remoteSessionsSnapshotLoaded = false
            }
            if !accountWarnings.isEmpty {
                logger.warning(
                    "Catalog loaded while account details were partially unavailable: \(accountWarnings.joined(separator: " "), privacy: .public)"
                )
            }
            lastError = catalogWarning
            catalogError = catalogWarning
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            // Pull-to-refresh can cancel an in-flight request; treat as non-failure.
            return
        } catch {
            guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
            if allGames.isEmpty || libraryGames.isEmpty {
                await hydrateCachedCatalog(for: session)
                guard accountIsCurrent(requestedUserId, generation: requestedGeneration, catalogGeneration: requestedCacheGeneration) else { return }
            }
            hydrateCachedAccount(for: session, onlyMissing: true)
            let message = OpenNOWErrorPresenter.message(
                for: error,
                fallback: "Account data could not be refreshed."
            )
            if allGames.isEmpty && libraryGames.isEmpty {
                lastError = "Account refresh failed: \(message)"
                catalogError = lastError
            } else {
                logger.warning("Using cached catalog after refresh failure: \(message, privacy: .public)")
                lastError = nil
                catalogError = nil
            }
        }
    }

    private func accountIsCurrent(_ userId: String, generation: UUID? = nil, catalogGeneration: UUID? = nil) -> Bool {
        authSession?.user.userId == userId && (generation == nil || generation == authGeneration)
            && (catalogGeneration == nil || catalogGeneration == catalogCacheGeneration)
    }

    private func preservingCatalogMetadata(in games: [CloudGame], from fallbackGames: [CloudGame],
                                           preservingLibraryStatus: Bool = true) -> [CloudGame] {
        let byID = Dictionary(fallbackGames.map { ($0.id, $0) }, uniquingKeysWith: { current, _ in current })
        let byUUID = Dictionary(
            fallbackGames.compactMap { game in game.uuid.map { ($0, game) } },
            uniquingKeysWith: { current, _ in current }
        )
        return games.map { game in
            let fallback = byID[game.id] ?? game.uuid.flatMap { byUUID[$0] }
            return game.fillingMissingMetadata(from: fallback, preservingLibraryStatus: preservingLibraryStatus)
        }
    }

    private func finishCatalogRefresh(for generation: UUID) {
        guard catalogRefreshScope == generation else { return }
        catalogRefreshScope = nil
        let waiters = catalogRefreshWaiters
        catalogRefreshWaiters.removeAll()
        for waiter in waiters { waiter.resume() }
    }

    func syncAccountLibrary(_ connector: AccountConnector) async {
        guard connector.canSyncLibrary, let session = authSession,
              !loadingAccountConnectors, connectorActionStore == nil else { return }
        accountError = nil
        connectorSyncFeedback = nil
        connectorActionStore = connector.store
        let userId = session.user.userId
        let generation = authGeneration
        let catalogGeneration = catalogCacheGeneration
        let store = normalizeGameStore(connector.store)
        defer {
            if accountIsCurrent(userId, generation: generation) { connectorActionStore = nil }
        }

        func checkScope() throws {
            try Task.checkCancellation()
            guard accountIsCurrent(userId, generation: generation, catalogGeneration: catalogGeneration) else {
                throw CancellationError()
            }
        }

        do {
            let refreshed = try await api.refreshSession(session)
            try checkScope()
            let initial = try await api.fetchAccountConnectors(session: refreshed, timeoutInterval: 8)
            try checkScope()
            accountConnectors = initial
            guard let baseline = initial.first(where: { normalizeGameStore($0.store) == store }),
                  baseline.canSyncLibrary else {
                connectorSyncFeedback = AccountLibrarySyncFeedback(
                    message: String(localized: "\(connector.label) library sync is unavailable."), failed: true
                )
                return
            }

            authSession = refreshed
            user = refreshed.user
            persistAuthSession(refreshed)
            try await api.requestAccountLibrarySync(store: store, session: refreshed)
            try checkScope()

            let completed = try await observeAccountLibrarySync(
                baseline: baseline, session: refreshed, checkScope: checkScope
            )
            try await refreshSyncedLibrary(
                session: refreshed, completedStore: completed ? store : nil,
                catalogGeneration: catalogGeneration, checkScope: checkScope
            )
            try checkScope()
            persistCachedAccount(for: refreshed)
            let message = completed
                ? String(localized: "\(connector.label) library updated.")
                : String(localized: "Sync requested. NVIDIA may still be updating your library.")
            connectorSyncFeedback = AccountLibrarySyncFeedback(message: message)
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            guard accountIsCurrent(userId, generation: generation, catalogGeneration: catalogGeneration) else { return }
            connectorSyncFeedback = AccountLibrarySyncFeedback(
                message: OpenNOWErrorPresenter.message(
                    for: error, fallback: String(localized: "Could not sync your \(connector.label) library.")
                ),
                failed: true
            )
        }
    }

    private func observeAccountLibrarySync(
        baseline: AccountConnector, session: AuthSession, checkScope: () throws -> Void
    ) async throws -> Bool {
        let store = normalizeGameStore(baseline.store)
        for delay in [2, 3, 5, 5, 10, 10, 10] {
            try await Task.sleep(for: .seconds(delay))
            try checkScope()
            let connectors: [AccountConnector]
            do {
                connectors = try await api.fetchAccountConnectors(session: session, timeoutInterval: 6)
            } catch where !OpenNOWErrorPresenter.isCancellation(error) {
                continue
            }
            try checkScope()
            if accountConnectors != connectors { accountConnectors = connectors }
            guard let current = connectors.first(where: { normalizeGameStore($0.store) == store }) else { continue }
            if current.librarySyncFinished(since: baseline) { return true }
            if ["SYNC_FAILED", "FAILED"].contains(current.syncState ?? ""),
               current.syncDate != baseline.syncDate || current.syncState != baseline.syncState {
                throw NSError(domain: "OpenNOW.AccountConnectors", code: 3, userInfo: [
                    NSLocalizedDescriptionKey: String(localized: "NVIDIA could not sync your \(baseline.label) library.")
                ])
            }
        }
        return false
    }

    private func refreshSyncedLibrary(
        session: AuthSession, completedStore: String?, catalogGeneration: UUID, checkScope: () throws -> Void
    ) async throws {
        // A catalog read already running may have fetched the old library. Let it publish
        // before reading and publishing ownership from the sync.
        while catalogRefreshScope == catalogGeneration {
            await withCheckedContinuation { catalogRefreshWaiters.append($0) }
            try checkScope()
        }
        catalogRefreshScope = catalogGeneration
        defer { finishCatalogRefresh(for: catalogGeneration) }
        let vpcId = cachedVpcId
        let fetched = try await api.fetchLibraryGames(session: session, vpcId: vpcId)
        try checkScope()
        // A completed sync is the whole answer, so a missing status must not revive old ownership.
        let synced = preservingCatalogMetadata(in: fetched, from: libraryGames + allGames,
                                               preservingLibraryStatus: completedStore == nil)
        let updated = LibrarySyncOwnership.afterSync(library: synced, catalog: allGames, syncedStore: completedStore)
        if allGames != updated.catalog { allGames = updated.catalog }
        if libraryGames != updated.library { libraryGames = updated.library }
        await persistCachedCatalog(allGames: allGames, featuredGames: featuredGames,
            libraryGames: libraryGames, vpcId: vpcId, for: session)
    }

    func refreshAccountConnectors() async {
        guard let session = authSession, !loadingAccountConnectors, connectorActionStore == nil else { return }
        accountError = nil
        let requestedUserId = session.user.userId
        let generation = authGeneration
        loadingAccountConnectors = true
        defer {
            if accountIsCurrent(requestedUserId, generation: generation) {
                loadingAccountConnectors = false
            }
        }
        do {
            let refreshed = try await api.refreshSession(session)
            let connectors = try await api.fetchAccountConnectors(session: refreshed)
            guard accountIsCurrent(requestedUserId, generation: generation) else { return }
            authSession = refreshed
            user = refreshed.user
            persistAuthSession(refreshed)
            accountConnectors = connectors
            persistCachedAccount(for: refreshed)
            lastError = nil
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            guard accountIsCurrent(requestedUserId, generation: generation) else { return }
            hydrateCachedAccount(for: session, onlyMissing: true)
            lastError = "Failed to load account connections: \(OpenNOWErrorPresenter.message(for: error, fallback: "Store connections could not be refreshed."))"
            accountError = lastError
        }
    }

    func connectAccountConnector(_ connector: AccountConnector, openURL: @escaping (URL) -> Void) async {
        guard let session = authSession, !loadingAccountConnectors, connectorActionStore == nil else { return }
        accountError = nil
        connectorSyncFeedback = nil
        let requestedUserId = session.user.userId
        let generation = authGeneration
        connectorActionStore = connector.store
        defer {
            if accountIsCurrent(requestedUserId, generation: generation) { connectorActionStore = nil }
        }
        do {
            let refreshed = try await api.refreshSession(session)
            guard accountIsCurrent(requestedUserId, generation: generation) else { return }
            authSession = refreshed
            user = refreshed.user
            persistAuthSession(refreshed)
            let url = try await api.accountConnectorLoginURL(store: connector.store, session: refreshed)
            guard accountIsCurrent(requestedUserId, generation: generation) else { return }
            openURL(url)
            scheduleAccountConnectorRefreshAfterLinking()
            lastError = nil
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            guard accountIsCurrent(requestedUserId, generation: generation) else { return }
            lastError = "Failed to connect \(connector.label): \(OpenNOWErrorPresenter.message(for: error, fallback: "The store connection could not be started."))"
            accountError = lastError
        }
    }

    func disconnectAccountConnector(_ connector: AccountConnector) async {
        guard let session = authSession, !loadingAccountConnectors, connectorActionStore == nil else { return }
        accountError = nil
        connectorSyncFeedback = nil
        let requestedUserId = session.user.userId
        let generation = authGeneration
        connectorActionStore = connector.store
        defer {
            if accountIsCurrent(requestedUserId, generation: generation) { connectorActionStore = nil }
        }
        do {
            let refreshed = try await api.refreshSession(session)
            guard accountIsCurrent(requestedUserId, generation: generation) else { return }
            authSession = refreshed
            user = refreshed.user
            persistAuthSession(refreshed)
            try await api.disconnectAccountConnector(store: connector.store, session: refreshed)
            let connectors = try await api.fetchAccountConnectors(session: refreshed)
            guard accountIsCurrent(requestedUserId, generation: generation) else { return }
            accountConnectors = connectors
            persistCachedAccount(for: refreshed)
            lastError = nil
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            guard accountIsCurrent(requestedUserId, generation: generation) else { return }
            lastError = "Failed to disconnect \(connector.label): \(OpenNOWErrorPresenter.message(for: error, fallback: "The store connection could not be removed."))"
            accountError = lastError
        }
    }

    private func scheduleAccountConnectorRefreshAfterLinking() {
        Task { [weak self] in
            let delays: [UInt64] = [5, 10, 10, 10, 10, 10]
            for seconds in delays {
                try? await Task.sleep(for: .seconds(seconds))
                guard let self else { return }
                await self.refreshAccountConnectors()
            }
        }
    }

    func launch(
        game: CloudGame,
        zoneUrl: String? = nil,
        launchOption: GameLaunchOption? = nil,
        streamOverride: DeepLinkStreamOverride? = nil
    ) async {
        guard !isEndingSession, !isLaunchingSession else { return }
        sessionError = nil
        guard supportsEmbeddedStreamer else {
            lastError = OpenNOWPlatform.streamingUnavailableReason
            sessionError = lastError
            return
        }
        var launchSettings = launchStreamSettings(for: game, streamOverride: streamOverride)
        let launchBitrateIsSessionOnly = streamBitrateIsSessionOnly(for: game)
        guard let session = authSession else {
            lastError = "Sign in first."
            sessionError = lastError
            return
        }
        let generation = authGeneration
        let operation = sessionOperationGeneration
        if let launchRestriction = launchRestrictionMessage(for: game) {
            lastError = launchRestriction
            return
        }
        if StreamZonePolicy.isBlocked(zoneUrl) {
            lastError = StreamZonePolicy.blockedZoneMessage
            return
        }
        isLaunchingSession = true
        showStreamLoading = true
        queueOverlayVisible = true
        defer { if operation == sessionOperationGeneration { isLaunchingSession = false } }
        do {
            logger.info("Launch requested game=\(game.title, privacy: .public) zoneUrl=\(zoneUrl ?? "default", privacy: .public)")
            let refreshed = try await api.refreshSession(session)
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { throw CancellationError() }
            authSession = refreshed
            user = refreshed.user
            persistAuthSession(refreshed)

            let effectiveLaunchOption = effectiveLaunchOption(for: game, requested: launchOption)
            let launchAppId = effectiveLaunchOption?.appId ?? game.launchAppId
            guard let launchAppId, !launchAppId.isEmpty else {
                throw NSError(
                    domain: "OpenNOW.Session",
                    code: 30,
                    userInfo: [NSLocalizedDescriptionKey: "Selected game has no launch app ID"]
                )
            }

            let deviceId = persistentDeviceId()
            let storedRegion = launchSettings.preferredRegion.trimmingCharacters(in: .whitespacesAndNewlines)
            let configuredRegion = StreamZonePolicy.isBlocked(storedRegion) ? "" : storedRegion
            let baseUrl = zoneUrl
                ?? (configuredRegion.isEmpty ? nil : configuredRegion)
                ?? refreshed.provider.streamingServiceUrl
            guard !StreamZonePolicy.isBlocked(baseUrl) else {
                throw NSError(
                    domain: "OpenNOW.StreamZonePolicy",
                    code: 1,
                    userInfo: [NSLocalizedDescriptionKey: StreamZonePolicy.blockedZoneMessage]
                )
            }
            let activeCandidates: [RemoteSessionCandidate]
            do {
                activeCandidates = try await api.fetchActiveSessions(
                    session: refreshed,
                    streamingBaseUrl: baseUrl,
                    vpcId: cachedVpcId,
                    settings: launchSettings,
                    deviceId: deviceId
                )
                remoteSessionsSnapshotLoaded = true
            } catch {
                activeCandidates = []
                remoteSessionsSnapshotLoaded = false
                logger.warning("Could not refresh active sessions before launch error=\(error.localizedDescription, privacy: .public)")
            }
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { throw CancellationError() }

            let compatibleCandidates = compatibleRemoteSessions(activeCandidates, settings: launchSettings, session: refreshed)
            resumableSessions = activeCandidates.filter {
                remoteSessionIsLaunchable($0) && remoteSessionIsAllowed($0)
            }
            let staleLaunchCandidate = activeCandidates.first {
                $0.appId == launchAppId
                    && remoteSessionIsAllowed($0)
                    && remoteSessionIsLaunchable($0)
                    && !remoteSession($0, matchesStreamSettings: launchSettings, session: refreshed)
            }
            let readyCandidate = compatibleCandidates.first {
                $0.appId == launchAppId && $0.serverIp != nil && ($0.status == 2 || $0.status == 3)
            }
            let launchingCandidate = compatibleCandidates.first {
                $0.appId == launchAppId && $0.status == 1
            }

            var started: ActiveSession
            if let readyCandidate {
                preserveLaunchInput(for: readyCandidate.id, in: &launchSettings)
                started = try await api.claimSession(
                    session: refreshed,
                    candidate: readyCandidate,
                    game: game,
                    streamingBaseUrl: baseUrl,
                    vpcId: cachedVpcId,
                    settings: launchSettings,
                    deviceId: deviceId,
                    touchProvisionedOverride: activeSession?.id == readyCandidate.id ? activeSession?.touchProvisioned : nil,
                    membershipTier: subscription?.membershipTier ?? refreshed.user.membershipTier
                )
            } else if let launchingCandidate {
                preserveLaunchInput(for: launchingCandidate.id, in: &launchSettings)
                started = try await api.resumeQueuedSession(
                    session: refreshed,
                    candidate: launchingCandidate,
                    game: game,
                    streamingBaseUrl: baseUrl,
                    vpcId: cachedVpcId,
                    settings: launchSettings,
                    deviceId: deviceId,
                    touchProvisioned: activeSession?.id == launchingCandidate.id ? activeSession?.touchProvisioned : nil
                )
            } else {
                if let staleLaunchCandidate, staleLaunchCandidate.status == 1 {
                    throw CloudMatchSessionLimitError(sessions: [staleLaunchCandidate], code: nil)
                }
                // Ask before anything is stopped or allocated, so Cancel leaves everything as it was.
                #if canImport(GameController)
                let physicalInputConnected = NativeStreamPhysicalInput.anyConnected
                #else
                let physicalInputConnected = false
                #endif
                let inputModes = NativeTouchSupport.launchInputModes(
                    game: game, launchOption: effectiveLaunchOption, settings: launchSettings,
                    physicalInputConnected: physicalInputConnected
                )
                if !inputModes.isEmpty {
                    guard let inputMode = await requestLaunchInputChoice(gameTitle: game.title, modes: inputModes) else {
                        guard generation == authGeneration, operation == sessionOperationGeneration else { return }
                        showStreamLoading = false
                        queueOverlayVisible = false
                        syncTrackedSessionSurface()
                        return
                    }
                    try Task.checkCancellation()
                    guard generation == authGeneration, operation == sessionOperationGeneration else { throw CancellationError() }
                    launchSettings = inputMode.applying(to: launchSettings)
                } else if launchSettings.touch.nativeTouchMode == .automatic,
                          !NativeTouchSupport.launchOptionSupportsTouch(effectiveLaunchOption, game: game) {
                    launchSettings.touch.nativeTouchMode = .never
                }
                if let staleLaunchCandidate {
                    try await api.stopRemoteSession(
                        session: refreshed,
                        candidate: staleLaunchCandidate,
                        streamingBaseUrl: baseUrl,
                        vpcId: cachedVpcId
                    )
                    try Task.checkCancellation()
                    guard generation == authGeneration, operation == sessionOperationGeneration else { throw CancellationError() }
                    resumableSessions.removeAll { $0.id == staleLaunchCandidate.id }
                    logger.info("Stopped stale session before relaunch id=\(staleLaunchCandidate.id, privacy: .public)")
                }
                func startNewSession(using settings: AppSettings) async throws -> ActiveSession {
                    try Task.checkCancellation()
                    guard generation == authGeneration, operation == sessionOperationGeneration else { throw CancellationError() }
                    return try await api.startSession(
                        session: refreshed,
                        game: game,
                        vpcId: cachedVpcId,
                        settings: settings,
                        streamProfile: StreamSettingsResolver.profile(
                            for: settings,
                            membershipTier: subscription?.membershipTier ?? user?.membershipTier
                        ),
                        streamingBaseUrl: baseUrl,
                        launchAppIdOverride: launchAppId,
                        launcherName: effectiveLaunchOption?.storefront ?? "Auto",
                        deviceId: deviceId,
                        accountLinked: shouldSendAccountLinked(game: game, launchOption: effectiveLaunchOption),
                        dlssEntitlements: subscription?.dlssOverrideEntitlements
                    )
                }
                do {
                    started = try await startNewSession(using: launchSettings)
                } catch let limit as CloudMatchSessionLimitError {
                    try Task.checkCancellation()
                    guard generation == authGeneration, operation == sessionOperationGeneration else { throw CancellationError() }
                    let blockingSessions = limit.sessions.filter {
                        remoteSessionIsLaunchable($0) && remoteSessionIsAllowed($0)
                    }
                    if !blockingSessions.isEmpty { resumableSessions = blockingSessions }
                    if let queued = compatibleRemoteSessions(blockingSessions, settings: launchSettings, session: refreshed)
                        .first(where: { $0.appId == launchAppId && $0.status == 1 }) {
                        preserveLaunchInput(for: queued.id, in: &launchSettings)
                        started = try await api.resumeQueuedSession(
                            session: refreshed, candidate: queued, game: game,
                            streamingBaseUrl: baseUrl, vpcId: cachedVpcId,
                            settings: launchSettings, deviceId: deviceId,
                            touchProvisioned: activeSession?.id == queued.id ? activeSession?.touchProvisioned : nil
                        )
                    } else {
                        throw limit
                    }
                }
            }
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { throw CancellationError() }
            activeSession = started
            activeStreamSettings = launchSettings
            activeStreamBitrateIsSessionOnly = launchBitrateIsSessionOnly
            adReportStateById = [:]
            adStartedAtById = [:]
                startSessionTasks()
            syncTrackedSessionSurface()
            logger.info("Session started id=\(started.id, privacy: .public) status=\(started.status) queue=\(started.queuePosition ?? -1)")
            lastError = nil
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            guard operation == sessionOperationGeneration else { return }
            logger.error("Session launch failed error=\(error.localizedDescription, privacy: .public)")
            showStreamLoading = false
            queueOverlayVisible = false
            syncTrackedSessionSurface()
            report(error, context: .launch)
        }
    }

    /// Re-attaching to the session already tracked keeps the input it was started with.
    private func preserveLaunchInput(for sessionID: String, in launchSettings: inout AppSettings) {
        guard activeSession?.id == sessionID, let activeStreamSettings else { return }
        launchSettings.touch = activeStreamSettings.touch
        launchSettings.streamerPreferences.touchControllerVisible = activeStreamSettings.streamerPreferences.touchControllerVisible
        launchSettings.fingerMouseEnabled = activeStreamSettings.fingerMouseEnabled
    }

    private func requestLaunchInputChoice(gameTitle: String, modes: [LaunchInputMode]) async -> LaunchInputMode? {
        let choice = PendingLaunchInputChoice(id: UUID(), gameTitle: gameTitle, modes: modes)
        return await withTaskCancellationHandler {
            await withCheckedContinuation { reply in
                guard !Task.isCancelled else {
                    reply.resume(returning: nil)
                    return
                }
                launchInputReply = reply
                pendingLaunchInputChoice = choice
            }
        } onCancel: {
            Task { @MainActor [weak self] in
                guard self?.pendingLaunchInputChoice?.id == choice.id else { return }
                self?.cancelLaunchInputChoice()
            }
        }
    }

    func chooseLaunchInputMode(_ mode: LaunchInputMode) {
        guard pendingLaunchInputChoice?.modes.contains(mode) == true else { return }
        finishLaunchInputChoice(mode)
    }

    func cancelLaunchInputChoice() {
        finishLaunchInputChoice(nil)
    }

    private func finishLaunchInputChoice(_ mode: LaunchInputMode?) {
        let reply = launchInputReply
        launchInputReply = nil
        pendingLaunchInputChoice = nil
        reply?.resume(returning: mode)
    }

    func scheduleLaunch(game: CloudGame, zoneUrl: String? = nil, launchOption: GameLaunchOption? = nil) {
        guard !isEndingSession, !isLaunchingSession else { return }
        let request = PendingLaunchRequest(game: game, zoneUrl: zoneUrl, launchOption: launchOption)
        // Starting a second game silently discards the rig the first one is holding, which on the
        // free tier also burns the hour. Ask first — this is the one confirmation in the launch
        // path that is worth the interruption.
        if let conflict = launchConflict(for: request) {
            pendingLaunchConflict = conflict
            return
        }
        performScheduledLaunch(request)
    }

    /// The live session a new launch would displace, if there is one.
    func launchConflict(for request: PendingLaunchRequest) -> LaunchConflict? {
        LaunchConflict.between(active: activeSession, request: request)
    }

    func confirmPendingLaunch() {
        guard !isEndingSession, !isLaunchingSession else { return }
        guard let conflict = pendingLaunchConflict else { return }
        pendingLaunchConflict = nil
        launchTask?.cancel()
        launchTask = Task {
            await self.endSession(cancelPendingLaunch: false)
            guard !Task.isCancelled else { return }
            await self.launch(
                game: conflict.request.game,
                zoneUrl: conflict.request.zoneUrl,
                launchOption: conflict.request.launchOption
            )
        }
    }

    func cancelPendingLaunch() {
        pendingLaunchConflict = nil
    }

    /// Records a failure in both channels at once.
    private func report(_ error: Error, context: OpenNOWFailure.Context) {
        let failure = OpenNOWFailure.classify(error, context: context)
        lastFailure = failure
        lastError = failure.message
        switch context {
        case .launch:
            catalogError = failure.message
            sessionError = failure.message
        case .session:
            sessionError = failure.message
        case .catalog:
            catalogError = failure.message
        case .account:
            accountError = failure.message
        }
        logger.error(
            "failure kind=\(failure.kind.rawValue, privacy: .public) context=\(String(describing: context), privacy: .public)"
        )
    }

    /// Debounced so a five-letter word is one request, not five.
    private func scheduleCatalogSearch() {
        catalogSearchTask?.cancel()
        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        if !remoteSearchResults.isEmpty { remoteSearchResults = [] }

        // Under three characters the server returns most of the catalog, which is slower and less
        // useful than the local list already on screen.
        guard query.count >= 3 else {
            isSearchingCatalog = false
            return
        }

        isSearchingCatalog = true
        catalogSearchTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 350 * NSEC_PER_MSEC)
            guard !Task.isCancelled, let self else { return }
            await self.runCatalogSearch(query: query)
        }
    }

    private func runCatalogSearch(query: String) async {
        let requestedGeneration = authGeneration
        defer {
            if !Task.isCancelled, requestedGeneration == authGeneration,
               searchText.trimmingCharacters(in: .whitespacesAndNewlines) == query {
                isSearchingCatalog = false
            }
        }
        guard let session = authSession else { return }
        do {
            let results = try await api.searchCatalog(
                token: session.tokens.idToken ?? session.tokens.accessToken,
                vpcId: cachedVpcId,
                query: query
            )
            // The query may have moved on while the request was in flight.
            guard !Task.isCancelled,
                  requestedGeneration == authGeneration,
                  searchText.trimmingCharacters(in: .whitespacesAndNewlines) == query else { return }
            remoteSearchResults = results
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            // A failed search is not worth a banner: the local results are still on screen and
            // still useful. It is logged for diagnostics and nothing else.
            logger.notice("catalog search failed query=\(query.count) chars error=\(error.localizedDescription, privacy: .public)")
        }
    }

    func clearFailure() {
        lastFailure = nil
        lastError = nil
        sessionError = nil
        catalogError = nil
    }

    func clearCatalogError() {
        catalogError = nil
        if lastFailure == nil { lastError = nil }
    }

    /// Runs the recovery the banner offered. The store owns what each one means, so the view
    /// never has to know how to retry a catalog load.
    func performRecovery(_ recovery: OpenNOWFailure.Recovery) {
        let context = lastFailure
        clearFailure()
        switch recovery {
        case .retry:
            Task { await refreshCatalog() }
        case .signIn:
            Task { await bootstrap() }
        case .changeServer:
            pendingSettingsRoute = .stream
        case .seePlans:
            pendingSettingsRoute = .account
        case .manageSessions:
            sessionManagementPresented = true
        case .reportProblem, .none:
            _ = context
        }
    }

    private func performScheduledLaunch(_ request: PendingLaunchRequest) {
        launchTask?.cancel()
        launchTask = Task {
            await self.launch(
                game: request.game,
                zoneUrl: request.zoneUrl,
                launchOption: request.launchOption
            )
        }
    }

    func handleIncomingURL(_ url: URL) {
        guard Self.isOpenNOWDeepLink(url) else { return }
        let parts = Self.deepLinkParts(from: url)
        let action = parts.first?.lowercased() ?? ""
        let query = Self.deepLinkQueryItems(from: url)

        switch action {
        case "launch", "play":
            guard let appId = parts.dropFirst().first ?? query["appid"] ?? query["appId"] ?? query["id"],
                  !appId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                lastError = "Deep link launch needs an app ID."
                return
            }
            scheduleDeepLinkLaunch(
                appId: appId,
                storefront: query["store"] ?? query["launcher"],
                streamOverride: DeepLinkStreamOverride(query: query),
                importURL: url
            )
        case "add", "import":
            Task { [weak self] in
                guard let self else { return }
                do {
                    let games = try await self.lookupGamesToAdd(url.absoluteString)
                    if let game = games.first { self.addImportedGame(game) }
                    self.lastError = nil
                } catch { self.lastError = error.localizedDescription }
            }
        case "resume", "continue", "jumpback":
            if let targetSession = query["session"], activeSession?.id != targetSession {
                sessionManagementPresented = true
            } else {
                jumpBackToSession()
            }
        case "refresh":
            launchTask?.cancel()
            launchTask = Task { await self.refreshCatalog() }
        case "stop", "terminate", "end":
            pendingTerminationConfirmation = SessionTerminationConfirmation(
                generation: authGeneration, operation: sessionOperationGeneration,
                activeID: activeSession?.id, activeStatus: activeSession?.status,
                remoteStatuses: Dictionary(resumableSessions.map { ($0.id, $0.status) }, uniquingKeysWith: { first, _ in first })
            )
        default:
            if let appId = parts.first, appId.rangeOfCharacter(from: CharacterSet.alphanumerics.inverted) == nil {
                scheduleDeepLinkLaunch(
                    appId: appId,
                    storefront: query["store"] ?? query["launcher"],
                    streamOverride: DeepLinkStreamOverride(query: query)
                )
            }
        }
    }

    private func scheduleDeepLinkLaunch(appId: String, storefront: String?, streamOverride: DeepLinkStreamOverride?, importURL: URL? = nil) {
        launchTask?.cancel()
        launchTask = Task { [weak self] in
            guard let self else { return }
            if self.authSession == nil {
                self.lastError = "Sign in before launching from a link."
                return
            }
            // Looking the game up takes time. Drop the launch if the account or session moved on.
            let accountScope = self.catalogCacheGeneration
            let sessionScope = self.sessionOperationGeneration
            @MainActor
            func isCurrent() -> Bool {
                !Task.isCancelled && self.catalogCacheGeneration == accountScope
                    && self.sessionOperationGeneration == sessionScope
            }
            if self.allGames.isEmpty {
                await self.refreshCatalog()
            }
            guard isCurrent() else { return }
            // A Home Screen icon can outlive the local catalog cache. Resolve its saved identity.
            if self.deepLinkLaunchTarget(appId: appId, storefront: storefront) == nil, let importURL {
                do {
                    let games = try await self.lookupGamesToAdd(importURL.absoluteString)
                    guard isCurrent() else { return }
                    if let game = games.first { self.addImportedGame(game) }
                } catch {
                    guard isCurrent(), !OpenNOWErrorPresenter.isCancellation(error) else { return }
                    self.lastError = OpenNOWErrorPresenter.message(for: error, fallback: "This game could not be opened.")
                    return
                }
            }
            guard let target = self.deepLinkLaunchTarget(appId: appId, storefront: storefront) else {
                self.lastError = "No catalog entry matches app ID \(appId)."
                return
            }
            await self.launch(
                game: target.game,
                zoneUrl: nil,
                launchOption: target.launchOption,
                streamOverride: streamOverride
            )
        }
    }

    private func deepLinkLaunchTarget(appId: String, storefront: String?) -> (game: CloudGame, launchOption: GameLaunchOption?)? {
        let normalizedAppId = appId.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalizedStore = storefront.map(normalizeGameStore)
        var seenGameIds = Set<String>()
        for game in allGames + libraryGames + featuredGames + importedGames {
            guard seenGameIds.insert(game.id).inserted else { continue }
            let matchingOption = game.launchOptions.first {
                $0.appId.caseInsensitiveCompare(normalizedAppId) == .orderedSame
                    && (normalizedStore == nil || normalizeGameStore($0.storefront) == normalizedStore)
            }
            if let matchingOption {
                return (game, matchingOption)
            }
            if game.launchAppId?.caseInsensitiveCompare(normalizedAppId) == .orderedSame || game.id.caseInsensitiveCompare(normalizedAppId) == .orderedSame {
                return (game, nil)
            }
        }
        return nil
    }

    private static func isOpenNOWDeepLink(_ url: URL) -> Bool {
        guard let scheme = url.scheme?.lowercased() else { return false }
        return scheme == "opennow" || scheme == "opennowios"
    }

    private static func deepLinkParts(from url: URL) -> [String] {
        var parts: [String] = []
        if let host = url.host(percentEncoded: false), !host.isEmpty {
            parts.append(host)
        }
        parts.append(contentsOf: url.pathComponents.filter { $0 != "/" })
        return parts.map { $0.removingPercentEncoding ?? $0 }
    }

    private static func deepLinkQueryItems(from url: URL) -> [String: String] {
        guard let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems else { return [:] }
        var result: [String: String] = [:]
        for item in items {
            result[item.name] = item.value
        }
        return result
    }

    func refreshRemoteSessions() async {
        guard let session = authSession else { return }
        let generation = authGeneration
        let operation = sessionOperationGeneration
        do {
            let refreshed = try await api.refreshSession(session)
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            authSession = refreshed
            persistAuthSession(refreshed)
            let streamSettings = nativeLaunchSettings(for: activeStreamSettings ?? settings, context: "refreshRemoteSessions")
            let remoteSessions = try await api.fetchActiveSessions(
                session: refreshed,
                streamingBaseUrl: refreshed.provider.streamingServiceUrl,
                vpcId: cachedVpcId,
                settings: streamSettings,
                deviceId: persistentDeviceId()
            )
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            resumableSessions = remoteSessions.filter {
                remoteSessionIsLaunchable($0) && remoteSessionIsAllowed($0)
            }
            remoteSessionsSnapshotLoaded = true
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch {
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            remoteSessionsSnapshotLoaded = false
            report(error, context: .session)
        }
    }

    func endRemoteSession(candidate: RemoteSessionCandidate) async {
        if activeSession?.id == candidate.id {
            await endSession()
            return
        }
        guard let session = authSession else {
            lastError = "Sign in first."
            return
        }
        let generation = authGeneration
        do {
            let refreshed = try await api.refreshSession(session)
            try Task.checkCancellation()
            guard generation == authGeneration else { return }
            if activeSession?.id == candidate.id {
                await endSession()
                return
            }
            authSession = refreshed
            persistAuthSession(refreshed)
            try await api.stopRemoteSession(
                session: refreshed,
                candidate: candidate,
                streamingBaseUrl: refreshed.provider.streamingServiceUrl,
                vpcId: cachedVpcId
            )
            try Task.checkCancellation()
            guard generation == authGeneration else { return }
            resumableSessions.removeAll { $0.id == candidate.id }
            if activeSession?.id == candidate.id { handleEndedSession(id: candidate.id) }
            await refreshRemoteSessions()
            guard generation == authGeneration else { return }
            lastError = nil
            sessionError = nil
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch where SessionLifecyclePolicy.isEnded(error) {
            guard generation == authGeneration else { return }
            handleEndedSession(id: candidate.id)
        } catch {
            guard generation == authGeneration else { return }
            report(error, context: .session)
        }
    }

    func resumeSession(candidate: RemoteSessionCandidate) async {
        guard !isEndingSession, !isLaunchingSession else { return }
        guard !endedSessionIDs.contains(candidate.id) else { return }
        let generation = authGeneration
        let operation = sessionOperationGeneration
        guard supportsEmbeddedStreamer else {
            lastError = OpenNOWPlatform.streamingUnavailableReason
            return
        }
        guard let session = authSession else {
            lastError = "Sign in first."
            return
        }
        guard let game = resolveGameForRemoteSession(candidate) else {
            lastError = "Unable to match this remote session to a known game."
            return
        }
        guard remoteSessionIsAllowed(candidate) else {
            lastError = StreamZonePolicy.blockedZoneMessage
            return
        }
        isLaunchingSession = true
        showStreamLoading = true
        queueOverlayVisible = true
        defer { if operation == sessionOperationGeneration { isLaunchingSession = false } }
        do {
            logger.info("Resume requested candidateId=\(candidate.id, privacy: .public) status=\(candidate.status)")
            let refreshed = try await api.refreshSession(session)
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            authSession = refreshed
            persistAuthSession(refreshed)
            let requestedSettings = nativeLaunchSettings(for: resumeStreamSettings(for: candidate),
                                                         context: "resumeSession")
            let resumeBitrateIsSessionOnly = streamBitrateIsSessionOnly(for: exactGameForRemoteSession(candidate))
            let streamSettings = streamSettingsByAdoptingRemoteProfile(
                candidate,
                base: requestedSettings,
                session: refreshed
            )
            let claimed: ActiveSession
            let claimTier = subscription?.membershipTier ?? refreshed.user.membershipTier
            if candidate.status == 1 {
                claimed = try await api.resumeQueuedSession(
                    session: refreshed, candidate: candidate, game: game,
                    streamingBaseUrl: refreshed.provider.streamingServiceUrl,
                    vpcId: cachedVpcId, settings: streamSettings, deviceId: persistentDeviceId()
                )
            } else {
                claimed = try await api.claimSession(
                    session: refreshed, candidate: candidate, game: game,
                    streamingBaseUrl: refreshed.provider.streamingServiceUrl,
                    vpcId: cachedVpcId, settings: streamSettings, deviceId: persistentDeviceId(),
                    membershipTier: claimTier
                )
            }
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            activeSession = claimed
            activeStreamSettings = streamSettings
            activeStreamBitrateIsSessionOnly = resumeBitrateIsSessionOnly
            adReportStateById = [:]
            adStartedAtById = [:]
                startSessionTasks()
            syncTrackedSessionSurface()
            logger.info("Session resumed id=\(claimed.id, privacy: .public) status=\(claimed.status) queue=\(claimed.queuePosition ?? -1)")
            lastError = nil
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch where SessionLifecyclePolicy.isEnded(error) {
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            handleEndedSession(id: candidate.id)
        } catch {
            guard operation == sessionOperationGeneration else { return }
            logger.error("Resume session failed error=\(error.localizedDescription, privacy: .public)")
            showStreamLoading = false
            queueOverlayVisible = false
            syncTrackedSessionSurface()
            report(error, context: .session)
        }
    }

    func scheduleResume(candidate: RemoteSessionCandidate) {
        guard !Task.isCancelled, !isEndingSession, !isLaunchingSession else { return }
        launchTask?.cancel()
        launchTask = Task { await self.resumeSession(candidate: candidate) }
    }

    var primaryRemoteJumpBackSession: RemoteSessionCandidate? {
        let activeId = activeSession?.id
        return resumableSessions.first {
            $0.id != activeId && ($0.status == 1 || $0.status == 2 || $0.status == 3)
        }
    }

    var canJumpBackToSession: Bool {
        activeSession != nil || primaryRemoteJumpBackSession != nil
    }

    func jumpBackToSession() {
        guard !isEndingSession else { return }
        if let active = activeSession {
            restoreActiveSessionSurface(active)
            return
        }

        if let candidate = primaryRemoteJumpBackSession {
            scheduleResume(candidate: candidate)
            return
        }

        let operation = sessionOperationGeneration
        launchTask?.cancel()
        launchTask = Task { [weak self] in
            guard let self else { return }
            await self.refreshRemoteSessions()
            guard !Task.isCancelled, operation == self.sessionOperationGeneration else { return }
            if let candidate = self.primaryRemoteJumpBackSession {
                self.scheduleResume(candidate: candidate)
            }
        }
    }

    func endSession(cancelPendingLaunch: Bool = true) async {
        guard !isEndingSession else { return }
        isEndingSession = true
        defer { isEndingSession = false }
        let session = authSession
        let active = activeSession
        let generation = authGeneration
        if cancelPendingLaunch {
            launchTask?.cancel()
            launchTask = nil
        }
        // Tear down local media and invalidate in-flight polls/claims before any network wait.
        showStreamLoading = false
        queueOverlayVisible = false
        clearLocalSessionState(reason: "endSession.requested")
        await NotificationManager.shared.cancelSessionNotifications()
        guard let session, let active else { return }
        do {
            let refreshed = try await api.refreshSession(session)
            guard generation == authGeneration else { return }
            authSession = refreshed
            persistAuthSession(refreshed)
            try await api.stopSession(session: refreshed, activeSession: active)
            guard generation == authGeneration else { return }
            resumableSessions.removeAll { $0.id == active.id }
            lastError = nil
            sessionError = nil
        } catch where SessionLifecyclePolicy.isEnded(error) {
            guard generation == authGeneration else { return }
            resumableSessions.removeAll { $0.id == active.id }
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            // Local teardown has already completed.
        } catch {
            guard generation == authGeneration else { return }
            await refreshRemoteSessions()
            guard generation == authGeneration else { return }
            lastError = "Disconnected from this device, but the cloud session could not be stopped. Check Active on Account to try again."
            sessionError = lastError
        }
    }

    func cancelTerminationConfirmation() {
        pendingTerminationConfirmation = nil
    }

    func confirmTermination(_ target: SessionTerminationConfirmation) {
        pendingTerminationConfirmation = nil
        guard target.generation == authGeneration, target.operation == sessionOperationGeneration,
              target.matches(active: activeSession, remote: resumableSessions), !isEndingSession else { return }
        launchTask?.cancel()
        launchTask = Task { await self.terminateAllSessions(reason: "deepLink.stop") }
    }

    private func terminateAllSessions(reason: String) async {
        guard !isEndingSession else { return }
        isEndingSession = true
        defer { isEndingSession = false }
        let activeToStop = activeSession
        let generation = authGeneration
        launchTask = nil
        clearLocalSessionState(reason: reason)
        let operation = sessionOperationGeneration
        showStreamLoading = false
        queueOverlayVisible = false
        await NotificationManager.shared.cancelSessionNotifications()

        guard let session = authSession else {
            clearLocalSessionState(reason: reason)
            return
        }

        var failures: [String] = []
        do {
            let refreshed = try await api.refreshSession(session)
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            authSession = refreshed
            persistAuthSession(refreshed)
            if let activeToStop {
                do {
                    try await api.stopSession(session: refreshed, activeSession: activeToStop)
                } catch {
                    failures.append(activeToStop.id)
                }
            }

            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            let remoteSessions = try await api.fetchActiveSessions(
                session: refreshed,
                streamingBaseUrl: refreshed.provider.streamingServiceUrl,
                vpcId: cachedVpcId,
                settings: settings,
                deviceId: persistentDeviceId()
            )
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            for candidate in remoteSessions where candidate.id != activeToStop?.id {
                guard generation == authGeneration, operation == sessionOperationGeneration else { return }
                do {
                    try await api.stopRemoteSession(
                        session: refreshed,
                        candidate: candidate,
                        streamingBaseUrl: refreshed.provider.streamingServiceUrl,
                        vpcId: cachedVpcId
                    )
                } catch {
                    failures.append(candidate.id)
                }
            }
        } catch {
            failures.append("refresh")
        }

        guard generation == authGeneration, operation == sessionOperationGeneration else { return }
        if failures.isEmpty { resumableSessions = [] }
        else { await refreshRemoteSessions() }
        guard generation == authGeneration, operation == sessionOperationGeneration else { return }
        lastError = failures.isEmpty ? nil : "Could not stop every remote session: \(failures.joined(separator: ", "))"
        sessionError = lastError
    }

    private func clearLocalSessionState(reason: String) {
        sessionReconciliationTask?.cancel()
        sessionReconciliationTask = nil
        sessionOperationGeneration = UUID()
        cancelLaunchInputChoice()
        reopenToken = UUID()
        isLaunchingSession = false
        finalizeSessionReport(reason: reason)
        if let id = activeSession?.id { QueueReadyAlert.forget(sessionId: id) }
        activeSession = nil
        sessionAvailability = .checking
        activeStreamSettings = nil
        setStreamSession(nil, reason: reason)
        adReportStateById = [:]
        adStartedAtById = [:]
        sessionPollTask?.cancel()
        sessionPollTask = nil
        endSessionPollBackgroundTask()
        syncTrackedSessionSurface()
    }

    func minimizeQueueOverlay() {
        withAnimation(.easeInOut(duration: 0.32)) {
            queueOverlayVisible = false
        }
    }

    func maximizeQueueOverlay() {
        guard let active = activeSession else { return }
        restoreActiveSessionSurface(active)
    }

    var canReopenStreamer: Bool {
        guard supportsEmbeddedStreamer else { return false }
        guard let active = activeSession else { return false }
        return !isEndingSession && sessionAvailability == .available && streamSession == nil && isReadyForStreamer(active)
    }

    var effectiveAdState: SessionAdState? {
        guard let active = activeSession else { return nil }
        if let adState = active.adState {
            return adState
        }
        guard isFreeTierUser else { return nil }
        guard active.status == 1, (active.queuePosition ?? 0) >= 1 else { return nil }
        return SessionAdState(
            isAdsRequired: true,
            sessionAdsRequired: true,
            isQueuePaused: nil,
            gracePeriodSeconds: nil,
            message: "Free-tier queue ads begin as soon as you enter queue.",
            sessionAds: [],
            ads: [],
            opportunity: SessionOpportunityInfo(
                state: nil,
                queuePaused: nil,
                gracePeriodSeconds: nil,
                message: "Free-tier queue ads begin as soon as you enter queue.",
                title: nil,
                description: nil
            ),
            serverSentEmptyAds: true
        )
    }

    var activeQueueAd: SessionAdInfo? {
        let ads = effectiveAdState?.sessionAds ?? effectiveAdState?.ads ?? []
        return ads.first
    }

    func reportQueueAdStarted(adId: String) {
        let lastAction = adReportStateById[adId]
        if lastAction == .start || lastAction == .resume || lastAction == .finish || lastAction == .cancel {
            return
        }
        adStartedAtById[adId] = adStartedAtById[adId] ?? Date()
        let action: SessionAdAction = (lastAction == .pause) ? .resume : .start
        adReportStateById[adId] = action
        Task { await reportQueueAdAction(adId: adId, action: action) }
    }

    func reportQueueAdPaused(adId: String) {
        let lastAction = adReportStateById[adId]
        guard lastAction == .start || lastAction == .resume else { return }
        adReportStateById[adId] = .pause
        Task { await reportQueueAdAction(adId: adId, action: .pause) }
    }

    func reportQueueAdFinished(adId: String, watchedTimeInMs: Int) {
        let lastAction = adReportStateById[adId]
        guard lastAction != .finish && lastAction != .cancel else { return }
        let completedAdDurationMs = activeQueueAd?.adLengthInSeconds.flatMap { Int(exactly: ($0 * 1000).rounded()) }
            ?? activeQueueAd?.durationMs
        adReportStateById[adId] = .finish
        if var active = activeSession {
            active.adState = removeSessionAdItem(active.adState, adId: adId)
            activeSession = active
            syncTrackedSessionSurface()
        }
        Task {
            await reportQueueAdAction(
                adId: adId,
                action: .finish,
                watchedTimeInMs: max(0, watchedTimeInMs),
                completedAdDurationMs: completedAdDurationMs
            )
        }
    }

    func reportQueueAdError(adId: String, message: String) {
        let lastAction = adReportStateById[adId]
        guard lastAction != .finish && lastAction != .cancel else { return }
        adReportStateById[adId] = .cancel
        Task {
            await reportQueueAdAction(
                adId: adId,
                action: .cancel,
                cancelReason: "error",
                errorInfo: message
            )
        }
    }

    /// `reconnecting` is for a stream that is about to reopen: its report keeps collecting, so
    /// the readings from before the reconnect stay with the ones after it, and no report sheet
    /// comes up between the two.
    func dismissStreamer(reconnecting: Bool = false) {
        if reconnecting {
            sessionReportAccumulator?.recordReconnect()
        } else {
            finalizeSessionReport(reason: "dismissStreamer")
        }
        sessionAvailability = .checking
        setStreamSession(nil, reason: "dismissStreamer")
        showStreamLoading = false
        queueOverlayVisible = false
        sessionPollTask?.cancel()
        sessionPollTask = nil
        startSessionReconciliation()
    }

    func handleNativeStreamTermination(id: String, event: NvstSeatTermination) {
        guard activeSession?.id == id, streamSession?.id == id else { return }
        recordDebugEvent("stream", "Host termination \(event.summary)")
        switch SessionLifecyclePolicy.nativeTerminationDisposition(event) {
        case .ended:
            handleEndedSession(id: id, message: nil)
        case .failed:
            handleEndedSession(id: id, message: "The cloud host ended this session: \(event.summary)")
        case .paused, .disconnected:
            dismissStreamer()
            lastError = event.isSessionPause ? nil : "The host disconnected this stream: \(event.summary). Check the session to reconnect."
            sessionError = lastError
        }
    }

    func reconcileStreamFailure(id: String) async -> Bool {
        let generation = authGeneration
        let operation = sessionOperationGeneration
        let presentation = streamPresentationGeneration
        while !Task.isCancelled {
            guard generation == authGeneration, operation == sessionOperationGeneration,
                  presentation == streamPresentationGeneration,
                  activeSession?.id == id, streamSession?.id == id,
                  let active = activeSession, let auth = authSession else { return false }
            guard currentScenePhase == .active else {
                do { try await Task.sleep(for: .seconds(15)) }
                catch { return false }
                continue
            }
            do {
                let refreshed = try await api.refreshSession(auth)
                try Task.checkCancellation()
                guard generation == authGeneration, operation == sessionOperationGeneration,
                      presentation == streamPresentationGeneration else { return false }
                authSession = refreshed
                persistAuthSession(refreshed)
                guard currentScenePhase == .active else { continue }
                let polled = try await api.pollSession(session: refreshed, activeSession: active, settings: currentStreamerSettings)
                try Task.checkCancellation()
                guard generation == authGeneration, operation == sessionOperationGeneration,
                      presentation == streamPresentationGeneration, activeSession?.id == id else { return false }
                activeSession = polled
                sessionAvailability = SessionLifecyclePolicy.isLaunchable(polled.status) ? .available : .unverified
                syncTrackedSessionSurface()
            } catch where OpenNOWErrorPresenter.isCancellation(error) {
                return false
            } catch {
                guard generation == authGeneration, operation == sessionOperationGeneration,
                      presentation == streamPresentationGeneration, activeSession?.id == id else { return false }
                if SessionLifecyclePolicy.isEnded(error) {
                    handleEndedSession(id: id, message: nil)
                    return true
                }
                sessionAvailability = .unverified
                syncTrackedSessionSurface()
            }
            do { try await Task.sleep(for: .seconds(15)) }
            catch { return false }
        }
        return false
    }

    func handleEndedSession(id: String, message: String? = RemoteSessionEndedError(status: nil).localizedDescription) {
        guard activeSession?.id == id || resumableSessions.contains(where: { $0.id == id }) else { return }
        if !endedSessionIDs.contains(id) {
            endedSessionIDs.append(id)
            if endedSessionIDs.count > 32 { endedSessionIDs.removeFirst() }
        }
        resumableSessions.removeAll { $0.id == id }
        if activeSession?.id == id {
            showStreamLoading = false
            queueOverlayVisible = false
            clearLocalSessionState(reason: "session.remoteEnded")
            Task { await NotificationManager.shared.cancelSessionNotifications() }
        }
        if activeSession == nil {
            showStreamLoading = false
            queueOverlayVisible = false
        }
        lastError = message
        sessionError = lastError
    }

    private func startSessionReconciliation() {
        sessionReconciliationTask?.cancel()
        guard activeSession != nil, streamSession == nil, !isEndingSession,
              currentScenePhase == .active else { return }
        let generation = authGeneration
        let operation = sessionOperationGeneration
        sessionReconciliationTask = Task { [weak self] in
            guard let self else { return }
            while !Task.isCancelled {
                guard generation == self.authGeneration, operation == self.sessionOperationGeneration,
                      let active = self.activeSession, self.streamSession == nil,
                      self.currentScenePhase == .active, !self.isLaunchingSession else { break }
                guard let auth = self.authSession else {
                    self.sessionAvailability = .unverified
                    self.syncTrackedSessionSurface()
                    break
                }
                do {
                    let refreshed = try await self.api.refreshSession(auth)
                    try Task.checkCancellation()
                    guard generation == self.authGeneration, operation == self.sessionOperationGeneration else { break }
                    self.authSession = refreshed
                    self.persistAuthSession(refreshed)
                    let polled = try await self.api.pollSession(session: refreshed, activeSession: active,
                                                                settings: self.currentStreamerSettings)
                    try Task.checkCancellation()
                    guard generation == self.authGeneration, operation == self.sessionOperationGeneration,
                          self.activeSession?.id == active.id, self.streamSession == nil else { break }
                    self.activeSession = polled
                    self.sessionAvailability = SessionLifecyclePolicy.isLaunchable(polled.status) ? .available : .unverified
                    self.syncTrackedSessionSurface()
                } catch where OpenNOWErrorPresenter.isCancellation(error) {
                    break
                } catch {
                    guard generation == self.authGeneration, operation == self.sessionOperationGeneration,
                          self.activeSession?.id == active.id, self.streamSession == nil else { break }
                    if SessionLifecyclePolicy.isEnded(error) || (error as NSError).domain == "OpenNOW.Queue" {
                        self.handleEndedSession(id: active.id)
                        break
                    }
                    self.sessionAvailability = .unverified
                    self.syncTrackedSessionSurface()
                }
                do { try await Task.sleep(for: .seconds(15)) }
                catch { break }
            }
        }
    }

    // MARK: - Session report
    //
    // The accumulator is a plain object rather than published state: it is written to about once a
    // second for as long as the session lasts, and invalidating the view hierarchy at that rate
    // over live video is exactly the cost the HUD is designed to avoid.

    /// Begins collecting telemetry for a stream. Safe to call again for the same session — a
    /// reconnect must not throw away the measurements taken before it.
    func beginSessionReport(for session: ActiveSession) {
        guard sessionReportSessionId != session.id else { return }
        sessionReportSessionId = session.id
        let settings = currentStreamerSettings
        let tier = subscription?.membershipTier ?? user?.membershipTier
        let eligible = StreamSettingsResolver.profile(for: settings, membershipTier: tier)
        sessionReportAccumulator = StreamSessionReportAccumulator(
            launchProfile: StreamReportLaunchProfile(
                gameTitle: session.game.title,
                selectedProfile: StreamSettingsResolver.profile(for: settings, membershipTier: nil),
                eligibleProfile: eligible,
                initialProfile: eligible,
                requestedCodec: settings.preferredCodec,
                eligibleCodec: settings.preferredCodec,
                hdrRequested: settings.hdrEnabled
            )
        )
    }

    func recordStreamRuntimeSample(_ sample: StreamRuntimeSample) {
        sessionReportAccumulator?.record(sample)
    }

    func recordStreamRecovery(reason: String) {
        let settings = currentStreamerSettings
        let tier = subscription?.membershipTier ?? user?.membershipTier
        sessionReportAccumulator?.recordRecovery(
            reason: reason,
            profile: StreamSettingsResolver.profile(for: settings, membershipTier: tier),
            codec: settings.preferredCodec
        )
    }

    /// Turns whatever was collected into a report. Produces nothing when the session never
    /// delivered a measurable frame — an empty report is worse than no report.
    func finalizeSessionReport(reason: String) {
        guard let accumulator = sessionReportAccumulator else { return }
        sessionReportAccumulator = nil
        sessionReportSessionId = nil
        guard let report = accumulator.finish() else { return }
        lastFinishedSessionReport = report
        if settings.sendSessionReports { sendSessionReport(report) }
        guard settings.showSessionReportAfterStream else { return }
        logger.notice(
            "session report reason=\(reason, privacy: .public) score=\(report.score) samples=\(report.sampleCount)"
        )
        sessionReport = report
    }

    /// The last finished session, kept so that a problem reported afterwards carries its
    /// measurements even once the report sheet is closed, or was never shown.
    private var lastFinishedSessionReport: SessionReport?

    private func reportBundle(_ kind: ReportBundle.Kind) -> ReportBundle {
        var system = "iOS"
        #if canImport(UIKit)
        system = "\(UIDevice.current.systemName) \(UIDevice.current.systemVersion)"
        #endif
        return ReportBundle(
            kind: kind,
            app: .init(version: Self.appVersionName, build: Self.appVersionCode),
            device: .init(model: OpenNOWPlatform.modelIdentifier, system: system)
        )
    }

    private func sendSessionReport(_ report: SessionReport) {
        guard ReportDestination.configuration != nil else { return }
        var bundle = reportBundle(.session)
        bundle.report = report
        Task {
            do {
                let id = try await ReportDestination.send(bundle)
                logger.notice("session report sent id=\(id, privacy: .public)")
            } catch {
                logger.error("session report not sent error=\(error.localizedDescription, privacy: .public)")
            }
        }
    }

    /// Persists a settings change made from inside the stream.
    ///
    /// Only the fields the control panel can actually reach are copied across. Taking the whole
    /// object would let a stale snapshot — the streamer holds one from when the session started —
    /// silently revert anything changed in Settings while the game was running.
    private var streamQualityRollback: StreamQualityRollback?

    /// The session's bitrate and codec before an in-stream change, and which of them that change
    /// saved to Settings: a bitrate the game has its own value for is for this session only.
    private struct StreamQualityRollback {
        let maxBitrateMbps: Int
        let preferredCodec: String
        var bitrateSaved = false
        var codecSaved = false
    }

    /// A resolution and frame rate picked in the stream panel, asked for on the next reopen of
    /// that session only. Saved Settings are left alone: this is an experiment, not a new default.
    /// Later reopens follow whatever GeForce NOW then has on record for the session.
    private var reopenVideoRequest: (sessionId: String, resolution: String, fps: Int)?

    func requestVideoOnNextReopen(resolution: String, fps: Int) {
        guard let sessionId = activeSession?.id else { return }
        reopenVideoRequest = (sessionId, resolution, fps)
    }

    func applyStreamerSettings(_ updated: AppSettings) {
        var next = settings
        next.streamStatsMetrics = updated.streamStatsMetrics
        next.controllerRumbleStrength = updated.controllerRumbleStrength
        next.controllerShortcuts = updated.controllerShortcuts
        next.metal4Enabled = updated.metal4Enabled
        next.evenFramePacing = updated.evenFramePacing
        next.metalFXUpscalingEnabled = updated.metalFXUpscalingEnabled
        next.touch = updated.touch
        // The launch choice forced the mode for this session only; save it just when the player
        // changed it in the stream.
        if updated.touch.nativeTouchMode == activeStreamSettings?.touch.nativeTouchMode {
            next.touch.nativeTouchMode = settings.touch.nativeTouchMode
        }
        activeStreamSettings?.touch = updated.touch
        next.hideStreamButtons = updated.hideStreamButtons
        activeStreamSettings?.hideStreamButtons = updated.hideStreamButtons
        next.mouseSensitivity = updated.mouseSensitivity
        next.mouseScrollSensitivity = updated.mouseScrollSensitivity
        next.controllerMouseEmulation = updated.controllerMouseEmulation
        next.steamControllerEnabled = updated.steamControllerEnabled
        next.steamControllerLayout = updated.steamControllerLayout
        next.steamControllerActiveLayout = updated.steamControllerActiveLayout
        next.steamControllerGameLayouts = updated.steamControllerGameLayouts
        next.steamControllerTuning = updated.steamControllerTuning
        next.steamControllerLayoutRevision = updated.steamControllerLayoutRevision
        next.streamKeyboardClearConfirmationDisabled = updated.streamKeyboardClearConfirmationDisabled
        next.mouseAcceleration = updated.mouseAcceleration
        next.showAntiAfkIndicator = updated.showAntiAfkIndicator
        next.clipboardPasteEnabled = updated.clipboardPasteEnabled
        // Bitrate and codec are each copied only when the in-stream panel moved that one away
        // from the session's own snapshot, so an unrelated in-stream change cannot revert
        // Settings or carry a game's own bitrate into them. A bitrate the game had its own value
        // for at launch changes this session only.
        let snapshot = currentStreamerSettings
        let bitrateChanged = snapshot.maxBitrateMbps != updated.maxBitrateMbps
        let codecChanged = snapshot.preferredCodec != updated.preferredCodec
        if bitrateChanged || codecChanged {
            if streamQualityRollback == nil {
                streamQualityRollback = StreamQualityRollback(
                    maxBitrateMbps: snapshot.maxBitrateMbps, preferredCodec: snapshot.preferredCodec)
            }
            if bitrateChanged && !activeStreamBitrateIsSessionOnly {
                streamQualityRollback?.bitrateSaved = true
                next.maxBitrateMbps = updated.maxBitrateMbps
                next.streamPreset = .custom
            }
            if codecChanged {
                streamQualityRollback?.codecSaved = true
                next.preferredCodec = updated.preferredCodec
                next.streamPreset = .custom
            }
            activeStreamSettings?.maxBitrateMbps = updated.maxBitrateMbps
            activeStreamSettings?.preferredCodec = updated.preferredCodec
            activeStreamSettings?.streamPreset = .custom
        }
        if let active = activeStreamSettings,
           active.controllerRumbleStrength != next.controllerRumbleStrength || active.controllerShortcuts != next.controllerShortcuts {
            activeStreamSettings?.controllerRumbleStrength = next.controllerRumbleStrength
            activeStreamSettings?.controllerShortcuts = next.controllerShortcuts
            syncTrackedSessionSurface()
        }
        guard next != settings else { return }
        settings = next
        persistSettings()
    }

    /// The new stream held, so the in-stream bitrate or codec change stands.
    func confirmInStreamQualityChange() {
        streamQualityRollback = nil
    }

    /// Restores the bitrate and codec from before an in-stream change that never produced a
    /// stable stream. A reopen reads the session's own snapshot, so without this a codec the
    /// host rejects would keep failing until the session ended.
    func rollBackUnconfirmedInStreamQualityChange() {
        guard let previous = streamQualityRollback else { return }
        streamQualityRollback = nil
        activeStreamSettings?.maxBitrateMbps = previous.maxBitrateMbps
        activeStreamSettings?.preferredCodec = previous.preferredCodec
        // Only what the change saved goes back, so a session-only bitrate never reaches Settings.
        var restored = settings
        if previous.bitrateSaved { restored.maxBitrateMbps = previous.maxBitrateMbps }
        if previous.codecSaved { restored.preferredCodec = previous.preferredCodec }
        guard restored != settings else { return }
        settings = restored
        persistSettings()
    }

    // MARK: - Report a problem

    /// Everything the app already knows that a maintainer would otherwise have to ask for.
    ///
    /// Collected at the moment the form opens rather than at submit, so the numbers describe the
    /// session the user is complaining about and not the idle state they returned to.
    func bugReportPreflightDeck() -> BugReportPreflightDeck {
        var items: [BugReportPreflightItem] = []

        #if canImport(UIKit)
        let device = UIDevice.current
        items.append(BugReportPreflightItem(
            label: "Device",
            value: "\(OpenNOWPlatform.modelIdentifier), \(device.systemName) \(device.systemVersion)"
        ))
        #endif

        items.append(BugReportPreflightItem(
            label: "App",
            value: "\(Self.appVersionName) (\(Self.appVersionCode))"
        ))

        let profile = StreamSettingsResolver.profile(
            for: currentStreamerSettings,
            membershipTier: subscription?.membershipTier ?? user?.membershipTier
        )
        items.append(BugReportPreflightItem(
            label: "Stream",
            value: "\(profile.resolutionString) · \(profile.fps) fps · \(currentStreamerSettings.preferredCodec)"
        ))

        if let session = activeSession ?? streamSession {
            items.append(BugReportPreflightItem(label: "Game", value: session.game.title))
            if !session.zone.isEmpty {
                items.append(BugReportPreflightItem(label: "Server", value: session.zone))
            }
        }

        if let report = sessionReport {
            items.append(BugReportPreflightItem(
                label: "Last session",
                value: "\(report.durationSeconds / 60) min, score \(report.score)"
            ))
        }

        let codecReport = NativeStreamCodecProbe.report()
        let codecSummary = NativeStreamVideoCodec.allCases
            .map { codec in
                let usable = codecReport.capability(for: codec)?.launchSafe == true
                return "\(codec.rawValue.uppercased()) \(usable ? "✓" : "✗")"
            }
            .joined(separator: " ")
        items.append(BugReportPreflightItem(label: "Decoders", value: codecSummary))

        items.append(BugReportPreflightItem(
            label: "Debug log",
            value: "Redacted diagnostics attached"
        ))

        items.append(BugReportPreflightItem(
            label: "Membership",
            value: subscription?.membershipTier ?? user?.membershipTier ?? "Unknown"
        ))

        var deck = BugReportPreflightDeck(items: items)
        if let known = knownIssueMatch(profile: profile, report: sessionReport) {
            deck.items.append(known)
        }
        return deck
    }

    /// A short, hand-maintained list of things already on the board. Matching one does not block
    /// the report — it tells the user before they spend time writing, and lets them say "no, mine
    /// is different", which is the signal worth capturing.
    private func knownIssueMatch(
        profile: StreamVideoProfile,
        report: SessionReport?
    ) -> BugReportPreflightItem? {
        if let report, report.deliveredResolution != nil,
           report.deliveredResolution != report.requestedResolution,
           (report.packetLossPercent ?? 0) > 1.0 {
            return BugReportPreflightItem(
                label: "Known issue",
                value: "Resolution drops on a weak connection",
                kind: .knownIssue(key: "ios-resolution-fallback-weak-link")
            )
        }
        if currentStreamerSettings.hdrEnabled,
           NativeStreamCodecProbe.report().capability(for: .h265)?.launchSafe != true {
            return BugReportPreflightItem(
                label: "Known issue",
                value: "HDR requested without a usable H.265 decoder",
                kind: .knownIssue(key: "ios-hdr-without-hevc")
            )
        }
        return nil
    }

    func submitBugReport(_ draft: BugReportDraft, deck: BugReportPreflightDeck) async -> Result<String, Error> {
        guard let reporterId = BugReportReporter.reporterId(stableDeviceId: persistentDeviceId()) else {
            return .failure(BugReportError.invalid("This installation has no reporting ID yet. Restart OpenNOW and try again."))
        }
        let diagnostics = await makeDiagnosticsExport()
        let diagnosticsAttachment = BugReportAttachment(
            fileName: "\(diagnosticsExportFileName).txt",
            contentType: "text/plain; charset=utf-8",
            data: Data(diagnostics.utf8)
        )
        let submission = BugReportSubmission(
            title: draft.title,
            description: draft.description,
            versionName: Self.appVersionName,
            versionCode: Self.appVersionCode,
            reporterId: reporterId,
            metadata: BugReportMetadata.build(deck: deck, overridesKnownIssue: draft.overridesKnownIssue),
            attachments: [diagnosticsAttachment]
        )
        do {
            // This build's reports go to whoever built it, never to the upstream project: the
            // maintainers there cannot act on a report about code they do not have.
            let (title, description) = try BugReportClient.validated(submission)
            var bundle = reportBundle(.problem)
            bundle.title = title
            bundle.description = description
            bundle.reporterId = reporterId
            bundle.metadata = submission.metadata
            // Reported from inside a stream, the session still running is the one meant.
            bundle.report = sessionReportAccumulator?.finish() ?? lastFinishedSessionReport
            bundle.diagnostics = diagnostics
            let reference = try await ReportDestination.send(bundle)
            logger.notice("bug report accepted reference=\(reference, privacy: .public)")
            return .success(reference)
        } catch {
            logger.error("bug report failed error=\(error.localizedDescription, privacy: .public)")
            return .failure(error)
        }
    }

    static var appVersionName: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "1.0"
    }

    static var appVersionCode: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "1"
    }

    func dismissSessionReport(disableFutureReports: Bool = false) {
        if disableFutureReports {
            settings.showSessionReportAfterStream = false
            persistSettings()
        }
        sessionReport = nil
    }

    private func restoreActiveSessionSurface(_ session: ActiveSession) {
        guard !isEndingSession else { return }
        guard activeSession?.id == session.id else { return }
        let hasQueuePoll = sessionPollTask?.isCancelled == false
        // The running poll owns the first handoff when a queue becomes ready.
        if !hasQueuePoll && streamSession == nil && isReadyForStreamer(session) {
            reopenStreamer()
            return
        }
        launchTask?.cancel()
        withAnimation(.easeInOut(duration: 0.32)) {
            showStreamLoading = true
            queueOverlayVisible = true
        }
        // Starting the poll resets the stream, so never do it while one is running.
        if !hasQueuePoll && streamSession == nil {
            startSessionTasks()
        } else {
            syncTrackedSessionSurface()
        }
    }

    func reopenStreamer() {
        guard !isEndingSession, !isLaunchingSession else { return }
        guard supportsEmbeddedStreamer else {
            lastError = OpenNOWPlatform.streamingUnavailableReason
            return
        }
        guard let active = activeSession, isReadyForStreamer(active) else { return }
        launchTask?.cancel()
        launchTask = Task { await self.reopenCurrentSession(active) }
    }

    /// Schedule a streamer reopen with a 0.8s delay.
    /// Automatically aborts if a new session starts before the delay completes.
    func scheduleStreamerReopen() {
        guard !isEndingSession else { return }
        guard supportsEmbeddedStreamer else { return }
        let token = UUID()
        reopenToken = token
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { [weak self] in
            guard let self, self.reopenToken == token else { return }
            self.reopenStreamer()
        }
    }

    func handleScenePhase(_ phase: ScenePhase) {
        currentScenePhase = phase
        #if DEBUG
        // The shell preview's session is made up; reconciling it would mark it unverified.
        if activeSession?.id == Self.debugActiveSessionPreviewID { return }
        #endif
        if phase == .active {
            sessionPollBackgroundAllowanceConsumed = false
            endSessionPollBackgroundTask()
            if streamSession == nil, activeSession != nil, !showStreamLoading {
                sessionAvailability = .checking
                startSessionReconciliation()
            }
        } else if activeSession != nil {
            refreshSessionPollBackgroundTask()
            sessionReconciliationTask?.cancel()
            sessionReconciliationTask = nil
            if streamSession == nil && !showStreamLoading { sessionAvailability = .unverified }
        }
        syncTrackedSessionSurface()
    }

    func persistSettings() {
        var normalized = settings
        normalized.normalizeStreamDefaults()
        if normalized != settings {
            settings = normalized
        }
        if let encoded = try? JSONEncoder().encode(normalized) {
            defaults.set(encoded, forKey: settingsKey)
        }
    }

    func setStreamColor(_ color: StreamColorQuality) {
        saveVideoSelection(StreamSettingsResolver.selectingColor(color,in:settings))
    }

    func setStreamHDR(_ enabled: Bool) {
        let h265Available = enabled && NativeStreamCodecProbe.report().capability(for:.h265)?.launchSafe == true
        saveVideoSelection(StreamSettingsResolver.selectingHDR(enabled,in:settings,h265Available:h265Available))
    }

    private func saveVideoSelection(_ updated: AppSettings) {
        guard updated != settings else { return }
        // Publish the complete choice once and persist before leaving the control.
        // The active session keeps its allocation snapshot until a fresh launch.
        settings = updated
        persistSettings()
    }

    func refreshTrackedSessionSurface() {
        syncTrackedSessionSurface()
    }

    func isFavorite(_ game: CloudGame) -> Bool {
        settings.favoriteGameIds.contains(game.id)
    }

    func toggleFavorite(_ game: CloudGame) {
        if settings.favoriteGameIds.contains(game.id) {
            removeFromHome(game)
            return
        }
        settings.favoriteGameIds.append(game.id)
        persistSettings()
    }

    /// Unpins the game and forgets its console Home tile size, as desktop's `removeFromHome`.
    func removeFromHome(_ game: CloudGame) {
        guard settings.favoriteGameIds.contains(game.id) else { return }
        settings.favoriteGameIds.removeAll { $0 == game.id }
        settings.homeTileSizes[catalogStableGameKey(game)] = nil
        persistSettings()
    }

    /// The game's console Home tile size (desktop `homeTileSize`): wide only when stored as wide.
    func homeTileSize(for game: CloudGame) -> OpenNOWGameTile.Size {
        settings.homeTileSizes[catalogStableGameKey(game)] == OpenNOWGameTile.Size.wide.rawValue ? .wide : .square
    }

    func setHomeTileSize(_ size: OpenNOWGameTile.Size, for game: CloudGame) {
        settings.homeTileSizes[catalogStableGameKey(game)] = size.rawValue
        persistSettings()
    }

    /// Saves a new console Home order (desktop `setHomeOrder`): the given ids that are pinned, once
    /// each, then any pinned id the order left out, so a game is never unpinned by a move.
    func setHomeOrder(_ ids: [String]) {
        settings.favoriteGameIds = Self.normalizedHomeOrder(ids, pinned: settings.favoriteGameIds)
        persistSettings()
    }

    nonisolated static func normalizedHomeOrder(_ ids: [String], pinned: [String]) -> [String] {
        var order: [String] = []
        for id in ids where pinned.contains(id) && !order.contains(id) {
            order.append(id)
        }
        return order + pinned.filter { !order.contains($0) }
    }

    func launchOptions(for game: CloudGame) -> [GameLaunchOption] {
        let options = game.launchOptions.filter { !$0.appId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        if !options.isEmpty {
            return options
        }
        if let launchAppId = game.launchAppId, !launchAppId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return [GameLaunchOption(storefront: game.platform.isEmpty ? "Auto" : game.platform, appId: launchAppId, supportedControls: nil)]
        }
        return []
    }

    func launchChoice(for game: CloudGame) -> GameLaunchChoice {
        let options = launchOptions(for: game)
        if let saved = defaultLaunchOption(for: game) { return .launch(saved) }
        if options.count > 1 { return .chooseLauncher }
        return .launch(options.first)
    }

    func defaultLaunchOption(for game: CloudGame) -> GameLaunchOption? {
        guard let defaultId = settings.defaultGameVariantIds[game.id] else { return nil }
        return launchOptions(for: game).first { $0.id == defaultId || $0.appId == defaultId }
    }

    func setDefaultGameVariant(game: CloudGame, option: GameLaunchOption?) {
        if let option {
            settings.defaultGameVariantIds[game.id] = option.id
        } else {
            settings.defaultGameVariantIds.removeValue(forKey: game.id)
        }
        persistSettings()
    }

    // MARK: Per-game stream settings

    /// The plan the stream settings' choices are offered for.
    var streamMembershipTier: String? { subscription?.membershipTier ?? user?.membershipTier }

    func gameStreamOverride(for game: CloudGame) -> GameStreamOverride? {
        settings.gameStreamOverrides[catalogStableGameKey(game)]
    }

    /// A stream of `game` launched now uses the game's own bitrate, so in-stream bitrate changes
    /// are for that session only. Read once, when the stream's settings are.
    private func streamBitrateIsSessionOnly(for game: CloudGame?) -> Bool {
        game.flatMap(gameStreamOverride(for:))?.maxBitrateMbps != nil
    }

    func hasGameStreamOverride(for game: CloudGame) -> Bool {
        gameStreamOverride(for: game).map { !$0.isEmpty } ?? false
    }

    /// The settings the game's next launch asks for, before a launch link's choices.
    func streamSettings(for game: CloudGame) -> AppSettings {
        settings.applyingGameStreamOverride(forGameKey: catalogStableGameKey(game))
    }

    /// Saves the game's own stream settings, a changed field limited to what Settings offers on
    /// the current plan; an empty override goes back to the global settings.
    func setGameStreamOverride(_ override: GameStreamOverride, for game: CloudGame) {
        var updated = settings
        let checked = override.validated(membershipTier: streamMembershipTier, changedFrom: gameStreamOverride(for: game))
        guard updated.setGameStreamOverride(checked, forGameKey: catalogStableGameKey(game)) else {
            logger.notice("Per-game stream settings not saved game=\(game.title, privacy: .public)")
            return
        }
        guard updated != settings else { return }
        settings = updated
        persistSettings()
    }

    func resetGameStreamOverride(for game: CloudGame) {
        guard settings.gameStreamOverrides.removeValue(forKey: catalogStableGameKey(game)) != nil else { return }
        persistSettings()
    }

    func launchRestrictionMessage(for game: CloudGame) -> String? {
        guard membershipTierRequiresPaid(game.membershipTierLabel), isFreeTierUser else {
            return nil
        }
        let requiredTier = game.membershipTierLabel.map(gameMetadataDisplayLabel) ?? "Premium"
        let article = requiredTier.first.map { "AEIOU".contains(String($0).uppercased()) ? "an" : "a" } ?? "a"
        return "\(game.title) requires \(article) \(requiredTier) GeForce NOW membership."
    }

    func clearFavorites() {
        settings.favoriteGameIds.removeAll()
        settings.homeTileSizes.removeAll()
        persistSettings()
    }

    func dismissContinuePlaying(_ game: CloudGame) {
        settings.dismissContinuePlaying(game)
        persistSettings()
    }

    func restoreContinuePlaying() {
        settings.dismissedContinuePlaying.removeAll()
        persistSettings()
    }

    func clearDefaultGameVariants() {
        settings.defaultGameVariantIds.removeAll()
        persistSettings()
    }

    /// Settings back to their defaults. Games' own stream settings are kept unless
    /// `includingGameStreamOverrides`; Reset App clears everything.
    func resetSettings(includingGameStreamOverrides: Bool) {
        let gameStreamOverrides = settings.gameStreamOverrides
        settings = .default
        if !includingGameStreamOverrides { settings.gameStreamOverrides = gameStreamOverrides }
        settings.normalizeStreamDefaults()
        persistSettings()
        CatalogWallpaperStorage.pruneManagedWallpapers(keeping: nil)
        refreshTrackedSessionSurface()
    }

    func resetApp() {
        Task { await NotificationManager.shared.cancelSessionNotifications() }
        launchTask?.cancel()
        launchTask = nil
        sessionPollTask?.cancel()
        endSessionPollBackgroundTask()
        clearImageCache()

        persistAuthState(PersistedAuthState())
        defaults.removeObject(forKey: authStateKey)
        defaults.removeObject(forKey: authSessionKey)
        defaults.removeObject(forKey: activeSessionSnapshotKey)
        defaults.removeObject(forKey: activeStreamSettingsKey)
        defaults.removeObject(forKey: activeStreamBitrateIsSessionOnlyKey)
        defaults.removeObject(forKey: deviceIdKey)
        removeAllCachedCatalog()
        removeAllCachedAccounts()
        cancelAccountRefresh()

        authSession = nil
        user = nil
        savedAccounts = []
        searchText = ""
        isAuthenticating = false
        isLoadingGames = false
        isLaunchingSession = false
        telemetry = SessionTelemetry(pingMs: 0, fps: 0, packetLossPercent: 0, bitrateMbps: 0)
        lastError = nil
        cachedVpcId = "GFN-PC"
        settings = .default
        settings.normalizeStreamDefaults()
        persistSettings()
        CatalogWallpaperStorage.pruneManagedWallpapers(keeping: nil)
        clearAccountScopedState()
    }

    func clearImageCache() {
        OpenNOWImageCache.shared.removeAll()
        OpenNOWImageCache.removeAllPersistentImages()
        URLCache.shared.removeAllCachedResponses()
    }

    func updateTouchControlLayout(_ layout: TouchControlLayout, profile: String) {
        settings.touchControlLayouts[profile] = layout
        persistSettings()
    }

    func updateStreamerPreferences(_ preferences: StreamerPreferences) {
        let sessionVisibility = activeStreamSettings?.streamerPreferences.touchControllerVisible
        let savedVisibility = settings.streamerPreferences.touchControllerVisible
        settings.streamerPreferences = preferences
        if preferences.touchControllerVisible == sessionVisibility {
            settings.streamerPreferences.touchControllerVisible = savedVisibility
        }
        if activeStreamSettings != nil {
            activeStreamSettings?.streamerPreferences = preferences
            syncTrackedSessionSurface()
        }
        persistSettings()
    }

    func setStreamTutorialCompleted(_ completed: Bool) {
        let activeStreamNeedsUpdate = activeStreamSettings.map { $0.streamTutorialCompleted != completed } ?? false
        guard settings.streamTutorialCompleted != completed || activeStreamNeedsUpdate else {
            return
        }
        settings.streamTutorialCompleted = completed
        if activeStreamSettings != nil {
            activeStreamSettings?.streamTutorialCompleted = completed
            syncTrackedSessionSurface()
        }
        persistSettings()
    }

    func setControllerTouchPromptDismissed(_ dismissed: Bool) {
        let activeStreamNeedsUpdate = activeStreamSettings.map { $0.controllerTouchPromptDismissed != dismissed } ?? false
        guard settings.controllerTouchPromptDismissed != dismissed || activeStreamNeedsUpdate else {
            return
        }
        settings.controllerTouchPromptDismissed = dismissed
        if activeStreamSettings != nil {
            activeStreamSettings?.controllerTouchPromptDismissed = dismissed
            syncTrackedSessionSurface()
        }
        persistSettings()
    }

    func updateStreamSharpening(enabled: Bool, amount: Double) {
        let normalizedAmount = min(max(amount, 0), 1)
        settings.streamSharpeningEnabled = enabled
        settings.streamSharpeningAmount = normalizedAmount
        if activeStreamSettings != nil {
            activeStreamSettings?.streamSharpeningEnabled = enabled
            activeStreamSettings?.streamSharpeningAmount = normalizedAmount
            syncTrackedSessionSurface()
        }
        persistSettings()
    }

    func updateFingerMouseEnabled(_ enabled: Bool) {
        let activeStreamNeedsUpdate = activeStreamSettings.map { $0.fingerMouseEnabled != enabled } ?? false
        guard settings.fingerMouseEnabled != enabled || activeStreamNeedsUpdate else {
            return
        }
        settings.fingerMouseEnabled = enabled
        if activeStreamSettings != nil {
            activeStreamSettings?.fingerMouseEnabled = enabled
            syncTrackedSessionSurface()
        }
        persistSettings()
    }

    func updatePhoneRumbleFallback(_ enabled: Bool) {
        let activeStreamNeedsUpdate = activeStreamSettings.map { $0.phoneRumbleFallback != enabled } ?? false
        guard settings.phoneRumbleFallback != enabled || activeStreamNeedsUpdate else {
            return
        }
        settings.phoneRumbleFallback = enabled
        if activeStreamSettings != nil {
            activeStreamSettings?.phoneRumbleFallback = enabled
            syncTrackedSessionSurface()
        }
        persistSettings()
    }

    func updateStreamStatsOverlayVisible(_ visible: Bool) {
        settings.showStatsOverlay = visible
        if activeStreamSettings != nil {
            activeStreamSettings?.showStatsOverlay = visible
            syncTrackedSessionSurface()
        }
        persistSettings()
    }

    private var effectiveProvider: LoginProvider? {
        if let provider = authSession?.provider {
            return provider
        }
        return providers.first(where: { $0.idpId == settings.selectedProviderIdpId }) ?? providers.first
    }

    var authProviderCode: String? {
        effectiveProvider?.code
    }

    var shouldUsePrintedWasteQueue: Bool {
        guard authProviderCode?.caseInsensitiveCompare("NVIDIA") == .orderedSame,
              isFreeTierUser,
              let host = effectiveProvider.flatMap({ URL(string: $0.streamingServiceUrl)?.host })?.lowercased() else {
            return false
        }
        return host.hasSuffix(".nvidiagrid.net")
    }

    var shouldPresentPrintedWasteQueue: Bool {
        shouldUsePrintedWasteQueue && !settings.hideServerSelector
    }

    /// Seconds since the active session started, or nil when there is no session.
    var sessionElapsedSeconds: Int? {
        activeSession.map { max(0, Int(Date().timeIntervalSince($0.startedAt))) }
    }

    func formattedSessionElapsed() -> String {
        Self.elapsedLabel(sessionElapsedSeconds ?? 0)
    }

    /// One owner for H:MM:SS, rather than the same arithmetic written out at each surface.
    static func elapsedLabel(_ seconds: Int) -> String {
        let hours = seconds / 3_600
        let minutes = (seconds % 3_600) / 60
        let remainingSeconds = seconds % 60
        if hours > 0 {
            return String(format: "%d:%02d:%02d", hours, minutes, remainingSeconds)
        }
        return String(format: "%02d:%02d", minutes, remainingSeconds)
    }

    /// Local matches first, then anything only the server knew about.
    ///
    /// Local results appear instantly as you type; the server's arrive a moment later and fill in
    /// the long tail. Ordering them this way means the list never reshuffles under a thumb that
    /// is already reaching for a result.
    var visibleLibraryGames: [CloudGame] {
        catalogPresentation.visibleLibraryGames
    }

    func lookupGamesToAdd(_ raw: String, title: String = "", storefront: String = "STEAM") async throws -> [CloudGame] {
        guard let session = authSession else {
            throw NSError(domain: "OpenNOW.GameImport", code: 2,
                          userInfo: [NSLocalizedDescriptionKey: "Sign in before adding a game."])
        }
        let reference = try GFNGameImportReference.parse(raw)
        let local = (allGames + libraryGames + importedGames + remoteSearchResults).filter { game in
            if let id = reference.launchID {
                return game.launchAppId == id || game.launchOptions.contains { $0.appId == id }
            }
            if let id = reference.catalogID { return game.uuid?.lowercased() == id.lowercased() }
            return false
        }
        if !local.isEmpty { return local }
        let matches: [CloudGame]
        do {
            matches = try await api.lookupImport(reference: reference, session: session, vpcId: cachedVpcId)
        } catch {
            if reference.launchID == nil { throw error }
            matches = []
        }
        guard authSession?.user.userId == session.user.userId else { throw CancellationError() }
        if !matches.isEmpty { return matches }
        guard let id = reference.launchID else {
            throw NSError(domain: "OpenNOW.GameImport", code: 3, userInfo: [NSLocalizedDescriptionKey:
                "NVIDIA did not return this game for your account and region. Try its GeForce NOW app ID or shared OpenNOW link."])
        }
        let store = normalizeGameStore(reference.store ?? storefront)
        let suppliedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        let name = !suppliedTitle.isEmpty ? suppliedTitle : reference.title ?? "Game \(id)"
        return [CloudGame(id: "added:\(store):\(id)", title: name, genre: "", platform: store,
            icon: "gamecontroller", imageUrl: nil, launchAppId: id,
            launchOptions: [GameLaunchOption(storefront: store, appId: id, supportedControls: nil)],
            uuid: reference.catalogID, summary: nil, longDescription: nil, publisher: nil,
            developer: nil, releaseDate: nil, featureLabels: nil, tags: nil, stores: [store],
            playType: nil, membershipTierLabel: nil, catalogSectionId: nil,
            catalogSectionTitle: "Added Games", contentRatings: nil)]
    }

    func addImportedGame(_ game: CloudGame) {
        guard let key = importedGamesKey else { return }
        importedGames.removeAll { catalogStableGameKey($0) == catalogStableGameKey(game) }
        importedGames.append(game)
        if let encoded = try? JSONEncoder().encode(importedGames) { defaults.set(encoded, forKey: key) }
    }

    func removeImportedGame(_ game: CloudGame) {
        importedGames.removeAll { $0.id == game.id }
        if let key = importedGamesKey, let encoded = try? JSONEncoder().encode(importedGames) {
            defaults.set(encoded, forKey: key)
        }
    }

    private var importedGamesKey: String? {
        authSession.map { "OpenNOW.iOS.addedGames.\(cacheDigest(for: $0.user.userId))" }
    }

    private func hydrateImportedGames() {
        guard let key = importedGamesKey, let data = defaults.data(forKey: key),
              let games = try? JSONDecoder().decode([CloudGame].self, from: data) else {
            importedGames = []
            return
        }
        importedGames = games
    }

    var catalogGames: [CloudGame] {
        catalogPresentation.catalogGames
    }

    var filteredCatalogGames: [CloudGame] {
        if let cachedFilteredCatalogGames { return cachedFilteredCatalogGames }
        let games = catalogPresentation.matchingGames(query: searchText, remoteResults: remoteSearchResults)
        cachedFilteredCatalogGames = games
        return games
    }

    var favoriteGames: [CloudGame] {
        guard !settings.favoriteGameIds.isEmpty else { return [] }
        return settings.favoriteGameIds.compactMap { catalogPresentation.favoriteGamesByID[$0] }
    }

    var catalogRevision: UUID { catalogContentGeneration }

    var catalogPresentation: CatalogPresentation {
        if let cachedCatalogPresentation { return cachedCatalogPresentation }
        let presentation = CatalogPresentation(allGames: allGames, libraryGames: libraryGames, importedGames: importedGames)
        cachedCatalogPresentation = presentation
        return presentation
    }

    private func invalidateCatalogPresentation() {
        catalogContentGeneration = UUID()
        cachedCatalogPresentation = nil
        cachedFilteredCatalogGames = nil
    }

    private func effectiveLaunchOption(for game: CloudGame, requested: GameLaunchOption?) -> GameLaunchOption? {
        if let requested {
            return requested
        }
        return defaultLaunchOption(for: game)
    }

    private func shouldSendAccountLinked(game: CloudGame, launchOption: GameLaunchOption?) -> Bool {
        let playType = game.playType?.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        if playType == "INSTALL_TO_PLAY" {
            return false
        }
        let launcher = launchOption?.storefront.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()
        if launcher == "XBOX" || launcher == "MICROSOFT" {
            return false
        }
        return true
    }

    private func compatibleRemoteSessions(
        _ candidates: [RemoteSessionCandidate],
        settings: AppSettings,
        session: AuthSession
    ) -> [RemoteSessionCandidate] {
        candidates.filter {
            remoteSessionIsAllowed($0)
                && remoteSession($0, matchesStreamSettings: settings, session: session)
        }
    }

    private func remoteSessionIsAllowed(_ candidate: RemoteSessionCandidate) -> Bool {
        !endedSessionIDs.contains(candidate.id) && !StreamZonePolicy.isBlocked(candidate.serverIp)
    }

    private func remoteSession(
        _ candidate: RemoteSessionCandidate,
        matchesStreamSettings settings: AppSettings,
        session: AuthSession
    ) -> Bool {
        let profile = StreamSettingsResolver.profile(
            for: settings,
            membershipTier: subscription?.membershipTier ?? session.user.membershipTier
        )
        return candidate.matchesStreamSettings(settings, profile: profile)
    }

    private func streamSettingsByAdoptingRemoteProfile(
        _ candidate: RemoteSessionCandidate,
        base: AppSettings,
        session: AuthSession
    ) -> AppSettings {
        var adopted = base
        let membershipTier = subscription?.membershipTier ?? session.user.membershipTier

        if let resolution = candidate.resolution?.trimmingCharacters(in: .whitespacesAndNewlines),
           !resolution.isEmpty {
            let parts = resolution.split(separator: "x", maxSplits: 1)
            if parts.count == 2,
               let width = Int(parts[0]),
               let height = Int(parts[1]),
               StreamSettingsResolver.customResolutionIsAvailable(
                width: width,
                height: height,
                membershipTier: membershipTier
               ) {
                adopted.preferredResolution = "\(width)x\(height)"
                if let known = StreamSettingsResolver.resolutionChoices.first(where: { $0.value == adopted.preferredResolution }) {
                    adopted.preferredAspectRatio = known.aspectRatio
                }
            }
        }

        if let fps = candidate.fps {
            let planLimit = StreamSettingsResolver.plan(for: membershipTier) >= .ultimate ? 120 : 60
            adopted.preferredFPS = min(max(fps, 30), planLimit)
        }
        adopted.streamPreset = .custom
        adopted.normalizeStreamDefaults()
        return nativeLaunchSettings(for: adopted, context: "adoptRemoteProfile")
    }

    private func remoteSessionIsLaunchable(_ candidate: RemoteSessionCandidate) -> Bool {
        candidate.status == 1 || candidate.status == 2 || candidate.status == 3
    }

    private func startSessionTasks() {
        guard !isEndingSession else { return }
        if activeSession != nil, authSession != nil {
            Task { await NotificationManager.shared.requestPermission() }
        }
        sessionReconciliationTask?.cancel()
        sessionReconciliationTask = nil
        sessionAvailability = .checking
        let operation = sessionOperationGeneration
        recordDebugEvent("queue", "Starting session poll status=\(activeSession?.status ?? -1) queue=\(activeSession?.queuePosition ?? -1)")
        setStreamSession(nil, reason: "startSessionTasks.reset")
        if activeSession != nil, activeStreamSettings == nil {
            activeStreamSettings = settings
        }
        reopenToken = UUID()
        sessionPollTask?.cancel()
        endSessionPollBackgroundTask()

        telemetry = SessionTelemetry(pingMs: 0, fps: 0, packetLossPercent: 0, bitrateMbps: 0)
        // No 1 Hz ticker here any more. `sessionElapsedSeconds` was `@Published` and reassigned
        // every second for the whole life of a session, which published a change through the store
        // to *every* observing view — the catalog and the queue screen included — so that one
        // `LabeledContent` on a Settings page nobody was looking at could count up. Elapsed time is
        // derived from `activeSession.startedAt` on demand instead, and the surfaces that show it
        // ticking use `Text(_:style: .timer)`, which the system animates locally.

        let pollID = UUID()
        sessionPollID = pollID
        sessionPollTask = Task { [weak self] in
            guard let self else { return }
            // A finished poll clears itself, so restoring the surface can tell it has to start one.
            defer {
                if self.sessionPollID == pollID {
                    self.sessionPollID = nil
                    self.sessionPollTask = nil
                    self.endSessionPollBackgroundTask()
                }
            }
            let generation = self.authGeneration
            var previousStatus = self.activeSession?.status
            var consecutivePollFailures = 0
            var setupTimeoutStartedAt: Date?
            var setupTimeoutNotified = false
            var previousSetupStep: Int?
            var readyPollStreak = 0
            var readySince: Date?
            var loggedReadyForStreamer = false
            var dismissedOverlayAfterReady = false
            while !Task.isCancelled {
                guard let session = self.authSession, let active = self.activeSession else {
                    try? await Task.sleep(for: .seconds(2))
                    continue
                }
                self.refreshSessionPollBackgroundTask()
                do {
                    let refreshed = try await self.api.refreshSession(session)
                    try Task.checkCancellation()
                    guard generation == self.authGeneration, operation == self.sessionOperationGeneration else { break }
                    self.authSession = refreshed
                    self.persistAuthSession(refreshed)
                    let polled = try await self.api.pollSession(
                        session: refreshed,
                        activeSession: active,
                        settings: self.currentStreamerSettings
                    )
                    try Task.checkCancellation()
                    guard generation == self.authGeneration, operation == self.sessionOperationGeneration else { break }
                    consecutivePollFailures = 0
                    if self.sessionError?.hasPrefix("Session poll failed:") == true {
                        self.sessionError = nil
                    }
                    self.activeSession = polled
                    self.sessionAvailability = SessionLifecyclePolicy.isLaunchable(polled.status) ? .available : .unverified
                    if polled.status != active.status || polled.queuePosition != active.queuePosition
                        || polled.sessionControlBaseUrl != active.sessionControlBaseUrl {
                        self.recordDebugEvent("queue", "Session updated status=\(polled.status) queue=\(polled.queuePosition ?? -1) control=\(URL(string: polled.sessionControlBaseUrl ?? "")?.host ?? "zone")")
                    }
                    self.syncTrackedSessionSurface()
                    // Keep the presented streamer session stable while polling continues.
                    // Replacing the fullScreenCover item every poll can trigger reconnect churn.
                    self.logger.info(
                        "Poll id=\(polled.id, privacy: .public) status=\(polled.status) queue=\(polled.queuePosition ?? -1) showOverlay=\(self.showStreamLoading) signalingServer=\(polled.signalingServer ?? "nil", privacy: .public) signalingUrl=\(polled.signalingUrl ?? "nil", privacy: .public) mediaIp=\(polled.mediaIp ?? "nil", privacy: .public) mediaPort=\(polled.mediaPort)"
                    )
                    let readyForStreamer = self.isReadyForStreamer(polled)
                    if readyForStreamer {
                        readyPollStreak += 1
                        if readySince == nil {
                            readySince = Date()
                        }
                    } else {
                        readyPollStreak = 0
                        readySince = nil
                    }

                    let requiredReadyPollStreak = (polled.status == 2) ? 3 : 2
                    // Status=2 sessions can still be warming transport; hold briefly
                    // before first handoff to reduce early connection churn.
                    let requiredReadyHoldSeconds: TimeInterval = (polled.status == 2) ? 5 : 3
                    let readyHoldElapsed = readySince.map { Date().timeIntervalSince($0) } ?? 0
                    if readyPollStreak >= requiredReadyPollStreak
                        && readyHoldElapsed >= requiredReadyHoldSeconds
                        && !loggedReadyForStreamer
                        // The streamer is only presented to an app that is on screen.
                        && self.currentScenePhase == .active
                    {
                        if !self.supportsEmbeddedStreamer {
                            self.logger.notice(
                                "Session ready but embedded streamer unavailable on \(OpenNOWPlatform.displayName, privacy: .public)."
                            )
                            self.lastError = OpenNOWPlatform.streamingUnavailableReason
                            self.sessionError = self.lastError
                            self.showStreamLoading = false
                            self.queueOverlayVisible = false
                            self.syncTrackedSessionSurface()
                            self.sessionPollTask?.cancel()
                            continue
                        }
                        let handoffSession = await self.prepareSessionForStreamer(polled)
                        guard !Task.isCancelled, operation == self.sessionOperationGeneration else { break }
                        if self.currentScenePhase == .active {
                            self.logger.notice(
                                "Session ready for streamer handoff id=\(handoffSession.id, privacy: .public) status=\(handoffSession.status) readyStreak=\(readyPollStreak) readyHoldSeconds=\(Int(readyHoldElapsed)). Presenting iOS streamer."
                            )
                            if self.activeSession?.id == handoffSession.id {
                                self.activeSession = handoffSession
                            }
                            self.setStreamSession(handoffSession, reason: "sessionPollTask.handoffReady")
                            self.recordDebugEvent("stream", "Session ready for streamer handoff status=\(handoffSession.status)")
                            loggedReadyForStreamer = true
                            self.sessionPollTask?.cancel()
                        }
                    } else if !readyForStreamer {
                        loggedReadyForStreamer = false
                        dismissedOverlayAfterReady = false
                    }
                    if polled.status == 2 && previousStatus == 1 {
                        await NotificationManager.shared.sendQueueSetupNotification(gameTitle: polled.game.title)
                    }
                    if polled.status == 3 && previousStatus != 3 {
                        await NotificationManager.shared.sendQueueReadyNotification(gameTitle: polled.game.title)
                    }
                    previousStatus = polled.status
                    if setupTimeoutNotified && (!self.isInSetupPhase(polled) || polled.seatSetupStep != previousSetupStep) {
                        if self.sessionError == "Session setup is taking longer than expected. Please retry." {
                            self.sessionError = nil
                            self.lastError = nil
                        }
                        setupTimeoutNotified = false
                    }
                    if polled.seatSetupStep != previousSetupStep { setupTimeoutStartedAt = nil }
                    previousSetupStep = polled.seatSetupStep
                    if self.isInSetupPhase(polled) {
                        if setupTimeoutStartedAt == nil {
                            setupTimeoutStartedAt = Date()
                        } else if let startedAt = setupTimeoutStartedAt,
                                  Date().timeIntervalSince(startedAt) >= self.setupPhaseTimeoutSeconds,
                                  !setupTimeoutNotified {
                            self.logger.error("Setup phase timeout exceeded for session id=\(polled.id, privacy: .public)")
                            self.lastError = "Session setup is taking longer than expected. Please retry."
                            self.sessionError = self.lastError
                            setupTimeoutNotified = true
                        }
                    } else {
                        setupTimeoutStartedAt = nil
                        setupTimeoutNotified = false
                    }
                    if !readyForStreamer && !self.queueOverlayVisible {
                        // If the user minimized during queue/setup, keep the loading
                        // experience reopenable so they can return to it.
                        self.showStreamLoading = true
                    }
                    if loggedReadyForStreamer && self.queueOverlayVisible && !dismissedOverlayAfterReady {
                        // Close the full-screen queue overlay so streamer can present,
                        // but keep the compact top indicator alive.
                        self.queueOverlayVisible = false
                        self.showStreamLoading = true
                        dismissedOverlayAfterReady = true
                    }
                } catch where OpenNOWErrorPresenter.isCancellation(error) {
                    // Neither teardown nor a superseded poll is a failure. iOS can also cancel a
                    // request on its own, and then this poll carries on.
                    guard !Task.isCancelled, generation == self.authGeneration,
                          operation == self.sessionOperationGeneration else { break }
                } catch where (error as NSError).domain == "OpenNOW.Queue" {
                    guard !Task.isCancelled, operation == self.sessionOperationGeneration else { break }
                    self.logger.notice("CloudMatch ended the queue request. Clearing the local session.")
                    self.clearLocalSessionState(reason: "queue.abandoned")
                    self.showStreamLoading = false
                    self.queueOverlayVisible = false
                    self.resumableSessions.removeAll { $0.id == active.id }
                    self.lastError = error.localizedDescription
                    self.catalogError = self.lastError
                    self.recordDebugEvent("queue", "Provider ended queue request")
                    await NotificationManager.shared.cancelSessionNotifications()
                    break
                } catch where SessionLifecyclePolicy.isEnded(error) {
                    guard !Task.isCancelled, operation == self.sessionOperationGeneration else { break }
                    self.handleEndedSession(id: active.id)
                    break
                } catch {
                    guard !Task.isCancelled, operation == self.sessionOperationGeneration else { break }
                    consecutivePollFailures += 1
                    self.sessionAvailability = .unverified
                    self.syncTrackedSessionSurface()
                    self.logger.error("Session poll failed attempt=\(consecutivePollFailures) error=\(error.localizedDescription, privacy: .public)")
                    self.recordDebugEvent("queue", "Poll failed attempt=\(consecutivePollFailures) error=\(error.localizedDescription)")
                    // One dropped poll is normal on a phone changing networks. Only say so once the
                    // failures are consistent enough to mean something.
                    if consecutivePollFailures >= 3 {
                        self.lastError = "Session poll failed: \(OpenNOWErrorPresenter.message(for: error, fallback: "The session status could not be refreshed."))"
                        self.sessionError = self.lastError
                    }
                }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func isInQueuePhase(_ session: ActiveSession) -> Bool {
        QueueSessionPhase.isQueued(session)
    }

    private func isInSetupPhase(_ session: ActiveSession) -> Bool {
        QueueSessionPhase.isSettingUp(session)
    }

    private func isReadyForStreamer(_ session: ActiveSession) -> Bool {
        guard !StreamZonePolicy.isBlocked(session.streamingBaseUrl),
              !StreamZonePolicy.isBlocked(session.serverIp),
              !StreamZonePolicy.isBlocked(session.zone) else {
            return false
        }
        // Match desktop behavior: allow connect on status 2 or 3.
        // Keep signaling non-empty checks below to avoid premature handoff.
        guard session.status == 2 || session.status == 3 else { return false }
        if (session.adState?.sessionAdsRequired ?? session.adState?.isAdsRequired ?? false) {
            return false
        }
        if let queuePosition = session.queuePosition, queuePosition > 1 {
            return false
        }
        if session.transportPreferenceError(settings: activeStreamSettings ?? settings) != nil {
            return true
        }
        if session.usesNativeTransport(settings: activeStreamSettings ?? settings) {
            return !(session.nativeRtspsEndpoints ?? []).isEmpty
        }
        return hasUsableSignalingEndpoint(session) && hasUsableMediaEndpoint(session)
    }

    private func hasUsableSignalingEndpoint(_ session: ActiveSession) -> Bool {
        let signalingUrl = session.signalingUrl?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !signalingUrl.isEmpty, let parsed = URL(string: signalingUrl), normalizedEndpointHost(from: signalingUrl) != nil {
            let scheme = (parsed.scheme ?? "").lowercased()
            if scheme == "wss" || scheme == "ws" || scheme == "rtsps" || scheme == "rtsp" || scheme == "https" {
                return true
            }
        }

        let signalingServer = session.signalingServer?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !signalingServer.isEmpty else { return false }
        if let parsed = URL(string: "https://\(signalingServer)"),
           normalizedEndpointHost(from: parsed.host) != nil {
            return true
        }
        return normalizedEndpointHost(from: signalingServer) != nil
    }

    private func hasUsableMediaEndpoint(_ session: ActiveSession) -> Bool {
        guard session.mediaPort > 0 else { return true }
        if normalizedEndpointHost(from: session.mediaIp) != nil {
            return true
        }
        return false
    }

    private func prepareSessionForStreamer(_ session: ActiveSession) async -> ActiveSession {
        let generation = authGeneration
        let operation = sessionOperationGeneration
        guard session.status == 2 else { return session }
        // Refresh auth token so it's valid for the upcoming signaling connection.
        // Do NOT claim/migrate the session — the polled server has already handled
        // this session throughout queue/setup and is ready to serve WebRTC offers.
        // Migrating to a different server (via claimSession PUT) moves to a cold
        // server that hasn't set up its WebRTC endpoint and won't offer in time.
        // This matches desktop behavior: connect signaling directly to the polled server.
        guard let currentAuth = authSession else { return session }
        do {
            let refreshed = try await api.refreshSession(currentAuth)
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { return session }
            authSession = refreshed
            persistAuthSession(refreshed)
        } catch {
            logger.error(
                "Pre-handoff auth refresh failed id=\(session.id, privacy: .public) error=\(error.localizedDescription, privacy: .public)"
            )
        }
        logger.info(
            "Pre-handoff ready id=\(session.id, privacy: .public) signalingServer=\(session.signalingServer ?? "nil", privacy: .public) signalingUrl=\(session.signalingUrl ?? "nil", privacy: .public) mediaIp=\(session.mediaIp ?? "nil", privacy: .public)"
        )
        return session
    }

    private func reopenCurrentSession(_ session: ActiveSession) async {
        guard !isEndingSession, !isLaunchingSession else { return }
        let generation = authGeneration
        let operation = sessionOperationGeneration
        guard let currentAuth = authSession else {
            sessionAvailability = .unverified
            lastError = "Sign in first."
            return
        }
        sessionReconciliationTask?.cancel()
        sessionReconciliationTask = nil
        sessionAvailability = .checking
        isLaunchingSession = true
        defer {
            if operation == sessionOperationGeneration {
                isLaunchingSession = false
                if streamSession == nil && !showStreamLoading { startSessionReconciliation() }
            }
        }

        do {
            let refreshed = try await api.refreshSession(currentAuth)
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            authSession = refreshed
            persistAuthSession(refreshed)
            let requestedStreamSettings = nativeLaunchSettings(for: requestedReopenSettings, context: "reopenCurrentSession")
            let polled = try await api.pollSession(session: refreshed, activeSession: session, settings: requestedStreamSettings)
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            activeSession = polled
            sessionAvailability = SessionLifecyclePolicy.isLaunchable(polled.status) ? .available : .unverified
            guard SessionLifecyclePolicy.isLaunchable(polled.status) else {
                lastError = "The cloud session is still cleaning up. Check again in a moment."
                sessionError = lastError
                syncTrackedSessionSurface()
                return
            }
            guard isReadyForStreamer(polled) else {
                activeStreamSettings = requestedStreamSettings
                showStreamLoading = true
                queueOverlayVisible = true
                startSessionTasks()
                syncTrackedSessionSurface()
                return
            }

            let candidate = RemoteSessionCandidate(
                id: polled.id,
                appId: polled.allocatedAppId,
                status: polled.status,
                serverIp: polled.serverIp,
                streamSettingsSignature: nil,
                resolution: polled.negotiatedStreamProfile?.resolution,
                fps: polled.negotiatedStreamProfile?.fps,
                colorQuality: polled.negotiatedStreamProfile?.colorQuality,
                hdrEnabled: polled.finalizedStreamingFeatures?.trueHdr
            )
            var streamSettings = streamSettingsByAdoptingRemoteProfile(
                candidate, base: requestedStreamSettings, session: refreshed
            )
            // Experimental: a size or frame rate picked in the stream panel replaces the one the
            // session was allocated with, to see whether GeForce NOW honours it on a resume.
            let videoRequest = reopenVideoRequest.flatMap { $0.sessionId == session.id ? $0 : nil }
            if videoRequest != nil { reopenVideoRequest = nil }
            if let videoRequest {
                streamSettings.preferredResolution = videoRequest.resolution
                if let known = StreamSettingsResolver.resolutionChoices.first(where: { $0.value == videoRequest.resolution }) {
                    streamSettings.preferredAspectRatio = known.aspectRatio
                }
                streamSettings.preferredFPS = videoRequest.fps
                streamSettings.streamPreset = .custom
            }
            let claimTier = subscription?.membershipTier ?? refreshed.user.membershipTier
            let requestedProfile = StreamSettingsResolver.profile(for: streamSettings, membershipTier: claimTier)
            let claimed = try await api.claimSession(
                session: refreshed,
                candidate: candidate,
                game: session.game,
                streamingBaseUrl: session.streamingBaseUrl,
                vpcId: session.zone,
                settings: streamSettings,
                deviceId: persistentDeviceId(),
                touchProvisionedOverride: session.touchProvisioned,
                membershipTier: claimTier
            )
            try Task.checkCancellation()
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            let server = claimed.negotiatedStreamProfile
            logger.notice(
                "Reopen claimed requested=\(requestedProfile.resolutionString, privacy: .public)@\(requestedProfile.fps) changeRequested=\(videoRequest != nil) serverRecord=\(server?.resolution ?? "unknown", privacy: .public)@\(server?.fps ?? 0) polled=\(candidate.resolution ?? "unknown", privacy: .public)@\(candidate.fps ?? 0) tier=\(claimTier, privacy: .public)"
            )
            sessionReportAccumulator?.recordReopen(
                changeRequested: videoRequest != nil, requested: requestedProfile,
                serverRecordResolution: server?.resolution, serverRecordFps: server?.fps
            )
            activeSession = claimed
            activeStreamSettings = streamSettings
            sessionAvailability = .available
            setStreamSession(claimed, reason: "reopenStreamer.claimed")
            lastError = nil
            sessionError = nil
        } catch where OpenNOWErrorPresenter.isCancellation(error) {
            return
        } catch where SessionLifecyclePolicy.isEnded(error) {
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            handleEndedSession(id: session.id)
        } catch {
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            sessionAvailability = .unverified
            syncTrackedSessionSurface()
            lastError = "Couldn't check the cloud session. Your session has been kept; try again when your connection is available."
            sessionError = lastError
        }
    }

    private var isFreeTierUser: Bool {
        membershipTierIsFree(subscription?.membershipTier ?? user?.membershipTier)
    }

    private func reportQueueAdAction(
        adId: String,
        action: SessionAdAction,
        watchedTimeInMs: Int? = nil,
        completedAdDurationMs: Int? = nil,
        cancelReason: String? = nil,
        errorInfo: String? = nil
    ) async {
        guard let session = authSession, let active = activeSession else { return }
        let generation = authGeneration
        let operation = sessionOperationGeneration
        let pausedTimeInMs: Int? = {
            guard let startedAt = adStartedAtById[adId], action == .finish || action == .cancel else {
                return nil
            }
            let elapsed = max(0, Int(Date().timeIntervalSince(startedAt) * 1000))
            let adDurationMs = completedAdDurationMs
                ?? activeQueueAd?.adLengthInSeconds.flatMap { Int(exactly: ($0 * 1000).rounded()) }
                ?? activeQueueAd?.durationMs
            guard let adDurationMs, elapsed > adDurationMs else { return 0 }
            return elapsed - adDurationMs
        }()
        do {
            let refreshed = try await api.refreshSession(session)
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            authSession = refreshed
            persistAuthSession(refreshed)
            let updated = try await api.reportSessionAd(
                session: refreshed,
                activeSession: active,
                adId: adId,
                action: action,
                watchedTimeInMs: watchedTimeInMs,
                pausedTimeInMs: pausedTimeInMs,
                cancelReason: cancelReason,
                errorInfo: errorInfo,
                settings: settings
            )
            guard generation == authGeneration, operation == sessionOperationGeneration else { return }
            // Merge into what polling has learned since this report was sent.
            if var previous = activeSession, previous.id == updated.id {
                let terminalAction = action == .finish || action == .cancel
                if terminalAction {
                    previous.adState = removeSessionAdItem(previous.adState, adId: adId)
                }
                activeSession = mergeQueueSessionState(
                    previous: previous,
                    next: updated,
                    preserveMissingAdState: !terminalAction
                )
            }
            if action == .finish || action == .cancel {
                adStartedAtById.removeValue(forKey: adId)
            }
        } catch {
            logger.error(
                "Ad report failed action=\(action.rawValue, privacy: .public) adId=\(adId, privacy: .public) error=\(error.localizedDescription, privacy: .public)"
            )
        }
    }

    private func refreshSessionPollBackgroundTask() {
        #if os(tvOS)
        sessionPollBackgroundTaskActive = true
        #else
        guard currentScenePhase != .active,
              !sessionPollBackgroundAllowanceConsumed,
              sessionPollBackgroundTaskId == .invalid else {
            return
        }
        sessionPollBackgroundAllowanceConsumed = true
        sessionPollBackgroundTaskId = UIApplication.shared.beginBackgroundTask(withName: "OpenNOW.SessionPoll") { [weak self] in
            Task { @MainActor [weak self] in
                self?.endSessionPollBackgroundTask()
            }
        }
        #endif
    }

    private func endSessionPollBackgroundTask() {
        #if os(tvOS)
        sessionPollBackgroundTaskActive = false
        #else
        guard sessionPollBackgroundTaskId != .invalid else { return }
        UIApplication.shared.endBackgroundTask(sessionPollBackgroundTaskId)
        sessionPollBackgroundTaskId = .invalid
        #endif
    }

    private func restoreTrackedSessionIfNeeded() {
        guard let persisted = activeSession else {
            syncTrackedSessionSurface()
            return
        }
        if Date().timeIntervalSince(persisted.startedAt) > sessionRestoreMaxAgeSeconds {
            logger.notice("Discarding stale persisted session id=\(persisted.id, privacy: .public)")
            activeSession = nil
            showStreamLoading = false
            queueOverlayVisible = false
            syncTrackedSessionSurface()
            return
        }
        if !resumableSessions.contains(where: { $0.id == persisted.id }) {
            if remoteSessionsSnapshotLoaded {
                logger.notice(
                    "Discarding persisted session id=\(persisted.id, privacy: .public) because it is absent from refreshed active-session list."
                )
                clearLocalSessionState(reason: "restoreTrackedSessionIfNeeded.missingRemote")
                return
            }
            logger.notice(
                "Persisted session id=\(persisted.id, privacy: .public) not present in active-session list; keeping it pollable for jump back."
            )
        }
        guard sessionPollTask == nil else {
            syncTrackedSessionSurface()
            return
        }
        showStreamLoading = true
        queueOverlayVisible = false
        startSessionTasks()
        syncTrackedSessionSurface()
    }

    /// The Live Activity's progress tint: the theme's `focus` for a dark surface, because the
    /// activity draws its own dark panel in either appearance.
    private var queueActivityFocusHex: UInt32 {
        OpenNOWTheme(settings: settings).dark.focus.hex
    }

    private func syncTrackedSessionSurface() {
        let active = activeSession
        updateQueueTrend(for: active)
        if let active {
            QueueReadyAlert.announceIfNeeded(
                sessionId: active.id,
                isReady: sessionAvailability == .available && (isReadyForStreamer(active) || active.status == 3),
                enabled: settings.queueReadySound
            )
        }
        persistActiveSession(active)
        persistActiveStreamSettings(active == nil ? nil : activeStreamSettings)
        Task { [weak self] in
            guard let self else { return }
            let active = self.activeSession
            let enabled = self.settings.queueLiveActivitiesEnabled
            var state = enabled ? active.flatMap { self.queueActivityState(for: $0) } : nil
            state?.focusHex = self.queueActivityFocusHex
            await QueueLiveActivityManager.shared.sync(
                sessionId: active?.id,
                gameTitle: active?.game.title,
                storeName: active.map { self.queueActivityStoreName(for: $0) },
                state: state,
                keepsUnverifiedActivity: enabled && self.streamSession == nil && self.sessionAvailability != .available,
                canStartActivity: self.currentScenePhase == .active
            )
        }
    }

    /// Feeds the trend estimator, and resets it when the queue is no longer the thing on screen.
    /// A stale trend from the previous launch is worse than no trend at all.
    private func updateQueueTrend(for session: ActiveSession?) {
        guard let session, !QueueSessionPhase.isPastQueue(session),
              let position = session.queuePosition, position > 0 else {
            displayQueuePosition = nil
            queueTrendSessionId = nil
            if !queueTrend.samples.isEmpty {
                queueTrend.reset()
            }
            return
        }
        if queueTrendSessionId != session.id {
            queueTrendSessionId = session.id
            displayQueuePosition = nil
            queueTrend.reset()
        }
        // Android keeps the lowest displayed position for a session so delayed polls cannot
        // make the queue numeral jump backwards.
        let stablePosition = min(displayQueuePosition ?? position, position)
        displayQueuePosition = stablePosition
        queueTrend.record(position: position)
    }

    private func queueActivityStoreName(for session: ActiveSession) -> String {
        let store = session.game.platform.trimmingCharacters(in: .whitespacesAndNewlines)
        if !store.isEmpty {
            return gameStoreDisplayName(store)
        }
        if let firstStore = session.game.stores?.first?.trimmingCharacters(in: .whitespacesAndNewlines), !firstStore.isEmpty {
            return gameStoreDisplayName(firstStore)
        }
        return "Store"
    }

    private func queueActivityState(for session: ActiveSession) -> QueueActivityAttributes.ContentState? {
        if streamSession != nil || sessionAvailability != .available {
            return nil
        }
        if isReadyForStreamer(session) || session.status == 3 {
            return QueueActivityAttributes.ContentState(
                phase: .ready,
                headline: "Ready to play",
                detail: "Tap to jump back in",
                queueLabel: "Ready",
                queuePosition: session.queuePosition,
                progress: 1
            )
        }
        if isInQueuePhase(session) {
            let detail: String
            let queueLabel: String
            let position = displayQueuePosition ?? session.queuePosition
            if let queue = position {
                // The Live Activity is glanced at from the lock screen, so the estimate matters
                // more here than anywhere: it is the difference between checking every minute and
                // putting the phone down. It only appears when the estimator has earned it.
                let position = queue == 1 ? "Next in queue" : "Queue #\(queue)"
                if let estimate = queueTrend.estimate() {
                    detail = "\(position) · \(estimate.label)"
                } else if case .holding = queueTrend.trend() {
                    detail = "\(position) · holding"
                } else {
                    detail = position
                }
                queueLabel = queue == 1 ? "Soon" : "Q\(queue)"
            } else {
                detail = "Waiting in queue"
                queueLabel = "Queue"
            }
            return QueueActivityAttributes.ContentState(
                phase: .queued,
                headline: position == 1 ? "You're next" : "In queue",
                detail: detail,
                queueLabel: queueLabel,
                queuePosition: position,
                progress: queueTrend.progress(),
                waitStartedAt: session.startedAt
            )
        }
        if isInSetupPhase(session) || session.status == 2 {
            return QueueActivityAttributes.ContentState(
                phase: .waiting,
                headline: "Preparing your rig",
                detail: "Setting up your cloud rig",
                queueLabel: "Setup",
                queuePosition: nil,
                progress: nil,
                waitStartedAt: session.startedAt
            )
        }
        return nil
    }

    private func resolveGameForRemoteSession(_ candidate: RemoteSessionCandidate) -> CloudGame? {
        exactGameForRemoteSession(candidate) ?? featuredGames.first ?? allGames.first ?? libraryGames.first
    }

    /// The game whose launch app ID is the session's, without `resolveGameForRemoteSession`'s
    /// fallback to an unrelated game.
    private func exactGameForRemoteSession(_ candidate: RemoteSessionCandidate) -> CloudGame? {
        guard let appId = candidate.appId else { return nil }
        let matches: (CloudGame) -> Bool = { $0.launchAppId == appId || $0.launchOptions.contains(where: { $0.appId == appId }) }
        return allGames.first(where: matches) ?? libraryGames.first(where: matches)
            ?? importedGames.first(where: matches)
    }

    /// What resuming `candidate` asks for before the session's own profile is adopted: the global
    /// stream settings, with the game's own on top only when the session's game is known exactly.
    func resumeStreamSettings(for candidate: RemoteSessionCandidate) -> AppSettings {
        settings.applyingGameStreamOverride(forGameKey: exactGameForRemoteSession(candidate).map(catalogStableGameKey))
    }

    /// Resolved catalog entry for a remote session (for Jump back in, Session list, etc.).
    func gameForRemoteSession(_ candidate: RemoteSessionCandidate) -> CloudGame? {
        resolveGameForRemoteSession(candidate)
    }

    private func streamSessionChangeCallsite() -> String {
        // Keep this compact for console readability while still surfacing
        // which flow is clearing/presenting the streamer item binding.
        Thread.callStackSymbols
            .dropFirst(2)
            .prefix(5)
            .map { $0.replacingOccurrences(of: "\t", with: " ") }
            .joined(separator: " <- ")
    }

    private func setStreamSession(_ session: ActiveSession?, reason: String) {
        let oldId = streamSession?.id ?? "nil"
        let newId = session?.id ?? "nil"
        guard oldId != newId else { return }
        logger.notice(
            "streamSession reason=\(reason, privacy: .public) \(oldId, privacy: .public) -> \(newId, privacy: .public) callsite=\(self.streamSessionChangeCallsite(), privacy: .public)"
        )
        streamSession = session
        if let session {
            // A stream and the report of the one before it never share the screen.
            sessionReport = nil
            beginSessionReport(for: session)
        }
        syncTrackedSessionSurface()
    }

    #if os(tvOS)
    func clearTVAuthLogs() {
        tvAuthLogs.removeAll(keepingCapacity: true)
    }

    private func appendTVAuthLog(_ message: String) {
        tvAuthLogs.append(message)
        if tvAuthLogs.count > 60 {
            tvAuthLogs.removeFirst(tvAuthLogs.count - 60)
        }
    }
    #endif

    private static func loadSettings(from defaults: UserDefaults) -> AppSettings? {
        guard let data = defaults.data(forKey: "OpenNOW.iOS.settings") else { return nil }
        return try? JSONDecoder().decode(AppSettings.self, from: data)
    }

    private static func loadAuthSession(from defaults: UserDefaults) -> AuthSession? {
        guard let data = defaults.data(forKey: "OpenNOW.iOS.authSession") else { return nil }
        return try? JSONDecoder().decode(AuthSession.self, from: data)
    }

    private static func loadAuthState(from defaults: UserDefaults) -> PersistedAuthState {
        if let data = AuthKeychainStore.load(),
           let state = try? JSONDecoder().decode(PersistedAuthState.self, from: data) {
            return normalizedAuthState(state)
        }

        let migratedState: PersistedAuthState
        if let data = defaults.data(forKey: "OpenNOW.iOS.authState"),
           let state = try? JSONDecoder().decode(PersistedAuthState.self, from: data) {
            migratedState = normalizedAuthState(state)
        } else if let legacySession = loadAuthSession(from: defaults) {
            migratedState = PersistedAuthState(
                sessions: [legacySession],
                activeUserId: legacySession.user.userId,
                selectedProvider: legacySession.provider
            )
        } else {
            return PersistedAuthState()
        }
        if !migratedState.sessions.isEmpty,
           let encoded = try? JSONEncoder().encode(migratedState),
           AuthKeychainStore.save(encoded) {
            defaults.removeObject(forKey: "OpenNOW.iOS.authState")
            defaults.removeObject(forKey: "OpenNOW.iOS.authSession")
        }
        return migratedState
    }

    private static func normalizedAuthState(_ state: PersistedAuthState) -> PersistedAuthState {
        var seen = Set<String>()
        let sessions = state.sessions.filter { session in
            guard !session.user.userId.isEmpty, !seen.contains(session.user.userId) else { return false }
            seen.insert(session.user.userId)
            return true
        }
        let activeUserId = state.activeUserId.flatMap { id in
            sessions.contains(where: { $0.user.userId == id }) ? id : nil
        } ?? sessions.first?.user.userId
        return PersistedAuthState(
            sessions: sessions,
            activeUserId: activeUserId,
            selectedProvider: state.selectedProvider ?? sessions.first(where: { $0.user.userId == activeUserId })?.provider
        )
    }

    private static func loadActiveSession(from defaults: UserDefaults) -> ActiveSession? {
        guard let data = defaults.data(forKey: "OpenNOW.iOS.activeSession") else { return nil }
        return try? JSONDecoder().decode(ActiveSession.self, from: data)
    }

    private static func loadActiveStreamSettings(from defaults: UserDefaults) -> AppSettings? {
        guard let data = defaults.data(forKey: "OpenNOW.iOS.activeStreamSettings") else { return nil }
        return try? JSONDecoder().decode(AppSettings.self, from: data)
    }

    private func scheduleCatalogHydration(for session: AuthSession) {
        catalogHydrationTask?.cancel()
        catalogHydrationTask = Task { [weak self] in
            guard let self else { return }
            await self.hydrateCachedCatalog(for: session)
        }
    }

    private func hydrateCachedCatalog(for session: AuthSession) async {
        let generation = catalogCacheGeneration
        let contentGeneration = catalogContentGeneration
        let snapshot = await loadCachedCatalog(for: session)
        guard !Task.isCancelled, generation == catalogCacheGeneration,
              contentGeneration == catalogContentGeneration, accountIsCurrent(session.user.userId) else { return }
        if let snapshot {
            if allGames.isEmpty {
                allGames = snapshot.allGames
                featuredGames = snapshot.featuredGames.isEmpty ? Array(snapshot.allGames.prefix(8)) : snapshot.featuredGames
            }
            if libraryGames.isEmpty {
                libraryGames = snapshot.libraryGames
            }
            if !snapshot.vpcId.isEmpty {
                cachedVpcId = snapshot.vpcId
            }
            return
        }

        let legacyLibraryGames = await loadLegacyCachedLibraryGames(for: session)
        guard !Task.isCancelled, generation == catalogCacheGeneration,
              contentGeneration == catalogContentGeneration, accountIsCurrent(session.user.userId) else { return }
        if !legacyLibraryGames.isEmpty && (libraryGames.isEmpty) {
            libraryGames = legacyLibraryGames
        }
    }

    private func loadCachedCatalog(for session: AuthSession) async -> CachedCatalogSnapshot? {
        guard let data = defaults.data(forKey: catalogCacheKey(for: session.user.userId)) else {
            return nil
        }
        return await catalogSnapshotCodec.decode(data)
    }

    private func hydrateCachedAccount(for session: AuthSession, onlyMissing: Bool = false) {
        guard let snapshot = loadCachedAccount(for: session) else { return }
        if !onlyMissing || subscription == nil {
            subscription = snapshot.subscription
        }
        if !onlyMissing || accountConnectors.isEmpty {
            accountConnectors = snapshot.accountConnectors
        }
        if !onlyMissing || availableRegions.isEmpty {
            availableRegions = snapshot.availableRegions
        }
        if !snapshot.vpcId.isEmpty {
            cachedVpcId = snapshot.vpcId
        }
        if accountIsCurrent(session.user.userId) {
            var cachedUser = session.user
            cachedUser.membershipTier = snapshot.membershipTier
            let cachedSession = AuthSession(
                provider: session.provider,
                tokens: session.tokens,
                user: cachedUser
            )
            authSession = cachedSession
            user = cachedUser
        }
    }

    private func loadCachedAccount(for session: AuthSession) -> CachedAccountSnapshot? {
        guard let data = defaults.data(forKey: accountCacheKey(for: session.user.userId)) else {
            return nil
        }
        return try? JSONDecoder().decode(CachedAccountSnapshot.self, from: data)
    }

    private func persistCachedAccount(for session: AuthSession) {
        let snapshot = CachedAccountSnapshot(
            schemaVersion: 1,
            cachedAt: Date().timeIntervalSince1970,
            membershipTier: subscription?.membershipTier ?? user?.membershipTier ?? session.user.membershipTier,
            subscription: subscription,
            accountConnectors: accountConnectors,
            availableRegions: availableRegions,
            vpcId: cachedVpcId
        )
        guard let encoded = try? JSONEncoder().encode(snapshot) else { return }
        defaults.set(encoded, forKey: accountCacheKey(for: session.user.userId))
    }

    private func persistCachedCatalog(
        allGames: [CloudGame],
        featuredGames: [CloudGame],
        libraryGames: [CloudGame],
        vpcId: String,
        for session: AuthSession
    ) async {
        let snapshot = CachedCatalogSnapshot(
            schemaVersion: 1,
            cachedAt: Date().timeIntervalSince1970,
            vpcId: vpcId,
            allGames: allGames,
            featuredGames: featuredGames,
            libraryGames: libraryGames
        )
        let generation = catalogCacheGeneration
        guard let encoded = await catalogSnapshotCodec.encode(snapshot), !Task.isCancelled,
              generation == catalogCacheGeneration, accountIsCurrent(session.user.userId) else { return }
        defaults.set(encoded, forKey: catalogCacheKey(for: session.user.userId))
        defaults.removeObject(forKey: legacyLibraryGamesCacheKey(for: session.user.userId))
    }

    private func loadLegacyCachedLibraryGames(for session: AuthSession) async -> [CloudGame] {
        guard let data = defaults.data(forKey: legacyLibraryGamesCacheKey(for: session.user.userId)) else {
            return []
        }
        return await catalogSnapshotCodec.decodeLegacyLibrary(data)
    }

    private func removeCachedCatalog(forUserId userId: String) {
        defaults.removeObject(forKey: catalogCacheKey(for: userId))
        defaults.removeObject(forKey: legacyLibraryGamesCacheKey(for: userId))
    }

    private func removeCachedAccount(forUserId userId: String) {
        defaults.removeObject(forKey: accountCacheKey(for: userId))
    }

    private func removeAllCachedCatalog() {
        let prefixes = [
            "\(catalogCacheKeyPrefix).",
            "\(legacyLibraryGamesCacheKeyPrefix)."
        ]
        for key in defaults.dictionaryRepresentation().keys where prefixes.contains(where: { key.hasPrefix($0) }) {
            defaults.removeObject(forKey: key)
        }
    }

    private func removeAllCachedAccounts() {
        let prefix = "\(accountCacheKeyPrefix)."
        for key in defaults.dictionaryRepresentation().keys where key.hasPrefix(prefix) {
            defaults.removeObject(forKey: key)
        }
    }

    private func catalogCacheKey(for userId: String) -> String {
        "\(catalogCacheKeyPrefix).\(cacheDigest(for: userId))"
    }

    private func accountCacheKey(for userId: String) -> String {
        "\(accountCacheKeyPrefix).\(cacheDigest(for: userId))"
    }

    private func legacyLibraryGamesCacheKey(for userId: String) -> String {
        "\(legacyLibraryGamesCacheKeyPrefix).\(cacheDigest(for: userId))"
    }

    private func cacheDigest(for value: String) -> String {
        SHA256.hash(data: Data(value.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    private func persistAuthSession(_ session: AuthSession) {
        var state = currentAuthState()
        state.sessions.removeAll { $0.user.userId == session.user.userId }
        state.sessions.insert(session, at: 0)
        state.activeUserId = session.user.userId
        state.selectedProvider = session.provider
        persistAuthState(state)
    }

    /// What the Keychain currently holds, mirrored in memory.
    ///
    /// Reading it back was two IPC round-trips to `securityd` plus a full JSON decode, and the
    /// session poll asked for it every two seconds for the whole life of a queue and a stream.
    private func currentAuthState() -> PersistedAuthState {
        if let persistedAuthState { return persistedAuthState }
        let loaded = Self.loadAuthState(from: defaults)
        persistedAuthState = loaded
        return loaded
    }

    private func persistAuthState(_ state: PersistedAuthState) {
        let normalized = Self.normalizedAuthState(state)
        // The poll loop re-persists the auth session on every tick, and `refreshSession` returns
        // the same tokens until they are near expiry — so in the steady state this was encoding
        // every saved account and writing the Keychain twice a minute, on the main actor, to store
        // bytes it had just read. Rewriting identical state is not persistence, it is a stall: it
        // is what made a 30 fps progress bar stutter and image decodes queue behind it.
        guard normalized != persistedAuthState else { return }
        if normalized.sessions.isEmpty {
            AuthKeychainStore.delete()
        } else {
            guard let encoded = try? JSONEncoder().encode(normalized),
                  AuthKeychainStore.save(encoded) else {
                lastError = "Could not securely save account credentials in Keychain."
                return
            }
        }
        persistedAuthState = normalized
        savedAccounts = normalized.savedAccounts
        defaults.removeObject(forKey: authStateKey)
        defaults.removeObject(forKey: authSessionKey)
    }

    private func persistActiveSession(_ session: ActiveSession?) {
        guard let session else {
            defaults.removeObject(forKey: activeSessionSnapshotKey)
            return
        }
        if let encoded = try? JSONEncoder().encode(session) {
            defaults.set(encoded, forKey: activeSessionSnapshotKey)
        }
    }

    private func persistActiveStreamSettings(_ settings: AppSettings?) {
        guard let settings else {
            defaults.removeObject(forKey: activeStreamSettingsKey)
            defaults.removeObject(forKey: activeStreamBitrateIsSessionOnlyKey)
            return
        }
        if let encoded = try? JSONEncoder().encode(settings) {
            defaults.set(encoded, forKey: activeStreamSettingsKey)
        }
        defaults.set(activeStreamBitrateIsSessionOnly, forKey: activeStreamBitrateIsSessionOnlyKey)
    }

    private func persistentDeviceId() -> String {
        if let existing = defaults.string(forKey: deviceIdKey), !existing.isEmpty {
            return existing
        }
        let generated = SHA256.hash(data: Data(UUID().uuidString.utf8)).compactMap { String(format: "%02x", $0) }.joined()
        defaults.set(generated, forKey: deviceIdKey)
        return generated
    }
}
